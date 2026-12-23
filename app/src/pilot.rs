//! The autopilot: finds the call, finds the cameras in it, shows them as cards and keeps doing
//! so without help. It lives on one worker thread. The window only sends it [`Cmd`]s and gets
//! [`Update`]s back, so nothing here can make the window wait.
//!
//! Off or hidden: no capture runs and the thread sleeps until a command comes. While it waits
//! for a call it is woken by window events. While cards are shown it looks at the layout of the
//! call every two seconds; faces are searched only for people who wear a mask.

use crate::people::{People, MAX_PEOPLE};
use crate::spots::{self, Area, Arrange};
use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use together_capture::discovery::{
    enumerate, SourceCandidate, SourceEvent, SourceKind, SourceWatcher,
};
use together_capture::{
    CaptureConfig, CaptureError, CaptureEvent, CaptureSession, FreezeState, GpuDevice,
    RegionSampler, SampleImage,
};
use together_core::{ContentSize, RegionRect, Shape, SourceState};
use together_detect::{find_tiles, Face, FaceFinder, FaceTracker, FrameRef};
use together_overlay::{
    CardBounds, CardConfig, CardHandle, CardLook, Decor, FacePose, FpsCap, FrameInput, FrameSlot,
    OverlayError, OverlayEvent, OverlayHost,
};
use windows::Win32::Foundation::HWND;

/// Between looks at the layout while something changes, and while all is calm.
const LOOK_SOON: Duration = Duration::from_millis(400);
const LOOK_CALM: Duration = Duration::from_secs(2);
/// Empty looks at one window before the next candidate gets its turn.
const EMPTY_LOOKS: u32 = 3;
/// How often the other windows are tried again while no camera is found.
const TRY_OTHERS: Duration = Duration::from_secs(10);
/// How long a new capture may take to deliver its first frame.
const FIRST_FRAME: Duration = Duration::from_secs(2);
/// Restart after a graphics failure.
const RETRY: Duration = Duration::from_secs(3);
/// Longest side of the picture the layout is read from, and of a face picture.
const LAYOUT_SIDE: u32 = 1280;
const FACE_SIDE: f32 = 320.0;
const SAMPLE_WAIT: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Off,
    /// The first look is under way.
    Looking,
    /// No call application is open. Waits for one.
    NoCall,
    /// The call application is open, no camera is visible in it. Keeps looking.
    NoCameras,
    Live,
    /// The call window is minimized.
    Minimized,
    /// The call window stopped drawing (usually completely covered).
    Frozen,
    /// The cards cannot be drawn. Tries again by itself.
    Failed,
}

/// What a card wears.
#[derive(Clone, Default)]
pub struct Outfit {
    pub frame: Option<Arc<Decor>>,
    pub mask: Option<Arc<Decor>>,
}

#[derive(Clone)]
pub struct Prefs {
    /// 15, 30 or 60.
    pub fps: u32,
    pub look: CardLook,
    /// By slot; missing ones wear nothing.
    pub outfits: Vec<Outfit>,
    /// Places the user chose, by slot.
    pub spots: Vec<Option<CardBounds>>,
    /// For cards without a place.
    pub arrange: Arrange,
    /// Card height as a fraction of the screen height.
    pub size: f32,
    /// The screen the cards go to.
    pub area: Area,
    /// Keep the bottom of the screen free.
    pub subtitles: bool,
    pub hide_from_capture: bool,
    pub click_through: bool,
}

pub enum Cmd {
    /// Start: find the call by itself, or use the window the user picked.
    Go(Option<isize>),
    /// Cards away, capture off.
    Stop,
    Prefs(Box<Prefs>),
    /// Put all cards in place again.
    Arrange,
    ClickThrough(bool),
    /// Regions marked by hand; `None` = find them.
    Regions(Option<Vec<RegionRect>>),
    /// A picture of the call window for marking.
    Still,
    /// The windows a call could be in.
    Choices,
    Overlay(OverlayEvent),
    Capture(u64, CaptureEvent),
    Source(SourceEvent),
    /// Behave as if the graphics card was reset: also what the tests use.
    LoseGraphics,
    Quit,
}

