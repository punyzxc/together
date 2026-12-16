//! The overlay thread: window creation, message loop, rendering schedule, commands.

use crate::gfx::{CardSurface, DrawParams, Pipeline, Readback};
use crate::window::{self, WndShared};
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use together_core::{Border, CardId, ContentSize, PixelRect, RegionRect, Shape, SourceState};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11ShaderResourceView};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, INFINITE};
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MsgWaitForMultipleObjects, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    QS_ALLINPUT, WM_QUIT,
};

#[derive(Debug)]
pub enum OverlayError {
    /// The overlay thread is gone or did not answer in time.
    HostGone,
    /// The card id is unknown (already destroyed).
    UnknownCard,
    /// The card is hidden or has no drawable size, so nothing can be rendered.
    NotRenderable,
    /// The region is non-finite or degenerate.
    InvalidRegion(together_core::RegionError),
    Windows(windows::core::Error),
}

impl fmt::Display for OverlayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OverlayError::HostGone => f.write_str("overlay thread is not running"),
            OverlayError::UnknownCard => f.write_str("unknown card"),
            OverlayError::NotRenderable => f.write_str("card is not renderable"),
            OverlayError::InvalidRegion(e) => write!(f, "invalid region: {e}"),
            OverlayError::Windows(e) => write!(f, "windows error: {e}"),
        }
    }
}

impl std::error::Error for OverlayError {}

impl From<windows::core::Error> for OverlayError {
    fn from(e: windows::core::Error) -> Self {
        OverlayError::Windows(e)
    }
}

pub type Result<T> = std::result::Result<T, OverlayError>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Maximum frame rate of a card. The renderer never presents faster than this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FpsCap {
    F15,
    F30,
    F60,
}

impl FpsCap {
    pub fn interval(self) -> Duration {
        Duration::from_micros(match self {
            FpsCap::F15 => 66_667,
            FpsCap::F30 => 33_333,
            FpsCap::F60 => 16_667,
        })
    }
}

/// Auto-reset Win32 event used to wake the overlay thread.
struct Event(HANDLE);

// SAFETY: event handles may be signalled from any thread.
unsafe impl Send for Event {}
// SAFETY: as above.
unsafe impl Sync for Event {}

impl Event {
    fn new() -> Result<Event> {
        // SAFETY: creates an unnamed auto-reset, initially non-signalled event.
        Ok(Event(unsafe { CreateEventW(None, false, false, None)? }))
    }

