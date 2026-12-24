use crate::content_state::{ContentMonitor, ContentState, FreezeState};
use crate::device::GpuDevice;
use crate::error::{CaptureError, Result};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use together_core::{ContentSize, SourceState};
use windows::core::{factory, IInspectable, Interface};
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureAccess,
    GraphicsCaptureAccessKind, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11ShaderResourceView, ID3D11Texture2D, D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindow, IsWindowVisible};

const PIXEL_FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
const POOL_BUFFERS: i32 = 3;
/// How long to wait for a full frame after the window grew before restarting the capture.
const RESIZE_WAIT: Duration = Duration::from_millis(150);
/// Upper limit of [`CaptureSession::set_min_interval`].
const MAX_MIN_INTERVAL: Duration = Duration::from_secs(60);

/// Tunables of a capture session.
#[derive(Debug, Clone)]
pub struct CaptureConfig {
    /// Show the system cursor in captured frames.
    pub capture_cursor: bool,
    /// Try `IsBorderRequired(false)` (the yellow capture border). The outcome is in
    /// [`CaptureSession::border_outcome`]; the border may still be shown.
    pub request_borderless: bool,
    /// A minimized/hidden window that delivered no frame for this long becomes `Paused`.
    pub pause_after: Duration,
    /// Period of the low-frequency state check (only the frame-timeout needs a timer).
    pub check_interval: Duration,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            capture_cursor: false,
            request_borderless: true,
            pause_after: Duration::from_millis(400),
            check_interval: Duration::from_millis(150),
        }
    }
}

/// Result of the attempt to remove the capture border. These are facts reported by the API,
/// not a claim that no border is visible.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BorderOutcome {
    /// `AppCapabilityAccessStatus` returned by `RequestAccessAsync(Borderless)` (raw value:
    /// 0 = DeniedBySystem, 1 = NotDeclaredByApp, 2 = DeniedByUser, 3 = UserPromptRequired,
    /// 4 = Allowed); `None` if the call failed.
    pub access_status: Option<i32>,
    /// `SetIsBorderRequired(false)` returned success.
    pub set_ok: bool,
    /// `IsBorderRequired` read back after the call (`None` if unreadable).
    pub is_border_required: Option<bool>,
    /// First error message, if any step failed.
    pub error: Option<String>,
}

/// Events emitted by a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureEvent {
    /// The state changed. `Lost` is final.
    StateChanged(SourceState),
    /// The content size of the source changed (the frame pool was recreated).
    ContentSizeChanged(ContentSize),
    /// The region became blank (black for a while: camera off or protected content) or
    /// shows content again. Only emitted while the source is Live.
    ContentStateChanged(ContentState),
    /// A soft hint that the Live source stopped updating (no frames, or frames with
    /// unchanged content for a long time) or updates again. Not an error. Only emitted
    /// while the source is Live.
    FreezeStateChanged(FreezeState),
}

/// The newest captured frame in a texture owned by the capture session.
///
/// `texture_size` is the allocated surface; only `content_size` of it is valid content
/// (they differ on the first frame after a resize). UV = `pixel / texture_size`.
#[derive(Clone)]
pub struct FrameSnapshot {
    pub texture: ID3D11Texture2D,
    pub srv: ID3D11ShaderResourceView,
    pub texture_size: ContentSize,
    pub content_size: ContentSize,
    /// Increments with every published frame.
    pub generation: u64,
    /// When Windows composed the picture.
    pub at: Instant,
}

// SAFETY: the texture and its SRV are free-threaded D3D11 resources of a device whose
// immediate context is multithread-protected; reference counting is atomic.
unsafe impl Send for FrameSnapshot {}
// SAFETY: see above.
unsafe impl Sync for FrameSnapshot {}

/// Called after each published frame, on a WinRT thread-pool thread or (for a frame deferred by
/// [`CaptureSession::set_min_interval`]) on the session's worker. Must be quick and
/// non-blocking, and must not drop the session.
pub type FrameCallback = Arc<dyn Fn(&FrameSnapshot) + Send + Sync>;

