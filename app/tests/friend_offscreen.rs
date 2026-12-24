//! Two programs, each with a painted camera: they meet with a code, each gets a card of the
//! other, and it goes when the other one leaves. Everything lives outside the visible desktop
//! and inside this computer.

mod call;

use call::*;
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use together::decor::Wardrobe;
use together::pilot::*;
use together::spots::{Area, Arrange};
use together_capture::Webcam;
use together_core::{Border, Shape};
use together_link::{Friend, Key, MemoryLookup, News, Reach};
use together_overlay::CardLook;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

struct Side {
    pilot: Pilot,
    seen: Arc<Mutex<Seen>>,
    news: Receiver<News>,
    prefs: Prefs,
}

fn side(key: Key, friend: Option<Friend>, net: &MemoryLookup, tile_of: usize) -> Side {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let world = World {
        finder: Box::new(Vec::new),
        screens: Box::new(Vec::new),
        taken: Box::new(|| false),
        sleeps: Box::new(|_| false),
        wake: Box::new(|_, _| false),
        camera: Box::new(move |gpu, _, _| {
            let ready: Vec<Vec<u8>> = (0..8).map(|n| tile(1, tile_of, n).1).collect();
            Webcam::painted(gpu, tile(1, tile_of, 0).0, move |n| {
                ready[n as usize % ready.len()].clone()
            })
        }),
        reach: Reach::Here(net.clone()),
        masks: Box::new(together_detect::MeshNet::new),
    };
    let mut outfits = vec![Outfit::default(); ME + 1];
    outfits[ME].mask = Wardrobe::default().mask(1);
    let prefs = Prefs {
        own: Some(OwnCamera::default()),
        link: Some(LinkPrefs {
            key,
            friend,
            invitation: None,
        }),
        dress: Dress { frame: 0, mask: 1 },
        fps: 30,
        look: CardLook {
            shape: Shape::Rounded { radius: 18.0 },
            border: Border::NONE,
            shadow: true,
            opacity: 1.0,
        },
        outfits,
        spots: vec![],
        arrange: Arrange::Corners,
        size: 0.2,
        area: Area {
            x: virtual_right() + 5000,
            y: 1200 * tile_of as i32,
            w: 1920,
            h: 1080,
        },
        subtitles: true,
        hide_from_capture: true,
        keep_call_alive: false,
        click_through: false,
    };
    let (tx, news) = channel();
    let old = sink(&seen);
    let both = Box::new(move |u: Update| {
        if let Update::Link(n) = &u {
            let _ = tx.send(n.clone());
        }
        old(u);
    });
    let pilot = Pilot::with(prefs.clone(), both, world, false).expect("pilot");
    pilot.send(Cmd::Prefs(Box::new(prefs.clone())));
    pilot.send(Cmd::Watch);
    Side {
        pilot,
        seen,
        news,
        prefs,
    }
}

impl Side {
    fn hear<T>(&self, what: &str, f: impl Fn(News) -> Option<T>) -> T {
        let end = Instant::now() + Duration::from_secs(12);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let n = self.news.recv_timeout(left);
            if let Some(t) = f(n.unwrap_or_else(|_| panic!("{what}: nothing"))) {
                return t;
            }
        }
    }
}

/// Processor time of this program in milliseconds, and its private memory in MB.
fn used() -> (f64, f64) {
    let mut t = [FILETIME::default(); 4];
    let [a, b, k, u] = &mut t;
    // SAFETY: valid out pointers, pseudo handle of this process.
    unsafe { GetProcessTimes(GetCurrentProcess(), a, b, k, u) }.expect("times");
    let ms = |f: &FILETIME| {
        ((u64::from(f.dwHighDateTime) << 32) + u64::from(f.dwLowDateTime)) as f64 / 10_000.0
    };
    let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = std::mem::size_of_val(&m) as u32;
    // SAFETY: a structure of the declared size.
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut m).cast(), size) }.expect("mem");
    (ms(k) + ms(u), m.PrivateUsage as f64 / 1_048_576.0)
}

