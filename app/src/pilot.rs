//! The autopilot: finds the call, finds the cameras in it, shows them as cards and keeps doing
//! so without help. It lives on one worker thread. The window only sends it [`Cmd`]s and gets
//! [`Update`]s back, so nothing here can make the window wait.
//!
//! Off or hidden: no capture runs and the thread sleeps until a command comes. While it waits
//! for a call it is woken by window events. While cards are shown it looks at the layout of the
//! call every two seconds; faces are searched only for people who wear a mask.

mod friend;
mod own;

pub use friend::{Dress, LinkPrefs, FRIEND};
pub use own::ME;

use crate::awake;
use crate::climb::{self, Climb};
use crate::cover::{self, FrontWatcher};
use crate::light::LightMeter;
use crate::pace::{shrink, Next, Pace, GLANCE};
use crate::people::{People, MAX_PEOPLE};
use crate::spots::{self, Area, Arrange};
use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use together_capture::discovery::{
    enumerate, SourceCandidate, SourceEvent, SourceKind, SourceWatcher,
};
use together_capture::{
    CaptureConfig, CaptureError, CaptureEvent, CaptureSession, FaultCallback, FrameSnapshot,
    FreezeState, GpuDevice, RegionSampler, SampleImage, Webcam, WebcamFault,
};
use together_core::{ContentSize, RegionRect, Shape, SourceState};
use together_detect::{CameraFinder, FrameRef, Head, HeadTracker, MeshNet};
use together_link::{News, Reach};
use together_overlay::{
    CardBounds, CardConfig, CardHandle, CardLook, Costume, Decor, FpsCap, FrameInput, FrameSlot,
    HeadPose, Hold, Light, OverlayError, OverlayEvent, OverlayHost, HOLDS,
};
use windows::Win32::Foundation::{HWND, RECT};

/// Between looks at the layout while something changes, and while all is calm.
const LOOK_SOON: Duration = Duration::from_millis(400);
const LOOK_CALM: Duration = Duration::from_secs(2);
/// Empty looks at one window before the next candidate gets its turn.
const EMPTY_LOOKS: u32 = 3;
/// How often the other windows are tried again while no camera is found.
const TRY_OTHERS: Duration = Duration::from_secs(10);
/// How long a new capture may take to deliver its first frame.
const FIRST_FRAME: Duration = Duration::from_secs(2);
/// While waiting for a call, window events wake the pilot; this is the net under them.
const LOOK_RARE: Duration = Duration::from_secs(15);
/// How soon after a window change the call window is checked for being covered.
const COVER_SOON: Duration = Duration::from_millis(150);
/// How long the masks rest after a failure in the face engine.
const MASKS_REST: Duration = Duration::from_secs(60);
/// Failures of the worker further apart than this have nothing to do with each other.
const FALLS_APART: Duration = Duration::from_secs(120);
/// Discord is restarted without a question at most this often.
const WAKE_AGAIN: Duration = Duration::from_secs(600);
/// Restart after a graphics failure.
const RETRY: Duration = Duration::from_secs(3);
/// Longest side of the picture the layout is read from, and of a face picture.
const LAYOUT_SIDE: u32 = 1280;
const FACE_SIDE: f32 = 640.0;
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
    pub mask: Option<Arc<Costume>>,
}

/// Which camera is the own one; without an id the first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OwnCamera {
    pub id: Option<String>,
}

#[derive(Clone)]
pub struct Prefs {
    /// The user wants Together to use the own camera.
    pub own: Option<OwnCamera>,
    /// The connection with the friend; `None`: there is none.
    pub link: Option<LinkPrefs>,
    /// What the user wears, for the friend.
    pub dress: Dress,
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
    /// Restart Discord right after its start if it would fall asleep behind other windows.
    pub keep_call_alive: bool,
    pub click_through: bool,
}

pub enum Cmd {
    /// The user wants the people of a call: of the one that is found, or of the window that was
    /// picked.
    Go(Option<isize>),
    /// The user wants the own camera on the screen, now.
    Me,
    /// Start by itself: wait for somebody to watch the own camera, or for a call if the user
    /// does not use that. A window of a call shows many pictures that are nobody's camera, so
    /// it is only searched by itself while there is nothing better.
    Watch,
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
    /// The user turned to this window.
    Front(isize),
    /// The user wants Discord restarted so that it stays awake.
    Wake,
    /// A new frame, when somebody wears a mask.
    Frame,
    /// The same from the own camera, and its first one.
    OwnFrame,
    /// The own camera with this number stopped.
    OwnFault(u64, WebcamFault),
    /// Ask for a code that brings a friend here.
    Invite,
    /// The code of a friend.
    Join(String),
    Forget,
    Link(News),
    /// The picture of the friend that is on the way to the card.
    FriendFrame(Dress, Option<HeadPose>, Instant),
    /// Behave as if the graphics card was reset: also what the tests use.
    LoseGraphics,
    Quit,
}

#[derive(Debug, Clone)]
pub enum Update {
    State(State),
    /// The slots that have a card on the screen now, in order.
    Cards(Vec<usize>),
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
    /// The call window will stop drawing once it is covered.
    Sleepy(bool),
    /// Why the own camera gives no picture; `None`: it does, or nobody watches it.
    Own(Option<WebcamFault>),
    /// About the friend.
    Link(News),
    /// An application has the screen for itself and may hide the cards.
    Taken,
}

