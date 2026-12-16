//! Lifecycle regression: one capture session feeds two off-screen cards through
//! live -> paused -> live -> lost -> stopped. The source is a child process hosting an own
//! off-screen, non-activating window; nothing here touches the visible desktop or the focus.

use capture_bench::fgwatch::FgWatch;
use capture_bench::offscreen::{fully_offscreen, offscreen_x, window_rect, KillJob};
use capture_bench::pattern::{region_a, region_b, STRIP_A, STRIP_B};
use capture_bench::rig::{CardSpec, Rig, Source};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use together_capture::{CaptureEvent, GpuDevice};
use together_core::{Border, SourceState};
use together_overlay::OverlayHost;
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

fn presented(rig: &Rig) -> Vec<u64> {
    rig.cards.iter().map(|c| c.handle.presented()).collect()
}

/// Waits (pumping capture events) until every card presented at least `n` more frames.
fn frames_flow(rig: &mut Rig, n: u64, timeout: Duration) -> bool {
    let base = presented(rig);
    let t0 = Instant::now();
    loop {
        rig.pump();
        let now = presented(rig);
        if now.iter().zip(&base).all(|(a, b)| a >= &(b + n)) {
            return true;
        }
        if t0.elapsed() > timeout {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// True if no card presented anything over `span`.
fn idle_for(rig: &mut Rig, span: Duration) -> bool {
    rig.pump();
    let a = presented(rig);
    std::thread::sleep(span);
    rig.pump();
    a == presented(rig)
}

/// The cards show no live counter (decode fails) once the stale frame is gone.
fn no_live_counter(rig: &Rig) -> bool {
    (0..rig.cards.len()).all(|i| rig.decode(i).is_none())
}

#[test]
fn two_cards_follow_one_session_through_the_lifecycle() {
    // SAFETY: process-wide DPI mode set before any window exists.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let gpu = match GpuDevice::new() {
        Ok(g) => Arc::new(g),
        Err(e) => {
            println!("SKIPPED: no usable GPU device ({e})");
            return;
        }
    };
    let host = match OverlayHost::new(gpu.device().clone()) {
        Ok(h) => h,
        Err(e) => {
            println!("SKIPPED: overlay host unavailable ({e})");
            return;
        }
    };
    let fg = FgWatch::start();
    let job = KillJob::new().expect("job");
    let ox = offscreen_x();
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_capture-bench"));
    let src = Source::spawn_exe(exe, &job, ox, 100, 640, 400, None).expect("source");
    assert!(fully_offscreen(&src.rect()), "source window is on-screen");

    let (mut rig, slot) = match Rig::start(&gpu, &host, &src) {
        Ok(r) => r,
        Err(e) => {
            println!("SKIPPED: capture is not available ({e})");
            return;
        }
    };
    // The frame callback owns a clone of this flag: it is the proof that stopping the session
    // drops the callback (and the slot clone it holds).
    let probe = Arc::new(AtomicBool::new(true));
    let p2 = probe.clone();
    let s2 = slot.clone();
    rig.session.set_on_frame(Some(Arc::new(move |f| {
        p2.load(Ordering::Relaxed);
        s2.set(capture_bench::rig::frame_input(f));
    })));

    let cx = ox + 900;
    for (i, (pos, size, region, strip)) in [
        ((cx, 100), (384u32, 100u32), region_a(), STRIP_A),
        ((cx, 300), (350, 100), region_b(), STRIP_B),
    ]
    .into_iter()
    .enumerate()
    {
        let planned = RECT {
            left: pos.0,
            top: pos.1,
            right: pos.0 + size.0 as i32,
            bottom: pos.1 + size.1 as i32,
        };
        assert!(fully_offscreen(&planned), "planned card {i} is on-screen");
        rig.add_card(
            &host,
            &slot,
            CardSpec {
                pos,
                size,
                region,
                strip,
                shape: together_core::Shape::Rect,
                border: Border::NONE,
            },
        )
        .expect("card");
    }
    for c in &rig.cards {
        assert!(fully_offscreen(&window_rect(c.handle.hwnd())));
    }

    // 1. live: one session, frames reach both cards.
    assert!(
        frames_flow(&mut rig, 5, Duration::from_secs(5)),
        "both cards must present live frames: {:?}",
        presented(&rig)
    );
    assert!(rig.session.frames_arrived() >= 5);
    assert_eq!(rig.session.state(), SourceState::Live);

    // 2. paused: minimize without activation.
    src.minimize((ox + 3000, 3000));
    assert!(src.is_iconic() && fully_offscreen(&src.rect()));
    let lat = rig.wait_event(Duration::from_secs(2), |e| {
        matches!(e, CaptureEvent::StateChanged(SourceState::Paused))
    });
    assert!(
        lat.is_some_and(|d| d <= Duration::from_secs(1)),
        "Paused within 1 s, got {lat:?}"
    );
    assert_eq!(rig.session.state(), SourceState::Paused);

    // 3. restore without activation: Live again, frames resume on both cards.
    src.restore();
    let lat = rig.wait_event(Duration::from_secs(2), |e| {
        matches!(e, CaptureEvent::StateChanged(SourceState::Live))
    });
    assert!(lat.is_some(), "no Live event after restore");
    assert!(!src.is_iconic());
    assert!(
        frames_flow(&mut rig, 5, Duration::from_secs(5)),
        "frames did not resume on both cards: {:?}",
        presented(&rig)
    );
    assert!(fully_offscreen(&src.rect()));

    // 4. lost: the source window is destroyed. The integration contract is: forward the state
    // to the cards and drop the stale frame from the shared slot.
    src.close();
    let lat = rig.wait_event(Duration::from_secs(2), |e| {
        matches!(e, CaptureEvent::StateChanged(SourceState::Lost))
    });
    assert!(
        lat.is_some_and(|d| d <= Duration::from_secs(1)),
        "Lost within 1 s, got {lat:?}"
    );
    assert_eq!(rig.session.state(), SourceState::Lost);
    slot.clear();
    std::thread::sleep(Duration::from_millis(400));
    assert!(
        no_live_counter(&rig),
        "a card still shows the stale live frame after Lost"
    );
    assert!(
        idle_for(&mut rig, Duration::from_millis(300)),
        "cards keep presenting after Lost"
    );

    // 5. stop: dropping the rig releases the session, its callback and the cards.
    let hwnds: Vec<_> = rig.cards.iter().map(|c| c.handle.hwnd()).collect();
    assert!(Arc::strong_count(&probe) >= 2);
    rig.cards.clear();
    drop(rig);
    assert_eq!(
        Arc::strong_count(&probe),
        1,
        "the capture session still holds its frame callback"
    );
    // The overlay thread destroys the windows asynchronously.
    let t0 = Instant::now();
    let alive = |hs: &[windows::Win32::Foundation::HWND]| {
        // SAFETY: IsWindow accepts any handle value.
        hs.iter()
            .filter(|h| {
                unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(**h)) }.as_bool()
            })
            .count()
    };
    while alive(&hwnds) > 0 && t0.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(alive(&hwnds), 0, "card windows survived");
    let f = fg.finish();
    assert_eq!(f.ours, 0, "a window of ours became the foreground window");
    drop(slot);
    drop(host);
    println!("lifecycle: ok (not SKIPPED)");
}