/// Two whole programs with both cameras and masks; one of them costs half of it.
/// `cargo test --release -p together --test friend_offscreen -- --ignored --nocapture`
#[test]
#[ignore = "takes a minute; run alone and in release"]
fn what_two_cameras_cost() {
    let memory = format!("Local\\Together-Cost-{}", std::process::id());
    std::env::set_var("TOGETHER_CAMERA_MEMORY", &memory);
    let net = MemoryLookup::new();
    let (ka, kb) = (Key::new(), Key::new());
    let a = side(ka.clone(), Some(kb.friend()), &net, 0);
    let b = side(kb.clone(), Some(ka.friend()), &net, 1);
    a.pilot.send(Cmd::Me);
    b.pilot.send(Cmd::Me);
    let both = |s: &Seen| s.slots == [ME, FRIEND];
    wait("a sees both", &a.seen, 10, both);
    wait("b sees both", &b.seen, 10, both);
    std::thread::sleep(Duration::from_secs(8));
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    let mut first = 0.0;
    for n in 0..4 {
        let (before, t) = (used().0, Instant::now());
        std::thread::sleep(Duration::from_secs(10));
        let (after, mem) = used();
        let cpu = (after - before) / t.elapsed().as_secs_f64() / 10.0 / cores;
        eprintln!(
            "one program: cpu {:.2} % of the computer; memory of both {mem:.0} MB",
            cpu / 2.0
        );
        first = if n == 0 { mem } else { first };
        assert!(mem < first + 40.0, "memory grew from {first} to {mem} MB");
    }
    assert!(both(&a.seen.lock().unwrap()) && both(&b.seen.lock().unwrap()));
}

#[test]
fn friends_see_each_other_without_a_call() {
    let memory = format!("Local\\Together-Friend-{}", std::process::id());
    std::env::set_var("TOGETHER_CAMERA_MEMORY", &memory);
    let net = MemoryLookup::new();
    let (ka, kb) = (Key::new(), Key::new());
    let a = side(ka.clone(), None, &net, 0);
    let b = side(kb.clone(), None, &net, 1);
    a.pilot.send(Cmd::Invite);
    let code = a.hear("a code", |n| match n {
        News::Invite(c) => Some(c),
        _ => None,
    });
    b.pilot.send(Cmd::Join(code));
    a.hear("a friend", |n| (n == News::Met(kb.friend())).then_some(()));
    b.hear("a friend", |n| (n == News::Met(ka.friend())).then_some(()));
    std::thread::sleep(Duration::from_millis(1500));
    assert!(
        a.seen.lock().unwrap().slots.is_empty(),
        "nobody shows anything yet"
    );

    // One turns the camera on: the other one sees it, without doing anything.
    a.pilot.send(Cmd::Me);
    wait("a sees a", &a.seen, 5, |s| s.slots == [ME]);
    wait("b sees a", &b.seen, 5, |s| {
        s.slots == [FRIEND] && s.state == State::Live
    });
    b.pilot.send(Cmd::Me);
    let both = |s: &Seen| s.slots == [ME, FRIEND];
    wait("b sees both", &b.seen, 5, both);
    wait("a sees both", &a.seen, 5, both);
    std::thread::sleep(Duration::from_secs(5));
    assert!(both(&a.seen.lock().unwrap()) && both(&b.seen.lock().unwrap()));

    // One puts everything away: gone here at once, and gone there.
    a.pilot.send(Cmd::Stop);
    wait("a is off", &a.seen, 3, |s| s.cards == 0);
    wait("b is alone", &b.seen, 6, |s| s.slots == [ME]);
    a.pilot.send(Cmd::Me);
    wait("a again", &a.seen, 6, both);
    wait("b again", &b.seen, 6, both);

    // The program of one ends and starts again.
    let prefs = a.prefs.clone();
    drop(a);
    wait("b alone", &b.seen, 10, |s| s.slots == [ME]);
    assert!(prefs.link.is_some());
    let a = side(ka, Some(kb.friend()), &net, 0);
    wait("a is back", &a.seen, 12, |s| s.slots == [FRIEND]);
}