pub(crate) struct Persist {
    pub texture: ID3D11Texture2D,
    pub srv: ID3D11ShaderResourceView,
    pub size: ContentSize,
}

// SAFETY: same reasoning as for `FrameSnapshot`.
unsafe impl Send for Persist {}

struct Latest {
    persist: Option<Persist>,
    snapshot: Option<FrameSnapshot>,
    content: ContentSize,
    state: SourceState,
    last_frame: Instant,
}

/// Decides which frames are published under a minimum interval.
#[derive(Default)]
struct RateGate {
    last: Option<Instant>,
}

impl RateGate {
    /// Earliest time of the next frame. 1/8 of slack absorbs delivery jitter: a 60 Hz source
    /// capped at 33 ms must yield every second frame, not every third.
    fn due(&self, min: Duration) -> Option<Instant> {
        self.last.map(|t| t + (min - min / 8))
    }

    fn admit(&mut self, now: Instant, min: Duration) -> bool {
        let open = min.is_zero() || self.due(min).is_none_or(|due| now >= due);
        if open {
            self.last = Some(now);
        }
        open
    }
}

/// A held frame comes first: no restart happens while one is held, so the (possibly past)
/// resize deadline must not wake the worker then.
fn next_deadline(held: Option<Instant>, awaiting_resize: Option<Instant>) -> Option<Instant> {
    held.or(awaiting_resize.map(|t| t + RESIZE_WAIT))
}

/// State of the frame path, shared by the WGC callback and the worker.
#[derive(Default)]
struct Delivery {
    pool_size: SizeInt32,
    gate: RateGate,
    /// Newest frame that arrived too early; published by the worker if nothing newer comes.
    held: Option<Direct3D11CaptureFrame>,
    /// Set when a frame of a grown window was unusable and no complete one followed yet.
    awaiting_resize: Option<Instant>,
    closed: bool,
}

// SAFETY: WGC frames of a free-threaded pool are agile; access is serialised by a mutex.
unsafe impl Send for Delivery {}

