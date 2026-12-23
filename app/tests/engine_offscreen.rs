//! The autopilot against a synthetic call window that lives entirely outside the visible
//! desktop (right of the virtual screen), never activates and never takes focus.
//! One #[test] only: the steps follow one call from "nothing there" to "hung up".

mod call;

use call::*;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use together::pilot::{Cmd, Outfit, Pilot, Prefs, State};
use together::spots::{Area, Arrange};
use together_core::{Border, RegionRect, Shape};
use together_overlay::{Anchor, CardLook, Decor, DecorLayer, FacePoint, SpriteImage};

#[test]
fn the_pilot_follows_a_call_without_help() {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let call = Arc::new(AtomicIsize::new(0));
    let area = Area {
        x: virtual_right() + 5000,
        y: 0,
        w: 1920,
        h: 1080,
    };
    let look = CardLook {
        shape: Shape::Rounded { radius: 18.0 },
        border: Border::NONE,
        shadow: true,
        opacity: 1.0,
    };
    let mut prefs = Prefs {
        fps: 30,
        look,
        outfits: vec![],
        spots: vec![],
        arrange: Arrange::Corners,
        size: 0.2,
        area,
        subtitles: true,
        hide_from_capture: true,
        keep_call_alive: false,
        click_through: false,
    };
    let pilot =
        Pilot::with_finder(prefs.clone(), sink(&seen), finder(&call), false).expect("pilot");

    // Nothing is open yet.
    pilot.send(Cmd::Go(None));
    wait("no call", &seen, 5, |s| s.state == State::NoCall);

    // The application opens without a call, then two cameras appear.
    let window = CallWindow::open().expect("off-screen test window");
    call.store(window.hwnd, Ordering::SeqCst);
    wait("waiting for cameras", &seen, 15, |s| {
        if s.state == State::Failed {
            eprintln!("no usable graphics");
        }
        s.state == State::NoCameras && s.cards == 0
    });
    SCENE.store(1, Ordering::SeqCst);
    wait("two cameras", &seen, 6, |s| {
        s.state == State::Live && s.cards == 2
    });

    // The call is rearranged: the same two cards stay.
    SCENE.store(2, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(3000));
    wait("rearranged", &seen, 3, |s| {
        s.state == State::Live && s.cards == 2
    });

    // Arrangement, size and shape apply to living cards.
    prefs.arrange = Arrange::Right;
    prefs.look.shape = Shape::Circle;
    pilot.send(Cmd::Prefs(Box::new(prefs.clone())));
    pilot.send(Cmd::Arrange);
    wait("arranged", &seen, 3, |s| {
        s.spots[..2].iter().flatten().count() == 2
            && s.spots[..2]
                .iter()
                .flatten()
                .all(|b| b.width == b.height && b.x + b.width as i32 > area.x + area.w - 40)
    });

    // Masks may be put on while the call runs.
    let dot = Arc::new(SpriteImage {
        width: 2,
        height: 2,
        rgba: vec![255; 16],
    });
    prefs.outfits = vec![Outfit {
        frame: None,
        mask: Some(Arc::new(Decor {
            layers: vec![DecorLayer {
                image: dot,
                anchor: Anchor::Face {
                    point: FacePoint::Nose,
                },
                offset: (0.0, 0.0),
                width: 1.0,
                rotation_deg: 0.0,
                behind: false,
                clip: false,
            }],
        })),
    }];
    pilot.send(Cmd::Prefs(Box::new(prefs.clone())));
    pilot.send(Cmd::Still);
    wait("still", &seen, 3, |s| s.still == Some((1280, 720)));

    // One camera goes off, then all.
    SCENE.store(3, Ordering::SeqCst);
    wait("one camera", &seen, 9, |s| s.cards == 1);
    SCENE.store(0, Ordering::SeqCst);
    wait("cameras off", &seen, 9, |s| {
        s.cards == 0 && s.state == State::NoCameras
    });

    // One person is opened to fill the whole window: no corners, no background.
    SCENE.store(WHOLE, Ordering::SeqCst);
    wait("one person fills the window", &seen, 9, |s| {
        s.cards == 1 && s.state == State::Live
    });
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(seen.lock().unwrap().cards, 1, "the large picture stays");
    SCENE.store(0, Ordering::SeqCst);
    wait("cameras off again", &seen, 9, |s| {
        s.cards == 0 && s.state == State::NoCameras
    });

    // Marked by hand: shown at once. Back to automatic: gone again.
    let hand = RegionRect::new(0.1, 0.1, 0.3, 0.3).unwrap();
    pilot.send(Cmd::Regions(Some(vec![hand])));
    wait("marked by hand", &seen, 3, |s| {
        s.cards == 1 && s.state == State::Live
    });
    pilot.send(Cmd::Regions(None));
    SCENE.store(1, Ordering::SeqCst);
    wait("automatic again", &seen, 6, |s| s.cards == 2);

    // Off and on again.
    pilot.send(Cmd::Stop);
    wait("stopped", &seen, 3, |s| {
        s.state == State::Off && s.cards == 0
    });
    pilot.send(Cmd::Go(None));
    wait("back", &seen, 6, |s| s.state == State::Live && s.cards == 2);

    // The call window closes, a new one opens later.
    call.store(0, Ordering::SeqCst);
    drop(window);
    wait("hung up", &seen, 6, |s| {
        s.state == State::NoCall && s.cards == 0
    });
    let window = CallWindow::open().expect("second window");
    call.store(window.hwnd, Ordering::SeqCst);
    wait("next call", &seen, 9, |s| {
        s.state == State::Live && s.cards == 2
    });

    // The graphics driver restarts, twice: everything is built anew and comes back.
    for _ in 0..2 {
        pilot.send(Cmd::LoseGraphics);
        wait("graphics lost", &seen, 3, |s| s.cards == 0);
        wait("graphics back", &seen, 9, |s| {
            s.state == State::Live && s.cards == 2
        });
    }
    drop(pilot);

    // The same with real window events, where nothing asks for the window list every two
    // seconds: the call that is already open must be found again.
    let seen = Arc::new(Mutex::new(Seen::default()));
    let pilot = Pilot::with_finder(prefs, sink(&seen), finder(&call), true).expect("pilot");
    pilot.send(Cmd::Go(None));
    wait("second start", &seen, 9, |s| {
        s.state == State::Live && s.cards == 2
    });
    pilot.send(Cmd::LoseGraphics);
    wait("graphics lost with events", &seen, 3, |s| s.cards == 0);
    wait("graphics back with events", &seen, 9, |s| {
        s.state == State::Live && s.cards == 2
    });
    drop(pilot);
}
