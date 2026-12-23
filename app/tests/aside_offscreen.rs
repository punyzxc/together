//! A covered call window is moved into a corner and comes back. Own windows and an invented
//! monitor outside the visible desktop; nothing is activated.
#![cfg(windows)]

mod call;

use call::*;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use together::app::look_of;
use together::aside::{covered, recover, Aside};
use together::pilot::{Cmd, Pilot, Prefs, State};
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

/// Pixels of the window on the screen.
fn seen(hwnd: isize, s: &RECT) -> i32 {
    let r = rect(hwnd);
    let w = r.right.min(s.right) - r.left.max(s.left);
    let h = r.bottom.min(s.bottom) - r.top.max(s.top);
    w.max(0) * h.max(0)
}

fn until(what: &str, ms: u64, f: impl Fn() -> bool) {
    let t0 = Instant::now();
    while !f() {
        assert!(t0.elapsed() < Duration::from_millis(ms), "{what}: too late");
        std::thread::sleep(Duration::from_millis(5));
    }
    eprintln!("{what}: {} ms", t0.elapsed().as_millis());
}

#[test]
fn a_covered_call_waits_in_the_corner_and_comes_back() {
    let left = virtual_right() + 1900;
    let screen = RECT {
        left,
        top: 0,
        right: left + 1600,
        bottom: 1000,
    };
    let window = CallWindow::open().expect("off-screen call window");
    SCENE.store(1, Ordering::SeqCst);
    let home = rect(window.hwnd);
    let at_home = || rect(window.hwnd) == home;
    let in_corner = || (1..=4).contains(&seen(window.hwnd, &screen)) && topmost(window.hwnd);

    let seen_state = Arc::new(Mutex::new(Seen::default()));
    let prefs = Prefs {
        fps: 30,
        look: look_of(Shape::Rounded),
        outfits: vec![],
        spots: vec![],
        arrange: Arrange::Corners,
        size: 0.25,
        subtitles: true,
        hide_from_capture: true,
        keep_call_alive: true,
        click_through: false,
        area: Area {
            x: left + 6000,
            y: 0,
            w: 1600,
            h: 900,
        },
    };
    let call = Arc::new(AtomicIsize::new(window.hwnd));
    let screens = Box::new(move || vec![screen]);
    let pilot = Pilot::with(
        prefs,
        sink(&seen_state),
        finder(&call),
        false,
        Some(screens),
    );
    let pilot = pilot.expect("pilot");
    pilot.send(Cmd::Go(None));
    wait("two cameras", &seen_state, 9, |s| {
        s.state == State::Live && s.cards == 2
    });
    assert!(at_home() && !covered(window.hwnd, &[screen]));

    // A window over a part of the call changes nothing.
    let part = Cover::open(RECT {
        right: left + 700,
        ..screen
    });
    let part = part.expect("small cover");
    part.raise_over(window.hwnd);
    std::thread::sleep(Duration::from_millis(2600));
    assert!(at_home() && !topmost(window.hwnd));
    drop(part);

    // A film over everything.
    let film = Cover::open(screen).expect("cover");
    film.raise_over(window.hwnd);
    assert!(covered(window.hwnd, &[screen]));
    until("into the corner", 3000, in_corner);
    let r = rect(window.hwnd);
    assert_eq!(r.right - r.left, home.right - home.left);
    assert_eq!(r.bottom - r.top, home.bottom - home.top);
    std::thread::sleep(Duration::from_millis(3000));
    assert!(in_corner());
    assert_eq!(seen_state.lock().unwrap().cards, 2, "the cards stay");

    // The user turns to the call.
    pilot.send(Cmd::Front(window.hwnd));
    until("back in front", 200, at_home);
    assert!(!topmost(window.hwnd) && !covered(window.hwnd, &[screen]));

    // Back to the film, then Together stops.
    film.raise_over(window.hwnd);
    pilot.send(Cmd::Front(film.hwnd));
    until("into the corner again", 1000, in_corner);
    pilot.send(Cmd::Stop);
    until("back behind the film", 1000, at_home);
    assert!(!topmost(window.hwnd) && covered(window.hwnd, &[screen]));
    drop(pilot);

    // Together ended without cleaning up.
    let aside = Aside::start(window.hwnd, &[screen]).expect("aside");
    std::mem::forget(aside);
    until("left behind", 500, in_corner);
    recover();
    until("found and put back", 500, at_home);
    assert!(!topmost(window.hwnd));

    // Somebody else moves the window: it is left where it was put.
    let mut aside = Aside::start(window.hwnd, &[screen]).expect("aside");
    until("once more", 500, in_corner);
    assert!(aside.keep(&[screen]));
    let flags = SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER;
    let own = HWND(window.hwnd as *mut _);
    // SAFETY: our own window, still outside the desktop.
    unsafe { SetWindowPos(own, None, left + 50, 60, 0, 0, flags) }.expect("move");
    until("moved by somebody", 500, || {
        rect(window.hwnd).left == left + 50
    });
    assert!(!aside.keep(&[screen]));
    drop(aside);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(rect(window.hwnd).left, left + 50);
    // SAFETY: a query. The tests never take the focus.
    let front = unsafe { GetForegroundWindow() }.0 as isize;
    assert!(front != window.hwnd && front != film.hwnd);
}
