//! The engine owns the GPU device and the overlay host and runs at most one capture session.
//!
//! * [`capture_still`]: one-shot snapshot for the region picker (session starts, first frame,
//!   read back once, session dropped).
//! * [`Engine::start_cards`]: one session, one shared frame slot, one card per region.
//! * [`Engine::stop_cards`]: destroys the cards and drops the session, so capture stops.
//!
//! No polling: capture events arrive over a channel and are forwarded by a blocking thread.

use crate::still::{self, Still};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;
use together_capture::{
    CaptureConfig, CaptureError, CaptureEvent, CaptureSession, FrameSnapshot, GpuDevice,
};
use together_core::{Border, ContentSize, RegionRect, Shape, SourceState};
use together_overlay::{
    CardBounds, CardConfig, CardHandle, FpsCap, FrameInput, FrameSlot, OverlayError, OverlayHost,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::IsIconic;

/// How long to wait for the first frame of a fresh session.
pub const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a refresh on a running session waits for its next frame before using the latest.
pub const REFRESH_WAIT: Duration = Duration::from_millis(500);

#[derive(Debug)]
pub enum EngineError {
    Gpu(CaptureError),
    Capture(CaptureError),
    Overlay(OverlayError),
    /// The window is gone.
    WindowGone,
    /// The window is minimized (no frames).
    Minimized,
    /// No first frame in time.
    NoFrame,
    /// No card with this index exists / no session runs.
    NoSession,
    Still(still::StillError),
}

impl EngineError {
    /// The notice code shown in the UI (see `notice-text` in main.slint).
    pub fn notice_code(&self) -> i32 {
        match self {
            EngineError::WindowGone => 7,
            EngineError::Minimized => 2,
            EngineError::NoFrame | EngineError::Still(_) => 1,
            EngineError::NoSession => 3,
            EngineError::Overlay(_) => 6,
            EngineError::Gpu(_) | EngineError::Capture(_) => 3,
        }
    }
}

fn map_capture(e: CaptureError) -> EngineError {
    match e {
        CaptureError::InvalidWindow => EngineError::WindowGone,
        e => EngineError::Capture(e),
    }
}

/// Events forwarded from the running session. Called on a worker thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineEvent {
    State(SourceState),
    ContentSize(ContentSize),
}

/// Called with the generation of the session that produced the event, so the receiver can
/// ignore events of a session that was already replaced (see [`Engine::session_id`]).
pub type EventSink = Arc<dyn Fn(u64, EngineEvent) + Send + Sync>;

pub struct CardSpec {
    pub position: (i32, i32),
    pub size: (u32, u32),
    pub region: RegionRect,
}

type Cards = Arc<Mutex<Vec<CardHandle>>>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

enum Wake {
    Frame,
    Cancel,
}

type Waiters = Arc<Mutex<Vec<Sender<Wake>>>>;

/// Cancels a still grab that is no longer wanted; the grab drops its session at once.
pub struct GrabHandle(Sender<Wake>);

impl GrabHandle {
    pub fn cancel(&self) {
        let _ = self.0.send(Wake::Cancel);
    }
}

struct Active {
    id: u64,
    session: Arc<CaptureSession>,
    slot: FrameSlot,
    waiters: Waiters,
    cards: Cards,
}

pub struct Engine {
    gpu: Arc<GpuDevice>,
    host: Arc<OverlayHost>,
    active: Option<Active>,
    sink: Option<EventSink>,
    click_through: bool,
    next_id: u64,
}

pub fn frame_input(s: &FrameSnapshot) -> FrameInput {
    FrameInput {
        srv: s.srv.clone(),
        texture_size: s.texture_size,
        content_size: s.content_size,
        generation: s.generation,
    }
}

impl Engine {
    pub fn new() -> Result<Engine, EngineError> {
        let gpu = Arc::new(GpuDevice::new().map_err(EngineError::Gpu)?);
        let host = Arc::new(OverlayHost::new(gpu.device().clone()).map_err(EngineError::Overlay)?);
        Ok(Engine {
            gpu,
            host,
            active: None,
            sink: None,
            click_through: false,
            next_id: 1,
        })
    }

    pub fn gpu(&self) -> Arc<GpuDevice> {
        self.gpu.clone()
    }

    /// The overlay host, for the exit-click-through hotkey (safe to use from any thread).
    pub fn host(&self) -> Arc<OverlayHost> {
        self.host.clone()
    }

    pub fn set_event_sink(&mut self, sink: Option<EventSink>) {
        self.sink = sink;
    }

