//! The window, the settings and the system parts (tray, hotkeys) around the [`Pilot`].
//!
//! All of this lives on the UI thread in one [`App`]. Nothing here waits for the capture or the
//! cards: commands go to the pilot's thread and its updates come back through the event loop.

use crate::awake;
use crate::camera;
use crate::decor::{self, Wardrobe, FRAMES, MASKS};
use crate::i18n::{self, Lang};
use crate::invitation;
use crate::pilot::{
    Cmd, Dress, LinkPrefs, Outfit, OwnCamera, Pilot, Prefs, State, Update, FRIEND, ME,
};
use crate::spots::{self, Area, Arrange};
use crate::store;
use crate::{MainWindow, Mark, Pick, Status, Theme, Worn};
use slint::{ComponentHandle, Image, ModelRc, SharedString, Timer, TimerMode, VecModel, Weak};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::Duration;
use together_capture::discovery::{SourceCandidate, SourceKind};
use together_capture::{webcams, WebcamFault, WebcamInfo};
use together_core::{Border, RegionRect, Shape};
use together_link::{Friend, Key, Link, News};
use together_overlay::{CardBounds, CardLook};
use together_system::autostart::{Autostart, RegistryAutostart};
use together_system::instance::{self, InstanceNames};
use together_system::settings::{
    Decor, Language, PerformanceMode, ReduceMotion, Settings, SettingsStore, Shape as SavedShape,
    Theme as ThemeMode,
};
use together_system::{
    HotkeyAction, HotkeyFailureKind, SystemConfig, SystemEvent, SystemHost, TrayAction,
};
use windows::core::BOOL;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