struct Inner {
    gpu: Arc<GpuDevice>,
    hwnd: isize,
    config: CaptureConfig,
    latest: Mutex<Latest>,
    events: Mutex<Sender<CaptureEvent>>,
    on_frame: Mutex<Option<FrameCallback>>,
    frames: AtomicU64,
    delivery: Mutex<Delivery>,
    min_interval_nanos: AtomicU64,
    commands: Mutex<Sender<Command>>,
    /// Lets tests exercise the software gate on Windows builds that throttle themselves.
    #[cfg(test)]
    no_os_interval: std::sync::atomic::AtomicBool,
    border: Mutex<BorderOutcome>,
    /// `GraphicsCaptureItem.Size` at session creation (a minimized window reports a stale size).
    initial_item_size: Mutex<ContentSize>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A poisoned lock only means another callback panicked; the data is still usable.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Inner {
    fn emit(&self, e: CaptureEvent) {
        let _ = lock(&self.events).send(e);
    }

    /// Sets the state and emits an event if it changed. `Lost` is sticky.
    fn set_state(&self, new: SourceState) {
        let mut l = lock(&self.latest);
        if l.state == new || l.state == SourceState::Lost {
            return;
        }
        l.state = new;
        drop(l);
        self.emit(CaptureEvent::StateChanged(new));
    }

    fn window_hidden(&self) -> bool {
        let hwnd = HWND(self.hwnd as *mut _);
        // SAFETY: both calls accept any handle value and only read window state.
        unsafe { IsIconic(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() }
    }

    fn window_exists(&self) -> bool {
        // SAFETY: IsWindow accepts any handle value.
        unsafe { IsWindow(Some(HWND(self.hwnd as *mut _))).as_bool() }
    }

    /// Low-frequency check. A static but visible window delivers no frames and must stay
    /// `Live`, so a frame timeout alone never pauses; it must come with minimized/hidden.
    fn check(&self) {
        if !self.window_exists() {
            self.set_state(SourceState::Lost);
            return;
        }
        let (state, idle) = {
            let l = lock(&self.latest);
            (l.state, l.last_frame.elapsed())
        };
        let hidden = self.window_hidden();
        match state {
            SourceState::Live if hidden && idle >= self.config.pause_after => {
                self.set_state(SourceState::Paused)
            }
            SourceState::Paused if !hidden => self.set_state(SourceState::Live),
            _ => {}
        }
    }

    fn min_interval(&self) -> Duration {
        Duration::from_nanos(self.min_interval_nanos.load(Ordering::SeqCst))
    }

    fn command(&self, c: Command) {
        let _ = lock(&self.commands).send(c);
    }

    fn on_frame_arrived(&self, pool: &Direct3D11CaptureFramePool) {
        let mut d = lock(&self.delivery);
        // Keep only the newest queued frame; older ones return to the pool when dropped.
        let mut newest = None;
        while let Ok(f) = pool.TryGetNextFrame() {
            newest = Some(f);
        }
        let Some(frame) = newest else { return };
        if d.closed {
            return;
        }
        if d.gate.admit(Instant::now(), self.min_interval()) {
            d.held = None;
            self.publish(pool, &mut d, frame);
        } else if d.held.replace(frame).is_none() {
            // Dropped before the copy; the worker publishes it if it stays the newest.
            self.command(Command::Wake);
        }
    }

    /// When the worker has to act on the frame path, if at all.
    fn delivery_deadline(&self) -> Option<Instant> {
        let d = lock(&self.delivery);
        let held = d
            .held
            .as_ref()
            .map(|_| d.gate.due(self.min_interval()).unwrap_or_else(Instant::now));
        next_deadline(held, d.awaiting_resize)
    }

    /// Publishes a due held frame. True if the capture has to be restarted to get a frame.
    fn flush(&self, pool: &Direct3D11CaptureFramePool) -> bool {
        let mut d = lock(&self.delivery);
        if d.held.is_some() && d.gate.admit(Instant::now(), self.min_interval()) {
            if let Some(frame) = d.held.take() {
                self.publish(pool, &mut d, frame);
            }
        }
        let restart = d.held.is_none()
            && d.awaiting_resize
                .is_some_and(|t| t.elapsed() >= RESIZE_WAIT);
        if restart {
            d.awaiting_resize = None;
        }
        restart
    }

    /// Copies `frame` into the persistent texture and notifies. Runs under the delivery lock,
    /// which keeps frames in order.
    fn publish(
        &self,
        pool: &Direct3D11CaptureFramePool,
        d: &mut Delivery,
        frame: Direct3D11CaptureFrame,
    ) {
        let (Ok(cs), Ok(surface)) = (frame.ContentSize(), frame.Surface()) else {
            return;
        };
        if cs.Width <= 0 || cs.Height <= 0 {
            return;
        }
        let content = ContentSize::new(cs.Width as u32, cs.Height as u32);
        let Ok(access) = surface.cast::<IDirect3DDxgiInterfaceAccess>() else {
            return;
        };
        // SAFETY: the surface of a D3D11 frame pool is backed by an ID3D11Texture2D on our device.
        let Ok(src) = (unsafe { access.GetInterface::<ID3D11Texture2D>() }) else {
            return;
        };

        let size_changed = cs.Width != d.pool_size.Width || cs.Height != d.pool_size.Height;
        if size_changed
            && pool
                .Recreate(self.gpu.winrt(), PIXEL_FORMAT, POOL_BUFFERS, cs)
                .is_ok()
        {
            d.pool_size = cs;
        }

        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: valid out pointer.
        unsafe { src.GetDesc(&mut desc) };
        let tex_size = ContentSize::new(desc.Width, desc.Height);
        if content.width > tex_size.width || content.height > tex_size.height {
            // The window grew: this frame still lives in the old, smaller surface (its content
            // would not fit). The pool was recreated above, but a window that does not paint
            // again sends nothing more: the worker restarts the capture after `RESIZE_WAIT`.
            if d.awaiting_resize.is_none() {
                d.awaiting_resize = Some(Instant::now());
                self.command(Command::Wake);
            }
            return;
        }

        let (snapshot, content_changed) = {
            let mut l = lock(&self.latest);
            let reuse = l.persist.as_ref().is_some_and(|p| p.size == tex_size);
            if !reuse {
                match create_persist(&self.gpu, tex_size) {
                    Ok(p) => l.persist = Some(p),
                    Err(_) => return,
                }
            }
            let Some(p) = l.persist.as_ref() else { return };
            // SAFETY: both textures belong to the same device and have identical size/format.
            unsafe { self.gpu.context().CopyResource(&p.texture, &src) };
            let generation = self.frames.fetch_add(1, Ordering::SeqCst) + 1;
            let snap = FrameSnapshot {
                texture: p.texture.clone(),
                srv: p.srv.clone(),
                texture_size: tex_size,
                content_size: content,
                generation,
                at: composed_at(&frame),
            };
            l.snapshot = Some(snap.clone());
            let changed = l.content != content && !l.content.is_empty();
            l.content = content;
            l.last_frame = Instant::now();
            (snap, changed)
        };
        drop(frame);
        d.awaiting_resize = None;
        if content_changed {
            self.emit(CaptureEvent::ContentSizeChanged(content));
        }
        self.set_state(SourceState::Live);
        let cb = lock(&self.on_frame).clone();
        if let Some(cb) = cb {
            cb(&snapshot);
        }
    }
}

/// The time stamp of a frame counts like the performance counter, in units of 100 ns.
fn composed_at(frame: &Direct3D11CaptureFrame) -> Instant {
    let now = Instant::now();
    let (mut ticks, mut rate) = (0i64, 0i64);
    // SAFETY: valid out pointers.
    let known = unsafe {
        QueryPerformanceCounter(&mut ticks).is_ok() && QueryPerformanceFrequency(&mut rate).is_ok()
    };
    let Some(then) = frame
        .SystemRelativeTime()
        .ok()
        .filter(|_| known && rate > 0)
    else {
        return now;
    };
    let clock = (i128::from(ticks) * 10_000_000 / i128::from(rate)) as i64;
    let age = Duration::from_nanos(clock.saturating_sub(then.Duration).max(0) as u64 * 100);
    // An old picture that comes late, as after a pause, says nothing about movement.
    now.checked_sub(age.min(Duration::from_millis(200)))
        .unwrap_or(now)
}

pub(crate) fn create_persist(gpu: &GpuDevice, size: ContentSize) -> windows::core::Result<Persist> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size.width,
        Height: size.height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let mut texture = None;
    let mut srv = None;
    // SAFETY: valid descriptor and out pointers; the SRV is created from the texture just made.
    unsafe {
        gpu.device()
            .CreateTexture2D(&desc, None, Some(&mut texture))?;
        let texture = texture
            .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER))?;
        gpu.device()
            .CreateShaderResourceView(&texture, None, Some(&mut srv))?;
        let srv =
            srv.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER))?;
        Ok(Persist { texture, srv, size })
    }
}