    fn set(&self) {
        // SAFETY: the handle is valid for the lifetime of `self`.
        unsafe {
            let _ = SetEvent(self.0);
        }
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the handle was created in `new` and is closed exactly once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// A texture the card samples from, with its sizes. Usually built from a capture snapshot.
#[derive(Clone)]
pub struct FrameInput {
    pub srv: ID3D11ShaderResourceView,
    /// Allocated texture size.
    pub texture_size: ContentSize,
    /// Valid content inside the texture (top-left aligned).
    pub content_size: ContentSize,
    /// Changes with every new frame.
    pub generation: u64,
}

// SAFETY: the SRV is a free-threaded D3D11 resource on a multithread-protected device.
unsafe impl Send for FrameInput {}
// SAFETY: as above.
unsafe impl Sync for FrameInput {}

struct SlotInner {
    frame: Mutex<Option<FrameInput>>,
    /// Bumped every time a published frame is cleared. Cards compare it with the epoch they
    /// last saw, so a clear is noticed even when the next frame reuses an old generation.
    epoch: AtomicU64,
    wake: Arc<Event>,
}

/// Where a card gets its frames. `set` is cheap and wakes the overlay thread.
#[derive(Clone)]
pub struct FrameSlot(Arc<SlotInner>);

impl FrameSlot {
    /// Publishes a new frame (call from the capture callback).
    pub fn set(&self, frame: FrameInput) {
        *lock(&self.0.frame) = Some(frame);
        self.0.wake.set();
    }

    /// Drops the current frame and its GPU references.
    pub fn clear(&self) {
        {
            let mut g = lock(&self.0.frame);
            if g.take().is_some() {
                self.0.epoch.fetch_add(1, Ordering::SeqCst);
            }
        }
        self.0.wake.set();
    }

    fn epoch(&self) -> u64 {
        self.0.epoch.load(Ordering::SeqCst)
    }

    fn get(&self) -> Option<FrameInput> {
        lock(&self.0.frame).clone()
    }
}

/// Position and size of a card window in physical screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Initial configuration of a card. Position and size are physical screen pixels.
pub struct CardConfig {
    pub position: (i32, i32),
    pub size: (u32, u32),
    pub region: RegionRect,
    pub shape: Shape,
    pub border: Border,
    pub fps: FpsCap,
    /// Keep the width / height ratio while resizing with the mouse.
    pub aspect_lock: bool,
    pub click_through: bool,
    pub visible: bool,
    pub frames: FrameSlot,
}

/// Capacity of the overlay event queue; further events are dropped and counted.
const EVENT_QUEUE: usize = 64;

/// Asynchronous notifications from the overlay thread (see `OverlayHost::try_recv_event`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayEvent {
    /// `SetWindowDisplayAffinity` failed for a card (`code` is the failure HRESULT) while
    /// asking for `requested` (`true` = exclude, `false` = allow capture). The card keeps
    /// whatever affinity it had before; nothing guarantees exclusion.
    CaptureExclusionFailed {
        card: CardId,
        code: i32,
        requested: bool,
    },
    /// The OS accepted the display affinity for a card. This is not a promise that every
    /// capture path leaves the card out (best effort, R-09).
    CaptureExclusionApplied { card: CardId, excluded: bool },
}

struct CardInfo {
    hwnd: isize,
    presented: AtomicU64,
    click_through: AtomicBool,
}

enum Update {
    Region(RegionRect),
    Shape(Shape),
    Border(Border),
    Fps(FpsCap),
    State(SourceState),
    ClickThrough(bool),
    AspectLock(bool),
    Frames(FrameSlot),
    Visible(bool),
    Move(i32, i32),
    Resize(u32, u32),
    Topmost,
    ExcludeFromCapture(bool),
    Redraw,
}

enum Cmd {
    Create(CardConfig, Sender<Result<(CardId, Arc<CardInfo>)>>),
    Update(CardId, Update),
    Readback(CardId, Sender<Result<Readback>>),
    Destroy(CardId),
    ClickThroughAll(bool, Sender<usize>),
    ExcludeFromCaptureAll(bool, Sender<usize>),
    Shutdown,
}

struct HostShared {
    tx: Mutex<Sender<Cmd>>,
    wake: Arc<Event>,
}

impl HostShared {
    fn send(&self, c: Cmd) -> Result<()> {
        lock(&self.tx).send(c).map_err(|_| OverlayError::HostGone)?;
        self.wake.set();
        Ok(())
    }
}

/// The overlay thread. Dropping it destroys all cards and releases every GPU/window resource.
pub struct OverlayHost {
    shared: Arc<HostShared>,
    events: Mutex<Receiver<OverlayEvent>>,
    dropped_events: Arc<AtomicU64>,
    thread: Option<JoinHandle<()>>,
}

impl OverlayHost {
    /// Starts the overlay thread on `device` (share it with the capture session).
    pub fn new(device: ID3D11Device) -> Result<OverlayHost> {
        let (tx, rx) = mpsc::channel();
        let wake = Arc::new(Event::new()?);
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
        let (ev_tx, ev_rx) = mpsc::sync_channel::<OverlayEvent>(EVENT_QUEUE);
        let dropped_events = Arc::new(AtomicU64::new(0));
        let thread_dropped = dropped_events.clone();
        let thread_wake = wake.clone();
        let device = SendDevice(device);
        let thread = std::thread::Builder::new()
            .name("together-overlay".into())
            .spawn(move || overlay_main(device, rx, thread_wake, ready_tx, ev_tx, thread_dropped))
            .map_err(|_| OverlayError::HostGone)?;
        match ready_rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                let _ = thread.join();
                return Err(e);
            }
            Err(_) => return Err(OverlayError::HostGone),
        }
        Ok(OverlayHost {
            shared: Arc::new(HostShared {
                tx: Mutex::new(tx),
                wake,
            }),
            events: Mutex::new(ev_rx),
            dropped_events,
            thread: Some(thread),
        })
    }

    /// Next pending overlay event, if any (polling; the event queue is bounded, see
    /// [`OverlayHost::dropped_events`]).
    pub fn try_recv_event(&self) -> Option<OverlayEvent> {
        lock(&self.events).try_recv().ok()
    }

    /// Number of events dropped because nobody drained the bounded event queue
    /// (`EVENT_QUEUE` entries). The overlay thread never blocks on it.
    pub fn dropped_events(&self) -> u64 {
        self.dropped_events.load(Ordering::SeqCst)
    }

    /// Sets the host-wide "exclude cards from screen capture" setting (used by every card
    /// created afterwards; default `true`), applies it to every card and returns how many cards
    /// were addressed. Blocks until the overlay thread has applied it (bounded wait); the
    /// outcome per card arrives as an `OverlayEvent`. Best effort, see R-09.
    pub fn set_exclude_from_capture_all(&self, excluded: bool) -> Result<usize> {
        let (tx, rx) = mpsc::channel();
        self.shared.send(Cmd::ExcludeFromCaptureAll(excluded, tx))?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| OverlayError::HostGone)
    }

    /// A new frame slot wired to this host's wake-up event.
    pub fn frame_slot(&self) -> FrameSlot {
        FrameSlot(Arc::new(SlotInner {
            frame: Mutex::new(None),
            epoch: AtomicU64::new(0),
            wake: self.shared.wake.clone(),
        }))
    }

    /// Turns click-through on or off for every card and returns how many cards changed.
    /// Blocks until the overlay thread has applied it (bounded wait).
    pub fn set_click_through_all(&self, on: bool) -> Result<usize> {
        let (tx, rx) = mpsc::channel();
        self.shared.send(Cmd::ClickThroughAll(on, tx))?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| OverlayError::HostGone)
    }

    /// The call for the host's global "exit click-through" hotkey: makes every card
    /// hit-testable again. Safe to call from any thread, at any time, repeatedly.
    pub fn exit_click_through(&self) -> Result<usize> {
        self.set_click_through_all(false)
    }

    /// Creates a card window. Blocks until the window exists.
    pub fn create_card(&self, config: CardConfig) -> Result<CardHandle> {
        let (tx, rx) = mpsc::channel();
        self.shared.send(Cmd::Create(config, tx))?;
        let (id, info) = rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| OverlayError::HostGone)??;
        Ok(CardHandle {
            id,
            info,
            host: self.shared.clone(),
        })
    }
}

