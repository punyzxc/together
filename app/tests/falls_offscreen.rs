//! Something breaks inside while the cards are on the screen: they stay or come back by
//! themselves. Everything lives outside the visible desktop and never takes focus.

mod call;

use call::*;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use together::decor::Wardrobe;
use together::pilot::{Cmd, Outfit, Pilot, Prefs, State, World};
use together::spots::{Area, Arrange};
use together_core::{Border, RegionRect, Shape};
use together_overlay::CardLook;
use windows::Win32::Foundation::RECT;

#[test]
fn the_cards_survive_failures_inside() {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let window = CallWindow::open().expect("off-screen test window");
    let call = Arc::new(AtomicIsize::new(window.hwnd));
    let trip = Arc::new(AtomicBool::new(false));
    let engines = Arc::new(AtomicUsize::new(0));
    let everywhere = RECT {
        left: -100_000,
        top: -100_000,
        right: 100_000,
        bottom: 100_000,
    };
    let (find, stumble, built) = (finder(&call), trip.clone(), engines.clone());
    let world = World {
        finder: Box::new(move || {
            assert!(
                !stumble.swap(false, Ordering::SeqCst),
                "a failure on purpose"
            );
            find()
        }),
        screens: Box::new(move || vec![everywhere]),
        taken: Box::new(|| false),
        sleeps: Box::new(|_| false),
        wake: Box::new(|_, _| false),
        camera: Box::new(|_, _, _| panic!("the real camera must stay off")),
        reach: together_link::Reach::Internet,
        masks: Box::new(move || {
            built.fetch_add(1, Ordering::SeqCst);
            panic!("a face engine that is broken on purpose")
        }),
    };
    let mut prefs = Prefs {
        fps: 30,
        look: CardLook {
            shape: Shape::Rounded { radius: 18.0 },
            border: Border::NONE,
            shadow: true,
            opacity: 1.0,
        },
        outfits: vec![],
        spots: vec![],
        arrange: Arrange::Corners,
        size: 0.2,
        area: Area {
            x: virtual_right() + 5000,
            y: 0,
            w: 1920,
            h: 1080,
        },
        subtitles: true,
        hide_from_capture: true,
        keep_call_alive: false,
        click_through: false,
        link: None,
        dress: Default::default(),
        own: None,
    };
    let pilot = Pilot::with(prefs.clone(), sink(&seen), world, false).expect("pilot");
    let one = RegionRect::new(0.1, 0.1, 0.3, 0.3).expect("a region");
    pilot.send(Cmd::Regions(Some(vec![one])));
    pilot.send(Cmd::Go(None));
    let live = |s: &Seen| s.state == State::Live && s.cards == 1;
    wait("live", &seen, 9, live);

    // The face engine breaks: the mask is missing, the card stays, and it is left alone.
    prefs.outfits = vec![Outfit {
        frame: None,
        mask: Wardrobe::default().mask(1),
    }];
    pilot.send(Cmd::Prefs(Box::new(prefs)));
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(50));
        assert!(live(&seen.lock().unwrap()), "the card went away");
    }
    assert_eq!(engines.load(Ordering::SeqCst), 1);

    // The worker itself falls over, twice: the card is back, still the one marked by hand.
    for _ in 0..2 {
        trip.store(true, Ordering::SeqCst);
        pilot.send(Cmd::Choices);
        wait("fallen", &seen, 3, |s| {
            s.state == State::Failed && s.cards == 0
        });
        wait("up again", &seen, 9, live);
    }

    // Switched off, a failure switches nothing on.
    pilot.send(Cmd::Stop);
    wait("off", &seen, 3, |s| s.state == State::Off);
    trip.store(true, Ordering::SeqCst);
    pilot.send(Cmd::Choices);
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!trip.load(Ordering::SeqCst), "it did fall");
    assert_eq!(seen.lock().unwrap().state, State::Off);
}
