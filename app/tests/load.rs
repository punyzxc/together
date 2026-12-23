//! What a running call costs. Two 580x326 cameras at 30 frames a second, off-screen:
//! `cargo test --release -p together --test load -- --ignored --nocapture`
//! `TOGETHER_SOAK_SECONDS` sets the length of the long part (60 by default).

mod call;

use call::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use together::app::look_of;
use together::decor::Wardrobe;
use together::pilot::{Cmd, Outfit, Pilot, Prefs, State};
use together::spots::{Area, Arrange};
use together_system::settings::Shape;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessHandleCount, GetProcessTimes,
};

/// Counts the bytes the program itself holds, apart from Windows and the graphics driver.
struct Counted;
static HELD: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

// SAFETY: passes everything on to the system allocator.
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        HELD.fetch_add(l.size() as i64, Ordering::Relaxed);
        // SAFETY: as promised by the caller.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        HELD.fetch_sub(l.size() as i64, Ordering::Relaxed);
        // SAFETY: as promised by the caller.
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static ALL: Counted = Counted;

/// The least within a second: pictures that are being looked at come and go.
fn held() -> f64 {
    let now = || {
        std::thread::sleep(Duration::from_millis(20));
        HELD.load(Ordering::Relaxed)
    };
    (0..50).map(|_| now()).min().unwrap_or(0) as f64 / 1e6
}

fn cpu_ms() -> f64 {
    let mut t = [FILETIME::default(); 4];
    let [a, b, k, u] = &mut t;
    // SAFETY: valid out pointers, pseudo handle of this process.
    unsafe { GetProcessTimes(GetCurrentProcess(), a, b, k, u) }.expect("times");
    let ms = |f: &FILETIME| {
        ((u64::from(f.dwHighDateTime) << 32) + u64::from(f.dwLowDateTime)) as f64 / 10_000.0
    };
    ms(k) + ms(u)
}

/// Private memory in MB.
fn memory() -> f64 {
    let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = std::mem::size_of_val(&m) as u32;
    // SAFETY: a structure of the declared size.
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut m).cast(), size) }.expect("mem");
    m.PrivateUsage as f64 / 1_048_576.0
}

/// CPU use in percent of the whole computer over `secs`.
fn measure(what: &str, secs: u64) -> (f64, f64) {
    let (c, t) = (cpu_ms(), Instant::now());
    std::thread::sleep(Duration::from_secs(secs));
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    let cpu = (cpu_ms() - c) / t.elapsed().as_secs_f64() / 10.0 / cores;
    let mem = memory();
    let mut handles = 0;
    // SAFETY: valid out pointer, pseudo handle of this process.
    let _ = unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut handles) };
    println!(
        "{what:<30} cpu {cpu:>5.2} %  private memory {mem:>6.1} MB, own {:>5.2} MB, handles {handles}",
        held()
    );
    (cpu, mem)
}

#[test]
#[ignore = "takes minutes; run alone and in release"]
fn a_long_call_stays_cheap() {
    let soak = std::env::var("TOGETHER_SOAK_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    FRAME_MS.store(33, Ordering::SeqCst);
    SCENE.store(1, Ordering::SeqCst);
    let window = CallWindow::open().expect("off-screen test window");
    std::thread::sleep(Duration::from_secs(2));
    measure("the test window alone", 8);

    let call = Arc::new(AtomicIsize::new(window.hwnd));
    let seen = Arc::new(Mutex::new(Seen::default()));
    let mut prefs = Prefs {
        fps: 30,
        look: look_of(Shape::Rounded),
        outfits: vec![],
        spots: vec![],
        arrange: Arrange::Corners,
        size: 0.25,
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
    let pilot =
        Pilot::with_finder(prefs.clone(), sink(&seen), finder(&call), false).expect("pilot");
    pilot.send(Cmd::Go(None));
    wait("two cameras", &seen, 15, |s| {
        s.state == State::Live && s.cards == 2
    });
    std::thread::sleep(Duration::from_secs(2));
    measure("two cards", 10);

    let mut wardrobe = Wardrobe::default();
    prefs.outfits = vec![
        Outfit {
            frame: wardrobe.frame(1),
            mask: wardrobe.mask(1),
        };
        2
    ];
    pilot.send(Cmd::Prefs(Box::new(prefs.clone())));
    std::thread::sleep(Duration::from_secs(2));
    let (_, first) = measure("two cards, bows and cat masks", 10);

    let end = Instant::now() + Duration::from_secs(soak);
    let (mut last, own) = (first, held());
    while Instant::now() < end {
        last = measure("still running", 20).1;
        let s = seen.lock().unwrap();
        assert!(s.state == State::Live && s.cards == 2, "the call was lost");
    }
    SIT.store(true, Ordering::SeqCst);
    std::thread::sleep(Duration::from_secs(1));
    for _ in 0..3 {
        measure("everybody sits still", 6);
    }
    // The graphics driver takes its stock in steps; what the program holds must not grow.
    assert!(
        held() < own + 3.0,
        "the program grew from {own} to {} MB",
        held()
    );
    assert!(last < first + 40.0, "memory grew from {first} to {last} MB");

    pilot.send(Cmd::Stop);
    wait("stopped", &seen, 3, |s| s.cards == 0);
    measure("stopped, only the test window", 8);
}