    pub fn is_capturing(&self) -> bool {
        self.active.is_some()
    }

    /// Generation of the running session (changes with every `start_cards`).
    pub fn session_id(&self) -> Option<u64> {
        self.active.as_ref().map(|a| a.id)
    }

    pub fn card_bounds(&self) -> Vec<Option<CardBounds>> {
        self.active.as_ref().map_or_else(Vec::new, |a| {
            lock(&a.cards).iter().map(|c| c.bounds()).collect()
        })
    }

    pub fn content_size(&self) -> Option<ContentSize> {
        self.active.as_ref().map(|a| a.session.content_size())
    }

    pub fn card_hwnds(&self) -> Vec<isize> {
        self.active.as_ref().map_or_else(Vec::new, |a| {
            lock(&a.cards).iter().map(|c| c.hwnd().0 as isize).collect()
        })
    }

    pub fn card_presented(&self) -> Vec<u64> {
        self.active.as_ref().map_or_else(Vec::new, |a| {
            lock(&a.cards).iter().map(|c| c.presented()).collect()
        })
    }

    /// A snapshot from the running session, on a worker thread: waits up to [`REFRESH_WAIT`]
    /// for its next frame, then reads back the latest one. Never starts a second session.
    /// `done` is not called when the grab was cancelled.
    pub fn spawn_active_still(
        &self,
        done: impl FnOnce(Result<Still, EngineError>) + Send + 'static,
    ) -> Option<GrabHandle> {
        let a = self.active.as_ref()?;
        let (tx, rx) = mpsc::channel::<Wake>();
        lock(&a.waiters).push(tx.clone());
        let session: Weak<CaptureSession> = Arc::downgrade(&a.session);
        let gpu = self.gpu.clone();
        let spawned = std::thread::Builder::new()
            .name("together-still".into())
            .spawn(move || {
                if let Ok(Wake::Cancel) = rx.recv_timeout(REFRESH_WAIT) {
                    return;
                }
                let r = session
                    .upgrade()
                    .and_then(|s| s.latest())
                    .ok_or(EngineError::NoFrame)
                    .and_then(|snap| still::grab(&gpu, &snap).map_err(EngineError::Still));
                done(r);
            });
        spawned.ok().map(|_| GrabHandle(tx))
    }

    /// Turns click-through on or off for all cards (and for cards created later).
    pub fn set_click_through(&mut self, on: bool) -> Result<(), EngineError> {
        self.click_through = on;
        self.host
            .set_click_through_all(on)
            .map(|_| ())
            .map_err(EngineError::Overlay)
    }

    pub fn click_through(&self) -> bool {
        self.click_through
    }

    /// Starts one capture session on `hwnd` and one card per spec. Replaces a running one.
    pub fn start_cards(&mut self, hwnd: isize, specs: &[CardSpec]) -> Result<(), EngineError> {
        self.stop_cards();
        let (session, rx) = CaptureSession::start(
            self.gpu.clone(),
            HWND(hwnd as *mut _),
            CaptureConfig::default(),
        )
        .map_err(map_capture)?;
        let session = Arc::new(session);
        let slot = self.host.frame_slot();
        let s2 = slot.clone();
        let waiters: Waiters = Arc::new(Mutex::new(Vec::new()));
        let w2 = waiters.clone();
        session.set_on_frame(Some(Arc::new(move |f: &FrameSnapshot| {
            s2.set(frame_input(f));
            for t in lock(&w2).drain(..) {
                let _ = t.send(Wake::Frame);
            }
        })));
        if let Some(f) = session.latest() {
            slot.set(frame_input(&f));
        }
        let cards: Cards = Arc::new(Mutex::new(Vec::new()));
        for s in specs {
            let handle = self.create_card(s, &slot)?; // `cards` and `session` drop on error
            lock(&cards).push(handle);
        }
        let id = self.next_id;
        self.next_id += 1;
        // State changes go to the cards and to the UI. The thread ends when the session (the
        // sender) is dropped.
        let fwd_cards = cards.clone();
        let sink = self.sink.clone();
        let sid = id;
        std::thread::Builder::new()
            .name("together-capture-events".into())
            .spawn(move || {
                while let Ok(ev) = rx.recv() {
                    match ev {
                        CaptureEvent::StateChanged(s) => {
                            for c in lock(&fwd_cards).iter() {
                                let _ = c.set_state(s);
                            }
                            if let Some(f) = &sink {
                                f(sid, EngineEvent::State(s));
                            }
                        }
                        CaptureEvent::ContentSizeChanged(c) => {
                            if let Some(f) = &sink {
                                f(sid, EngineEvent::ContentSize(c));
                            }
                        }
                        // Blank-content (#94) and frozen-source (#162) hints are not shown
                        // in the UI yet.
                        CaptureEvent::ContentStateChanged(_)
                        | CaptureEvent::FreezeStateChanged(_) => {}
                    }
                }
            })
            .map_err(|_| EngineError::Capture(CaptureError::WorkerGone))?;
        self.active = Some(Active {
            id,
            session,
            slot,
            waiters,
            cards,
        });
        Ok(())
    }

