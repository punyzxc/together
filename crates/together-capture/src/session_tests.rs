//! Real WGC sessions on the tests' own off-screen windows.

use crate::test_util::gpu;
use crate::test_window::TestWindow;
use crate::{CaptureConfig, CaptureSession, GpuDevice, RegionSampler};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use together_core::{ContentSize, RegionRect, SourceState};
use windows::Graphics::Capture::GraphicsCaptureSession;

const RED: u32 = 0x0000_00FF;
const GREEN: u32 = 0x0000_FF00;
const BLUE: u32 = 0x00FF_0000;

fn setup() -> Option<Arc<GpuDevice>> {
    if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
        eprintln!("SKIPPED: Windows Graphics Capture is not supported");
        return None;
    }
    gpu()
}

fn start(gpu: &Arc<GpuDevice>, w: &TestWindow) -> CaptureSession {
    let t0 = Instant::now();
    let (s, _events) =
        CaptureSession::start(gpu.clone(), w.hwnd(), CaptureConfig::default()).unwrap();
    println!("start() took {:?}", t0.elapsed());
    s
}

fn until(timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let t0 = Instant::now();
    while !done() {
        if t0.elapsed() > timeout {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

/// `[b, g, r]` in the middle of the newest frame.
fn centre(gpu: &Arc<GpuDevice>, s: &CaptureSession) -> Option<[u8; 3]> {
    let f = s.latest()?;
    let mut sampler = RegionSampler::new(gpu.clone());
    let r = RegionRect::new(0.4, 0.4, 0.2, 0.2).unwrap();
    sampler.request(&f, r, 1, 1).unwrap();
    let i = sampler.wait(Duration::from_secs(5)).unwrap()?;
    Some([i.bgra[0], i.bgra[1], i.bgra[2]])
}

#[test]
fn static_window_delivers_a_first_frame_and_follows_a_single_resize() {
    let Some(gpu) = setup() else { return };
    let w = TestWindow::new(320, 200, RED, false);
    let s = start(&gpu, &w);
    assert!(until(Duration::from_secs(3), || s.latest().is_some()));
    assert_eq!(s.content_size(), ContentSize::new(320, 200));
    let ok = until(Duration::from_secs(2), || {
        centre(&gpu, &s) == Some([0, 0, 255])
    });
    assert!(
        ok,
        "centre {:?} frames {}",
        centre(&gpu, &s),
        s.frames_arrived()
    );
    for (width, height) in [(640, 400), (240, 160), (800, 500)] {
        std::thread::sleep(Duration::from_millis(300));
        w.resize(width, height, RED);
        let want = ContentSize::new(width as u32, height as u32);
        assert!(
            until(Duration::from_secs(3), || s.content_size() == want),
            "content {:?} after resize to {want:?}",
            s.content_size()
        );
    }
    assert_eq!(s.state(), SourceState::Live);
}

#[test]
fn minimized_source_is_paused_as_soon_as_start_returns() {
    let Some(gpu) = setup() else { return };
    let w = TestWindow::new(320, 200, RED, true);
    for _ in 0..5 {
        let s = start(&gpu, &w);
        assert_eq!(s.state(), SourceState::Paused);
    }
}

#[test]
fn min_interval_caps_the_rate_and_never_loses_the_last_frame() {
    check_min_interval(false);
}

#[test]
fn software_gate_alone_caps_the_rate_and_picks_up_the_last_frame() {
    check_min_interval(true);
}

fn check_min_interval(software_only: bool) {
    let Some(gpu) = setup() else { return };
    let w = TestWindow::new(320, 200, RED, false);
    let s = start(&gpu, &w);
    if software_only {
        s.disable_os_interval();
    }
    assert!(until(Duration::from_secs(3), || s.latest().is_some()));
    // About one second of fast painting; returns frames published meanwhile.
    let animate = || {
        let (before, t0) = (s.frames_arrived(), Instant::now());
        for i in 0.. {
            if t0.elapsed() >= Duration::from_secs(1) {
                break;
            }
            w.paint(if i % 2 == 0 { RED } else { GREEN });
            std::thread::sleep(Duration::from_millis(8));
        }
        s.frames_arrived() - before
    };
    let free = animate();
    let interval = Duration::from_millis(200);
    s.set_min_interval(Some(interval));
    std::thread::sleep(Duration::from_millis(300));
    let capped = animate();
    println!("frames in 1 s: unlimited {free}, 200 ms interval {capped}");
    assert!(free >= 20, "source too slow: {free}");
    assert!((3..=7).contains(&capped), "capped {capped}");
    // A lone frame right after another one is deferred, then published.
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(500));
        w.paint(GREEN);
        std::thread::sleep(Duration::from_millis(40));
        w.paint(BLUE);
        assert!(
            until(Duration::from_secs(2), || centre(&gpu, &s)
                == Some([255, 0, 0])),
            "last frame lost: {:?}",
            centre(&gpu, &s)
        );
        w.paint(RED);
    }
    s.set_min_interval(None);
    std::thread::sleep(Duration::from_millis(300));
    let restored = animate();
    assert!(restored >= 20, "limit not removed: {restored}");
}

#[test]
fn two_samplers_on_a_live_session_read_painted_colours_only() {
    let Some(gpu) = setup() else { return };
    let w = TestWindow::new(320, 200, RED, false);
    let s = start(&gpu, &w);
    assert!(until(Duration::from_secs(3), || s.latest().is_some()));
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let samplers: Vec<_> = [(64, 40), (160, 100)]
            .into_iter()
            .map(|(width, height)| {
                let (gpu, s) = (gpu.clone(), &s);
                scope.spawn(move || {
                    let mut sampler = RegionSampler::new(gpu);
                    for _ in 0..150 {
                        let f = s.latest().unwrap();
                        sampler
                            .request(&f, RegionRect::FULL, width, height)
                            .unwrap();
                        let i = sampler.wait(Duration::from_secs(5)).unwrap().unwrap();
                        for px in i.bgra.as_chunks::<4>().0 {
                            assert!(
                                *px == [0, 0, 255, 255] || *px == [0, 255, 0, 255],
                                "unexpected pixel {px:?}"
                            );
                        }
                        std::thread::sleep(Duration::from_millis(3));
                    }
                })
            })
            .collect();
        let painter = {
            let (w, done) = (&w, &done);
            scope.spawn(move || {
                for i in 0.. {
                    if done.load(Ordering::SeqCst) {
                        break;
                    }
                    w.paint(if i % 2 == 0 { GREEN } else { RED });
                    std::thread::sleep(Duration::from_millis(8));
                }
            })
        };
        let results: Vec<_> = samplers.into_iter().map(|t| t.join()).collect();
        done.store(true, Ordering::SeqCst);
        painter.join().unwrap();
        results.into_iter().for_each(|r| r.unwrap());
    });
    assert!(s.frames_arrived() > 10, "nothing was rendered in parallel");
    // SAFETY: plain query on a live device.
    unsafe { gpu.device().GetDeviceRemovedReason() }.unwrap();
}

#[test]
fn a_frame_knows_when_it_was_painted() {
    let Some(gpu) = setup() else { return };
    let w = TestWindow::new(320, 200, RED, false);
    let s = start(&gpu, &w);
    assert!(until(Duration::from_secs(3), || s.latest().is_some()));
    let mut late = Vec::new();
    for i in 0..20 {
        let old = s.latest().unwrap().generation;
        let painted = Instant::now();
        w.paint(if i % 2 == 0 { GREEN } else { RED });
        assert!(until(Duration::from_secs(3), || s
            .latest()
            .is_some_and(|f| f.generation > old)));
        let at = s.latest().unwrap().at;
        // The clocks of Windows and of the program are the same one.
        assert!(at <= Instant::now(), "from the future");
        assert!(
            painted.saturating_duration_since(at) < Duration::from_millis(20),
            "older than its picture"
        );
        late.push(at.saturating_duration_since(painted));
        std::thread::sleep(Duration::from_millis(10));
    }
    late.sort();
    eprintln!("composed after {:?}, at most {:?}", late[10], late[19]);
    assert!(late[10] < Duration::from_millis(40), "{late:?}");
}