pub type Sink = Box<dyn Fn(Update) + Send>;
/// Lists the windows a call could be in, best first.
pub type Finder = Box<dyn Fn() -> Vec<SourceCandidate> + Send>;

/// The graphics card, which camera, and whom to tell if it fails.
pub type OpenCamera = Box<dyn Fn(Arc<GpuDevice>, Option<String>, FaultCallback) -> Webcam + Send>;

/// What the pilot sees and does outside; the tests bring their own.
pub struct World {
    /// Windows a call could be in, best first.
    pub finder: Finder,
    /// The monitors.
    pub screens: Box<dyn Fn() -> Vec<RECT> + Send>,
    /// Does an application have the screen for itself?
    pub taken: Box<dyn Fn() -> bool + Send>,
    /// Does this window stop drawing when it is covered?
    pub sleeps: Box<dyn Fn(isize) -> bool + Send>,
    /// Restarts the application of this window so that it stays awake. The flag says whether
    /// the user asked for it now; false if nothing was done.
    pub wake: Box<dyn Fn(isize, bool) -> bool + Send>,
    /// Opens the own camera.
    pub camera: OpenCamera,
    /// Where the friend is looked for.
    pub reach: Reach,
    /// Builds the face engine once somebody wears a mask.
    pub masks: Box<dyn Fn() -> MeshNet + Send>,
}

impl World {
    fn real() -> World {
        World {
            finder: Box::new(enumerate),
            screens: Box::new(cover::screens),
            taken: Box::new(climb::screen_taken),
            sleeps: Box::new(awake::sleeps),
            wake: Box::new(awake::wake),
            camera: Box::new(Webcam::start),
            reach: Reach::Internet,
            masks: Box::new(MeshNet::new),
        }
    }
}

/// Handle to the worker. Dropping it removes the cards and stops the capture.
pub struct Pilot {
    tx: Sender<Cmd>,
    thread: Option<JoinHandle<()>>,
}

impl Pilot {
    pub fn start(prefs: Prefs, sink: Sink) -> std::io::Result<Pilot> {
        Self::with(prefs, sink, World::real(), true)
    }

    /// For tests: `finder` replaces the search for windows, which may be anywhere.
    pub fn with_finder(
        prefs: Prefs,
        sink: Sink,
        finder: Finder,
        watch: bool,
    ) -> std::io::Result<Pilot> {
        // The windows of the tests are outside the desktop: a screen that reaches there.
        let everywhere = RECT {
            left: -100_000,
            top: -100_000,
            right: 100_000,
            bottom: 100_000,
        };
        let world = World {
            finder,
            screens: Box::new(move || vec![everywhere]),
            taken: Box::new(|| false),
            sleeps: Box::new(|_| false),
            wake: Box::new(|_, _| false),
            camera: Box::new(Webcam::start),
            reach: Reach::Internet,
            masks: Box::new(MeshNet::new),
        };
        Self::with(prefs, sink, world, watch)
    }