impl Drop for OverlayHost {
    fn drop(&mut self) {
        let _ = self.shared.send(Cmd::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Handle to one card. Dropping it destroys the card window.
pub struct CardHandle {
    id: CardId,
    info: Arc<CardInfo>,
    host: Arc<HostShared>,
}

impl CardHandle {
    pub fn id(&self) -> CardId {
        self.id
    }

    /// Native window handle (for diagnostics and tests).
    pub fn hwnd(&self) -> HWND {
        HWND(self.info.hwnd as *mut _)
    }

    /// Number of frames presented so far.
    pub fn presented(&self) -> u64 {
        self.info.presented.load(Ordering::SeqCst)
    }

    pub fn is_click_through(&self) -> bool {
        self.info.click_through.load(Ordering::SeqCst)
    }

    /// Current window bounds in physical screen pixels (what the host persists as the card's
    /// placement). `None` if the window is gone.
    pub fn bounds(&self) -> Option<CardBounds> {
        let mut r = windows::Win32::Foundation::RECT::default();
        // SAFETY: GetWindowRect may be called from any thread; the out pointer is valid.
        unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(self.hwnd(), &mut r) }
            .ok()?;
        Some(CardBounds {
            x: r.left,
            y: r.top,
            width: (r.right - r.left).max(0) as u32,
            height: (r.bottom - r.top).max(0) as u32,
        })
    }

    /// Asks Windows to leave this card out of screen capture (`true`) or not (`false`). Applied
    /// on the overlay thread; the result is reported as an `OverlayEvent`. Best effort (R-09):
    /// it does not promise the card is hidden from every capture path.
    pub fn set_exclude_from_capture(&self, excluded: bool) -> Result<()> {
        self.update(Update::ExcludeFromCapture(excluded))
    }

    /// Puts the card back above other topmost windows without activating it.
    pub fn reassert_topmost(&self) -> Result<()> {
        self.update(Update::Topmost)
    }

    fn update(&self, u: Update) -> Result<()> {
        self.host.send(Cmd::Update(self.id, u))
    }

    pub fn set_region(&self, r: RegionRect) -> Result<()> {
        let r = r.validated().map_err(OverlayError::InvalidRegion)?;
        self.update(Update::Region(r))
    }

    pub fn set_shape(&self, s: Shape) -> Result<()> {
        self.update(Update::Shape(s))
    }

    pub fn set_border(&self, b: Border) -> Result<()> {
        self.update(Update::Border(b))
    }

    pub fn set_fps(&self, f: FpsCap) -> Result<()> {
        self.update(Update::Fps(f))
    }

    /// `Paused` and `Lost` show a dimmed / dark card with a glyph; the stale frame never
    /// pretends to be live.
    pub fn set_state(&self, s: SourceState) -> Result<()> {
        self.update(Update::State(s))
    }

    /// Click-through on/off. See the module docs of `window::set_click_through` for the
    /// style combination that works with DirectComposition windows.
    pub fn set_click_through(&self, on: bool) -> Result<()> {
        self.info.click_through.store(on, Ordering::SeqCst);
        self.update(Update::ClickThrough(on))
    }

    /// Locks the current window ratio for mouse resizing.
    pub fn set_aspect_lock(&self, on: bool) -> Result<()> {
        self.update(Update::AspectLock(on))
    }

    pub fn set_frames(&self, slot: FrameSlot) -> Result<()> {
        self.update(Update::Frames(slot))
    }

    /// Hidden cards do not render.
    pub fn set_visible(&self, v: bool) -> Result<()> {
        self.update(Update::Visible(v))
    }

    pub fn move_to(&self, x: i32, y: i32) -> Result<()> {
        self.update(Update::Move(x, y))
    }

    pub fn resize(&self, w: u32, h: u32) -> Result<()> {
        self.update(Update::Resize(w, h))
    }

    /// Forces a redraw (e.g. after changing a property while no new frame arrives).
    pub fn redraw(&self) -> Result<()> {
        self.update(Update::Redraw)
    }

    /// Renders the card now and returns its back buffer (BGRA, premultiplied alpha) as it is
    /// presented. For tests and diagnostics only.
    pub fn readback(&self) -> Result<Readback> {
        let (tx, rx) = mpsc::channel();
        self.host.send(Cmd::Readback(self.id, tx))?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| OverlayError::HostGone)?
    }
}

impl Drop for CardHandle {
    fn drop(&mut self) {
        let _ = self.host.send(Cmd::Destroy(self.id));
    }
}

struct SendDevice(ID3D11Device);
// SAFETY: ID3D11Device is free-threaded.
unsafe impl Send for SendDevice {}

struct Card {
    info: Arc<CardInfo>,
    hwnd: HWND,
    wnd: Arc<WndShared>,
    /// `f32::to_bits` of the ratio the user asked to lock; 0 = none.
    user_aspect_bits: u32,
    surface: CardSurface,
    region: RegionRect,
    shape: Shape,
    border: Border,
    fps: FpsCap,
    state: SourceState,
    visible: bool,
    frames: FrameSlot,
    last_generation: Option<u64>,
    /// Slot epoch this card has already reacted to.
    seen_epoch: u64,
    last_present: Option<Instant>,
    dirty: bool,
    readbacks: Vec<Sender<Result<Readback>>>,
}

impl Card {
    /// Publishes the effective aspect lock to the window procedure: a shape that forces a
    /// ratio (Square) wins over the user's lock.
    fn sync_aspect(&self) {
        let bits = self
            .shape
            .forced_aspect()
            .map_or(self.user_aspect_bits, f32::to_bits);
        self.wnd.aspect_bits.store(bits, Ordering::Relaxed);
    }

