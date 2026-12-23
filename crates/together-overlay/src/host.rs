//! The overlay thread: card state, message loop, rendering schedule, commands.

use crate::costume::stage::Shot;
use crate::costume::{Costume, HeadPose};
use crate::decor::{self, Decor, FacePose};
use crate::geom;
use crate::gfx::{CardSurface, Pipeline, Readback, Scene, Sprite};
use crate::window::{self, CardState, Classes, Settings};
use crate::CardLook;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use together_core::{Border, CardId, ContentSize, RegionRect, Shape, SourceState};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11ShaderResourceView};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, INFINITE};
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MsgWaitForMultipleObjects, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    QS_ALLINPUT, WM_QUIT,
};

/// Focus spring stiffness: settles in about a quarter of a second.
const FOCUS_OMEGA: f32 = 23.0;
/// Time constant of the face pose easing.
const POSE_TAU: f32 = 0.05;
/// Mask fade in/out, seconds.
const MASK_FADE: f32 = 0.15;
/// Longest step an animation takes at once (after an idle period).
const MAX_STEP: f32 = 0.05;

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
    /// A decor image has a wrong size or a layer has non-finite numbers.
    InvalidImage,
    Windows(windows::core::Error),
}

impl fmt::Display for OverlayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OverlayError::HostGone => f.write_str("overlay thread is not running"),
            OverlayError::UnknownCard => f.write_str("unknown card"),
            OverlayError::NotRenderable => f.write_str("card is not renderable"),
            OverlayError::InvalidRegion(e) => write!(f, "invalid region: {e}"),
            OverlayError::InvalidImage => f.write_str("invalid decor image"),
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

/// Counters written by the overlay thread.
#[derive(Default)]
struct Counters {
    wakeups: AtomicU64,
    timer_held: AtomicBool,
    textures: AtomicUsize,
    visible_cards: AtomicUsize,
}

/// Diagnostics of the overlay thread (for tests and measurements).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayStats {
    /// Times the thread woke from its wait.
    pub wakeups: u64,
    /// Whether the 1 ms timer resolution is currently held.
    pub timer_resolution_held: bool,
    /// Decor textures currently on the GPU.
    pub sprite_textures: usize,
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
    /// When the picture was taken.
    pub at: Instant,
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
    counters: Arc<Counters>,
}

/// Where a card gets its frames. `set` is cheap and wakes the overlay thread.
#[derive(Clone)]
pub struct FrameSlot(Arc<SlotInner>);