    /// `watch`: listen to window events.
    pub fn with(prefs: Prefs, sink: Sink, world: World, watch: bool) -> std::io::Result<Pilot> {
        keep_com_loaded();
        let (tx, rx) = mpsc::channel();
        let tx2 = tx.clone();
        let thread = std::thread::Builder::new()
            .name("together-pilot".into())
            .spawn(move || {
                use windows::Win32::System::Threading as th;
                // Looking for faces may wait a moment; a game may not.
                // SAFETY: the pseudo handle of this thread.
                let _ = unsafe {
                    th::SetThreadPriority(th::GetCurrentThread(), th::THREAD_PRIORITY_BELOW_NORMAL)
                };
                let mut worker = Worker::new(prefs, sink, world, watch, tx2);
                let mut falls = 0;
                loop {
                    let since = Instant::now();
                    if catch_unwind(AssertUnwindSafe(|| worker.run(&rx))).is_ok() {
                        break;
                    }
                    falls = if since.elapsed() > FALLS_APART {
                        1
                    } else {
                        falls + 1
                    };
                    worker = worker.up_again(pause_after(falls));
                }
            })?;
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

/// One second after the first failure, then longer and longer: a failure that comes back at
/// once must not keep the computer busy.
fn pause_after(falls: u32) -> Duration {
    Duration::from_secs(1 << falls.saturating_sub(1).min(5))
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
    face: Face,
    masked: bool,
}

/// What is known about the head of one person who wears a mask.
struct Face {
    head: HeadTracker,
    light: LightMeter,
    /// Time of the frame of the last look at the head.
    looked: Option<Instant>,
    pose: Option<HeadPose>,
    /// When to look again.
    pace: Pace,
}

impl Default for Face {
    fn default() -> Self {
        Face {
            head: HeadTracker::without_expression(),
            light: LightMeter::default(),
            looked: None,
            pose: None,
            pace: Pace::default(),
        }
    }
}

/// Everything that is needed to look at a face.
struct Eyes<'a> {
    faces: &'a mut RegionSampler,
    glances: &'a mut RegionSampler,
    net: &'a mut MeshNet,
    cameras: &'a mut CameraFinder,
    started: Instant,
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
    glances: RegionSampler,
    device: Arc<GpuDevice>,
}

struct Worker {
    prefs: Prefs,
    sink: Sink,
    world: World,
    watch: bool,
    tx: Sender<Cmd>,
    state: State,
    on: bool,
    /// Look for people in the window of a call.
    search: bool,
    /// The window the user picked, until it closes.
    picked: Option<isize>,
    fixed: Option<Vec<RegionRect>>,
    call: Option<Call>,
    cards: BTreeMap<usize, Card>,
    people: People,
    gpu: Option<Gpu>,
    cameras: CameraFinder,
    /// Only there while somebody wears a mask.
    mesh: Option<MeshNet>,
    watcher: Option<SourceWatcher>,
    look_at: Option<Instant>,
    /// From then on faces may be looked for again.
    face_at: Option<Instant>,
    /// The next frame shall be reported, for the masks.
    eager: Arc<AtomicBool>,
    /// The frame the masks were looked at last.
    faced: u64,
    others_at: Instant,
    started: Instant,
    next_id: u64,
    /// Windows already looked at in this round.
    tried: Vec<isize>,
    /// A new call window appeared while the old one was minimized.
    popped_out: bool,
    front: Option<FrontWatcher>,
    /// Goes back in front of windows that fill the screen.
    climb: Climb,
    /// The user was told that an application has the screen for itself.
    told_taken: bool,
    /// The call window is behind other windows and paused.
    covered: bool,
    /// The call window stops drawing once it is covered.
    sleepy: bool,
    woken: Option<Instant>,
    own: own::Own,
    buddy: friend::Buddy,
    own_at: Option<Instant>,
}

fn is_minimized(hwnd: isize) -> bool {
    // SAFETY: query on a window handle value.
    unsafe { windows::Win32::UI::WindowsAndMessaging::IsIconic(HWND(hwnd as *mut _)).as_bool() }
}

/// The next window to look at: candidates come best first with "is minimized". A minimized one
/// gives no picture, so it is taken only if nothing is open yet.
fn choose(list: &[(isize, bool)], tried: &[isize], busy: bool) -> Option<isize> {
    list.iter()
        .filter(|(h, minimized)| !tried.contains(h) && !(busy && *minimized))
        .min_by_key(|(_, minimized)| *minimized)
        .map(|(h, _)| *h)
}

/// Only Discord is looked at without being picked. A messenger shows private messages in the
/// same window as its pictures: it is captured only if the user chooses it.
fn automatic(c: &SourceCandidate) -> bool {
    c.kind == SourceKind::Discord
}

fn fps_cap(fps: u32) -> FpsCap {
    match fps {
        0..=15 => FpsCap::F15,
        16..=30 => FpsCap::F30,
        _ => FpsCap::F60,
    }
}

impl Worker {
    fn new(prefs: Prefs, sink: Sink, world: World, watch: bool, tx: Sender<Cmd>) -> Worker {
        let now = Instant::now();
        Worker {
            prefs,
            sink,
            world,
            watch,
            tx,
            state: State::Off,
            on: false,
            search: false,
            picked: None,
            fixed: None,
            call: None,
            cards: BTreeMap::new(),
            people: People::default(),
            gpu: None,
            cameras: CameraFinder::new(),
            mesh: None,
            watcher: None,
            look_at: None,
            face_at: None,
            eager: Arc::default(),
            faced: 0,
            others_at: now,
            started: now,
            next_id: 1,
            tried: Vec::new(),
            popped_out: false,
            front: None,
            climb: Climb::default(),
            told_taken: false,
            covered: false,
            sleepy: false,
            woken: None,
            own: own::Own::default(),
            buddy: friend::Buddy::default(),
            own_at: Some(now),
        }
    }