enum Command {
    Stop,
    /// A new deadline exists on the frame path.
    Wake,
    MinInterval,
}

/// A running capture of one window. Dropping it stops the capture and releases all resources.
pub struct CaptureSession {
    inner: Arc<Inner>,
    cmd: Sender<Command>,
    worker: Option<JoinHandle<()>>,
}

impl CaptureSession {
    /// Starts capturing `hwnd`. Only call this for a window the user explicitly selected.
    ///
    /// Returns the session and the receiver for [`CaptureEvent`]s. The session starts `Live`
    /// (or `Paused` if the window is already minimized).
    pub fn start(
        gpu: Arc<GpuDevice>,
        hwnd: HWND,
        config: CaptureConfig,
    ) -> Result<(CaptureSession, Receiver<CaptureEvent>)> {
        if hwnd.0.is_null() {
            return Err(CaptureError::InvalidWindow);
        }
        // SAFETY: IsWindow accepts any handle value.
        if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            return Err(CaptureError::InvalidWindow);
        }
        if !GraphicsCaptureSession::IsSupported()? {
            return Err(CaptureError::Unsupported);
        }
        let (ev_tx, ev_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let inner = Arc::new(Inner {
            gpu,
            hwnd: hwnd.0 as isize,
            config,
            latest: Mutex::new(Latest {
                persist: None,
                snapshot: None,
                content: ContentSize::new(0, 0),
                state: SourceState::Live,
                last_frame: Instant::now(),
            }),
            events: Mutex::new(ev_tx),
            on_frame: Mutex::new(None),
            frames: AtomicU64::new(0),
            delivery: Mutex::new(Delivery::default()),
            min_interval_nanos: AtomicU64::new(0),
            commands: Mutex::new(cmd_tx.clone()),
            #[cfg(test)]
            no_os_interval: Default::default(),
            border: Mutex::new(BorderOutcome::default()),
            initial_item_size: Mutex::new(ContentSize::new(0, 0)),
        });
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
        let worker_inner = inner.clone();
        let worker = std::thread::Builder::new()
            .name("together-capture".into())
            .spawn(move || {
                let inner = worker_inner.clone();
                let work = AssertUnwindSafe(|| worker_main(worker_inner, cmd_rx, ready_tx));
                if catch_unwind(work).is_err() {
                    inner.set_state(SourceState::Lost); // the owner starts a new capture
                }
            })
            .map_err(|_| CaptureError::WorkerGone)?;
        match ready_rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                let _ = worker.join();
                return Err(e);
            }
            Err(_) => return Err(CaptureError::WorkerGone),
        }
        Ok((
            CaptureSession {
                inner,
                cmd: cmd_tx,
                worker: Some(worker),
            },
            ev_rx,
        ))
    }

    /// Registers the per-frame callback (replaces a previous one).
    pub fn set_on_frame(&self, cb: Option<FrameCallback>) {
        *lock(&self.inner.on_frame) = cb;
    }

    /// Publishes about one frame per `interval` (`None`: every frame; capped at 60 s); 1/8 of
    /// slack means frames can be as close as 7/8 of it. Earlier frames are dropped before the GPU copy; the last one of a burst is still
    /// published when the interval has passed. Also asks Windows to deliver less often where
    /// `MinUpdateInterval` exists.
    pub fn set_min_interval(&self, interval: Option<Duration>) {
        let nanos = interval
            .unwrap_or_default()
            .min(MAX_MIN_INTERVAL)
            .as_nanos() as u64;
        self.inner.min_interval_nanos.store(nanos, Ordering::SeqCst);
        self.inner.command(Command::MinInterval);
    }

    #[cfg(test)]
    pub(crate) fn disable_os_interval(&self) {
        self.inner.no_os_interval.store(true, Ordering::SeqCst);
    }

    /// The newest frame, if any frame arrived yet.
    pub fn latest(&self) -> Option<FrameSnapshot> {
        lock(&self.inner.latest).snapshot.clone()
    }

    pub fn state(&self) -> SourceState {
        lock(&self.inner.latest).state
    }

    /// Last known content size (0x0 before the first frame).
    pub fn content_size(&self) -> ContentSize {
        lock(&self.inner.latest).content
    }

    /// Total frames published since the start (frames skipped by
    /// [`Self::set_min_interval`] are not counted).
    pub fn frames_arrived(&self) -> u64 {
        self.inner.frames.load(Ordering::SeqCst)
    }

    /// The item size reported by WGC when the session was created. If the window was
    /// minimized at that moment this is NOT the real content size - never use it as a
    /// reference for region math (the S-01 bug).
    pub fn initial_item_size(&self) -> ContentSize {
        *lock(&self.inner.initial_item_size)
    }

    pub fn border_outcome(&self) -> BorderOutcome {
        lock(&self.inner.border).clone()
    }
}

