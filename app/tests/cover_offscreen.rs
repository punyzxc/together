//! A call window behind other windows: no window is moved, the cards wait or go on. Own windows
//! and an invented monitor outside the visible desktop; the real Discord is never touched.
#![cfg(windows)]

mod call;

use call::*;
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use together::app::look_of;
use together::cover::covered;
use together::pilot::{Cmd, Pilot, Prefs, State, World};
use together::spots::{Area, Arrange};
use together_system::settings::Shape;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;

fn rect(hwnd: isize) -> RECT {
    let mut r = RECT::default();
    // SAFETY: a query on our own window.
    unsafe { GetWindowRect(HWND(hwnd as *mut _), &mut r) }.expect("rect");
    r
}

fn topmost(hwnd: isize) -> bool {
    // SAFETY: a query on our own window.
    let style = unsafe { GetWindowLongPtrW(HWND(hwnd as *mut _), GWL_EXSTYLE) };
    style as u32 & WS_EX_TOPMOST.0 != 0
}

fn prefs(left: i32, keep_call_alive: bool) -> Prefs {
    Prefs {
        fps: 30,
        look: look_of(Shape::Rounded),
        outfits: vec![],
        spots: vec![],
        arrange: Arrange::Corners,
        size: 0.25,
        subtitles: true,
        hide_from_capture: true,
        keep_call_alive,
        click_through: false,
        link: None,
        dress: Default::default(),
        own: None,
        area: Area {
            x: left + 6000,
            y: 0,
            w: 1600,
            h: 900,
        },
    }
}

/// The tests share the scene of the call window.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn screen() -> RECT {
    let left = virtual_right() + 1900;
    RECT {
        left,
        top: 0,
        right: left + 1600,
        bottom: 1000,
    }
}

/// How often the pilot restarted the call application: without a question, and asked.
#[derive(Default)]
struct Wakes([AtomicUsize; 2]);

fn world(call: &Arc<AtomicIsize>, sleeps: bool, wakes: &Arc<Wakes>) -> World {
    let wakes = wakes.clone();
    World {
        finder: finder(call),
        screens: Box::new(|| vec![screen()]),
        sleeps: Box::new(move |_| sleeps),
        wake: Box::new(move |_, asked| {
            wakes.0[usize::from(asked)].fetch_add(1, Ordering::SeqCst);
            true
        }),
        camera: Box::new(|_, _, _| panic!("the real camera must stay off")),
        reach: together_link::Reach::Internet,
        masks: Box::new(together_detect::MeshNet::new),
    }
}

fn live(s: &Seen) -> bool {
    s.state == State::Live && s.cards == 2
}

fn call_with_two_cameras() -> CallWindow {
    SCENE.store(0, Ordering::SeqCst);
    let window = CallWindow::open().expect("off-screen call window");
    SCENE.store(1, Ordering::SeqCst);
    window
}

#[test]
fn a_sleepy_call_under_a_film_pauses_the_cards() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let window = call_with_two_cameras();
    let home = rect(window.hwnd);
    let seen = Arc::new(Mutex::new(Seen::default()));
    let call = Arc::new(AtomicIsize::new(window.hwnd));
    let wakes = Arc::default();
    let prefs = prefs(screen().left, false);
    let pilot = Pilot::with(prefs, sink(&seen), world(&call, true, &wakes), false);
    let pilot = pilot.expect("pilot");
    pilot.send(Cmd::Go(None));
    wait("two cameras", &seen, 9, live);
    assert!(seen.lock().unwrap().sleepy);
    let film = Cover::open(screen()).expect("cover");
    film.raise_over(window.hwnd);
    assert!(covered(window.hwnd, &[screen()]));
    // The call shows its grey pause picture.
    SCENE.store(0, Ordering::SeqCst);
    pilot.send(Cmd::Front(film.hwnd));
    wait("paused", &seen, 3, |s| s.state == State::Frozen);
    std::thread::sleep(Duration::from_millis(3000));
    assert_eq!(seen.lock().unwrap().cards, 2, "the cards wait");
    assert!(rect(window.hwnd) == home && !topmost(window.hwnd));
    SCENE.store(1, Ordering::SeqCst);
    drop(film);
    wait("live again", &seen, 4, live);
    assert_eq!(wakes.0[0].load(Ordering::SeqCst), 0, "nobody agreed");
    // The user presses the button.
    pilot.send(Cmd::Wake);
    wait("restarting", &seen, 2, |s| s.cards == 0);
    assert_eq!(wakes.0[1].load(Ordering::SeqCst), 1);
    wait("found again", &seen, 9, live);
}

#[test]
fn a_call_that_stays_awake_goes_on_under_a_film() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let window = call_with_two_cameras();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let call = Arc::new(AtomicIsize::new(window.hwnd));
    let wakes = Arc::default();
    let prefs = prefs(screen().left, true);
    let pilot = Pilot::with(prefs, sink(&seen), world(&call, false, &wakes), false);
    let pilot = pilot.expect("pilot");
    pilot.send(Cmd::Go(None));
    wait("two cameras", &seen, 9, live);
    let film = Cover::open(screen()).expect("cover");
    film.raise_over(window.hwnd);
    pilot.send(Cmd::Front(film.hwnd));
    for _ in 0..12 {
        std::thread::sleep(Duration::from_millis(250));
        let s = seen.lock().unwrap();
        assert!(live(&s) && !s.sleepy);
    }
    assert_eq!(wakes.0[0].load(Ordering::SeqCst), 0);
}

#[test]
fn once_agreed_a_fresh_call_is_restarted_a_single_time() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let window = call_with_two_cameras();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let call = Arc::new(AtomicIsize::new(window.hwnd));
    let wakes: Arc<Wakes> = Arc::default();
    let prefs = prefs(screen().left, true);
    let pilot = Pilot::with(prefs, sink(&seen), world(&call, true, &wakes), false);
    let pilot = pilot.expect("pilot");
    pilot.send(Cmd::Go(None));
    // This one falls asleep again after its restart: it is shown, not restarted for ever.
    wait("two cameras", &seen, 12, live);
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(wakes.0[0].load(Ordering::SeqCst), 1);
    assert_eq!(wakes.0[1].load(Ordering::SeqCst), 0);
}