    fn needs_frame_draw(&self) -> bool {
        self.visible
            && self.state == SourceState::Live
            && lock(&self.frames.0.frame)
                .as_ref()
                .is_some_and(|f| Some(f.generation) != self.last_generation)
    }

    /// Draws the card. `force` ignores the fps cap.
    fn render(&mut self, pipe: &Pipeline) {
        let frame = self.frames.get();
        let crop = frame
            .as_ref()
            .and_then(|f| self.region.to_pixels(f.content_size))
            .unwrap_or(PixelRect {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            });
        let dp = DrawParams {
            srv: frame.as_ref().map(|f| &f.srv),
            tex_size: frame
                .as_ref()
                .map_or((1, 1), |f| (f.texture_size.width, f.texture_size.height)),
            crop,
            shape: self.shape,
            border: self.border,
            state: self.state,
        };
        let want_readback = !self.readbacks.is_empty();
        match self.surface.draw(pipe, &dp, want_readback) {
            Ok(img) => {
                self.info.presented.fetch_add(1, Ordering::SeqCst);
                self.last_present = Some(Instant::now());
                self.dirty = false;
                if let Some(f) = &frame {
                    self.last_generation = Some(f.generation);
                }
                if let Some(img) = img {
                    for r in self.readbacks.drain(..) {
                        let _ = r.send(Ok(img.clone()));
                    }
                }
            }
            Err(e) => {
                let msg = e.to_string();
                for r in self.readbacks.drain(..) {
                    let _ = r.send(Err(OverlayError::Windows(windows::core::Error::new(
                        windows::Win32::Foundation::E_FAIL,
                        msg.clone(),
                    ))));
                }
                self.dirty = false;
            }
        }
    }
}

struct Overlay {
    events: SyncSender<OverlayEvent>,
    dropped_events: Arc<AtomicU64>,
    /// Host-wide "exclude cards from screen capture" setting (best effort, R-09), owned by the
    /// overlay thread so creation and changes are strictly ordered. New cards get this value.
    exclude: bool,
    pipe: Pipeline,
    class: Vec<u16>,
    cards: HashMap<u64, Card>,
    next_id: u64,
}

impl Overlay {
    fn apply_exclusion(&self, id: CardId, hwnd: HWND, excluded: bool) {
        let ev = match window::set_capture_exclusion(hwnd, excluded) {
            Ok(()) => OverlayEvent::CaptureExclusionApplied { card: id, excluded },
            Err(code) => OverlayEvent::CaptureExclusionFailed {
                card: id,
                code,
                requested: excluded,
            },
        };
        if self.events.try_send(ev).is_err() {
            self.dropped_events.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn create(&mut self, cfg: CardConfig) -> Result<(CardId, Arc<CardInfo>)> {
        let (mut w, mut h) = (
            cfg.size.0.max(window::MIN_CARD_SIZE as u32),
            cfg.size.1.max(window::MIN_CARD_SIZE as u32),
        );
        if cfg.shape.forced_aspect().is_some() {
            w = w.min(h);
            h = w;
        }
        let region = cfg
            .region
            .validated()
            .map_err(OverlayError::InvalidRegion)?;
        let wnd = WndShared::new(w, h);
        wnd.set_shape(cfg.shape);
        let hwnd =
            window::create_card_window(&self.class, cfg.position.0, cfg.position.1, w, h, &wnd)?;
        // Apply the capture affinity before the window is shown or rendered, so a card that
        // appears during a screen share is never capturable for a moment (when the OS accepts it).
        let id = self.next_id;
        self.next_id += 1;
        self.apply_exclusion(CardId(id), hwnd, self.exclude);
        let surface = match CardSurface::new(&self.pipe, hwnd, w, h) {
            Ok(s) => s,
            Err(e) => {
                window::destroy(hwnd);
                return Err(e);
            }
        };
        let user_aspect_bits = if cfg.aspect_lock {
            (w as f32 / h as f32).to_bits()
        } else {
            0
        };
        let info = Arc::new(CardInfo {
            hwnd: hwnd.0 as isize,
            presented: AtomicU64::new(0),
            click_through: AtomicBool::new(cfg.click_through),
        });
        let mut card = Card {
            info: info.clone(),
            hwnd,
            wnd,
            user_aspect_bits,
            surface,
            region,
            shape: cfg.shape,
            border: cfg.border,
            fps: cfg.fps,
            state: SourceState::Live,
            visible: cfg.visible,
            seen_epoch: cfg.frames.epoch(),
            frames: cfg.frames,
            last_generation: None,
            last_present: None,
            dirty: true,
            readbacks: Vec::new(),
        };
        card.sync_aspect();
        if cfg.click_through {
            window::set_click_through(hwnd, true);
        }
        if cfg.visible {
            window::show_no_activate(hwnd, true);
            card.render(&self.pipe);
        }
        self.cards.insert(id, card);
        Ok((CardId(id), info))
    }

    fn update(&mut self, id: CardId, u: Update) {
        if let Update::ExcludeFromCapture(on) = u {
            if let Some(hwnd) = self.cards.get(&id.0).map(|c| c.hwnd) {
                self.apply_exclusion(id, hwnd, on);
            }
            return;
        }
        let Some(c) = self.cards.get_mut(&id.0) else {
            return;
        };
        match u {
            Update::Region(r) => {
                if let Ok(r) = r.validated() {
                    c.region = r;
                }
            }
            Update::Shape(s) => {
                c.shape = s;
                c.wnd.set_shape(s);
                c.sync_aspect();
                if s.forced_aspect().is_some() {
                    let side = c
                        .wnd
                        .width
                        .load(Ordering::SeqCst)
                        .min(c.wnd.height.load(Ordering::SeqCst));
                    window::move_resize(c.hwnd, None, Some((side, side)));
                }
            }
            Update::Border(b) => c.border = b,
            Update::Fps(f) => c.fps = f,
            Update::State(s) => c.state = s,
            Update::ClickThrough(on) => window::set_click_through(c.hwnd, on),
            Update::AspectLock(on) => {
                let (w, h) = (
                    c.wnd.width.load(Ordering::SeqCst).max(1) as f32,
                    c.wnd.height.load(Ordering::SeqCst).max(1) as f32,
                );
                c.user_aspect_bits = if on { (w / h).to_bits() } else { 0 };
                c.sync_aspect();
            }
            Update::Frames(slot) => {
                c.seen_epoch = slot.epoch();
                c.frames = slot;
                c.last_generation = None;
            }
            Update::Visible(v) => {
                c.visible = v;
                window::show_no_activate(c.hwnd, v);
                if v {
                    // R-08: a card that becomes visible again is a restore point.
                    window::reassert_topmost(c.hwnd);
                }
            }
            Update::Move(x, y) => window::move_resize(c.hwnd, Some((x, y)), None),
            Update::Resize(w, h) => window::move_resize(c.hwnd, None, Some((w, h))),
            Update::Topmost => window::reassert_topmost(c.hwnd),
            Update::ExcludeFromCapture(_) => {}
            Update::Redraw => {}
        }
        c.dirty = true;
    }

    fn destroy_card(&mut self, id: CardId) {
        if let Some(c) = self.cards.remove(&id.0) {
            for r in c.readbacks {
                let _ = r.send(Err(OverlayError::UnknownCard));
            }
            // Release the swap chain and DComp objects before the window goes away.
            let hwnd = c.hwnd;
            drop(c.surface);
            window::destroy(hwnd);
        }
    }

    fn handle(&mut self, cmd: Cmd) -> bool {
        match cmd {
            Cmd::Create(cfg, reply) => {
                let _ = reply.send(self.create(cfg));
            }
            Cmd::Update(id, u) => self.update(id, u),
            Cmd::Readback(id, reply) => match self.cards.get_mut(&id.0) {
                Some(c) if c.visible => {
                    c.readbacks.push(reply);
                    c.dirty = true;
                }
                Some(_) => {
                    let _ = reply.send(Err(OverlayError::NotRenderable));
                }
                None => {
                    let _ = reply.send(Err(OverlayError::UnknownCard));
                }
            },
            Cmd::Destroy(id) => self.destroy_card(id),
            Cmd::ClickThroughAll(on, reply) => {
                for c in self.cards.values_mut() {
                    window::set_click_through(c.hwnd, on);
                    c.info.click_through.store(on, Ordering::SeqCst);
                    c.dirty = true;
                }
                let _ = reply.send(self.cards.len());
            }
            Cmd::ExcludeFromCaptureAll(on, reply) => {
                self.exclude = on;
                let targets: Vec<(u64, HWND)> =
                    self.cards.iter().map(|(id, c)| (*id, c.hwnd)).collect();
                for (id, hwnd) in &targets {
                    self.apply_exclusion(CardId(*id), hwnd.to_owned(), on);
                }
                let _ = reply.send(targets.len());
            }
            Cmd::Shutdown => return false,
        }
        true
    }

    /// Applies pending window resizes and renders what is due. Returns how long the thread
    /// may sleep (`None` = until the next event).
    fn tick(&mut self) -> Option<Duration> {
        let now = Instant::now();
        let mut next: Option<Duration> = None;
        let pipe = &self.pipe;
        for c in self.cards.values_mut() {
            // The slot was cleared since we last looked: forget the generation and redraw
            // once into the no-frame state (hidden cards redraw when they are shown).
            let epoch = c.frames.epoch();
            if epoch != c.seen_epoch {
                c.seen_epoch = epoch;
                c.last_generation = None;
                c.dirty = true;
            }
            if c.wnd.size_dirty.swap(false, Ordering::SeqCst) {
                let (w, h) = (
                    c.wnd.width.load(Ordering::SeqCst),
                    c.wnd.height.load(Ordering::SeqCst),
                );
                if c.surface.resize(w, h).is_ok() {
                    c.dirty = true;
                }
            }
            if !c.visible {
                for r in c.readbacks.drain(..) {
                    let _ = r.send(Err(OverlayError::NotRenderable));
                }
                continue;
            }
            if c.dirty || !c.readbacks.is_empty() {
                c.render(pipe);
                continue;
            }
            if c.needs_frame_draw() {
                let due = c.last_present.map_or(Duration::ZERO, |t| {
                    c.fps
                        .interval()
                        .saturating_sub(now.saturating_duration_since(t))
                });
                if due.is_zero() {
                    c.render(pipe);
                } else {
                    next = Some(next.map_or(due, |n| n.min(due)));
                }
            }
        }
        next
    }
}

fn overlay_main(
    device: SendDevice,
    rx: Receiver<Cmd>,
    wake: Arc<Event>,
    ready: Sender<Result<()>>,
    events: SyncSender<OverlayEvent>,
    dropped_events: Arc<AtomicU64>,
) {
    // SAFETY: COM/DPI initialisation for this thread; balanced below.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    // SAFETY: plain call; a failure (already set) is harmless.
    unsafe {
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    // 1 ms timer resolution: the fps throttle waits for sub-frame deadlines (default tick is 15.6 ms).
    // SAFETY: balanced with timeEndPeriod below.
    unsafe { timeBeginPeriod(1) };
    static CLASS_SEQ: AtomicU64 = AtomicU64::new(0);
    let class_name = format!(
        "TogetherOverlayCard{}",
        CLASS_SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let setup = Pipeline::new(&device.0)
        .and_then(|pipe| window::register_class(&class_name).map(|c| (pipe, c)));
    let mut ov = match setup {
        Ok((pipe, class)) => {
            let _ = ready.send(Ok(()));
            Overlay {
                events,
                dropped_events,
                exclude: true,
                pipe,
                class,
                cards: HashMap::new(),
                next_id: 1,
            }
        }
        Err(e) => {
            let _ = ready.send(Err(e));
            // SAFETY: matches timeBeginPeriod above.
            unsafe { timeEndPeriod(1) };
            if com {
                // SAFETY: matches CoInitializeEx above.
                unsafe { CoUninitialize() };
            }
            return;
        }
    };
    'main: loop {
        let mut msg = MSG::default();
        // SAFETY: standard message pump on the thread that owns the windows.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'main;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        while let Ok(cmd) = rx.try_recv() {
            if !ov.handle(cmd) {
                break 'main;
            }
        }
        let timeout = ov.tick();
        let ms = timeout.map_or(INFINITE, |d| {
            d.as_millis().min(u32::MAX as u128 - 1) as u32 + 1
        });
        // SAFETY: waits for the wake event or any message; the event outlives the loop.
        let r = unsafe { MsgWaitForMultipleObjects(Some(&[wake.0]), false, ms, QS_ALLINPUT) };
        let _ = r == WAIT_OBJECT_0;
    }
    let ids: Vec<u64> = ov.cards.keys().copied().collect();
    for id in ids {
        ov.destroy_card(CardId(id));
    }
    window::unregister_class(&ov.class);
    drop(ov);
    // SAFETY: matches timeBeginPeriod above.
    unsafe { timeEndPeriod(1) };
    if com {
        // SAFETY: matches CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
}