impl Drop for CaptureSession {
    fn drop(&mut self) {
        let _ = self.cmd.send(Command::Stop);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

/// Initialises COM (MTA) for the worker thread and uninitialises it on every exit path.
struct ComGuard(bool);

impl ComGuard {
    fn mta() -> ComGuard {
        // SAFETY: balanced by CoUninitialize in Drop when initialisation succeeded.
        ComGuard(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: matches the successful CoInitializeEx in `mta`.
            unsafe { CoUninitialize() };
        }
    }
}

struct Setup {
    capture: Capture,
    item: GraphicsCaptureItem,
    closed_token: i64,
    /// `MinUpdateInterval` before any change; `None` if this Windows has no such property.
    default_interval: Option<TimeSpan>,
}

impl Setup {
    /// Best effort: the software gate caps the rate either way.
    fn apply_min_interval(&self, inner: &Inner) {
        #[cfg(test)]
        if inner.no_os_interval.load(Ordering::SeqCst) {
            return;
        }
        let Some(default) = self.default_interval else {
            return;
        };
        let min = inner.min_interval();
        let value = if min.is_zero() {
            default
        } else {
            TimeSpan {
                Duration: ((min - min / 8).as_nanos() / 100) as i64,
            }
        };
        let _ = self.capture.session.SetMinUpdateInterval(value);
    }

    /// Replaces the frame pool and capture session (a pool serves only one session): a new
    /// capture starts with a frame of the current content even if the window never paints
    /// again. The old capture stays if the new one cannot be created.
    fn restart(&mut self, inner: &Arc<Inner>) -> windows::core::Result<()> {
        let new = Capture::new(inner, &self.item)?;
        if inner.config.request_borderless {
            let _ = new.session.SetIsBorderRequired(false);
        }
        std::mem::replace(&mut self.capture, new).close();
        lock(&inner.delivery).held = None;
        self.apply_min_interval(inner);
        self.capture.session.StartCapture()
    }
}

/// One frame pool with its session and handler, not yet started.
struct Capture {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    frame_token: i64,
}

impl Capture {
    fn new(inner: &Arc<Inner>, item: &GraphicsCaptureItem) -> windows::core::Result<Capture> {
        let size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            inner.gpu.winrt(),
            PIXEL_FORMAT,
            POOL_BUFFERS,
            size,
        )?;
        let session = pool.CreateCaptureSession(item)?;
        let _ = session.SetIsCursorCaptureEnabled(inner.config.capture_cursor);
        lock(&inner.delivery).pool_size = size;
        let handler_inner = inner.clone();
        // The pool comes from the handler's `sender` argument: capturing a clone of it would
        // make a reference cycle (pool -> handler -> pool).
        let frame_token = pool.FrameArrived(&TypedEventHandler::<
            Direct3D11CaptureFramePool,
            IInspectable,
        >::new(move |sender, _| {
            if let Some(pool) = sender.as_ref() {
                handler_inner.on_frame_arrived(pool);
            }
            Ok(())
        }))?;
        Ok(Capture {
            pool,
            session,
            frame_token,
        })
    }

    fn close(&self) {
        let _ = self.pool.RemoveFrameArrived(self.frame_token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

fn setup(inner: &Arc<Inner>) -> Result<Setup> {
    let hwnd = HWND(inner.hwnd as *mut _);
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    // SAFETY: `hwnd` was validated with IsWindow by the caller; the item keeps no raw pointer.
    let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(hwnd)? };
    let size = item.Size()?;
    *lock(&inner.initial_item_size) =
        ContentSize::new(size.Width.max(0) as u32, size.Height.max(0) as u32);
    let capture = Capture::new(inner, &item)?;
    if inner.config.request_borderless {
        *lock(&inner.border) = request_borderless(&capture.session);
    }
    let default_interval = capture.session.MinUpdateInterval().ok();
    let closed_token = {
        let inner = inner.clone();
        item.Closed(
            &TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                inner.set_state(SourceState::Lost);
                Ok(())
            }),
        )?
    };
    capture.session.StartCapture()?;
    Ok(Setup {
        capture,
        item,
        closed_token,
        default_interval,
    })
}

fn request_borderless(session: &GraphicsCaptureSession) -> BorderOutcome {
    let mut out = BorderOutcome::default();
    match GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless)
        .and_then(|op| op.join())
    {
        Ok(status) => out.access_status = Some(status.0),
        Err(e) => out.error = Some(format!("RequestAccessAsync: {e}")),
    }
    match session.SetIsBorderRequired(false) {
        Ok(()) => out.set_ok = true,
        Err(e) => {
            out.error
                .get_or_insert_with(|| format!("SetIsBorderRequired: {e}"));
        }
    }
    out.is_border_required = session.IsBorderRequired().ok();
    out
}