#[derive(Debug, Clone)]
pub enum Update {
    State(State),
    /// Number of cards on the screen.
    Cards(usize),
    /// A card was put somewhere, by the user or by an arrangement.
    Moved {
        slot: usize,
        bounds: CardBounds,
    },
    /// Double click or right click on a card.
    Activated,
    /// A picture of the call window (`None`: no picture now).
    Still(Option<Arc<SampleImage>>),
    Choices(Vec<SourceCandidate>),
}

pub type Sink = Box<dyn Fn(Update) + Send>;
/// Lists the windows a call could be in, best first.
pub type Finder = Box<dyn Fn() -> Vec<SourceCandidate> + Send>;

/// Handle to the worker. Dropping it removes the cards and stops the capture.
pub struct Pilot {
    tx: Sender<Cmd>,
    thread: Option<JoinHandle<()>>,
}

impl Pilot {
    pub fn start(prefs: Prefs, sink: Sink) -> std::io::Result<Pilot> {
        Self::with_finder(prefs, sink, Box::new(enumerate), true)
    }

    /// For tests: `finder` replaces the search for windows.
    pub fn with_finder(
        prefs: Prefs,
        sink: Sink,
        finder: Finder,
        watch: bool,
    ) -> std::io::Result<Pilot> {
        keep_com_loaded();
        let (tx, rx) = mpsc::channel();
        let tx2 = tx.clone();
        let thread = std::thread::Builder::new()
            .name("together-pilot".into())
            .spawn(move || Worker::new(prefs, sink, finder, watch, tx2).run(&rx))?;
        Ok(Pilot {
            tx,
            thread: Some(thread),
        })
    }

    /// Never blocks.
    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }
}

/// Keeps COM (and with it the capture library of Windows) loaded until the process ends.
///
/// The `windows` crate remembers addresses inside that library. If the last thread using COM
/// ended, Windows would unload it, and the next capture after a graphics reset would crash.
fn keep_com_loaded() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: no preconditions; the cookie is dropped on purpose, the usage never ends.
        let _ = unsafe { windows::Win32::System::Com::CoIncrementMTAUsage() };
    });
}