/// Card height at the ends of the size slider.
const SMALLEST: f32 = 0.10;
const LARGEST: f32 = 0.50;
/// Settings are written once the user stops changing them.
const SAVE_AFTER: Duration = Duration::from_millis(800);
struct App {
    ui: Weak<MainWindow>,
    pilot: Pilot,
    system: Option<SystemHost>,
    store: Option<SettingsStore>,
    settings: Settings,
    wardrobe: Wardrobe,
    state: State,
    /// The cameras have never been shown yet.
    new: bool,
    /// Slots of the cards on the screen.
    cards: Vec<usize>,
    /// Card height as a fraction of the screen.
    size: f32,
    arrange: Arrange,
    spots: Vec<Option<CardBounds>>,
    clicks: bool,
    has_hotkey: bool,
    lang: Lang,
    windows: Vec<SourceCandidate>,
    cameras: Vec<WebcamInfo>,
    /// The user asked for a code or has one: the link runs although there is no friend yet.
    inviting: bool,
    /// The new invitation goes out as a file, not as text.
    as_file: bool,
    /// The invitation this program was opened with, until the user says yes.
    received: Option<String>,
    marks: Vec<RegionRect>,
    /// "Not now" was the answer to restarting Discord.
    later: bool,
    save_timer: Timer,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` with the app and its window. `None` before the start and after the end.
fn with<R>(f: impl FnOnce(&mut App, &MainWindow) -> R) -> Option<R> {
    APP.with(|a| {
        let mut a = a.try_borrow_mut().ok()?;
        let app = a.as_mut()?;
        let ui = app.ui.upgrade()?;
        Some(f(app, &ui))
    })
}

thread_local! {
    /// What the pilot said and the window has not heard yet.
    static NEWS: RefCell<VecDeque<Update>> = const { RefCell::new(VecDeque::new()) };
}

/// Passes the news on. Some calls into Windows let other events in while the app is busy: the
/// news wait then instead of getting lost.
fn hear() {
    let next = || NEWS.with(|n| n.borrow_mut().pop_front());
    let heard = with(|app, ui| {
        while let Some(u) = next() {
            app.on_update(ui, u);
        }
    });
    if heard.is_none() {
        Timer::single_shot(Duration::from_millis(30), hear);
    }
}

// ---------------------------------------------------------------- Windows facts

fn system_dark() -> bool {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let mut v = 1u32;
    let mut n = 4u32;
    // SAFETY: valid out pointers sized for a DWORD.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut v as *mut u32).cast()),
            Some(&mut n),
        )
    };
    r.is_ok() && v == 0
}

fn system_russian() -> bool {
    // SAFETY: no preconditions. Primary language id 0x19 is Russian.
    unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() & 0x3ff == 0x19 }
}

fn system_reduces_motion() -> bool {
    let mut on = BOOL(1);
    // SAFETY: the parameter matches the documented BOOL output.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut on as *mut BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && !on.as_bool()
}

fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

/// Work area of the monitor under the window (the primary one if it is hidden).
fn screen_of(ui: &MainWindow) -> Area {
    let (p, s) = (ui.window().position(), ui.window().size());
    let r = rect(p.x, p.y, (s.width as i32).max(1), (s.height as i32).max(1));
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: valid rectangle and a correctly sized out struct.
    let ok = unsafe { GetMonitorInfoW(MonitorFromRect(&r, MONITOR_DEFAULTTOPRIMARY), &mut info) };
    let w = info.rcWork;
    if !ok.as_bool() || w.right <= w.left || w.bottom <= w.top {
        return Area {
            x: 0,
            y: 0,
            w: 1920,
            h: 1040,
        };
    }
    Area {
        x: w.left,
        y: w.top,
        w: w.right - w.left,
        h: w.bottom - w.top,
    }
}

/// Started by Windows together with the session, not by the user.
fn just_logged_in() -> bool {
    // SAFETY: no preconditions.
    unsafe { windows::Win32::System::SystemInformation::GetTickCount64() < 180_000 }
}

// ---------------------------------------------------------------- choices <-> settings

pub fn look_of(shape: SavedShape) -> CardLook {
    CardLook {
        shape: match shape {
            SavedShape::Circle => Shape::Circle,
            SavedShape::Heart => Shape::Heart,
            SavedShape::Rect => Shape::Rect,
            SavedShape::Square => Shape::Square,
            SavedShape::Oval => Shape::Oval,
            SavedShape::Rounded => Shape::Rounded { radius: 22.0 },
        },
        border: Border::NONE,
        shadow: true,
        opacity: 1.0,
    }
}

const SHAPES: [SavedShape; 4] = [
    SavedShape::Rounded,
    SavedShape::Circle,
    SavedShape::Heart,
    SavedShape::Rect,
];

fn slider_of(size: f32) -> f32 {
    ((size - SMALLEST) / (LARGEST - SMALLEST)).clamp(0.0, 1.0)
}

impl App {
    fn prefs(&mut self, ui: &MainWindow) -> Prefs {
        let s = &self.settings;
        let mut outfits = Vec::new();
        for c in &s.cards {
            outfits.push(Outfit {
                frame: self
                    .wardrobe
                    .frame(decor::index_of(FRAMES, c.decor.frame.as_deref())),
                mask: self
                    .wardrobe
                    .mask(decor::index_of(MASKS, c.decor.mask.as_deref())),
            });
        }
        Prefs {
            fps: s.performance_mode.fps(),
            look: look_of(s.cards[0].appearance.shape),
            outfits,
            spots: self.spots.clone(),
            arrange: self.arrange,
            size: self.size,
            area: screen_of(ui),
            subtitles: s.ui.subtitle_space,
            hide_from_capture: s.privacy.hide_from_capture,
            keep_call_alive: s.ui.keep_call_alive,
            link: self.link(),
            dress: Dress {
                frame: decor::index_of(FRAMES, s.cards[ME].decor.frame.as_deref()) as u8,
                mask: decor::index_of(MASKS, s.cards[ME].decor.mask.as_deref()) as u8,
            },
            own: s.privacy.own_camera.then(|| OwnCamera {
                id: s.privacy.camera_id.clone(),
            }),
            click_through: self.clicks,
        }
    }

    /// The connection, if there is a friend or one is invited right now.
    fn link(&self) -> Option<LinkPrefs> {
        let p = &self.settings.privacy;
        let friend = p.friend.as_deref().and_then(Friend::from_text);
        if friend.is_none() && p.invitation.is_none() && !self.inviting {
            return None;
        }
        let key = p.link_key.as_deref().and_then(Key::from_text)?;
        Some(LinkPrefs {
            key,
            friend,
            invitation: p.invitation.clone(),
        })
    }

    fn push(&mut self, ui: &MainWindow) {
        let p = self.prefs(ui);
        self.pilot.send(Cmd::Prefs(Box::new(p)));
    }

    /// A setting changed: tell the pilot, save soon.
    fn changed(&mut self, ui: &MainWindow) {
        self.push(ui);
        self.save_soon();
    }

    fn save_soon(&self) {
        self.save_timer
            .start(TimerMode::SingleShot, SAVE_AFTER, || {
                with(|app, _| app.save());
            });
    }

    fn save(&mut self) {
        store::put_spots(&mut self.settings, &self.spots);
        if let Some(s) = &self.store {
            // A full disk or a locked file must not disturb a call; the next change retries.
            let _ = if self.new {
                s.save(&store::without_cards(&self.settings))
            } else {
                s.save(&self.settings)
            };
        }
    }

    fn go(&mut self, ui: &MainWindow, target: Option<isize>) {
        self.push(ui);
        self.pilot.send(Cmd::Go(target));
    }

    /// The cards whose looks are chosen here.
    fn mine(&self) -> impl Iterator<Item = usize> + '_ {
        self.cards.iter().copied().filter(|s| *s != FRIEND)
    }

    /// The slots the pickers change: the chosen person or everyone.
    fn targets(&self, ui: &MainWindow) -> std::ops::Range<usize> {
        let picked = usize::try_from(ui.get_chosen()).ok();
        match picked.and_then(|i| self.mine().nth(i)) {
            Some(slot) if self.mine().count() > 1 => slot..slot + 1,
            _ => 0..self.settings.cards.len(),
        }
    }

    // ------------------------------------------------------------ window

    fn show_people(&self, ui: &MainWindow) {
        // What the friend wears is the choice of the friend.
        let cards: Vec<usize> = self.mine().collect();
        let text = |key| i18n::text(self.lang, key);
        let mut names: Vec<SharedString> = vec![text("everyone").into()];
        // The user's own card is the last one.
        names.extend(
            cards
                .iter()
                .enumerate()
                .map(|(i, slot)| match (*slot, cards.len()) {
                    (ME, _) => text("you").into(),
                    (_, 0..=2) => slint::format!("{} {}", text("person"), i + 1),
                    _ => slint::format!("{}", i + 1),
                }),
        );
        ui.set_people(ModelRc::new(VecModel::from(names)));
        ui.set_cards(self.cards.len() as i32);
        ui.set_choices(cards.len() as i32);
    }

    fn show_choices(&self, ui: &MainWindow) {
        let s = &self.settings;
        let one = &s.cards[self.targets(ui).start];
        let shape = s.cards[0].appearance.shape;
        ui.set_shape(SHAPES.iter().position(|x| *x == shape).unwrap_or(0) as i32);
        ui.set_frame(decor::index_of(FRAMES, one.decor.frame.as_deref()) as i32);
        ui.set_mask(decor::index_of(MASKS, one.decor.mask.as_deref()) as i32);
        ui.set_size(slider_of(self.size));
        ui.set_clicks(self.clicks);
        ui.set_has_hotkey(self.has_hotkey);
        ui.set_auto_show(s.privacy.auto_show);
        ui.set_autostart(s.autostart);
        ui.set_subtitles(s.ui.subtitle_space);
        ui.set_private_cards(s.privacy.hide_from_capture);
        ui.set_alive(s.ui.keep_call_alive);
        ui.set_own(s.privacy.own_camera);
        ui.set_friend_known(s.privacy.friend.is_some());
        ui.set_smooth(match s.performance_mode {
            PerformanceMode::Eco => 0,
            PerformanceMode::Balanced => 1,
            PerformanceMode::Quality => 2,
        });
        ui.set_theme_mode(match s.theme {
            ThemeMode::System => 0,
            ThemeMode::Light => 1,
            ThemeMode::Dark => 2,
        });
        ui.set_language(match s.ui.language {
            Language::System => 0,
            Language::Ru => 1,
            Language::En => 2,
        });
        ui.set_by_hand(!self.marks.is_empty());
    }

    fn apply_theme(&self, ui: &MainWindow) {
        let t = ui.global::<Theme>();
        t.set_dark(match self.settings.theme {
            ThemeMode::System => system_dark(),
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
        });
        t.set_reduced_motion(self.still_picture());
    }

    fn still_picture(&self) -> bool {
        match self.settings.ui.reduce_motion {
            ReduceMotion::System => system_reduces_motion(),
            ReduceMotion::On => true,
            ReduceMotion::Off => false,
        }
    }

    fn apply_language(&mut self, ui: &MainWindow) {
        self.lang = match self.settings.ui.language {
            Language::Ru => Lang::Ru,
            Language::En => Lang::En,
            Language::System if system_russian() => Lang::Ru,
            Language::System => Lang::En,
        };
        let key = self.settings.hotkeys.toggle_click_through.clone();
        i18n::apply_with_hotkey(ui, self.lang, Some(&key));
        fill_pickers(ui, self.lang);
        self.show_people(ui);
    }

    fn open(&mut self, ui: &MainWindow) {
        self.apply_theme(ui);
        let _ = ui.show();
        ui.window().set_minimized(false);
        ui.window().with_winit_focus();
    }

    fn set_clicks(&mut self, ui: &MainWindow, on: bool) {
        // Never without a key that brings the cards back.
        self.clicks = on && self.has_hotkey;
        self.pilot.send(Cmd::ClickThrough(self.clicks));
        if let Some(s) = &self.system {
            s.set_click_through_checked(self.clicks);
        }
        ui.set_clicks(self.clicks);
    }

    // ------------------------------------------------------------ own camera

    fn own_note(&self, ui: &MainWindow, key: Option<&str>) {
        ui.set_own_note(key.map_or("", |k| i18n::text(self.lang, k)).into());
    }

    /// Asking for the cameras takes a moment, so another thread does it.
    fn open_own(&mut self, ui: &MainWindow) {
        self.show_cameras(ui);
        ui.set_page(5);
        std::thread::spawn(|| {
            let list = webcams();
            let _ = slint::invoke_from_event_loop(move || {
                with(|a, ui| {
                    a.cameras = list;
                    a.show_cameras(ui);
                });
            });
        });
    }

    fn show_cameras(&self, ui: &MainWindow) {
        let names: Vec<SharedString> = self.cameras.iter().map(|c| (&c.name).into()).collect();
        let id = self.settings.privacy.camera_id.as_deref();
        let which = self.cameras.iter().position(|c| Some(c.id.as_str()) == id);
        ui.set_cameras(ModelRc::new(VecModel::from(names)));
        ui.set_camera(which.unwrap_or(0) as i32);
    }

    fn switch_own(&mut self, ui: &MainWindow, on: bool) {
        let done = if on {
            camera::set_up()
        } else {
            camera::take_away()
        };
        if on && done.is_err() {
            return self.own_note(ui, Some("own-failed"));
        }
        self.settings.privacy.own_camera = on;
        // The first time the user looks as chosen for everybody.
        let look = self.settings.cards[0].decor.clone();
        let mine = &mut self.settings.cards[ME].decor;
        if on && *mine == Decor::default() {
            *mine = look;
        }
        self.own_note(ui, None);
        self.changed(ui);
        self.show_choices(ui);
    }

    // ------------------------------------------------------------ friend

    fn friend_note(&self, ui: &MainWindow, key: &str) {
        ui.set_friend_note(i18n::text(self.lang, key).into());
    }

    /// Gets the link going, with a key of our own the first time.
    fn start_link(&mut self, ui: &MainWindow) {
        self.inviting = true;
        let p = &mut self.settings.privacy;
        if p.link_key.as_deref().and_then(Key::from_text).is_none() {
            p.link_key = Some(Key::new().to_text());
        }
        self.changed(ui);
    }

    /// `as_file`: the program with the invitation in it, else only the text.
    fn invite(&mut self, ui: &MainWindow, as_file: bool) {
        self.as_file = as_file;
        ui.set_page(6);
        self.start_link(ui);
        self.pilot.send(Cmd::Invite);
        self.own_now(ui);
    }

    fn join(&mut self, ui: &MainWindow) {
        let text = arboard::Clipboard::new().and_then(|mut c| c.get_text());
        match text.ok().and_then(|t| Link::code_in(&t)) {
            Some((code, _)) => self.join_with(ui, code),
            None => self.friend_note(ui, "friend-no-code"),
        }
    }

    fn join_with(&mut self, ui: &MainWindow, code: String) {
        ui.set_page(6);
        self.friend_note(ui, "friend-joining");
        self.settings.privacy.invitation = Some(code.clone());
        self.start_link(ui);
        // For a link that ran already.
        self.pilot.send(Cmd::Join(code));
        self.own_now(ui);
    }

    /// Opened with an invitation in the name of the file: asks, unless it was accepted before.
    fn welcome(&mut self, ui: &MainWindow) {
        let Some((code, from)) = invitation::received() else {
            return;
        };
        let p = &self.settings.privacy;
        let me = p.link_key.as_deref().and_then(Key::from_text);
        let known = p.friend.as_deref().and_then(Friend::from_text) == Some(from);
        let mine = me.is_some_and(|k| k.friend() == from);
        if !known && !mine && p.invitation.as_ref() != Some(&code) {
            self.received = Some(code);
            ui.set_page(7);
        }
    }

    /// The camera of the user goes on now; the button says so.
    fn own_now(&mut self, ui: &MainWindow) {
        self.switch_own(ui, true);
        if self.settings.privacy.own_camera {
            self.push(ui);
            self.pilot.send(Cmd::Me);
        }
    }

    fn copy_invitation(&self, code: String) -> &'static str {
        let done = if self.as_file {
            // A large program takes a moment to copy; the user waits for exactly this.
            invitation::make(&code).is_ok_and(|file| {
                let board = arboard::Clipboard::new();
                board.and_then(|mut c| c.set().file_list(&[file])).is_ok()
            })
        } else {
            let board = arboard::Clipboard::new();
            board.and_then(|mut c| c.set_text(code)).is_ok()
        };
        match (done, self.as_file) {
            (false, _) => "friend-not-copied",
            (true, true) => "friend-file",
            (true, false) => "friend-copied",
        }
    }

    fn forget_friend(&mut self, ui: &MainWindow) {
        self.pilot.send(Cmd::Forget);
        self.inviting = false;
        self.settings.privacy.friend = None;
        self.settings.privacy.invitation = None;
        invitation::sweep();
        ui.set_friend_known(false);
        ui.set_friend_up(false);
        ui.set_friend_note("".into());
        self.changed(ui);
    }

    fn on_link(&mut self, ui: &MainWindow, n: News) {
        match n {
            News::Invite(code) => {
                self.settings.privacy.invitation = Some(code.clone());
                self.save_soon();
                let key = self.copy_invitation(code);
                self.friend_note(ui, key);
            }
            News::Met(f) => {
                self.settings.privacy.friend = Some(f.to_text());
                self.settings.privacy.invitation = None;
                self.inviting = false;
                invitation::sweep();
                ui.set_friend_known(true);
                ui.set_friend_note("".into());
                self.changed(ui);
            }
            News::NotMet => {
                self.settings.privacy.invitation = None;
                self.save_soon();
                self.friend_note(ui, "friend-not-met");
            }
            News::NotThere => self.friend_note(ui, "friend-not-there"),
            News::Up { .. } => {
                ui.set_friend_up(true);
                ui.set_friend_direct(true);
            }
            News::Way { direct } => ui.set_friend_direct(direct),
            News::Down => ui.set_friend_up(false),
            News::Dark | News::Whole | News::Frame(_) => {}
        }
    }

    // ------------------------------------------------------------ events

    fn on_update(&mut self, ui: &MainWindow, u: Update) {
        match u {
            Update::State(s) => {
                self.state = s;
                ui.set_status(status_of(s));
                if matches!(s, State::Live | State::NoCameras)
                    && ui.get_page() == 2
                    && ui.get_still_aspect() <= 0.0
                {
                    // Marking was opened before the call was found.
                    self.pilot.send(Cmd::Still);
                }
                if s == State::Live && self.new {
                    // The text above the button says so: pressed once, automatic from then on.
                    // The switch in the settings turns it off for good.
                    self.new = false;
                    self.settings.privacy.auto_show = true;
                    ui.set_auto_show(true);
                    self.save_soon();
                }
            }
            Update::Taken => ui.set_taken(true),
            Update::Cards(slots) => {
                // "Participant 2" is the second card, whatever its slot; a new set starts over.
                self.cards = slots;
                ui.set_only_me(!self.cards.is_empty() && self.cards.iter().all(|s| *s >= ME));
                ui.set_me_here(self.cards.contains(&ME));
                ui.set_chosen(-1);
                self.show_people(ui);
                self.show_choices(ui);
            }
            Update::Moved { slot, bounds } => {
                if let Some(s) = self.spots.get_mut(slot) {
                    *s = Some(bounds);
                }
                self.save_soon();
            }
            Update::Sleepy(s) => ui.set_sleepy(s && !self.later),
            Update::Own(fault) => {
                let key = fault.map(|f| match f {
                    WebcamFault::Missing => "own-missing",
                    WebcamFault::Denied => "own-denied",
                    WebcamFault::Busy => "own-busy",
                    WebcamFault::Gone | WebcamFault::Failed => "own-gone",
                });
                self.own_note(ui, key);
            }
            Update::Link(n) => self.on_link(ui, n),
            Update::Activated => self.open(ui),
            Update::Still(still) => {
                let picture = still.map(|i| {
                    let mut px =
                        slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(i.width, i.height);
                    for (d, s) in px.make_mut_bytes().chunks_mut(4).zip(i.bgra.chunks(4)) {
                        d.copy_from_slice(&[s[2], s[1], s[0], 255]);
                    }
                    (
                        Image::from_rgba8(px),
                        i.width as f32 / i.height.max(1) as f32,
                    )
                });
                let (image, aspect) = picture.unwrap_or_default();
                ui.set_still(image);
                ui.set_still_aspect(aspect);
            }
            Update::Choices(list) => {
                self.windows = list
                    .into_iter()
                    .filter(|c| c.kind != SourceKind::Other)
                    .collect();
                let names: Vec<SharedString> = self
                    .windows
                    .iter()
                    .map(|c| window_name(self.lang, c).into())
                    .collect();
                ui.set_windows(ModelRc::new(VecModel::from(names)));
            }
        }
    }

    fn on_system(&mut self, ui: &MainWindow, ev: SystemEvent) {
        match ev {
            SystemEvent::ActivateRequested
            | SystemEvent::Tray(TrayAction::OpenWindow)
            | SystemEvent::Hotkey(HotkeyAction::OpenWindow) => self.open(ui),
            SystemEvent::Tray(TrayAction::ToggleClickThrough)
            | SystemEvent::Hotkey(HotkeyAction::ToggleClickThrough) => {
                self.set_clicks(ui, !self.clicks)
            }
            SystemEvent::Tray(TrayAction::ToggleCards)
            | SystemEvent::Hotkey(HotkeyAction::ToggleCards) => {
                if self.state == State::Off {
                    self.go(ui, None);
                } else {
                    self.pilot.send(Cmd::Stop);
                }
            }
            SystemEvent::Tray(TrayAction::Exit) | SystemEvent::LeaveRequested => {
                self.save();
                let _ = slint::quit_event_loop();
            }
        }
    }

    fn register_hotkeys(&mut self) {
        let Some(system) = &self.system else {
            return;
        };
        let failures = system.register_hotkeys(&self.settings.hotkeys);
        self.has_hotkey = !failures.iter().any(|f| {
            f.action == HotkeyAction::ToggleClickThrough
                && matches!(
                    f.kind,
                    HotkeyFailureKind::ExitUnavailable | HotkeyFailureKind::Other(_)
                )
        });
        // Taken by another program, but the spare combination works: show that one.
        if self.has_hotkey
            && failures
                .iter()
                .any(|f| f.action == HotkeyAction::ToggleClickThrough)
        {
            self.settings.hotkeys.toggle_click_through =
                together_system::hotkey::FALLBACK_EXIT_CLICK_THROUGH.into();
        }
    }

    fn show_marks(&self, ui: &MainWindow) {
        let v: Vec<Mark> = self
            .marks
            .iter()
            .map(|r| Mark {
                x: r.x,
                y: r.y,
                w: r.w,
                h: r.h,
            })
            .collect();
        ui.set_marks(ModelRc::new(VecModel::from(v)));
    }
}

fn status_of(s: State) -> Status {
    match s {
        State::Off => Status::Idle,
        State::Looking => Status::Looking,
        State::NoCall => Status::NoCall,
        State::NoCameras => Status::NoCameras,
        State::Live => Status::Live,
        State::Minimized => Status::Minimized,
        State::Frozen => Status::Frozen,
        State::Failed => Status::Failed,
    }
}

/// The application name only; window titles are never read.
fn window_name(lang: Lang, c: &SourceCandidate) -> String {
    let program = c.process_name.trim_end_matches(".exe");
    let name = match c.kind {
        SourceKind::Discord => "Discord".to_owned(),
        SourceKind::Telegram => "Telegram".to_owned(),
        SourceKind::Browser => format!("{} ({program})", i18n::text(lang, "browser")),
        SourceKind::Other => program.to_owned(),
    };
    format!("{name}, {} × {}", c.size.0, c.size.1)
}

/// Averages pixels down to `width`. The window draws pictures without smoothing them, so a
/// picture that is larger than its place would get ragged edges.
fn shrink(image: Image, width: f32) -> Image {
    let size = image.size();
    let w = width.round() as u32;
    if w == 0 || w >= size.width {
        return image;
    }
    let Some(src) = image.to_rgba8_premultiplied() else {
        return image;
    };
    let h = (size.height as f32 * w as f32 / size.width as f32)
        .round()
        .max(1.0) as u32;
    let src_px = src.as_slice();
    // Every target pixel covers the interval [a, b) of source pixels with fractional ends.
    let cover = |i: u32, target: u32, source: u32| {
        let k = source as f32 / target as f32;
        let (a, b) = (i as f32 * k, ((i + 1) as f32 * k).min(source as f32));
        (a as u32..b.ceil() as u32).map(move |p| {
            let part = (b.min(p as f32 + 1.0) - a.max(p as f32)).max(0.0);
            (p as usize, part / k)
        })
    };
    let mut out = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(w, h);
    let across: Vec<Vec<(usize, f32)>> =
        (0..w).map(|x| cover(x, w, size.width).collect()).collect();
    for (y, line) in (0..h).zip(out.make_mut_slice().chunks_mut(w as usize)) {
        let rows: Vec<(usize, f32)> = cover(y, h, size.height).collect();
        for (px, cols) in line.iter_mut().zip(&across) {
            let mut sum = [0.5f32; 4];
            for &(sy, ky) in &rows {
                let row = &src_px[sy * size.width as usize..];
                for &(sx, kx) in cols {
                    let p = row[sx];
                    for (s, v) in sum.iter_mut().zip([p.r, p.g, p.b, p.a]) {
                        *s += f32::from(v) * kx * ky;
                    }
                }
            }
            let [r, g, b, a] = sum.map(|v| v.min(255.0) as u8);
            *px = slint::Rgba8Pixel { r, g, b, a };
        }
    }
    Image::from_rgba8_premultiplied(out)
}

macro_rules! thumb {
    ($name:literal) => {
        include_bytes!(concat!("../../design/v3/art/", $name, "-s.png")).as_slice()
    };
}

/// Labels and small pictures of the pickers, in the order of the catalogue.
pub fn fill_pickers(ui: &MainWindow, lang: Lang) {
    let width = 34.0 * ui.get_scale();
    const NOTHING: &[u8] = include_bytes!("../../design/v2/icons/x.svg");
    let pick = |label: &str, png: &[u8]| Pick {
        label: i18n::text(lang, label).into(),
        picture: shrink(
            Image::load_from_data(png, Some("png")).unwrap_or_default(),
            width,
        ),
    };
    let nothing = || Pick {
        label: i18n::text(lang, "none").into(),
        picture: Image::load_from_svg_data(NOTHING).unwrap_or_default(),
    };
    let frames = [
        thumb!("bow"),
        thumb!("cherry"),
        thumb!("heart"),
        thumb!("moon"),
        thumb!("cat"),
    ];
    let masks = [
        thumb!("catface"),
        thumb!("bunny"),
        thumb!("glasses"),
        thumb!("stache"),
        thumb!("crown"),
    ];
    let model = |items: &[decor::Item], art: &[&[u8]]| {
        let mut v = vec![nothing()];
        v.extend(items[1..].iter().zip(art).map(|(i, a)| pick(i.label, a)));
        ModelRc::new(VecModel::from(v))
    };
    // What the cards on the start screen wear.
    let worn = |png: &[u8], width: f32| {
        let image = Image::load_from_data(png, Some("png")).unwrap_or_default();
        shrink(image, width * ui.get_scale())
    };
    ui.set_worn(Worn {
        ears: worn(include_bytes!("../../design/v3/art/cat.png"), 96.0),
        bow: worn(include_bytes!("../../design/v3/art/bow.png"), 56.0),
        heart: worn(include_bytes!("../../design/v3/art/heart.png"), 38.0),
    });
    ui.set_frames(model(FRAMES, &frames));
    ui.set_masks(model(MASKS, &masks));
}

trait Front {
    fn with_winit_focus(&self);
}
impl Front for slint::Window {
    /// Brings our own window to the front after a user action (tray, hotkey, second start).
    fn with_winit_focus(&self) {
        use slint::winit_030::WinitWindowAccessor;
        self.with_winit_window(|w| w.focus_window());
    }
}

/// Runs the program until the user quits.
pub fn run() -> Result<(), slint::PlatformError> {
    // Two of them would fight for the camera and the friend. Without an answer from Windows it
    // is better to start than not to.
    let me = std::env::current_exe().unwrap_or_default();
    let _only = match instance::claim(&InstanceNames::default(), &me) {
        Ok(None) => return Ok(()),
        Ok(guard) => guard,
        Err(_) => None,
    };
    let ui = MainWindow::new()?;
    let mut store = SettingsStore::default_location().ok();
    let mut settings = store
        .as_mut()
        .map(|s| s.load().settings)
        .unwrap_or_default();
    let new = store::is_new(&settings);
    store::complete(&mut settings);
    let area = screen_of(&ui);
    let spots: Vec<_> = store::spots(&settings)
        .into_iter()
        .map(|b| b.filter(|b| spots::reachable(b, area)))
        .collect();
    let size = store::size(&settings, area).unwrap_or(0.2);
    let marks = store::marks(&settings);
    let wake = ui.as_weak();
    let pilot = Pilot::start(
        // Real preferences follow as soon as the app exists.
        Prefs {
            fps: 30,
            look: look_of(settings.cards[0].appearance.shape),
            outfits: vec![],
            spots: vec![],
            arrange: Arrange::Corners,
            size,
            area,
            subtitles: true,
            hide_from_capture: true,
            keep_call_alive: false,
            click_through: false,
            own: None,
            link: None,
            dress: Dress::default(),
        },
        Box::new(move |u| {
            let _ = wake.upgrade_in_event_loop(move |_| {
                NEWS.with(|n| n.borrow_mut().push_back(u));
                hear();
            });
        }),
    )
    .map_err(|e| slint::PlatformError::Other(e.to_string()))?;
    let system = SystemHost::start(
        SystemConfig {
            tray_enabled: true,
            light_taskbar: !system_dark(),
            ..Default::default()
        },
        || {
            let _ = slint::invoke_from_event_loop(|| {
                with(|app, ui| {
                    while let Some(ev) =
                        app.system.as_ref().and_then(|s| s.events().try_recv().ok())
                    {
                        app.on_system(ui, ev);
                    }
                });
            });
        },
    )
    .ok();

    if settings.privacy.own_camera {
        // This version may bring a newer camera. Nobody waits for the disk.
        std::thread::spawn(|| drop(camera::set_up()));
    }
    let mut app = App {
        ui: ui.as_weak(),
        pilot,
        system,
        store,
        settings,
        wardrobe: Wardrobe::default(),
        state: State::Off,
        new,
        cards: Vec::new(),
        size,
        arrange: Arrange::Corners,
        spots,
        clicks: false,
        has_hotkey: false,
        lang: Lang::Ru,
        cameras: Vec::new(),
        inviting: false,
        as_file: false,
        received: None,
        windows: Vec::new(),
        marks,
        later: false,
        save_timer: Timer::default(),
    };
    app.register_hotkeys();
    if app.settings.autostart {
        // The program may have been moved since.
        let _ = std::env::current_exe()
            .and_then(|exe| Autostart::new(RegistryAutostart).set_enabled(true, &exe));
    }
    app.apply_theme(&ui);
    app.apply_language(&ui);
    app.show_choices(&ui);
    app.show_marks(&ui);
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    if !app.marks.is_empty() {
        app.pilot.send(Cmd::Regions(Some(app.marks.clone())));
    }
    let has_tray = app.system.is_some();
    let quiet = has_tray && app.settings.autostart && just_logged_in();
    let auto = app.settings.privacy.auto_show;
    if auto {
        app.push(&ui);
        app.pilot.send(Cmd::Watch);
    }
    if app.settings.privacy.friend.is_some() || app.settings.privacy.invitation.is_some() {
        app.push(&ui); // the link waits for the friend from the start
    }
    app.welcome(&ui);
    APP.with(|a| *a.borrow_mut() = Some(app));
    connect(&ui);
    ui.window().on_close_requested(move || {
        if !has_tray {
            let _ = slint::quit_event_loop();
        }
        // Hidden: the cards stay, the tray icon brings the window back.
        slint::CloseRequestResponse::HideWindow
    });
    if !quiet {
        ui.show()?;
    }
    let r = slint::run_event_loop_until_quit();
    // Cards and capture end before the window system does.
    if let Some(mut app) = APP.with(|a| a.borrow_mut().take()) {
        app.save();
    }
    r
}

fn connect(ui: &MainWindow) {
    ui.on_rescaled(|| {
        // Not inside the change notification: it runs while the window is being drawn.
        Timer::single_shot(Duration::ZERO, || {
            with(|a, ui| {
                fill_pickers(ui, a.lang);
            });
        });
    });
    ui.on_main_action(|| {
        with(|a, ui| {
            // Asked once, before the first film stops the cards.
            if !a.later && awake::sleeper().is_some() {
                ui.set_page(4);
            } else {
                a.go(ui, None);
            }
        });
    });
    ui.on_wake_now(|| {
        with(|a, ui| {
            ui.set_page(0);
            ui.set_sleepy(false);
            a.settings.ui.keep_call_alive = true;
            a.changed(ui);
            a.show_choices(ui);
            a.pilot.send(Cmd::Wake);
        });
    });
    ui.on_wake_later(|| {
        with(|a, ui| {
            a.later = true;
            ui.set_page(0);
            ui.set_sleepy(false);
            if a.state == State::Off {
                a.go(ui, None);
            }
        });
    });
    ui.on_cancel(|| {
        with(|a, _| a.pilot.send(Cmd::Stop));
    });
    ui.on_pick_shape(|i| {
        with(|a, ui| {
            for c in &mut a.settings.cards {
                c.appearance.shape = SHAPES[(i as usize).min(SHAPES.len() - 1)];
            }
            a.changed(ui);
            a.show_choices(ui);
        });
    });
    ui.on_pick_frame(|i| {
        with(|a, ui| {
            for t in a.targets(ui) {
                a.settings.cards[t].decor.frame =
                    decor::id_of(FRAMES, i as usize).map(str::to_owned);
            }
            a.changed(ui);
            a.show_choices(ui);
        });
    });
    ui.on_pick_mask(|i| {
        with(|a, ui| {
            for t in a.targets(ui) {
                a.settings.cards[t].decor.mask = decor::id_of(MASKS, i as usize).map(str::to_owned);
            }
            a.changed(ui);
            a.show_choices(ui);
        });
    });
    ui.on_pick_place(|i| {
        with(|a, ui| {
            a.arrange = Arrange::ALL[(i as usize).min(Arrange::ALL.len() - 1)];
            a.spots.fill(None);
            a.push(ui);
            a.pilot.send(Cmd::Arrange);
        });
    });
    ui.on_size_moved(|v| {
        with(|a, ui| {
            a.size = SMALLEST + v * (LARGEST - SMALLEST);
            a.push(ui);
        });
    });
    ui.on_chosen_changed(|| {
        with(|a, ui| a.show_choices(ui));
    });
    ui.on_set_clicks(|v| {
        with(|a, ui| a.set_clicks(ui, v));
    });
    ui.on_set_auto_show(|v| {
        with(|a, ui| {
            a.settings.privacy.auto_show = v;
            a.new = false;
            a.save_soon();
            a.show_choices(ui);
            if v && a.state == State::Off {
                a.go(ui, None);
            }
        });
    });
    ui.on_set_autostart(|v| {
        with(|a, ui| {
            let done = std::env::current_exe()
                .and_then(|exe| Autostart::new(RegistryAutostart).set_enabled(v, &exe));
            if done.is_ok() {
                a.settings.autostart = v;
                a.save_soon();
            }
            a.show_choices(ui);
        });
    });
    ui.on_set_subtitles(|v| {
        with(|a, ui| {
            a.settings.ui.subtitle_space = v;
            a.changed(ui);
            a.show_choices(ui);
        });
    });
    ui.on_set_alive_mode(|v| {
        with(|a, ui| {
            if v && awake::sleeper().is_some() {
                // It takes a restart: that is explained first.
                a.show_choices(ui);
                ui.set_page(4);
                return;
            }
            a.settings.ui.keep_call_alive = v;
            a.changed(ui);
            a.show_choices(ui);
        });
    });
    ui.on_invite(|| {
        with(|a, ui| a.invite(ui, true));
    });
    ui.on_invite_text(|| {
        with(|a, ui| a.invite(ui, false));
    });
    ui.on_accept(|| {
        with(|a, ui| {
            if let Some(code) = a.received.take() {
                a.join_with(ui, code);
            }
        });
    });
    ui.on_join(|| {
        with(|a, ui| a.join(ui));
    });
    ui.on_forget_friend(|| {
        with(|a, ui| a.forget_friend(ui));
    });
    ui.on_open_own(|| {
        with(|a, ui| a.open_own(ui));
    });
    ui.on_own_switched(|on| {
        with(|a, ui| a.switch_own(ui, on));
    });
    ui.on_own_now(|| {
        with(|a, ui| a.own_now(ui));
    });
    ui.on_pick_camera(|i| {
        with(|a, ui| {
            let Some(c) = a.cameras.get(i as usize) else {
                return;
            };
            a.settings.privacy.camera_id = Some(c.id.clone());
            ui.set_camera(i);
            a.changed(ui);
        });
    });
    ui.on_set_private(|v| {
        with(|a, ui| {
            a.settings.privacy.hide_from_capture = v;
            a.changed(ui);
            a.show_choices(ui);
        });
    });
    ui.on_set_smooth(|i| {
        with(|a, ui| {
            a.settings.performance_mode = match i {
                0 => PerformanceMode::Eco,
                2 => PerformanceMode::Quality,
                _ => PerformanceMode::Balanced,
            };
            a.changed(ui);
            a.show_choices(ui);
        });
    });
    ui.on_set_theme(|i| {
        with(|a, ui| {
            a.settings.theme = match i {
                1 => ThemeMode::Light,
                2 => ThemeMode::Dark,
                _ => ThemeMode::System,
            };
            a.apply_theme(ui);
            a.save_soon();
            a.show_choices(ui);
        });
    });
    ui.on_set_language(|i| {
        with(|a, ui| {
            a.settings.ui.language = match i {
                1 => Language::Ru,
                2 => Language::En,
                _ => Language::System,
            };
            a.apply_language(ui);
            a.save_soon();
            a.show_choices(ui);
        });
    });
    ui.on_open_windows(|| {
        with(|a, ui| {
            a.pilot.send(Cmd::Choices);
            ui.set_page(3);
        });
    });
    ui.on_pick_window(|i| {
        with(|a, ui| {
            if let Some(hwnd) = a.windows.get(i as usize).map(|c| c.hwnd) {
                a.go(ui, Some(hwnd));
                ui.set_page(0);
            }
        });
    });
    ui.on_open_marking(|| {
        with(|a, ui| {
            if a.state == State::Off {
                a.go(ui, None);
            }
            a.pilot.send(Cmd::Still);
            a.marks = store::marks(&a.settings);
            a.show_marks(ui);
            ui.set_page(2);
        });
    });
    ui.on_mark_drawn(|x0, y0, x1, y1| {
        with(|a, ui| {
            let c = |v: f32| v.clamp(0.0, 1.0);
            let (l, r) = (c(x0.min(x1)), c(x0.max(x1)));
            let (t, b) = (c(y0.min(y1)), c(y0.max(y1)));
            // A stray click is not a camera.
            if r - l > 0.03 && b - t > 0.03 && a.marks.len() < crate::people::MAX_PEOPLE {
                if let Ok(m) = RegionRect::new(l, t, r - l, b - t) {
                    a.marks.push(m);
                    a.show_marks(ui);
                }
            }
        });
    });
    ui.on_mark_removed(|i| {
        with(|a, ui| {
            if (i as usize) < a.marks.len() {
                a.marks.remove(i as usize);
                a.show_marks(ui);
            }
        });
    });
    ui.on_marking_done(|| {
        with(|a, ui| {
            store::put_marks(&mut a.settings, &a.marks);
            a.pilot.send(Cmd::Regions(Some(a.marks.clone())));
            a.save_soon();
            a.show_choices(ui);
            ui.set_page(0);
        });
    });
    ui.on_marking_auto(|| {
        with(|a, ui| {
            a.marks.clear();
            store::put_marks(&mut a.settings, &[]);
            a.pilot.send(Cmd::Regions(None));
            a.save_soon();
            a.show_choices(ui);
            ui.set_page(0);
        });
    });
}
