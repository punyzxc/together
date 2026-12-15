use crate::content_state::{ContentMonitor, ContentState, FreezeState};
use crate::device::GpuDevice;
use crate::error::{CaptureError, Result};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use together_core::{ContentSize, SourceState};
use windows::core::{factory, IInspectable, Interface};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureAccess, GraphicsCaptureAccessKind,
    GraphicsCaptureItem, GraphicsCaptureSession,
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
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindow, IsWindowVisible};

const PIXEL_FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
const POOL_BUFFERS: i32 = 3;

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
    /// Increments with every captured frame.
    pub generation: u64,
}

// SAFETY: the texture and its SRV are free-threaded D3D11 resources of a device whose
// immediate context is multithread-protected; reference counting is atomic.
unsafe impl Send for FrameSnapshot {}
// SAFETY: see above.
unsafe impl Sync for FrameSnapshot {}

/// Called on a WinRT thread-pool thread after each new frame; must be quick and non-blocking.
pub type FrameCallback = Arc<dyn Fn(&FrameSnapshot) + Send + Sync>;

struct Persist {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    size: ContentSize,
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

struct Inner {
    gpu: Arc<GpuDevice>,
    hwnd: isize,
    config: CaptureConfig,
    latest: Mutex<Latest>,
    events: Mutex<Sender<CaptureEvent>>,
    on_frame: Mutex<Option<FrameCallback>>,
    frames: AtomicU64,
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

    fn on_frame_arrived(&self, pool: &Direct3D11CaptureFramePool, pool_size: &mut SizeInt32) {
        // Keep only the newest queued frame; older ones return to the pool when dropped.
        let mut newest = None;
        while let Ok(f) = pool.TryGetNextFrame() {
            newest = Some(f);
        }
        let Some(frame) = newest else { return };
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

        let size_changed = cs.Width != pool_size.Width || cs.Height != pool_size.Height;
        if size_changed
            && pool
                .Recreate(self.gpu.winrt(), PIXEL_FORMAT, POOL_BUFFERS, cs)
                .is_ok()
        {
            *pool_size = cs;
        }

        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: valid out pointer.
        unsafe { src.GetDesc(&mut desc) };
        let tex_size = ContentSize::new(desc.Width, desc.Height);
        if content.width > tex_size.width || content.height > tex_size.height {
            // The window grew: this frame still lives in the old, smaller surface (its content
            // would not fit). The pool was recreated above; the next frame is complete.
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
            };
            l.snapshot = Some(snap.clone());
            let changed = l.content != content && !l.content.is_empty();
            l.content = content;
            l.last_frame = Instant::now();
            (snap, changed)
        };
        drop(frame);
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

fn create_persist(gpu: &GpuDevice, size: ContentSize) -> windows::core::Result<Persist> {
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
            border: Mutex::new(BorderOutcome::default()),
            initial_item_size: Mutex::new(ContentSize::new(0, 0)),
        });
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
        let worker_inner = inner.clone();
        let worker = std::thread::Builder::new()
            .name("together-capture".into())
            .spawn(move || worker_main(worker_inner, cmd_rx, ready_tx))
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

    /// Total frames received from WGC since the start.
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
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    item: GraphicsCaptureItem,
    frame_token: i64,
    closed_token: i64,
}

fn setup(inner: &Arc<Inner>) -> Result<Setup> {
    let hwnd = HWND(inner.hwnd as *mut _);
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    // SAFETY: `hwnd` was validated with IsWindow by the caller; the item keeps no raw pointer.
    let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(hwnd)? };
    let size = item.Size()?;
    *lock(&inner.initial_item_size) =
        ContentSize::new(size.Width.max(0) as u32, size.Height.max(0) as u32);
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        inner.gpu.winrt(),
        PIXEL_FORMAT,
        POOL_BUFFERS,
        size,
    )?;
    let session = pool.CreateCaptureSession(&item)?;
    let _ = session.SetIsCursorCaptureEnabled(inner.config.capture_cursor);
    if inner.config.request_borderless {
        *lock(&inner.border) = request_borderless(&session);
    }

    let frame_token = {
        let inner = inner.clone();
        let pool_size = Mutex::new(size);
        // The pool comes from the handler's `sender` argument: capturing a clone of it would
        // make a reference cycle (pool -> handler -> pool).
        pool.FrameArrived(
            &TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(
                move |sender, _| {
                    if let Some(pool) = sender.as_ref() {
                        inner.on_frame_arrived(pool, &mut lock(&pool_size));
                    }
                    Ok(())
                },
            ),
        )?
    };
    let closed_token = {
        let inner = inner.clone();
        item.Closed(
            &TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                inner.set_state(SourceState::Lost);
                Ok(())
            }),
        )?
    };
    session.StartCapture()?;
    Ok(Setup {
        pool,
        session,
        item,
        frame_token,
        closed_token,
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
    let s = match setup(&inner) {
        Ok(s) => {
            let _ = ready.send(Ok(()));
            s
        }
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    // A window that is already minimized/hidden will not deliver frames: start Paused.
    if inner.window_hidden() {
        inner.set_state(SourceState::Paused);
    }
    // Stop (or a dropped sender) ends the loop; a timeout runs the low-frequency state check.
    let mut monitor = ContentMonitor::new();
    while let Err(RecvTimeoutError::Timeout) = cmd.recv_timeout(inner.config.check_interval) {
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
    let _ = s.pool.RemoveFrameArrived(s.frame_token);
    let _ = s.item.RemoveClosed(s.closed_token);
    let _ = s.session.Close();
    let _ = s.pool.Close();
    // Release GPU objects held by the latest snapshot and the persistent texture.
    let mut l = lock(&inner.latest);
    l.snapshot = None;
    l.persist = None;
}