fn worker_main(inner: Arc<Inner>, cmd: Receiver<Command>, ready: Sender<Result<()>>) {
    let _com = ComGuard::mta();
    let mut s = match setup(&inner) {
        Ok(s) => s,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    // A window that is already minimized/hidden will not deliver frames: it is Paused before
    // `start` returns.
    if inner.window_hidden() {
        inner.set_state(SourceState::Paused);
    }
    let _ = ready.send(Ok(()));
    // The loop sleeps until the next state check, a frame deadline or a command.
    let mut monitor = ContentMonitor::new();
    let mut next_check = Instant::now() + inner.config.check_interval;
    loop {
        let wake = inner
            .delivery_deadline()
            .map_or(next_check, |d| d.min(next_check));
        match cmd.recv_timeout(wake.saturating_duration_since(Instant::now())) {
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Command::MinInterval) => s.apply_min_interval(&inner),
            Ok(Command::Wake) | Err(RecvTimeoutError::Timeout) => {}
        }
        if inner.flush(&s.capture.pool) {
            // On failure the previous frame stays; the next paint of the window recovers.
            let _ = s.restart(&inner);
        }
        if Instant::now() < next_check {
            continue;
        }
        next_check = Instant::now() + inner.config.check_interval;
        inner.check();
        let frame = {
            let l = lock(&inner.latest);
            if l.state == SourceState::Live {
                l.snapshot.clone()
            } else {
                None
            }
        };
        let update = monitor.tick(&inner.gpu, frame.as_ref());
        if let Some(cs) = update.content {
            inner.emit(CaptureEvent::ContentStateChanged(cs));
        }
        if let Some(fs) = update.freeze {
            inner.emit(CaptureEvent::FreezeStateChanged(fs));
        }
    }
    drop(monitor);
    {
        let mut d = lock(&inner.delivery);
        d.closed = true;
        d.held = None;
    }
    let _ = s.item.RemoveClosed(s.closed_token);
    s.capture.close();
    // Release GPU objects held by the latest snapshot and the persistent texture.
    let mut l = lock(&inner.latest);
    l.snapshot = None;
    l.persist = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_frame_hides_an_overdue_resize_deadline() {
        let now = Instant::now();
        let held = now + Duration::from_secs(1);
        let overdue = now - Duration::from_secs(1);
        assert_eq!(next_deadline(Some(held), Some(overdue)), Some(held));
        assert_eq!(next_deadline(None, Some(now)), Some(now + RESIZE_WAIT));
        assert_eq!(next_deadline(None, None), None);
    }

    #[test]
    fn rate_gate_caps_jittery_sources_and_passes_everything_without_a_limit() {
        let t0 = Instant::now();
        let at = |us| t0 + Duration::from_micros(us);
        let cap = Duration::from_micros(33_333);
        let mut gate = RateGate::default();
        // One second of a jittery 60 Hz source gives 30 frames.
        let published = (0..60u64)
            .filter(|i| gate.admit(at(i * 16_667 - (i % 3) * 500 + 1_000), cap))
            .count();
        assert_eq!(published, 30);
        let mut gate = RateGate::default();
        assert!(gate.admit(t0, cap));
        assert!(!gate.admit(at(10_000), cap));
        assert!(gate.admit(at(10_000), Duration::ZERO));
        assert_eq!(gate.due(cap), Some(at(10_000) + (cap - cap / 8)));
    }
}
