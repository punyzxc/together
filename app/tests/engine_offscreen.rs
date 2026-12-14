//! Engine start/stop against a synthetic window that lives entirely outside the visible
//! desktop (right of the virtual screen), never activates and never takes focus.
//! Needs a hardware D3D11 device; without one the test reports "skipped" and returns.

use std::sync::mpsc;
use std::time::{Duration, Instant};
use together::engine::{CardSpec, Engine};
use together_core::RegionRect;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

fn virtual_right() -> i32 {
    // SAFETY: GetSystemMetrics has no preconditions.
    unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN) }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_TIMER => {
            // SAFETY: repaint our own window.
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            // SAFETY: standard paint cycle on our own window; the colour changes every tick.
            unsafe {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let t = (GetTickCount() / 30) as u8;
                let brush = CreateSolidBrush(windows::Win32::Foundation::COLORREF(
                    u32::from(t) | (u32::from(255 - t) << 8) | (0x40 << 16),
                ));
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                FillRect(dc, &r, brush);
                let _ = DeleteObject(brush.into());
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: ends this thread's message loop.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: default processing.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn GetTickCount() -> u32;
}

/// An own window, off-screen, no-activate. Closed on drop.
struct TestSource {
    hwnd: isize,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl TestSource {
    fn spawn() -> Option<TestSource> {
        let (tx, rx) = mpsc::channel();
        let x = virtual_right() + 2000;
        let thread = std::thread::spawn(move || {
            // SAFETY: plain Win32 window creation and message loop on this thread.
            unsafe {
                let inst = GetModuleHandleW(None).expect("module");
                let class = w!("TogetherTestSource");
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(proc),
                    hInstance: inst.into(),
                    lpszClassName: class,
                    ..Default::default()
                };
                RegisterClassW(&wc);
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    class,
                    w!(""),
                    WS_POPUP,
                    x,
                    100,
                    640,
                    360,
                    None,
                    None,
                    Some(inst.into()),
                    None,
                );
                let Ok(hwnd) = hwnd else {
                    let _ = tx.send(0isize);
                    return;
                };
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                SetTimer(Some(hwnd), 1, 33, None);
                let _ = tx.send(hwnd.0 as isize);
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = DispatchMessageW(&msg);
                }
            }
        });
        let hwnd = rx
            .recv_timeout(Duration::from_secs(5))
            .ok()
            .filter(|h| *h != 0)?;
        let mut r = RECT::default();
        // SAFETY: query on our own window.
        unsafe {
            let _ = GetWindowRect(HWND(hwnd as *mut _), &mut r);
        }
        // Hard safety rule: never proceed unless the window is really off the desktop.
        assert!(
            r.left >= virtual_right(),
            "test window is not off-screen: {r:?}"
        );
        Some(TestSource {
            hwnd,
            thread: Some(thread),
        })
    }
}

impl Drop for TestSource {
    fn drop(&mut self) {
        // SAFETY: asks our own window to close.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd as *mut _)),
                WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            );
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn wait_until(limit: Duration, mut f: impl FnMut() -> bool) -> bool {
    let t0 = Instant::now();
    while t0.elapsed() < limit {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    f()
}

fn is_window(h: isize) -> bool {
    // SAFETY: query on a handle value.
    unsafe { IsWindow(Some(HWND(h as *mut _))).as_bool() }
}

#[test]
fn two_cards_receive_frames_then_stop_releases_everything() {
    let mut engine = match Engine::new() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("SKIPPED: no usable GPU/overlay host ({e:?})");
            return;
        }
    };
    let src = TestSource::spawn().expect("off-screen test window");
    let away = virtual_right() + 3000;
    let specs = vec![
        CardSpec {
            position: (away, 100),
            size: (160, 120),
            region: RegionRect::new(0.0, 0.0, 0.5, 0.5).unwrap(),
        },
        CardSpec {
            position: (away + 200, 100),
            size: (160, 120),
            region: RegionRect::new(0.5, 0.5, 0.5, 0.5).unwrap(),
        },
    ];
    engine.start_cards(src.hwnd, &specs).expect("start cards");
    assert!(engine.is_capturing());
    let cards = engine.card_hwnds();
    assert_eq!(cards.len(), 2);
    assert!(cards.iter().all(|h| is_window(*h)));

    // Both cards present frames and keep presenting (live update).
    assert!(
        wait_until(Duration::from_secs(8), || engine
            .card_presented()
            .iter()
            .all(|n| *n > 0)),
        "cards did not receive a first frame: {:?}",
        engine.card_presented()
    );
    let first = engine.card_presented();
    assert!(
        wait_until(Duration::from_secs(5), || engine
            .card_presented()
            .iter()
            .zip(&first)
            .all(|(n, f)| n > f)),
        "cards stopped updating: {:?} vs {:?}",
        engine.card_presented(),
        first
    );

    // Stop: capture dropped, card windows destroyed, nothing left running.
    engine.stop_cards();
    assert!(!engine.is_capturing());
    assert!(engine.card_hwnds().is_empty());
    assert!(
        wait_until(Duration::from_secs(3), || cards
            .iter()
            .all(|h| !is_window(*h))),
        "card windows still exist after stop"
    );
    // Stopping twice is harmless, and the engine can start again.
    engine.stop_cards();
    engine.start_cards(src.hwnd, &specs[..1]).expect("restart");
    assert!(engine.is_capturing());
    engine.stop_cards();
    assert!(!engine.is_capturing());
}