impl Drop for Pilot {
    fn drop(&mut self) {
        self.send(Cmd::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Card {
    handle: CardHandle,
    region: RegionRect,
    tracker: FaceTracker,
    masked: bool,
}

struct Call {
    id: u64,
    hwnd: isize,
    session: Arc<CaptureSession>,
    since: Instant,
    /// Frame of the last look; the same frame is not looked at twice.
    looked: u64,
    empty: u32,
}

struct Gpu {
    // Field order is drop order: cards and host go before the device.
    slot: FrameSlot,
    host: OverlayHost,
    layout: RegionSampler,
    faces: RegionSampler,
    device: Arc<GpuDevice>,
}

struct Worker {
    prefs: Prefs,
    sink: Sink,
    finder: Finder,
    watch: bool,
    tx: Sender<Cmd>,
    state: State,
    on: bool,
    /// The window the user picked, until it closes.
    picked: Option<isize>,
    fixed: Option<Vec<RegionRect>>,
    call: Option<Call>,
    cards: BTreeMap<usize, Card>,
    people: People,
    gpu: Option<Gpu>,
    finder_net: FaceFinder,
    watcher: Option<SourceWatcher>,
    look_at: Option<Instant>,
    face_at: Option<Instant>,
    others_at: Instant,
    started: Instant,
    next_id: u64,
    /// Windows already looked at in this round.
    tried: Vec<isize>,
}

fn is_minimized(hwnd: isize) -> bool {
    // SAFETY: query on a window handle value.
    unsafe { windows::Win32::UI::WindowsAndMessaging::IsIconic(HWND(hwnd as *mut _)).as_bool() }
}

/// Only applications made for calls are looked at without being picked.
fn automatic(c: &SourceCandidate) -> bool {
    matches!(c.kind, SourceKind::Discord | SourceKind::Telegram)
}

fn fps_cap(fps: u32) -> FpsCap {
    match fps {
        0..=15 => FpsCap::F15,
        16..=30 => FpsCap::F30,
        _ => FpsCap::F60,
    }
}

impl Worker {
    fn new(prefs: Prefs, sink: Sink, finder: Finder, watch: bool, tx: Sender<Cmd>) -> Worker {
        let now = Instant::now();
        Worker {
            prefs,
            sink,
            finder,
            watch,
            tx,
            state: State::Off,
            on: false,
            picked: None,
            fixed: None,
            call: None,
            cards: BTreeMap::new(),
            people: People::default(),
            gpu: None,
            finder_net: FaceFinder::new(),
            watcher: None,
            look_at: None,
            face_at: None,
            others_at: now,
            started: now,
            next_id: 1,
            tried: Vec::new(),
        }
    }

    fn run(mut self, rx: &Receiver<Cmd>) {
        loop {
            let due = [self.look_at, self.face_at].into_iter().flatten().min();
            let cmd = match due {
                Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match cmd {
                Ok(Cmd::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(c) => self.command(c),
                Err(RecvTimeoutError::Timeout) => {}
            }
            let now = Instant::now();
            if self.look_at.is_some_and(|t| t <= now) {
                self.look_at = None;
                self.look();
            }
            if self.face_at.is_some_and(|t| t <= now) {
                self.face_at = None;
                self.follow_faces();
            }
        }
        self.hang_up();
    }

    fn command(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Go(target) => {
                self.picked = target;
                self.on = true;
                self.started = Instant::now();
                self.tried.clear();
                if self.watch && self.watcher.is_none() {
                    self.start_watcher();
                }
                let keep = match (&self.call, target) {
                    (Some(c), Some(t)) => c.hwnd == t,
                    (Some(_), None) => !self.people.is_empty(),
                    _ => false,
                };
                if !keep {
                    self.hang_up();
                    self.set_state(State::Looking);
                }
                self.look_in(Duration::ZERO);
            }
            Cmd::Stop => {
                self.on = false;
                self.picked = None;
                self.hang_up();
                self.watcher = None;
                self.look_at = None;
                self.set_state(State::Off);
            }
            Cmd::Prefs(p) => self.apply(*p),
            Cmd::Arrange => self.arrange(),
            Cmd::ClickThrough(on) => {
                self.prefs.click_through = on;
                if let Some(g) = &self.gpu {
                    let _ = g.host.set_click_through_all(on);
                }
            }
            Cmd::Regions(r) => {
                self.fixed = r.filter(|v| !v.is_empty());
                self.people.clear();
                if self.on {
                    self.look_in(Duration::ZERO);
                }
            }
            Cmd::Still => {
                let still = self.sample_layout().map(|(_, i)| Arc::new(i));
                (self.sink)(Update::Still(still));
            }
            Cmd::Choices => (self.sink)(Update::Choices((self.finder)())),
            Cmd::Overlay(ev) => self.overlay_event(ev),
            Cmd::Capture(id, ev) => self.capture_event(id, ev),
            Cmd::Source(SourceEvent::Added(c)) => {
                // A new call window (for example a popped-out one) gets a look at once.
                if self.on && automatic(&c) && self.people.is_empty() && self.picked.is_none() {
                    self.tried.clear();
                    self.others_at = Instant::now();
                    self.look_in(LOOK_SOON);
                }
            }
            // The capture of a closed window reports `Lost` itself.
            Cmd::Source(SourceEvent::Removed(_)) => {}
            Cmd::LoseGraphics => self.restart_graphics(),
            Cmd::Quit => {}
        }
    }

    fn start_watcher(&mut self) {
        let Ok((watcher, events)) = SourceWatcher::start() else {
            return;
        };
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new()
            .name("together-windows".into())
            .spawn(move || {
                // Ends when the watcher or the pilot is gone.
                while let Ok(ev) = events.recv() {
                    if tx.send(Cmd::Source(ev)).is_err() {
                        break;
                    }
                }
            });
        self.watcher = Some(watcher);
    }

    fn set_state(&mut self, s: State) {
        if self.state != s {
            self.state = s;
            (self.sink)(Update::State(s));
        }
    }

    fn look_in(&mut self, d: Duration) {
        let at = Instant::now() + d;
        self.look_at = Some(self.look_at.map_or(at, |t| t.min(at)));
    }

    // ------------------------------------------------------------ graphics

    fn gpu(&mut self) -> Option<&mut Gpu> {
        if self.gpu.is_none() {
            let device = Arc::new(GpuDevice::new().ok()?);
            let host = OverlayHost::new(device.device().clone()).ok()?;
            let tx = std::sync::Mutex::new(self.tx.clone());
            host.set_event_callback(Some(Arc::new(move |ev| {
                if let Ok(tx) = tx.lock() {
                    let _ = tx.send(Cmd::Overlay(ev));
                }
            })));
            let _ = host.set_exclude_from_capture_all(self.prefs.hide_from_capture);
            let _ = host.set_reserved_bottom(self.reserved());
            self.gpu = Some(Gpu {
                slot: host.frame_slot(),
                host,
                layout: RegionSampler::new(device.clone()),
                faces: RegionSampler::new(device.clone()),
                device,
            });
        }
        self.gpu.as_mut()
    }

    fn reserved(&self) -> f32 {
        if self.prefs.subtitles {
            spots::SUBTITLES
        } else {
            0.0
        }
    }

    /// The driver was reset or the drawing thread is gone: start over in a moment.
    fn restart_graphics(&mut self) {
        self.hang_up();
        self.gpu = None;
        if self.on {
            self.set_state(State::Failed);
            self.look_in(RETRY);
        }
    }

    // ------------------------------------------------------------ the call

    /// Ends the capture and removes the cards.
    fn hang_up(&mut self) {
        let had = !self.cards.is_empty();
        self.cards.clear();
        if let Some(c) = self.call.take() {
            c.session.set_on_frame(None);
        }
        if let Some(g) = &mut self.gpu {
            g.slot.clear();
            g.layout.clear();
            g.faces.clear();
        }
        self.people.clear();
        self.face_at = None;
        if had {
            (self.sink)(Update::Cards(0));
        }
    }

    /// Opens the best window that was not tried yet. False if there is none.
    fn dial(&mut self) -> bool {
        let list: Vec<isize> = match self.picked {
            Some(h) => vec![h],
            None => (self.finder)()
                .iter()
                .filter(|c| automatic(c))
                .map(|c| c.hwnd)
                .collect(),
        };
        if list.is_empty() {
            self.hang_up();
            return false;
        }
        // Visible windows first; a minimized one gives no picture.
        let next = list
            .iter()
            .filter(|h| !self.tried.contains(h))
            .min_by_key(|h| is_minimized(**h))
            .copied();
        let Some(hwnd) = next else {
            return self.call.is_some();
        };
        self.tried.push(hwnd);
        if self.call.as_ref().is_some_and(|c| c.hwnd == hwnd) {
            return true;
        }
        self.hang_up();
        let Some(device) = self.gpu().map(|g| g.device.clone()) else {
            self.restart_graphics();
            return true;
        };
        let started = CaptureSession::start(device, HWND(hwnd as *mut _), CaptureConfig::default());
        let (session, events) = match started {
            Ok(s) => s,
            Err(CaptureError::InvalidWindow) => return self.dial(),
            Err(_) => {
                self.look_in(RETRY);
                return true;
            }
        };
        let id = self.next_id;
        self.next_id += 1;
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new()
            .name("together-call".into())
            .spawn(move || {
                // Ends when the session is dropped.
                while let Ok(ev) = events.recv() {
                    if tx.send(Cmd::Capture(id, ev)).is_err() {
                        break;
                    }
                }
            });
        // Only the layout is needed until somebody is found.
        session.set_min_interval(Some(LOOK_SOON / 2));
        self.call = Some(Call {
            id,
            hwnd,
            session: Arc::new(session),
            since: Instant::now(),
            looked: 0,
            empty: 0,
        });
        true
    }

    fn capture_event(&mut self, id: u64, ev: CaptureEvent) {
        if self.call.as_ref().is_none_or(|c| c.id != id) {
            return; // from a capture that was already replaced
        }
        match ev {
            CaptureEvent::StateChanged(SourceState::Lost) => {
                self.hang_up();
                self.picked = None;
                self.tried.clear();
                self.set_state(State::Looking);
                self.look_in(LOOK_SOON);
            }
            CaptureEvent::StateChanged(s) => {
                for c in self.cards.values() {
                    let _ = c.handle.set_state(s);
                }
                if s == SourceState::Paused {
                    self.set_state(State::Minimized);
                } else {
                    self.settle();
                }
                self.look_in(LOOK_SOON);
            }
            CaptureEvent::ContentSizeChanged(_) => self.look_in(LOOK_SOON / 2),
            CaptureEvent::FreezeStateChanged(FreezeState::Frozen(_)) => {
                if !self.cards.is_empty() {
                    self.set_state(State::Frozen);
                }
            }
            CaptureEvent::FreezeStateChanged(FreezeState::Ok) => self.settle(),
            CaptureEvent::ContentStateChanged(_) => {}
        }
    }

    /// The state that follows from what is on the screen.
    fn settle(&mut self) {
        if !self.cards.is_empty() {
            self.set_state(State::Live);
        } else if self.state != State::Looking {
            self.set_state(State::NoCameras);
        }
    }

    // ------------------------------------------------------------ looking at the layout

    /// The call window scaled down, with the number of its frame.
    fn sample_layout(&mut self) -> Option<(u64, SampleImage)> {
        let frame = self.call.as_ref()?.session.latest()?;
        let size = frame.content_size;
        if size.is_empty() {
            return None;
        }
        let g = self.gpu.as_mut()?;
        g.layout.clear();
        let full = RegionRect::FULL;
        let (w, h) = fit(size, LAYOUT_SIDE);
        if !g.layout.request(&frame, full, w, h).ok()? {
            return None;
        }
        let image = g.layout.wait(SAMPLE_WAIT).ok()??;
        Some((frame.generation, image))
    }

    fn look(&mut self) {
        if !self.on {
            return;
        }
        if self.call.is_none() && !self.dial() {
            self.tried.clear();
            self.set_state(State::NoCall);
            if self.watcher.is_none() {
                self.look_in(LOOK_CALM); // no window events: ask again
            }
            return;
        }
        let Some(call) = &self.call else {
            return; // the next try is already planned
        };
        if call.session.state() == SourceState::Paused {
            self.set_state(State::Minimized);
            return; // the capture reports when the window is back
        }
        if let Some(fixed) = self.fixed.clone() {
            self.people.set_fixed(&fixed);
            if call.session.latest().is_none() {
                return self.look_in(LOOK_SOON / 4);
            }
            return self.deal();
        }
        let Some(generation) = call.session.latest().map(|f| f.generation) else {
            if call.since.elapsed() < FIRST_FRAME {
                self.look_in(LOOK_SOON / 4);
            } else {
                self.nobody();
            }
            return;
        };
        // A window that did not draw since the last look still looks the same.
        let same = generation == call.looked && !self.people.unsettled();
        if !same {
            if let Some((generation, img)) = self.sample_layout() {
                let tiles = find_tiles(FrameRef {
                    width: img.width,
                    height: img.height,
                    stride: img.width as usize * 4,
                    bgra: &img.bgra,
                });
                if let Some(c) = &mut self.call {
                    c.looked = generation;
                }
                self.people.update(&tiles);
            }
        }
        if self.people.is_empty() && !self.people.unsettled() {
            return self.nobody();
        }
        if let Some(c) = &mut self.call {
            c.empty = 0;
        }
        self.deal();
    }

    /// No camera in this window (yet): try the others, then keep an eye on the best one.
    fn nobody(&mut self) {
        self.deal();
        let Some(call) = &mut self.call else { return };
        call.empty += 1;
        let empty = call.empty;
        if empty < EMPTY_LOOKS {
            return self.look_in(LOOK_SOON);
        }
        if self.picked.is_none() {
            let before = self.tried.len();
            if self.others_at <= Instant::now() || self.state == State::Looking {
                self.dial();
            }
            if self.tried.len() > before {
                return self.look_in(LOOK_SOON / 2);
            }
            if self.others_at <= Instant::now() {
                self.others_at = Instant::now() + TRY_OTHERS;
                self.tried.clear();
            }
        }
        self.set_state(State::NoCameras);
        self.look_in(LOOK_CALM);
    }

    // ------------------------------------------------------------ cards

    fn card_aspect(&self, region: RegionRect) -> f32 {
        if let Some(a) = shape_aspect(self.prefs.look.shape) {
            return a;
        }
        let size = self.call.as_ref().map(|c| c.session.content_size());
        size.and_then(|s| region.aspect_on(s))
            .unwrap_or(16.0 / 9.0)
            .clamp(0.75, 2.4)
    }

    /// Makes the cards match the people.
    fn deal(&mut self) {
        let people: Vec<(usize, RegionRect)> =
            self.people.shown().map(|p| (p.slot, p.region)).collect();
        let before = self.cards.len();
        self.cards
            .retain(|slot, _| people.iter().any(|(s, _)| s == slot));
        let mut changed = self.cards.len() != before;
        let fresh: Vec<_> = people
            .iter()
            .filter(|(s, _)| !self.cards.contains_key(s))
            .copied()
            .collect();
        for (slot, region) in &people {
            if let Some(c) = self.cards.get_mut(slot) {
                if moved(c.region, *region) {
                    let _ = c.handle.set_region(*region);
                    c.region = *region;
                }
            }
        }
        if !fresh.is_empty() {
            let spots = self.free_spots(&people);
            for (slot, region) in fresh {
                match self.create_card(slot, region, spots[&slot]) {
                    Ok(card) => {
                        self.cards.insert(slot, card);
                        changed = true;
                    }
                    Err(_) => return self.restart_graphics(),
                }
            }
        }
        if changed {
            self.pace();
            (self.sink)(Update::Cards(self.cards.len()));
        }
        if self.cards.is_empty() {
            if self.people.unsettled() {
                self.look_in(LOOK_SOON);
            } else if self.state == State::Live {
                self.set_state(State::NoCameras);
            }
            return;
        }
        if !matches!(self.state, State::Frozen | State::Minimized) {
            self.set_state(State::Live);
        }
        if self.fixed.is_none() {
            self.look_in(if self.people.unsettled() {
                LOOK_SOON
            } else {
                LOOK_CALM
            });
        }
    }

    /// A place for every slot: the one the user chose, else the arrangement.
    fn free_spots(&self, people: &[(usize, RegionRect)]) -> BTreeMap<usize, CardBounds> {
        let sizes: Vec<(u32, u32)> = people
            .iter()
            .map(|(_, r)| spots::size(self.prefs.area, self.prefs.size, self.card_aspect(*r)))
            .collect();
        let auto = spots::arrange(
            self.prefs.arrange,
            self.prefs.area,
            &sizes,
            self.prefs.subtitles,
        );
        people
            .iter()
            .zip(auto)
            .map(|((slot, _), a)| {
                (
                    *slot,
                    self.prefs.spots.get(*slot).copied().flatten().unwrap_or(a),
                )
            })
            .collect()
    }

    fn create_card(
        &mut self,
        slot: usize,
        region: RegionRect,
        at: CardBounds,
    ) -> Result<Card, OverlayError> {
        let prefs = self.prefs.clone();
        let state = self
            .call
            .as_ref()
            .map_or(SourceState::Live, |c| c.session.state());
        let g = self.gpu().ok_or(OverlayError::HostGone)?;
        let handle = g.host.create_card(CardConfig {
            position: (at.x, at.y),
            size: (at.width, at.height),
            region,
            shape: prefs.look.shape,
            border: prefs.look.border,
            fps: fps_cap(prefs.fps),
            aspect_lock: true,
            click_through: prefs.click_through,
            visible: false,
            frames: g.slot.clone(),
        })?;
        handle.set_look(prefs.look)?;
        let mut card = Card {
            handle,
            region,
            tracker: FaceTracker::new(),
            masked: false,
        };
        dress(&mut card, prefs.outfits.get(slot))?;
        card.handle.set_state(state)?;
        card.handle.set_visible(true)?;
        Ok(card)
    }

    /// Frames flow to the cards at the chosen rate, or slowly if only the layout is watched.
    fn pace(&mut self) {
        let (Some(call), Some(g)) = (&self.call, &self.gpu) else {
            return;
        };
        if self.cards.is_empty() {
            call.session.set_on_frame(None);
            call.session.set_min_interval(Some(LOOK_SOON / 2));
            g.slot.clear();
            self.face_at = None;
            return;
        }
        let rate = Duration::from_secs(1) / self.prefs.fps.clamp(1, 60);
        call.session.set_min_interval(Some(rate));
        let slot = g.slot.clone();
        call.session.set_on_frame(Some(Arc::new(move |f| {
            slot.set(FrameInput {
                srv: f.srv.clone(),
                texture_size: f.texture_size,
                content_size: f.content_size,
                generation: f.generation,
            });
        })));
        if let Some(f) = call.session.latest() {
            g.slot.set(FrameInput {
                srv: f.srv,
                texture_size: f.texture_size,
                content_size: f.content_size,
                generation: f.generation,
            });
        }
        if self.cards.values().any(|c| c.masked) && self.face_at.is_none() {
            self.face_at = Some(Instant::now());
        }
    }

    fn apply(&mut self, prefs: Prefs) {
        let old = std::mem::replace(&mut self.prefs, prefs);
        let p = self.prefs.clone();
        if let Some(g) = &self.gpu {
            if old.hide_from_capture != p.hide_from_capture {
                let _ = g.host.set_exclude_from_capture_all(p.hide_from_capture);
            }
            if old.subtitles != p.subtitles {
                let _ = g.host.set_reserved_bottom(self.reserved());
            }
            if old.click_through != p.click_through {
                let _ = g.host.set_click_through_all(p.click_through);
            }
        }
        for (slot, card) in &mut self.cards {
            if old.look != p.look {
                let _ = card.handle.set_look(p.look);
            }
            if old.fps != p.fps {
                let _ = card.handle.set_fps(fps_cap(p.fps));
            }
            let _ = dress(card, p.outfits.get(*slot));
        }
        if self.cards.is_empty() {
            return;
        }
        let resized = (old.size - p.size).abs() > f32::EPSILON
            || shape_aspect(old.look.shape) != shape_aspect(p.look.shape);
        if resized {
            self.resize();
        }
        self.pace();
    }

    /// New size or shape: every card grows or shrinks around its middle.
    fn resize(&mut self) {
        let area = self.prefs.area;
        for (slot, card) in &self.cards {
            let Some(b) = card.handle.bounds() else {
                continue;
            };
            let (w, h) = spots::size(area, self.prefs.size, self.card_aspect(card.region));
            let x = b.x + (b.width as i32 - w as i32) / 2;
            let y = b.y + (b.height as i32 - h as i32) / 2;
            let inside = |v: i32, lo: i32, len: i32, side: i32| {
                // Cards on another monitor stay there.
                if v >= lo - side && v <= lo + len {
                    v.clamp(lo, (lo + len - side).max(lo))
                } else {
                    v
                }
            };
            let bounds = CardBounds {
                x: inside(x, area.x, area.w, w as i32),
                y: inside(y, area.y, area.h, h as i32),
                width: w,
                height: h,
            };
            self.put(*slot, card, bounds);
        }
    }

    fn arrange(&mut self) {
        self.prefs.spots.clear();
        let people: Vec<_> = self.cards.iter().map(|(s, c)| (*s, c.region)).collect();
        for (slot, bounds) in self.free_spots(&people) {
            if let Some(card) = self.cards.get(&slot) {
                self.put(slot, card, bounds);
            }
        }
    }

    fn put(&self, slot: usize, card: &Card, bounds: CardBounds) {
        let _ = card.handle.resize(bounds.width, bounds.height);
        let _ = card.handle.move_to(bounds.x, bounds.y);
        (self.sink)(Update::Moved { slot, bounds });
    }

    fn overlay_event(&mut self, ev: OverlayEvent) {
        match ev {
            OverlayEvent::Moved { card, bounds } => {
                let slot = self.cards.iter().find(|(_, c)| c.handle.id() == card);
                if let Some((&slot, _)) = slot {
                    if self.prefs.spots.len() <= slot {
                        self.prefs.spots.resize(slot + 1, None);
                    }
                    self.prefs.spots[slot] = Some(bounds);
                    (self.sink)(Update::Moved { slot, bounds });
                }
            }
            OverlayEvent::Activated { .. } | OverlayEvent::ContextMenu { .. } => {
                (self.sink)(Update::Activated)
            }
            OverlayEvent::DeviceLost => self.restart_graphics(),
            OverlayEvent::CaptureExclusionFailed { .. }
            | OverlayEvent::CaptureExclusionApplied { .. } => {}
        }
    }

    // ------------------------------------------------------------ faces

    fn follow_faces(&mut self) {
        let (Some(call), Some(g)) = (&self.call, &mut self.gpu) else {
            return;
        };
        if !self.cards.values().any(|c| c.masked) {
            return;
        }
        let begun = Instant::now();
        // Fifteen looks a second (ten in Eco) are enough: the tracker smooths the way between.
        let mut rest = Duration::from_millis(if self.prefs.fps <= 15 { 100 } else { 66 });
        if call.session.state() != SourceState::Live || self.state == State::Frozen {
            rest = Duration::from_millis(500);
        } else if let Some(frame) = call.session.latest() {
            let now = begun.duration_since(self.started).as_millis() as u64;
            for card in self.cards.values_mut().filter(|c| c.masked) {
                let aspect = card.region.aspect_on(frame.content_size).unwrap_or(1.0);
                let (w, h) = if aspect >= 1.0 {
                    (FACE_SIDE, FACE_SIDE / aspect)
                } else {
                    (FACE_SIDE * aspect, FACE_SIDE)
                };
                g.faces.clear();
                let asked = g.faces.request(&frame, card.region, w as u32, h as u32);
                if !matches!(asked, Ok(true)) {
                    continue;
                }
                let Ok(Some(img)) = g.faces.wait(SAMPLE_WAIT) else {
                    continue;
                };
                let faces =
                    self.finder_net
                        .find(&img.bgra, img.width, img.height, img.width as usize * 4);
                let face = card.tracker.update(&faces, now);
                let _ = card
                    .handle
                    .set_face(face.map(|f| pose(&f, img.width, img.height)));
            }
        }
        // Never more than about half of one core, however slow the computer is.
        self.face_at =
            Some(Instant::now() + rest.saturating_sub(begun.elapsed()).max(begun.elapsed()));
    }
}

fn dress(card: &mut Card, outfit: Option<&Outfit>) -> Result<(), OverlayError> {
    let outfit = outfit.cloned().unwrap_or_default();
    card.masked = outfit.mask.is_some();
    card.handle.set_frame(outfit.frame)?;
    if !card.masked {
        card.tracker.reset();
        card.handle.set_face(None)?;
    }
    card.handle.set_mask(outfit.mask)
}

fn shape_aspect(s: Shape) -> Option<f32> {
    match s {
        Shape::Square | Shape::Circle | Shape::Heart => Some(1.0),
        Shape::Rect | Shape::Rounded { .. } | Shape::Oval => None,
    }
}

/// Small differences are measuring noise: a card must not shake.
fn moved(a: RegionRect, b: RegionRect) -> bool {
    const EPS: f32 = 0.004;
    (a.x - b.x).abs() > EPS
        || (a.y - b.y).abs() > EPS
        || (a.w - b.w).abs() > EPS
        || (a.h - b.h).abs() > EPS
}

fn fit(size: ContentSize, side: u32) -> (u32, u32) {
    let k = (side as f32 / size.width.max(size.height) as f32).min(1.0);
    (
        ((size.width as f32 * k) as u32).max(1),
        ((size.height as f32 * k) as u32).max(1),
    )
}

pub fn pose(f: &Face, w: u32, h: u32) -> FacePose {
    let n = |p: together_detect::Point| (p.x / w as f32, p.y / h as f32);
    FacePose {
        left_eye: n(f.left_eye),
        right_eye: n(f.right_eye),
        nose: n(f.nose),
        mouth: n(f.mouth),
    }
}

const _: () = assert!(MAX_PEOPLE <= 9);