impl FrameSlot {
    /// Publishes a new frame (call from the capture callback). With no visible card the
    /// overlay thread is not woken; a card that is shown later draws the latest frame.
    pub fn set(&self, frame: FrameInput) {
        *lock(&self.0.frame) = Some(frame);
        if self.0.counters.visible_cards.load(Ordering::SeqCst) > 0 {
            self.0.wake.set();
        }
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

/// Position and size of a card's video rect in physical screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Initial configuration of a card. Position and size are physical screen pixels. The card
/// starts without shadow or decor and fully opaque (see [`CardHandle::set_look`]).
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
    /// The user finished dragging, resizing or wheel-resizing a card.
    Moved { card: CardId, bounds: CardBounds },
    /// Double click on a card.
    Activated { card: CardId },
    /// Right click on a card, at screen coordinates.
    ContextMenu { card: CardId, x: i32, y: i32 },
    /// The D3D device was removed or reset: nothing renders any more; recreate the device,
    /// the host and the cards. Reported once.
    DeviceLost,
}

/// Called on the overlay thread for every event. It must return quickly and must not call
/// blocking methods of the host or a card (`create_card`, `readback`, `*_all`): they would
/// wait for this very thread.
pub type EventCallback = Arc<dyn Fn(OverlayEvent) + Send + Sync>;

#[derive(Clone)]
pub(crate) struct EventSink {
    tx: SyncSender<OverlayEvent>,
    dropped: Arc<AtomicU64>,
    callback: Arc<Mutex<Option<EventCallback>>>,
}

impl EventSink {
    pub fn emit(&self, ev: OverlayEvent) {
        let callback = lock(&self.callback).clone();
        let queued = self.tx.try_send(ev).is_ok();
        match callback {
            Some(f) => f(ev),
            None if !queued => {
                self.dropped.fetch_add(1, Ordering::SeqCst);
            }
            None => {}
        }
    }
}

struct CardInfo {
    grip: isize,
    visual: isize,
    presented: AtomicU64,
    click_through: AtomicBool,
}

enum Update {
    Region(RegionRect),
    Shape(Shape),
    Border(Border),
    Look(CardLook),
    Frame(Option<Arc<Decor>>),
    Mask(Option<Arc<Decor>>),
    Face(Option<FacePose>),
    Costume(Option<Arc<Costume>>),
    Head(Option<HeadPose>, Instant),
    Focus((f32, f32)),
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
    Snap(bool),
    ReservedBottom(f32),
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
    callback: Arc<Mutex<Option<EventCallback>>>,
    counters: Arc<Counters>,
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
        let callback = Arc::new(Mutex::new(None));
        let counters = Arc::new(Counters::default());
        let sink = EventSink {
            tx: ev_tx,
            dropped: dropped_events.clone(),
            callback: callback.clone(),
        };
        let (thread_wake, thread_counters) = (wake.clone(), counters.clone());
        let device = SendDevice(device);
        let thread = std::thread::Builder::new()
            .name("together-overlay".into())
            .spawn(move || overlay_main(device, rx, thread_wake, ready_tx, sink, thread_counters))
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
            callback,
            counters,
            thread: Some(thread),
        })
    }

    /// Next pending overlay event, if any (polling; the event queue is bounded, see
    /// [`OverlayHost::dropped_events`]).
    pub fn try_recv_event(&self) -> Option<OverlayEvent> {
        lock(&self.events).try_recv().ok()
    }

    /// Delivers every later event to `callback` (see [`EventCallback`] for its restrictions),
    /// in addition to the queue (which then just fills up; nothing counts as dropped).
    pub fn set_event_callback(&self, callback: Option<EventCallback>) {
        *lock(&self.callback) = callback;
    }

    /// Number of events lost because there was no callback and nobody drained the bounded event
    /// queue (`EVENT_QUEUE` entries). The overlay thread never blocks on it.
    pub fn dropped_events(&self) -> u64 {
        self.dropped_events.load(Ordering::SeqCst)
    }

    pub fn stats(&self) -> OverlayStats {
        OverlayStats {
            wakeups: self.counters.wakeups.load(Ordering::SeqCst),
            timer_resolution_held: self.counters.timer_held.load(Ordering::SeqCst),
            sprite_textures: self.counters.textures.load(Ordering::SeqCst),
        }
    }

    /// Snapping of dragged cards to work-area edges and to each other (default on).
    pub fn set_snap(&self, on: bool) -> Result<()> {
        self.shared.send(Cmd::Snap(on))
    }

    /// Keeps cards out of the bottom `fraction` of their monitor (for subtitles); 0 = off.
    pub fn set_reserved_bottom(&self, fraction: f32) -> Result<()> {
        self.shared.send(Cmd::ReservedBottom(fraction))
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
            counters: self.counters.clone(),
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

    /// Creates a card. Blocks until its windows exist.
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

/// Handle to one card. Dropping it destroys the card windows.
pub struct CardHandle {
    id: CardId,
    info: Arc<CardInfo>,
    host: Arc<HostShared>,
}

impl CardHandle {
    pub fn id(&self) -> CardId {
        self.id
    }

    /// The input window: its rectangle is the video rect (for diagnostics and tests).
    pub fn hwnd(&self) -> HWND {
        HWND(self.info.grip as *mut _)
    }

    /// The window that shows the pixels; never receives input.
    pub fn visual_hwnd(&self) -> HWND {
        HWND(self.info.visual as *mut _)
    }

    /// Number of frames presented so far.
    pub fn presented(&self) -> u64 {
        self.info.presented.load(Ordering::SeqCst)
    }

    pub fn is_click_through(&self) -> bool {
        self.info.click_through.load(Ordering::SeqCst)
    }

    /// Current video rect in physical screen pixels (what the host persists as the card's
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

    /// The point of the region (normalized) the aspect-fill crop centres on. The card eases
    /// there while new frames arrive.
    pub fn set_focus(&self, focus: (f32, f32)) -> Result<()> {
        self.update(Update::Focus(focus))
    }

    pub fn set_shape(&self, s: Shape) -> Result<()> {
        self.update(Update::Shape(s))
    }

    pub fn set_border(&self, b: Border) -> Result<()> {
        self.update(Update::Border(b))
    }

    /// Shape, border, shadow and opacity at once.
    pub fn set_look(&self, look: CardLook) -> Result<()> {
        self.update(Update::Look(look))
    }

    /// Decor layers of the frame (`None` removes them).
    pub fn set_frame(&self, decor: Option<Arc<Decor>>) -> Result<()> {
        self.update(Update::Frame(Self::checked(decor)?))
    }

    /// Decor layers of the face mask (`None` removes them).
    pub fn set_mask(&self, decor: Option<Arc<Decor>>) -> Result<()> {
        self.update(Update::Mask(Self::checked(decor)?))
    }

    fn checked(decor: Option<Arc<Decor>>) -> Result<Option<Arc<Decor>>> {
        match &decor {
            Some(d) if !d.is_valid() => Err(OverlayError::InvalidImage),
            _ => Ok(decor),
        }
    }

    /// The latest face pose, or `None` when no face is visible.
    pub fn set_face(&self, pose: Option<FacePose>) -> Result<()> {
        self.update(Update::Face(pose.filter(|p| p.is_finite())))
    }

    pub fn set_fps(&self, f: FpsCap) -> Result<()> {
        self.update(Update::Fps(f))
    }

    /// `Paused` and `Lost` show a dimmed / dark card with a glyph; the stale frame never
    /// pretends to be live.
    pub fn set_state(&self, s: SourceState) -> Result<()> {
        self.update(Update::State(s))
    }

    /// Click-through on/off: the input window is hidden while it is on.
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
    /// Things worn on the head (`None` takes them off).
    pub fn set_costume(&self, costume: Option<Arc<Costume>>) -> Result<()> {
        self.update(Update::Costume(costume))
    }

    /// Where the head is in the frame taken at `at`, or `None` when it is not seen. On later
    /// frames the movement is continued until the next call.
    pub fn set_head(&self, pose: Option<HeadPose>, at: Instant) -> Result<()> {
        self.update(Update::Head(pose.filter(HeadPose::is_finite), at))
    }

    pub fn redraw(&self) -> Result<()> {
        self.update(Update::Redraw)
    }

    /// Renders the card now and returns its whole back buffer (video plus margins; BGRA,
    /// premultiplied alpha). For tests and diagnostics only.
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

/// Sprite textures keyed by image address; the `Weak` keeps the address from being reused.
type SpriteCache = HashMap<
    usize,
    (
        std::sync::Weak<crate::SpriteImage>,
        ID3D11ShaderResourceView,
    ),
>;

struct Card {
    info: Arc<CardInfo>,
    state: Rc<CardState>,
    /// `f32::to_bits` of the ratio the user asked to lock; 0 = none.
    user_aspect_bits: u32,
    /// Ratio before a 1:1 shape was chosen.
    free_aspect: f32,
    surface: CardSurface,
    region: RegionRect,
    fps: FpsCap,
    source: SourceState,
    visible: bool,
    frames: FrameSlot,
    last_generation: Option<u64>,
    /// Slot epoch this card has already reacted to.
    seen_epoch: u64,
    last_present: Option<Instant>,
    dirty: bool,
    readbacks: Vec<Sender<Result<Readback>>>,
    focus: [f32; 2],
    focus_velocity: [f32; 2],
    focus_target: [f32; 2],
    /// Whether a frame was drawn yet (before that the focus jumps instead of easing).
    focused: bool,
    pose_target: Option<[f32; 8]>,
    pose: Option<[f32; 8]>,
    mask_alpha: f32,
    /// The last two places of the head and when they came.
    head: Option<(HeadPose, Instant)>,
    head_before: Option<(HeadPose, Instant)>,
    head_seen: bool,
    costume_alpha: f32,
}

impl Card {
    fn has_mask(&self) -> bool {
        self.state.mask.borrow().is_some() || self.state.frame.borrow().is_some()
    }

    /// A pose ease or mask fade is still running.
    fn animating(&self) -> bool {
        if self.source != SourceState::Live {
            return false;
        }
        let target = f32::from(u8::from(self.head_seen));
        if self.state.costume.borrow().is_some()
            && self.head.is_some()
            && self.costume_alpha != target
        {
            return true;
        }
        if !self.has_mask() {
            return false;
        }
        match self.pose_target {
            Some(t) => self.mask_alpha < 1.0 || self.pose != Some(t),
            None => self.pose.is_some(),
        }
    }

    /// Fades the costume with the head and says where the head is in the picture taken at `now`.
    fn step_head(&mut self, dt: f32, now: Instant) -> Option<HeadPose> {
        let step = dt / MASK_FADE;
        self.costume_alpha = if self.head_seen {
            (self.costume_alpha + step).min(1.0)
        } else {
            (self.costume_alpha - step).max(0.0)
        };
        if self.costume_alpha == 0.0 && !self.head_seen {
            (self.head, self.head_before) = (None, None);
        }
        let (pose, at) = self.head?;
        let Some((before, then)) = self.head_before.filter(|_| self.head_seen) else {
            return Some(pose);
        };
        let seconds = |a: Instant, b: Instant| a.saturating_duration_since(b).as_secs_f32();
        Some(pose.ahead(&before, seconds(at, then), seconds(now, at)))
    }

    fn step_face(&mut self, dt: f32) {
        match self.pose_target {
            Some(target) => {
                match &mut self.pose {
                    Some(shown) => {
                        let k = 1.0 - (-dt / POSE_TAU).exp();
                        for (s, t) in shown.iter_mut().zip(target) {
                            *s += (t - *s) * k;
                            if (t - *s).abs() < 0.001 {
                                *s = t;
                            }
                        }
                    }
                    None => self.pose = Some(target),
                }
                self.mask_alpha = (self.mask_alpha + dt / MASK_FADE).min(1.0);
            }
            None => {
                self.mask_alpha = (self.mask_alpha - dt / MASK_FADE).max(0.0);
                if self.mask_alpha == 0.0 {
                    self.pose = None;
                }
            }
        }
    }

    /// The effective aspect lock: a 1:1 shape wins over the user's lock.
    fn sync_aspect(&self) {
        let forced = CardLook::forced_aspect(self.state.look.get().shape);
        self.state
            .aspect
            .set(forced.unwrap_or(f32::from_bits(self.user_aspect_bits)));
    }

    fn region_aspect(&self) -> Option<f32> {
        let f = self.frames.get()?;
        let c = f.content_size;
        let a = (self.region.w * c.width as f32) / (self.region.h * c.height as f32);
        (a.is_finite() && a > 0.0).then_some(a)
    }

    fn set_look(&mut self, look: CardLook) {
        let old = self.state.look.get();
        let was = CardLook::forced_aspect(old.shape);
        let now = CardLook::forced_aspect(look.shape);
        self.state.look.set(look.sanitized());
        if was.is_some() != now.is_some() {
            let v = self.state.video_rect();
            let (w, h) = (v.w.max(1) as u32, v.h.max(1) as u32);
            let aspect = match now {
                Some(a) => {
                    self.free_aspect = w as f32 / h as f32;
                    a
                }
                None => self.region_aspect().unwrap_or(self.free_aspect),
            };
            let (nw, nh) = geom::with_aspect(w, h, aspect);
            let min = window::MIN_CARD_SIZE as u32;
            let (nw, nh) = (nw.max(min), nh.max(min));
            if now.is_none() && self.user_aspect_bits != 0 {
                self.user_aspect_bits = (nw as f32 / nh as f32).to_bits();
            }
            self.sync_aspect();
            self.state.place(
                Some((v.x + (v.w - nw as i32) / 2, v.y + (v.h - nh as i32) / 2)),
                Some((nw, nh)),
            );
        }
        self.sync_aspect();
        self.state.sync();
    }

    fn needs_draw(&self) -> bool {
        self.visible
            && (self.animating()
                || (self.source == SourceState::Live
                    && lock(&self.frames.0.frame)
                        .as_ref()
                        .is_some_and(|f| Some(f.generation) != self.last_generation)))
    }

    /// Video size and margins of the surface the card should have right now.
    fn layout(&self) -> ((u32, u32), [u32; 4]) {
        let v = self.state.video_rect();
        let video = (v.w.max(1) as u32, v.h.max(1) as u32);
        (video, self.state.margins(video))
    }

    fn sprites(
        &self,
        pipe: &Pipeline,
        cache: &mut SpriteCache,
        video: (f32, f32),
        face: Option<FacePose>,
    ) -> Result<(Vec<Sprite>, Vec<Sprite>)> {
        let (mut behind, mut front) = (Vec::new(), Vec::new());
        // Mask first, so the frame stays on top of it.
        let mask = self.state.mask.borrow().clone();
        let frame = self.state.frame.borrow().clone();
        let live = self.source == SourceState::Live;
        let layers = mask
            .iter()
            .filter(|_| live)
            .chain(frame.iter())
            .flat_map(|d| &d.layers);
        for layer in layers {
            let Some(quad) = decor::place(layer, video, face) else {
                continue;
            };
            let alpha = match layer.anchor {
                crate::Anchor::Face { .. } => self.mask_alpha,
                crate::Anchor::Card { .. } => 1.0,
            };
            if alpha <= 0.0 {
                continue;
            }
            let key = Arc::as_ptr(&layer.image) as usize;
            let srv = match cache.get(&key) {
                Some((_, srv)) => srv.clone(),
                None => {
                    let srv = pipe.upload(&layer.image)?;
                    cache.insert(key, (Arc::downgrade(&layer.image), srv.clone()));
                    srv
                }
            };
            let sprite = Sprite {
                srv,
                quad,
                alpha,
                clip: layer.clip,
            };
            if layer.behind {
                behind.push(sprite);
            } else {
                front.push(sprite);
            }
        }
        Ok((behind, front))
    }

    fn draw(&mut self, pipe: &Pipeline, cache: &mut SpriteCache) -> Result<Option<Readback>> {
        let now = Instant::now();
        let dt = self
            .last_present
            .map_or(MAX_STEP, |t| now.duration_since(t).as_secs_f32())
            .min(MAX_STEP);
        let (video, margin) = self.layout();
        self.surface.resize(
            video.0 + margin[0] + margin[2],
            video.1 + margin[1] + margin[3],
        )?;
        self.step_face(dt);
        let frame = self.frames.get();
        let head = self.step_head(dt, frame.as_ref().map_or(now, |f| f.at));
        let mut worn = None;
        let mut uv = [0.0, 0.0, 1.0, 1.0];
        let mut face = None;
        if let Some(f) = &frame {
            for i in 0..2 {
                if self.focused {
                    geom::spring(
                        &mut self.focus[i],
                        &mut self.focus_velocity[i],
                        self.focus_target[i],
                        FOCUS_OMEGA,
                        dt,
                    );
                } else {
                    self.focus[i] = self.focus_target[i];
                }
            }
            self.focused = true;
            let (cw, ch) = (f.content_size.width as f32, f.content_size.height as f32);
            let r = self.region;
            let region = [r.x * cw, r.y * ch, r.w * cw, r.h * ch];
            let crop = geom::fill_crop(
                region,
                video.0 as f32 / video.1 as f32,
                (self.focus[0], self.focus[1]),
            );
            let (tw, th) = (
                f.texture_size.width.max(1) as f32,
                f.texture_size.height.max(1) as f32,
            );
            uv = [
                crop[0] / tw,
                crop[1] / th,
                (crop[0] + crop[2]) / tw,
                (crop[1] + crop[3]) / th,
            ];
            worn = head.map(|p| {
                let k = video.1 as f32 / crop[3];
                let centre = (
                    (region[0] + p.centre.0 * region[2] - crop[0]) * k,
                    (region[1] + p.centre.1 * region[3] - crop[1]) * k,
                );
                (p, centre, p.scale * region[3] * k)
            });
            face = self.pose.map(|p| {
                FacePose::from_array(p).to_video(region, crop, (video.0 as f32, video.1 as f32))
            });
        }
        let costume = self.state.costume.borrow().clone();
        let live = self.source == SourceState::Live;
        let shot = costume.as_deref().zip(worn).filter(|_| live);
        let shot = shot.map(|(costume, (pose, centre, cm))| Shot {
            costume,
            pose,
            centre: (centre.0 + margin[0] as f32, centre.1 + margin[1] as f32),
            cm,
            strength: self.costume_alpha * self.state.look.get().opacity,
        });
        let (behind, front) = self.sprites(pipe, cache, (video.0 as f32, video.1 as f32), face)?;
        let scene = Scene {
            srv: frame.as_ref().map(|f| &f.srv),
            uv,
            video,
            margin,
            dpi_scale: self.state.dpi_scale(),
            look: self.state.look.get(),
            state: self.source,
            behind,
            front,
            costume: shot,
        };
        let img = self
            .surface
            .draw(pipe, &scene, !self.readbacks.is_empty())?;
        self.info.presented.fetch_add(1, Ordering::SeqCst);
        self.last_present = Some(now);
        if let Some(f) = &frame {
            self.last_generation = Some(f.generation);
        }
        Ok(img)
    }

    /// Draws the card (the caller applies the fps cap). False when drawing failed.
    fn render(&mut self, pipe: &Pipeline, cache: &mut SpriteCache) -> bool {
        self.dirty = false;
        match self.draw(pipe, cache) {
            Ok(img) => {
                if let Some(img) = img {
                    for r in self.readbacks.drain(..) {
                        let _ = r.send(Ok(img.clone()));
                    }
                }
                true
            }
            Err(e) => {
                let msg = e.to_string();
                for r in self.readbacks.drain(..) {
                    let _ = r.send(Err(OverlayError::Windows(windows::core::Error::new(
                        windows::Win32::Foundation::E_FAIL,
                        msg.clone(),
                    ))));
                }
                false
            }
        }
    }
}

struct Overlay {
    rx: Receiver<Cmd>,
    events: EventSink,
    counters: Arc<Counters>,
    settings: Rc<Settings>,
    /// Host-wide "exclude cards from screen capture" setting (best effort, R-09), owned by the
    /// overlay thread so creation and changes are strictly ordered. New cards get this value.
    exclude: bool,
    pipe: Pipeline,
    classes: Classes,
    sprites: SpriteCache,
    cards: HashMap<u64, Card>,
    next_id: u64,
    device_lost: bool,
    timer_held: bool,
    quit: bool,
}

impl Overlay {
    fn apply_exclusion(&self, state: &CardState, excluded: bool) {
        let result = window::set_capture_exclusion(state.visual.get(), excluded)
            .and_then(|()| window::set_capture_exclusion(state.grip.get(), excluded));
        self.events.emit(match result {
            Ok(()) => OverlayEvent::CaptureExclusionApplied {
                card: state.id,
                excluded,
            },
            Err(code) => OverlayEvent::CaptureExclusionFailed {
                card: state.id,
                code,
                requested: excluded,
            },
        });
    }

    fn create(&mut self, cfg: CardConfig) -> Result<(CardId, Arc<CardInfo>)> {
        let min = window::MIN_CARD_SIZE as u32;
        let (mut w, mut h) = (cfg.size.0.max(min), cfg.size.1.max(min));
        let free_aspect = w as f32 / h as f32;
        if CardLook::forced_aspect(cfg.shape).is_some() {
            w = w.min(h);
            h = w;
        }
        let region = cfg
            .region
            .validated()
            .map_err(OverlayError::InvalidRegion)?;
        let look = CardLook {
            shape: cfg.shape,
            border: cfg.border,
            shadow: false,
            opacity: 1.0,
        };
        let id = self.next_id;
        self.next_id += 1;
        let state = CardState::new(CardId(id), look, self.settings.clone(), self.events.clone());
        window::create_card_windows(&self.classes, &state, cfg.position.0, cfg.position.1, w, h)?;
        // Apply the capture affinity before the windows are shown or rendered, so a card that
        // appears during a screen share is never capturable for a moment (when the OS accepts it).
        self.apply_exclusion(&state, self.exclude);
        let surface = match CardSurface::new(&self.pipe, state.visual.get(), w, h) {
            Ok(s) => s,
            Err(e) => {
                window::destroy(&state);
                return Err(e);
            }
        };
        let info = Arc::new(CardInfo {
            grip: state.grip.get().0 as isize,
            visual: state.visual.get().0 as isize,
            presented: AtomicU64::new(0),
            click_through: AtomicBool::new(cfg.click_through),
        });
        let mut card = Card {
            info: info.clone(),
            state,
            user_aspect_bits: if cfg.aspect_lock {
                (w as f32 / h as f32).to_bits()
            } else {
                0
            },
            free_aspect,
            surface,
            region,
            fps: cfg.fps,
            source: SourceState::Live,
            visible: cfg.visible,
            seen_epoch: cfg.frames.epoch(),
            frames: cfg.frames,
            last_generation: None,
            last_present: None,
            dirty: true,
            readbacks: Vec::new(),
            focus: [0.5; 2],
            focus_velocity: [0.0; 2],
            focus_target: [0.5; 2],
            focused: false,
            pose_target: None,
            pose: None,
            mask_alpha: 0.0,
            head: None,
            head_before: None,
            head_seen: false,
            costume_alpha: 0.0,
        };
        card.sync_aspect();
        if cfg.visible {
            self.counters.visible_cards.fetch_add(1, Ordering::SeqCst);
            window::show(&card.state, true, cfg.click_through);
            card.render(&self.pipe, &mut self.sprites);
        }
        self.cards.insert(id, card);
        Ok((CardId(id), info))
    }

    /// Frees textures no card refers to any more.
    fn sweep_sprites(&mut self) {
        let used: std::collections::HashSet<usize> = self
            .cards
            .values()
            .flat_map(|c| {
                [
                    c.state.frame.borrow().clone(),
                    c.state.mask.borrow().clone(),
                ]
            })
            .flatten()
            .flat_map(|d| {
                d.layers
                    .iter()
                    .map(|l| Arc::as_ptr(&l.image) as usize)
                    .collect::<Vec<_>>()
            })
            .collect();
        self.sprites.retain(|k, _| used.contains(k));
        let bare = self
            .cards
            .values()
            .all(|c| c.state.costume.borrow().is_none());
        self.pipe.sweep_costumes(bare);
    }

    fn update(&mut self, id: CardId, u: Update) {
        if let Update::ExcludeFromCapture(on) = u {
            if let Some(c) = self.cards.get(&id.0) {
                self.apply_exclusion(&c.state, on);
            }
            return;
        }
        let Some(c) = self.cards.get_mut(&id.0) else {
            return;
        };
        let mut redraw = true;
        let mut sweep = false;
        match u {
            Update::Region(r) => {
                if let Ok(r) = r.validated() {
                    c.region = r;
                }
            }
            Update::Shape(shape) => c.set_look(CardLook {
                shape,
                ..c.state.look.get()
            }),
            Update::Border(border) => c.set_look(CardLook {
                border,
                ..c.state.look.get()
            }),
            Update::Look(look) => c.set_look(look),
            Update::Frame(d) => {
                *c.state.frame.borrow_mut() = d;
                c.state.sync();
                sweep = true;
            }
            Update::Mask(d) => {
                *c.state.mask.borrow_mut() = d;
                c.state.sync();
                sweep = true;
            }
            Update::Costume(d) => {
                *c.state.costume.borrow_mut() = d;
                c.state.sync();
                sweep = true;
            }
            // Drawn with the next frame of the video.
            Update::Head(p, at) => {
                c.head_seen = p.is_some();
                if let Some(p) = p {
                    // After a gap the old movement means nothing.
                    c.head_before = c.head.filter(|_| c.costume_alpha > 0.0);
                    c.head = Some((p, at));
                }
                redraw = false;
            }
            // Paced by the fps cap through `animating`, not drawn at once.
            Update::Face(p) => {
                c.pose_target = p.map(FacePose::to_array);
                redraw = false;
            }
            // Eases while frames arrive.
            Update::Focus((x, y)) => {
                if x.is_finite() && y.is_finite() {
                    c.focus_target = [x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)];
                }
                redraw = false;
            }
            Update::Fps(f) => c.fps = f,
            Update::State(s) => c.source = s,
            Update::ClickThrough(on) => {
                window::show(&c.state, c.visible, on);
                redraw = false;
            }
            Update::AspectLock(on) => {
                let v = c.state.video_rect();
                c.user_aspect_bits = if on {
                    (v.w.max(1) as f32 / v.h.max(1) as f32).to_bits()
                } else {
                    0
                };
                c.sync_aspect();
            }
            Update::Frames(slot) => {
                c.seen_epoch = slot.epoch();
                c.frames = slot;
                c.last_generation = None;
            }
            Update::Visible(v) => {
                if v != c.visible {
                    let n = &self.counters.visible_cards;
                    if v {
                        n.fetch_add(1, Ordering::SeqCst);
                    } else {
                        n.fetch_sub(1, Ordering::SeqCst);
                    }
                }
                c.visible = v;
                window::show(&c.state, v, c.info.click_through.load(Ordering::SeqCst));
                if v {
                    // R-08: a card that becomes visible again is a restore point.
                    window::reassert_topmost(c.state.visual.get());
                }
            }
            Update::Move(x, y) => {
                c.state.place(Some((x, y)), None);
                redraw = false;
            }
            Update::Resize(w, h) => {
                let (w, h) = match CardLook::forced_aspect(c.state.look.get().shape) {
                    Some(_) => (w.min(h), w.min(h)),
                    None => (w, h),
                };
                c.state.place(None, Some((w, h)));
                redraw = false;
            }
            Update::Topmost => {
                window::reassert_topmost(c.state.visual.get());
                redraw = false;
            }
            Update::ExcludeFromCapture(_) => {}
            Update::Redraw => {}
        }
        c.dirty |= redraw;
        if sweep {
            self.sweep_sprites();
        }
    }

    fn destroy_card(&mut self, id: CardId) {
        if let Some(c) = self.cards.remove(&id.0) {
            for r in c.readbacks {
                let _ = r.send(Err(OverlayError::UnknownCard));
            }
            if c.visible {
                self.counters.visible_cards.fetch_sub(1, Ordering::SeqCst);
            }
            // Release the swap chain and DComp objects before the windows go away.
            drop(c.surface);
            window::destroy(&c.state);
            self.sweep_sprites();
        }
    }

    fn handle(&mut self, cmd: Cmd) -> bool {
        match cmd {
            Cmd::Create(cfg, reply) => {
                let _ = reply.send(self.create(cfg));
            }
            Cmd::Update(id, u) => self.update(id, u),
            Cmd::Readback(id, reply) => match self.cards.get_mut(&id.0) {
                Some(c) if c.visible => c.readbacks.push(reply),
                Some(_) => {
                    let _ = reply.send(Err(OverlayError::NotRenderable));
                }
                None => {
                    let _ = reply.send(Err(OverlayError::UnknownCard));
                }
            },
            Cmd::Destroy(id) => self.destroy_card(id),
            Cmd::ClickThroughAll(on, reply) => {
                for c in self.cards.values() {
                    window::show(&c.state, c.visible, on);
                    c.info.click_through.store(on, Ordering::SeqCst);
                }
                let _ = reply.send(self.cards.len());
            }
            Cmd::ExcludeFromCaptureAll(on, reply) => {
                self.exclude = on;
                for c in self.cards.values() {
                    self.apply_exclusion(&c.state, on);
                }
                let _ = reply.send(self.cards.len());
            }
            Cmd::Snap(on) => self.settings.snap.set(on),
            Cmd::ReservedBottom(f) => {
                self.settings.reserved_bottom.set(f);
                for c in self.cards.values() {
                    c.state.apply_reserved();
                }
            }
            Cmd::Shutdown => return false,
        }
        true
    }

    /// Handles every queued command. False after `Shutdown`.
    fn drain(&mut self) -> bool {
        while !self.quit {
            match self.rx.try_recv() {
                Ok(cmd) => self.quit = !self.handle(cmd),
                Err(_) => break,
            }
        }
        !self.quit
    }

    fn hold_timer(&mut self, on: bool) {
        if on == self.timer_held {
            return;
        }
        self.timer_held = on;
        self.counters.timer_held.store(on, Ordering::SeqCst);
        // SAFETY: every timeBeginPeriod is matched by one timeEndPeriod through `timer_held`.
        unsafe {
            if on {
                timeBeginPeriod(1);
            } else {
                timeEndPeriod(1);
            }
        }
    }

    /// Renders what is due. Returns how long the thread may sleep (`None` = until the next
    /// event).
    fn tick(&mut self) -> Option<Duration> {
        let now = Instant::now();
        let (mut pace, mut wheel): (Option<Duration>, Option<Duration>) = (None, None);
        let min = |a: Option<Duration>, b: Duration| Some(a.map_or(b, |a| a.min(b)));
        let pipe = &self.pipe;
        let mut failed = false;
        for c in self.cards.values_mut() {
            if let Some(d) = c.state.flush_wheel(now) {
                wheel = min(wheel, d);
            }
            // The slot was cleared since we last looked: forget the generation and redraw
            // once into the no-frame state (hidden cards redraw when they are shown).
            let epoch = c.frames.epoch();
            if epoch != c.seen_epoch {
                c.seen_epoch = epoch;
                c.last_generation = None;
                c.dirty = true;
            }
            if !c.visible || self.device_lost {
                for r in c.readbacks.drain(..) {
                    let _ = r.send(Err(OverlayError::NotRenderable));
                }
                continue;
            }
            let (video, m) = c.layout();
            let resized = (c.surface.width, c.surface.height)
                != (video.0 + m[0] + m[2], video.1 + m[1] + m[3]);
            if c.dirty || resized || !c.readbacks.is_empty() {
                failed |= !c.render(pipe, &mut self.sprites);
            } else if c.needs_draw() {
                let due = c.last_present.map_or(Duration::ZERO, |t| {
                    c.fps
                        .interval()
                        .saturating_sub(now.saturating_duration_since(t))
                });
                if due.is_zero() {
                    failed |= !c.render(pipe, &mut self.sprites);
                } else {
                    pace = min(pace, due);
                }
            }
            // An animation started or still running needs another step.
            if c.animating() {
                pace = min(pace, c.fps.interval());
            }
        }
        if failed && !self.device_lost && self.pipe.device_lost() {
            self.device_lost = true;
            self.events.emit(OverlayEvent::DeviceLost);
        }
        self.counters
            .textures
            .store(self.sprites.len(), Ordering::SeqCst);
        self.hold_timer(pace.is_some());
        match (pace, wheel) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

thread_local! {
    static OVERLAY: RefCell<Option<Rc<RefCell<Overlay>>>> = const { RefCell::new(None) };
}

/// Keeps commands and rendering going while Windows runs the modal move/size loop inside a
/// message dispatch. Does nothing when the overlay is already busy on this thread.
pub(crate) fn modal_pump() {
    let Some(ov) = OVERLAY.with(|o| o.borrow().clone()) else {
        return;
    };
    let Ok(mut ov) = ov.try_borrow_mut() else {
        return;
    };
    if ov.drain() {
        ov.tick();
    } else {
        // Shutting down during a drag: end the modal loop.
        // SAFETY: releases the capture held by a window of this thread, if any.
        let _ = unsafe { ReleaseCapture() };
    }
}

fn overlay_main(
    device: SendDevice,
    rx: Receiver<Cmd>,
    wake: Arc<Event>,
    ready: Sender<Result<()>>,
    events: EventSink,
    counters: Arc<Counters>,
) {
    // SAFETY: COM/DPI initialisation for this thread; balanced below.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    // SAFETY: plain call; a failure (already set) is harmless.
    unsafe {
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    static CLASS_SEQ: AtomicU64 = AtomicU64::new(0);
    let class_name = format!(
        "TogetherOverlayCard{}",
        CLASS_SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let setup = Pipeline::new(&device.0)
        .and_then(|pipe| window::register_classes(&class_name).map(|c| (pipe, c)));
    match setup {
        Ok((pipe, classes)) => {
            let _ = ready.send(Ok(()));
            let ov = Rc::new(RefCell::new(Overlay {
                rx,
                events,
                counters,
                settings: Rc::new(Settings {
                    snap: Cell::new(true),
                    reserved_bottom: Cell::new(0.0),
                    grips: RefCell::new(Vec::new()),
                }),
                exclude: true,
                pipe,
                classes,
                sprites: HashMap::new(),
                cards: HashMap::new(),
                next_id: 1,
                device_lost: false,
                timer_held: false,
                quit: false,
            }));
            OVERLAY.with(|o| *o.borrow_mut() = Some(ov.clone()));
            // Should drawing ever fail badly, the owner builds everything anew, as after a reset
            // of the graphics card, instead of the program ending.
            let drawing = AssertUnwindSafe(|| run(&ov, &wake));
            if catch_unwind(drawing).is_err() {
                let sink = AssertUnwindSafe(|| ov.borrow().events.emit(OverlayEvent::DeviceLost));
                let _ = catch_unwind(sink);
            }
            OVERLAY.with(|o| *o.borrow_mut() = None);
            let mut ov = ov.borrow_mut();
            let ids: Vec<u64> = ov.cards.keys().copied().collect();
            for id in ids {
                ov.destroy_card(CardId(id));
            }
            ov.hold_timer(false);
            window::unregister_classes(&ov.classes);
        }
        Err(e) => {
            let _ = ready.send(Err(e));
        }
    }
    if com {
        // SAFETY: matches CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
}

/// The message loop. The overlay is never borrowed while a message is dispatched.
fn run(ov: &Rc<RefCell<Overlay>>, wake: &Event) {
    loop {
        let mut msg = MSG::default();
        // SAFETY: standard message pump on the thread that owns the windows.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let timeout = {
            let mut ov = ov.borrow_mut();
            if !ov.drain() {
                return;
            }
            ov.tick()
        };
        let ms = timeout.map_or(INFINITE, |d| {
            d.as_millis().min(u32::MAX as u128 - 1) as u32 + 1
        });
        // SAFETY: waits for the wake event or any message; the event outlives the loop.
        unsafe { MsgWaitForMultipleObjects(Some(&[wake.0]), false, ms, QS_ALLINPUT) };
        ov.borrow().counters.wakeups.fetch_add(1, Ordering::SeqCst);
    }
}