    fn create_card(&self, s: &CardSpec, slot: &FrameSlot) -> Result<CardHandle, EngineError> {
        self.host
            .create_card(CardConfig {
                position: s.position,
                size: s.size,
                region: s.region,
                shape: Shape::Rect,
                border: Border::NONE,
                fps: FpsCap::F30,
                aspect_lock: true,
                click_through: self.click_through,
                visible: true,
                frames: slot.clone(),
            })
            .map_err(EngineError::Overlay)
    }

    /// Adds one card to the running session (same capture, same frame slot). Existing cards
    /// are not touched.
    pub fn add_card(&mut self, spec: &CardSpec) -> Result<(), EngineError> {
        let a = self.active.as_ref().ok_or(EngineError::NoSession)?;
        let handle = self.create_card(spec, &a.slot)?;
        lock(&a.cards).push(handle);
        Ok(())
    }

    /// Destroys card `index` only. The session keeps running. False if there is no such card.
    pub fn remove_card(&mut self, index: usize) -> bool {
        let Some(a) = self.active.as_ref() else {
            return false;
        };
        let mut cards = lock(&a.cards);
        if index < cards.len() {
            cards.remove(index);
            true
        } else {
            false
        }
    }

    /// Destroys the cards and drops the session. Harmless when nothing runs.
    pub fn stop_cards(&mut self) {
        if let Some(a) = self.active.take() {
            lock(&a.cards).clear(); // each CardHandle drop destroys its window
            drop(a.session); // stops capture, joins its worker
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop_cards();
    }
}

/// One-shot snapshot of `hwnd` on a worker thread: starts a session, waits up to
/// [`FIRST_FRAME_TIMEOUT`] for a frame, reads it back once and stops the session. Cancelling
/// the returned handle drops the session at once and `done` is not called.
/// Only use this when no capture session runs on `hwnd`.
pub fn spawn_still(
    gpu: &Arc<GpuDevice>,
    hwnd: isize,
    done: impl FnOnce(Result<Still, EngineError>) + Send + 'static,
) -> Option<GrabHandle> {
    let (tx, rx) = mpsc::channel::<Wake>();
    let gpu = gpu.clone();
    let tx2 = tx.clone();
    std::thread::Builder::new()
        .name("together-still".into())
        .spawn(move || {
            if let Some(r) = run_still(&gpu, hwnd, tx2, rx) {
                done(r);
            }
        })
        .ok()?;
    Some(GrabHandle(tx))
}

fn run_still(
    gpu: &Arc<GpuDevice>,
    hwnd: isize,
    tx: Sender<Wake>,
    rx: mpsc::Receiver<Wake>,
) -> Option<Result<Still, EngineError>> {
    let h = HWND(hwnd as *mut _);
    // SAFETY: query on a window handle value.
    if unsafe { IsIconic(h) }.as_bool() {
        return Some(Err(EngineError::Minimized));
    }
    let session = match CaptureSession::start(gpu.clone(), h, CaptureConfig::default()) {
        Ok((s, _events)) => s,
        Err(e) => return Some(Err(map_capture(e))),
    };
    session.set_on_frame(Some(Arc::new(move |_f: &FrameSnapshot| {
        let _ = tx.send(Wake::Frame);
    })));
    if session.latest().is_none() {
        match rx.recv_timeout(FIRST_FRAME_TIMEOUT) {
            Ok(Wake::Frame) => {}
            Ok(Wake::Cancel) => return None, // session dropped here
            Err(_) => return Some(Err(EngineError::NoFrame)),
        }
    } else if let Ok(Wake::Cancel) = rx.try_recv() {
        return None;
    }
    let r = match session.latest() {
        Some(snap) => still::grab(gpu, &snap).map_err(EngineError::Still),
        None => Err(EngineError::NoFrame),
    };
    drop(session);
    Some(r)
}