    /// A new worker after this one fell over, with everything the user had chosen. What was
    /// built for the call may be half done, so all of it goes and is made again.
    fn up_again(mut self, pause: Duration) -> Worker {
        let _ = catch_unwind(AssertUnwindSafe(|| self.hang_up()));
        let mut w = Worker::new(self.prefs, self.sink, self.world, self.watch, self.tx);
        w.next_id = self.next_id; // late news from the old capture must not fit the new one
        w.state = self.state;
        w.picked = self.picked;
        w.fixed = self.fixed;
        w.woken = self.woken;
        w.told_taken = self.told_taken;
        w.on = self.on;
        w.search = self.search;
        if w.on {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                if w.watch {
                    w.start_watcher();
                }
                w.set_state(State::Failed);
            }));
            w.look_in(pause);
        }
        w
    }

    fn run(&mut self, rx: &Receiver<Cmd>) {
        loop {
            let due = [self.look_at, self.face_at, self.own_at, self.climb.at()];
            let due = due.into_iter().flatten().min();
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
            if self.own_at.is_some_and(|t| t <= now) {
                self.own_tick();
                self.friend_tick();
                if self.buddy.known() {
                    self.own_at.get_or_insert(now + own::ASK);
                }
            }
            if self.climb.at().is_some_and(|t| t <= now) {
                self.climb.looked(now);
                self.rise();
            }
            if self.look_at.is_some_and(|t| t <= now) {
                self.look_at = None;
                self.look();
            }
            if self.face_at.is_some_and(|t| t <= now) {
                self.face_at = None;
                self.faces();
            }
        }
        self.hang_up();
    }

    fn go(&mut self, target: Option<isize>) {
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

    fn command(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Go(target) => {
                self.search = true;
                self.go(target);
            }
            Cmd::Me => {
                self.own.ask(true);
                self.own_at = Some(Instant::now());
                self.go(None);
            }
            Cmd::Watch => {
                self.search = self.prefs.own.is_none();
                self.go(None);
            }
            Cmd::Stop => {
                self.on = false;
                self.search = false;
                self.own.ask(false);
                self.own_at = Some(Instant::now());
                self.friend_tick();
                self.picked = None;
                self.hang_up();
                self.own_card();
                self.rest();
                self.watcher = None;
                self.front = None;
                self.climb.stop();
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
            Cmd::Choices => (self.sink)(Update::Choices((self.world.finder)())),
            Cmd::Overlay(ev) => self.overlay_event(ev),
            Cmd::Capture(id, ev) => self.capture_event(id, ev),
            Cmd::Source(SourceEvent::Added(c)) => {
                // A new call window (for example a popped-out one) gets a look at once.
                let idle = self.people.is_empty() || self.paused();
                if self.on && automatic(&c) && idle && self.picked.is_none() {
                    self.tried.clear();
                    self.others_at = Instant::now();
                    self.popped_out = true;
                    self.look_in(LOOK_SOON);
                }
            }
            // The capture of a closed window reports `Lost` itself.
            Cmd::Source(SourceEvent::Removed(_)) => {}
            // Something may cover the call window now, or no longer.
            Cmd::Front(hwnd) => {
                self.climb.begin(hwnd, Instant::now());
                if self.call.is_some() {
                    self.look_in(COVER_SOON);
                }
            }
            Cmd::Wake => self.wake(),
            Cmd::Frame => self.faces(),
            Cmd::OwnFrame => self.own_frame(),
            Cmd::OwnFault(id, f) => self.own_fault(id, f),
            Cmd::Invite => self.friend_do(|l| l.invite()),
            Cmd::Join(code) => self.friend_do(|l| l.join(&code)),
            Cmd::Forget => self.friend_do(|l| l.forget()),
            Cmd::Link(n) => self.friend_news(n),
            Cmd::FriendFrame(d, h, at) => self.friend_frame(d, h, at),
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
        let tx = std::sync::Mutex::new(self.tx.clone());
        self.front = FrontWatcher::start(Box::new(move |hwnd| {
            if let Ok(tx) = tx.lock() {
                let _ = tx.send(Cmd::Front(hwnd));
            }
        }));
    }

    /// Puts the cards back in front of a window that fills the screen, without taking the focus.
    fn rise(&mut self) {
        let all = || {
            let own = self.own.card().into_iter();
            self.cards.values().chain(own).chain(self.buddy.card())
        };
        if all().next().is_none() {
            return self.climb.stop();
        }
        let screens = (self.world.screens)();
        let under = |c: &Card| cover::under_full_screen(c.handle.hwnd().0 as isize, &screens);
        if all().any(under) && self.climb.may_rise() {
            for c in all() {
                let _ = c.handle.reassert_topmost();
            }
        }
        if !self.told_taken && (self.world.taken)() {
            self.told_taken = true;
            (self.sink)(Update::Taken);
        }
    }

    /// The user asked for it: Discord ends and starts again, the call has to be joined again.
    fn wake(&mut self) {
        let call = self.call.as_ref().map(|c| c.hwnd);
        let found = call.or_else(|| {
            let list = (self.world.finder)();
            list.iter().find(|c| automatic(c)).map(|c| c.hwnd)
        });
        self.hang_up();
        self.on = true;
        self.set_state(State::NoCall);
        if let Some(hwnd) = found {
            (self.world.wake)(hwnd, true);
            self.woken = Some(Instant::now());
        }
        self.tried.clear();
        self.look_in(RETRY);
    }

    /// Notes whether this window falls asleep; one that was started just now is restarted if
    /// the user agreed to that before. True if it is on its way.
    fn check_sleep(&mut self, hwnd: isize) -> bool {
        let sleepy = (self.world.sleeps)(hwnd);
        if sleepy && self.prefs.keep_call_alive {
            let rested = self.woken.is_none_or(|t| t.elapsed() > WAKE_AGAIN);
            if rested && (self.world.wake)(hwnd, false) {
                self.woken = Some(Instant::now());
                return true;
            }
        }
        if sleepy != self.sleepy {
            self.sleepy = sleepy;
            (self.sink)(Update::Sleepy(sleepy));
        }
        false
    }

    /// A covered call window shows a grey pause picture or an old one: the cards stay and say
    /// so, instead of vanishing. True while there is nothing to look at.
    fn pause_covered(&mut self) -> bool {
        let Some(call) = &self.call else {
            return false;
        };
        let state = call.session.state();
        let covered = state == SourceState::Live
            && self.sleepy
            && call.looked != 0
            && cover::covered(call.hwnd, &(self.world.screens)());
        if covered != self.covered {
            self.covered = covered;
            let show = if covered { SourceState::Paused } else { state };
            for c in self.cards.values() {
                let _ = c.handle.set_state(show);
            }
            if !covered && self.state == State::Frozen {
                self.set_state(State::Looking);
                self.settle();
            }
        }
        if covered {
            self.set_state(State::Frozen);
        }
        covered
    }

    fn set_state(&mut self, s: State) {
        if self.state != s {
            self.state = s;
            (self.sink)(Update::State(s));
        }
    }

    fn paused(&self) -> bool {
        let state = self.call.as_ref().map(|c| c.session.state());
        state == Some(SourceState::Paused)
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
                glances: RegionSampler::new(device.clone()),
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
    /// Gives the graphics memory back if nothing is shown.
    fn rest(&mut self) {
        let friend = self.buddy.is_up() && self.on;
        if self.cards.is_empty() && self.call.is_none() && !self.own.runs() && !friend {
            self.friend_dim();
            self.gpu = None;
        }
        if !self.own.wears_mask() && !self.cards.values().any(|c| c.masked) {
            self.mesh = None;
        }
    }

    /// Tells the window which cards there are.
    fn report(&self) {
        let extra = self.extras().into_iter().map(|e| e.0);
        let slots = self.cards.keys().copied().chain(extra).collect();
        (self.sink)(Update::Cards(slots));
    }

    /// The cards that do not come from the window of the call.
    fn extras(&self) -> Vec<(usize, RegionRect)> {
        let own = self.own.card().map(|_| ME);
        let friend = self.buddy.card().map(|_| FRIEND);
        let all = own.into_iter().chain(friend);
        all.map(|s| (s, RegionRect::FULL)).collect()
    }

    /// The cards changed and the state may be another one.
    fn state_again(&mut self) {
        let soon = if self.search {
            LOOK_SOON
        } else {
            Duration::ZERO
        };
        self.look_in(soon);
    }

    /// The people changed without the call changing.
    fn deal_again(&mut self) {
        if self.call.is_some() && !self.people.is_empty() {
            self.look_in(LOOK_SOON);
        }
    }

    fn restart_graphics(&mut self) {
        self.friend_dim();
        self.own_close();
        self.hang_up();
        self.gpu = None;
        self.tried.clear();
        if self.on {
            self.set_state(State::Failed);
            self.look_in(RETRY);
        }
    }

    /// The cards report a lost device themselves; without cards nobody else would notice.
    fn graphics_lost(&self) -> bool {
        self.gpu.as_ref().is_some_and(|g| {
            // SAFETY: a query on a live device.
            unsafe { g.device.device().GetDeviceRemovedReason() }.is_err()
        })
    }

    // ------------------------------------------------------------ the call

    /// Ends the capture and removes the cards.
    fn hang_up(&mut self) {
        let had = !self.cards.is_empty();
        self.cards.clear();
        self.covered = false;
        if let Some(c) = self.call.take() {
            c.session.set_on_frame(None);
        }
        if let Some(g) = &mut self.gpu {
            g.slot.clear();
            g.layout.clear();
            g.faces.clear();
            g.glances.clear();
        }
        self.people.clear();
        self.cameras = CameraFinder::new(); // gives more than twenty megabytes back
        self.face_at = None;
        self.eager.store(false, Ordering::SeqCst);
        self.faced = 0;
        if !self.own.wears_mask() {
            self.mesh = None;
        }
        if had {
            self.report();
        }
        if matches!(self.state, State::Frozen | State::Minimized) {
            self.set_state(State::Looking); // that was about the old window
        }
    }

    /// Windows a call may be in, best first, each with "is minimized".
    fn candidates(&self) -> Vec<(isize, bool)> {
        let list = match self.picked {
            Some(h) => vec![h],
            None => (self.world.finder)()
                .iter()
                .filter(|c| automatic(c))
                .map(|c| c.hwnd)
                .collect(),
        };
        list.into_iter().map(|h| (h, is_minimized(h))).collect()
    }

    /// Opens the best window that was not tried yet. False if there is none.
    fn dial(&mut self) -> bool {
        let list = self.candidates();
        if list.is_empty() {
            self.hang_up();
            return false;
        }
        let Some(hwnd) = choose(&list, &self.tried, self.call.is_some()) else {
            return self.call.is_some();
        };
        self.tried.push(hwnd);
        if self.call.as_ref().is_some_and(|c| c.hwnd == hwnd) {
            return true;
        }
        self.hang_up();
        if self.check_sleep(hwnd) {
            self.tried.clear();
            self.set_state(State::NoCall);
            self.look_in(RETRY);
            return true;
        }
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
        let (w, h) = fit(size, LAYOUT_SIDE);
        let image = sample(&mut g.layout, &frame, RegionRect::FULL, w, h)?;
        Some((frame.generation, image))
    }

    fn look(&mut self) {
        if !self.on {
            return;
        }
        if self.graphics_lost() {
            return self.restart_graphics();
        }
        if !self.search {
            self.hang_up();
            return self.set_state(match (self.extras().is_empty(), self.own.asked()) {
                (false, _) => State::Live,
                (true, true) => State::Looking,
                (true, false) => State::NoCall,
            });
        }
        if self.call.is_none() && !self.dial() {
            self.tried.clear();
            self.set_state(State::NoCall);
            // There is a window that would not open: try again soon.
            let nothing = self.candidates().is_empty();
            if nothing {
                self.rest(); // waiting may take hours: give the memory back
            }
            let calm = self.watcher.is_none() || !nothing;
            return self.look_in(if calm { LOOK_CALM } else { LOOK_RARE });
        }
        if self.pause_covered() {
            return self.look_in(LOOK_CALM);
        }
        let Some(call) = &self.call else {
            return; // the next try is already planned
        };
        if call.session.state() == SourceState::Paused {
            let current = call.hwnd;
            self.set_state(State::Minimized);
            // The capture reports when the window is back. Meanwhile the call may go on in
            // another window: a popped-out one, or one that was not looked at yet.
            if self.picked.is_none() {
                if self.others_at <= Instant::now() {
                    self.others_at = Instant::now() + TRY_OTHERS;
                    self.tried.clear();
                }
                if !self.tried.contains(&current) {
                    self.tried.push(current);
                }
                if self.people.is_empty() || self.popped_out {
                    self.dial();
                }
                self.popped_out = false;
            }
            return self.look_in(LOOK_CALM);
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
        let same = generation == call.looked && !self.people.missing();
        if !same {
            if let Some((generation, img)) = self.sample_layout() {
                let view = FrameRef {
                    width: img.width,
                    height: img.height,
                    stride: img.width as usize * 4,
                    bgra: &img.bgra,
                };
                self.people.look(&view, &mut self.cameras);
                self.find_twins(&img);
                if let Some(c) = &mut self.call {
                    c.looked = generation;
                }
            }
        }
        if self.people.is_empty() && (same || !self.people.unsettled()) {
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
        // The most likely window is minimized: that is why nobody is seen.
        let hidden = self.picked.is_none() && self.candidates().first().is_some_and(|c| c.1);
        self.set_state(if hidden {
            State::Minimized
        } else {
            State::NoCameras
        });
        self.look_in(LOOK_CALM);
    }

    // ------------------------------------------------------------ cards

    fn card_aspect(&self, slot: usize, region: RegionRect) -> f32 {
        if let Some(a) = shape_aspect(self.prefs.look.shape) {
            return a;
        }
        if slot == ME {
            return self.own.aspect().clamp(0.75, 2.4);
        }
        if slot == FRIEND {
            return 16.0 / 9.0;
        }
        let size = self.call.as_ref().map(|c| c.session.content_size());
        size.and_then(|s| region.aspect_on(s))
            .unwrap_or(16.0 / 9.0)
            .clamp(0.75, 2.4)
    }

    /// Makes the cards match the people.
    /// The people of the call without the user, who has an own card.
    fn others(&self) -> impl Iterator<Item = (usize, RegionRect)> + '_ {
        let all = self.people.shown().map(|p| (p.slot, p.region));
        all.filter(|(slot, _)| !self.own.is_twin(*slot))
    }

    fn deal(&mut self) {
        let people: Vec<(usize, RegionRect)> = self.others().collect();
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
            let mut all = people.clone();
            all.extend(self.extras());
            let spots = self.free_spots(&all);
            for (slot, region) in fresh {
                let state = self.call.as_ref().map(|c| c.session.state());
                let state = state.unwrap_or(SourceState::Live);
                let Some(frames) = self.gpu().map(|g| g.slot.clone()) else {
                    return self.restart_graphics();
                };
                match self.create_card(slot, region, spots[&slot], frames, state) {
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
            self.report();
        }
        let only_me =
            self.cards.is_empty() && self.people.shown().any(|p| self.own.is_twin(p.slot));
        if self.cards.is_empty() && !only_me {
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
        self.look_in(if self.people.unsettled() {
            LOOK_SOON
        } else {
            LOOK_CALM
        });
    }

    /// A place for every slot: the one the user chose, else the arrangement.
    fn free_spots(&self, people: &[(usize, RegionRect)]) -> BTreeMap<usize, CardBounds> {
        let sizes: Vec<(u32, u32)> = people
            .iter()
            .map(|(s, r)| {
                let aspect = self.card_aspect(*s, *r);
                spots::size(self.prefs.area, self.prefs.size, aspect)
            })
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
                let saved = self.prefs.spots.get(*slot).copied().flatten();
                let Some(b) = saved.filter(|b| spots::reachable(b, self.prefs.area)) else {
                    return (*slot, a);
                };
                // The chosen height stays; the shape or the camera may be another one now.
                let aspect = a.width as f32 / a.height.max(1) as f32;
                let size = ((b.height as f32 * aspect).round() as u32, b.height);
                if size.0.abs_diff(b.width) <= b.width / 50 {
                    return (*slot, b);
                }
                (*slot, spots::around(&b, size, self.prefs.area))
            })
            .collect()
    }

    fn create_card(
        &mut self,
        slot: usize,
        region: RegionRect,
        at: CardBounds,
        frames: FrameSlot,
        state: SourceState,
    ) -> Result<Card, OverlayError> {
        let prefs = self.prefs.clone();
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
            frames,
        })?;
        handle.set_look(prefs.look)?;
        let mut card = Card {
            handle,
            region,
            face: Face::default(),
            masked: false,
        };
        dress(&mut card, prefs.outfits.get(slot))?;
        card.handle.set_state(state)?;
        card.handle.set_visible(true)?;
        Ok(card)
    }

    /// Looks for faces if there is a frame that was not looked at, else asks for the next one.
    fn faces(&mut self) {
        let now = Instant::now();
        if self.face_at.is_some_and(|t| t > now) {
            return; // the last look was hard work; the timer goes on from there
        }
        self.eager.store(true, Ordering::SeqCst);
        let latest = self.call.as_ref().and_then(|c| c.session.latest());
        if latest.is_none_or(|f| f.generation == self.faced) {
            return;
        }
        self.eager.store(false, Ordering::SeqCst);
        // Without masks the cards are still what matters: they stay.
        if catch_unwind(AssertUnwindSafe(|| self.follow_faces())).is_err() {
            self.mesh = None;
            for c in self.cards.values_mut().filter(|c| c.masked) {
                c.face.pose = None;
                let _ = c.handle.set_head(None, now);
            }
            self.face_at = Some(Instant::now() + MASKS_REST);
        }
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
        let (slot, eager, tx) = (g.slot.clone(), self.eager.clone(), self.tx.clone());
        call.session.set_on_frame(Some(Arc::new(move |f| {
            slot.set(FrameInput {
                srv: f.srv.clone(),
                texture_size: f.texture_size,
                content_size: f.content_size,
                generation: f.generation,
                at: f.at,
            });
            if eager.swap(false, Ordering::SeqCst) {
                let _ = tx.send(Cmd::Frame);
            }
        })));
        if let Some(f) = call.session.latest() {
            g.slot.set(FrameInput {
                srv: f.srv,
                texture_size: f.texture_size,
                content_size: f.content_size,
                generation: f.generation,
                at: f.at,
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
        let own = self.own.card_mut().map(|c| (&ME, c));
        for (slot, card) in self.cards.iter_mut().chain(own) {
            if old.look != p.look {
                let _ = card.handle.set_look(p.look);
            }
            if old.fps != p.fps {
                let _ = card.handle.set_fps(fps_cap(p.fps));
            }
            let _ = dress(card, p.outfits.get(*slot));
        }
        if let Some(c) = self.buddy.card_mut() {
            let _ = c.handle.set_look(p.look); // what is worn comes from the friend
            let _ = c.handle.set_fps(fps_cap(p.fps));
        }
        self.friend_apply();
        self.own_dress();
        if old.own != p.own {
            self.own_close();
            self.own.forgive();
            self.own_at = Some(Instant::now());
        }
        let resized = (old.size - p.size).abs() > f32::EPSILON
            || shape_aspect(old.look.shape) != shape_aspect(p.look.shape);
        if resized {
            self.resize();
        }
        self.pace();
    }

    /// New size or shape: every card grows or shrinks around its middle, also the cards of
    /// people whose camera is off now.
    fn resize(&mut self) {
        let area = self.prefs.area;
        let slots = self.prefs.spots.len().max(FRIEND + 1);
        for slot in 0..slots {
            let card = self.card(slot);
            let now = card.and_then(|c| c.handle.bounds());
            let saved = self.prefs.spots.get(slot).copied().flatten();
            let Some(b) = now.or(saved) else {
                continue;
            };
            let aspect = match card {
                Some(c) => self.card_aspect(slot, c.region),
                None => shape_aspect(self.prefs.look.shape).unwrap_or(16.0 / 9.0),
            };
            let size = spots::size(area, self.prefs.size, aspect);
            self.put(slot, spots::around(&b, size, area));
        }
    }

    fn arrange(&mut self) {
        self.prefs.spots.clear();
        let mut people: Vec<_> = self.cards.iter().map(|(s, c)| (*s, c.region)).collect();
        people.extend(self.extras());
        for (slot, bounds) in self.free_spots(&people) {
            self.put(slot, bounds);
        }
    }

    /// Moves the card of `slot`, if there is one, and remembers the place.
    fn card(&self, slot: usize) -> Option<&Card> {
        match slot {
            ME => self.own.card(),
            FRIEND => self.buddy.card(),
            _ => self.cards.get(&slot),
        }
    }

    fn put(&mut self, slot: usize, bounds: CardBounds) {
        if let Some(card) = self.card(slot) {
            let _ = card.handle.resize(bounds.width, bounds.height);
            let _ = card.handle.move_to(bounds.x, bounds.y);
        }
        self.placed(slot, bounds);
    }

    fn placed(&mut self, slot: usize, bounds: CardBounds) {
        if self.prefs.spots.len() <= slot {
            self.prefs.spots.resize(slot + 1, None);
        }
        self.prefs.spots[slot] = Some(bounds);
        (self.sink)(Update::Moved { slot, bounds });
    }

    fn overlay_event(&mut self, ev: OverlayEvent) {
        match ev {
            OverlayEvent::Moved { card, bounds } => {
                let slots = self.cards.keys().copied().chain([ME, FRIEND]);
                let mut slots = slots.collect::<Vec<_>>().into_iter();
                let of = |s: &usize| self.card(*s).is_some_and(|c| c.handle.id() == card);
                if let Some(slot) = slots.find(of) {
                    self.placed(slot, bounds);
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
            if !self.own.wears_mask() {
                self.mesh = None; // gives the memory back
            }
            return;
        }
        let net = self.mesh.get_or_insert_with(|| (self.world.masks)());
        let begun = Instant::now();
        let Some(frame) = call.session.latest() else {
            return;
        };
        self.faced = frame.generation;
        let mut eyes = Eyes {
            faces: &mut g.faces,
            glances: &mut g.glances,
            net,
            cameras: &mut self.cameras,
            started: self.started,
        };
        for card in self.cards.values_mut().filter(|c| c.masked) {
            if card.face.follow(&mut eyes, &frame, card.region) {
                let _ = card.handle.set_head(card.face.pose, frame.at);
            }
        }
        // Never more than about half of one core, however slow the computer is.
        self.face_at = Some(Instant::now() + begun.elapsed());
    }
}

/// One finished picture, or `None` if the graphics card did not deliver it in time.
impl Face {
    /// Looks for the head in `frame` if that is worth it. True: tell the card where it is.
    fn follow(&mut self, eyes: &mut Eyes, frame: &FrameSnapshot, region: RegionRect) -> bool {
        let at = frame.at;
        let now = at.saturating_duration_since(eyes.started).as_millis() as u64;
        let aspect = region.aspect_on(frame.content_size).unwrap_or(1.0);
        // Never larger than the picture is in the call.
        let side = region.w * frame.content_size.width as f32;
        let side = side
            .max(region.h * frame.content_size.height as f32)
            .min(FACE_SIDE);
        let (w, h) = if aspect >= 1.0 {
            (side, side / aspect)
        } else {
            (side * aspect, side)
        };
        let size = (w, h);
        // A quick head gets a look at every frame; for the rest a glance decides.
        let glance = if self.pace.quick(at) {
            None
        } else {
            sample(eyes.glances, frame, region, GLANCE.0, GLANCE.1)
        };
        match glance.as_ref().map(|i| self.pace.glance(&i.bgra, at)) {
            Some(Next::Wait) => return false,
            Some(Next::Same) => return self.pose.is_some(),
            Some(Next::Look) | None => {}
        }
        // Without a picture the tracker lets go of the mask in time.
        let img = sample(eyes.faces, frame, region, w as u32, h as u32);
        let dark = [0; 4 * 64 * 64];
        let view = match &img {
            Some(i) => FrameRef {
                width: i.width,
                height: i.height,
                stride: i.width as usize * 4,
                bgra: &i.bgra,
            },
            None => FrameRef {
                width: 64,
                height: 64,
                stride: 256,
                bgra: &dark,
            },
        };
        let faces = match &img {
            Some(i) if self.head.lost() => {
                eyes.cameras
                    .faces()
                    .find(&i.bgra, i.width, i.height, i.width as usize * 4)
            }
            _ => Vec::new(),
        };
        let head = self.head.update(eyes.net, &view, &faces, now);
        let head = head.filter(|h| h.presence > 0.5);
        let dt = self
            .looked
            .map_or(1.0, |t| at.saturating_duration_since(t).as_secs_f32());
        let pose = head.map(|h| {
            let light = match &img {
                Some(i) if h.presence == 1.0 => self.light.update(i, h, dt),
                _ => self.light.last(),
            };
            head_pose(h, size, light)
        });
        self.looked = Some(at);
        self.pose = pose;
        let small = match (glance, &img) {
            (Some(g), _) => g.bgra,
            (None, Some(i)) => shrink(&i.bgra, i.width, i.height),
            _ => Vec::new(),
        };
        self.pace.looked(&small, at, pose.as_ref(), aspect);
        true
    }
}

fn sample(
    from: &mut RegionSampler,
    frame: &FrameSnapshot,
    region: RegionRect,
    w: u32,
    h: u32,
) -> Option<SampleImage> {
    let image = match from.request(frame, region, w, h) {
        Ok(true) => from.wait(SAMPLE_WAIT).ok().flatten(),
        _ => None,
    };
    if image.is_none() {
        from.clear(); // the late picture belongs to nobody
    }
    image
}

fn dress(card: &mut Card, outfit: Option<&Outfit>) -> Result<(), OverlayError> {
    let outfit = outfit.cloned().unwrap_or_default();
    card.masked = outfit.mask.is_some();
    card.handle.set_frame(outfit.frame)?;
    if !card.masked {
        card.face = Face::default();
        card.handle.set_head(None, Instant::now())?;
    }
    card.handle.set_costume(outfit.mask)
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

/// The head for the card: shares of the picture instead of its pixels.
pub fn head_pose(head: &Head, (w, h): (f32, f32), light: Light) -> HeadPose {
    // Where the points of each hold are on the usual head: bridge and tip of the nose, lip.
    const USUAL: [(Hold, usize, [f32; 3]); 3] = [
        (Hold::Bridge, 168, [0.0, 3.27, 5.24]),
        (Hold::Nose, 1, [0.0, -1.13, 7.48]),
        (Hold::Lip, 164, [0.0, -2.52, 5.93]),
    ];
    let mut moves = [[0.0; 3]; HOLDS];
    for (hold, point, usual) in USUAL {
        let p = head.shape[point];
        moves[hold as usize] = std::array::from_fn(|i| (p[i] - usual[i]).clamp(-1.8, 1.8));
    }
    let fit = &head.fit;
    HeadPose {
        turn: fit.turn.0,
        centre: (fit.centre[0] / w, fit.centre[1] / h),
        scale: fit.scale / h,
        moves,
        light,
    }
}

const _: () = assert!(MAX_PEOPLE <= 9);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_in_a_row_slow_down() {
        let secs = [1, 2, 3, 6, 7, 1000].map(|n| pause_after(n).as_secs());
        assert_eq!(secs, [1, 2, 4, 32, 32, 32]);
    }

    #[test]
    fn a_minimized_window_is_only_the_last_resort() {
        let list = [(1, true), (2, false), (3, false)];
        assert_eq!(choose(&list, &[], false), Some(2));
        assert_eq!(choose(&list, &[2], false), Some(3));
        assert_eq!(choose(&list, &[2, 3], false), Some(1));
        // Watching something already: never leave it for a window without a picture.
        assert_eq!(choose(&list, &[2, 3], true), None);
        assert_eq!(choose(&[], &[], false), None);
    }
}
