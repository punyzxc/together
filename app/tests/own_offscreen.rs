//! The own camera from end to end with a painted one: it runs only while a program watches the
//! camera "Together", has its own card without a double from the call, and does not depend on
//! the window of the call. Everything lives outside the visible desktop.

mod call;

use call::*;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use together::decor::Wardrobe;
use together::pilot::{Cmd, Outfit, OwnCamera, Pilot, Prefs, State, World, ME};
use together::spots::{Area, Arrange};
use together_camera::share::Receiver;
use together_camera::{HEIGHT, PICTURE, WIDTH};
use together_capture::Webcam;
use together_core::{Border, Shape};
use together_overlay::CardLook;
use windows::Win32::Foundation::RECT;

/// Counts the cameras that are open.
struct Light(Arc<AtomicUsize>);

impl Drop for Light {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[test]
fn the_own_camera_is_there_when_somebody_watches() {
    let memory = format!("Local\\Together-Own-{}", std::process::id());
    std::env::set_var("TOGETHER_CAMERA_MEMORY", &memory);
    let seen = Arc::new(Mutex::new(Seen::default()));
    let window = CallWindow::open().expect("off-screen test window");
    SCENE.store(1, Ordering::SeqCst);
    let call = Arc::new(AtomicIsize::new(window.hwnd));
    let (on, opened) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let everywhere = RECT {
        left: -100_000,
        top: -100_000,
        right: 100_000,
        bottom: 100_000,
    };
    let (light, count) = (on.clone(), opened.clone());
    let world = World {
        finder: finder(&call),
        screens: Box::new(move || vec![everywhere]),
        taken: Box::new(|| false),
        sleeps: Box::new(|_| false),
        wake: Box::new(|_, _| false),
        // It sees what the second tile of the call shows.
        camera: Box::new(move |gpu, id, _| {
            assert_eq!(id.as_deref(), Some("mine"));
            light.fetch_add(1, Ordering::SeqCst);
            count.fetch_add(1, Ordering::SeqCst);
            let light = Light(light.clone());
            // Painted before: that must not slow the camera down.
            let ready: Vec<Vec<u8>> = (0..8).map(|n| tile(1, 1, n).1).collect();
            Webcam::painted(gpu, tile(1, 1, 0).0, move |n| {
                let _ = &light;
                ready[n as usize % ready.len()].clone()
            })
        }),
        reach: together_link::Reach::Internet,
        masks: Box::new(together_detect::MeshNet::new),
    };
    let mut prefs = Prefs {
        own: Some(OwnCamera {
            id: Some("mine".into()),
        }),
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
    };
    let pilot = Pilot::with(prefs.clone(), sink(&seen), world, false).expect("pilot");
    // Started by itself: with an own camera the window of the call is left alone.
    pilot.send(Cmd::Watch);
    std::thread::sleep(Duration::from_millis(2500));
    {
        let s = seen.lock().unwrap();
        assert!(s.cards == 0 && s.state == State::NoCall, "{:?}", s.slots);
    }
    // Only when the user asks for it.
    pilot.send(Cmd::Go(None));
    wait("the call", &seen, 12, |s| s.cards == 2);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(opened.load(Ordering::SeqCst), 0, "nobody watches yet");

    // Discord turns the video on.
    let watching = Arc::new(AtomicBool::new(true));
    let newest = Arc::new(Mutex::new((0u64, vec![0u8; PICTURE])));
    let watcher = {
        let (watching, newest) = (watching.clone(), newest.clone());
        std::thread::spawn(move || {
            let r = Receiver::new().expect("memory");
            let mut p = vec![0; PICTURE];
            while watching.load(Ordering::SeqCst) {
                let n = r.count();
                if r.read(&mut p) {
                    let mut s = newest.lock().unwrap();
                    s.0 = n;
                    s.1.copy_from_slice(&p);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        })
    };
    wait("own card", &seen, 6, |s| s.slots.contains(&ME));
    // The tile of the call that shows the same goes; the other person stays.
    wait("no double", &seen, 9, |s| {
        s.slots.len() == 2 && s.slots[1] == ME
    });
    assert_eq!(seen.lock().unwrap().slots[0], 0, "the other person");
    let pictures = || newest.lock().unwrap().0;
    // Over two seconds: other programs need the graphics card too.
    let rate = || {
        let before = pictures();
        std::thread::sleep(Duration::from_secs(2));
        let rate = (pictures() - before) / 2;
        eprintln!("{rate} pictures a second");
        rate
    };
    let first = rate();
    assert!((20..=34).contains(&first), "{first} pictures a second");

    // A mask: the picture of the others changes where the head is.
    let look = || {
        std::thread::sleep(Duration::from_millis(40));
        newest.lock().unwrap().1.clone()
    };
    // The camera moves a little, so there are several pictures without a mask.
    let plain: Vec<Vec<u8>> = (0..24).map(|_| look()).collect();
    prefs.outfits = vec![Outfit::default(); ME + 1];
    prefs.outfits[ME].mask = Wardrobe::default().mask(5);
    pilot.send(Cmd::Prefs(Box::new(prefs.clone())));
    std::thread::sleep(Duration::from_millis(2500));
    let masked = look();
    let changed = |a: &[u8], b: &[u8], rows: std::ops::Range<usize>| {
        let differs = |i: &usize| a[*i].abs_diff(b[*i]) > 40;
        let all = rows.start * WIDTH..rows.end * WIDTH;
        all.clone().filter(differs).count() as f32 / all.len() as f32
    };
    // Compared with the most similar one.
    let least = |rows: std::ops::Range<usize>| {
        let all = plain.iter().map(|p| changed(p, &masked, rows.clone()));
        all.fold(1.0, f32::min)
    };
    let (top, bottom) = (least(0..HEIGHT / 3), least(HEIGHT * 3 / 4..HEIGHT));
    eprintln!("changed above {top:.3}, below {bottom:.3}");
    assert!(top > 0.008 && bottom < 0.004, "no crown for the others");

    // The call window goes away: the own card stays, and so does the picture for the others.
    drop(window);
    call.store(0, Ordering::SeqCst);
    wait("only me", &seen, 9, |s| s.slots == [ME]);
    let now = rate();
    assert!(now >= 20, "{now} pictures a second");

    // Cards off: the others still see the user.
    pilot.send(Cmd::Stop);
    wait("no cards", &seen, 3, |s| {
        s.cards == 0 && s.state == State::Off
    });
    let now = rate();
    assert!(now >= 20, "{now} pictures a second");
    assert_eq!(
        (on.load(Ordering::SeqCst), opened.load(Ordering::SeqCst)),
        (1, 1)
    );

    // Discord turns the video off: so does the camera.
    watching.store(false, Ordering::SeqCst);
    watcher.join().unwrap();
    let begun = Instant::now();
    while on.load(Ordering::SeqCst) > 0 {
        assert!(
            begun.elapsed() < Duration::from_secs(6),
            "the light stays on"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    eprintln!("camera off after {:?}", begun.elapsed());

    // The button: the user is on the screen at once, without a call and without a watcher.
    pilot.send(Cmd::Me);
    wait("me alone", &seen, 4, |s| s.slots == [ME]);
    std::thread::sleep(Duration::from_millis(3500));
    {
        let s = seen.lock().unwrap();
        assert!(
            s.slots == [ME] && s.state == State::Live,
            "nobody has to watch"
        );
    }
    pilot.send(Cmd::Stop);
    wait("put away", &seen, 3, |s| s.cards == 0);
    let begun = Instant::now();
    while on.load(Ordering::SeqCst) > 0 {
        assert!(
            begun.elapsed() < Duration::from_secs(3),
            "the light stays on"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}
