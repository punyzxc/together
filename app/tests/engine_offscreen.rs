//! Engine start/stop against a synthetic window that lives entirely outside the visible
//! desktop (right of the virtual screen), never activates and never takes focus.
//! Needs a hardware D3D11 device; without one the test reports "skipped" and returns.

use std::sync::mpsc;
use std::time::{Duration, Instant};
use together::engine::{CardSpec, Engine};
use together_capture::GpuDevice;
use together_core::RegionRect;
use windows::core::{w, Interface};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;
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
        WM_DESTROY => {
            // SAFETY: ends this thread's message loop.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: default processing.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Presents one solid frame of the test window; the colour changes every time. A swap chain,
/// because DWM clips GDI drawing outside the desktop away: such a window never changes.
struct Painter {
    gpu: GpuDevice,
    chain: IDXGISwapChain1,
    n: u32,
}

impl Painter {
    fn new(hwnd: HWND) -> Painter {
        let gpu = GpuDevice::new().expect("device");
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            ..Default::default()
        };
        // SAFETY: a live window of this thread and a valid descriptor.
        let chain = unsafe {
            let dxgi: IDXGIDevice = gpu.device().cast().expect("dxgi");
            let factory: IDXGIFactory2 = dxgi.GetAdapter().unwrap().GetParent().unwrap();
            factory
                .CreateSwapChainForHwnd(gpu.device(), hwnd, &desc, None, None)
                .expect("swap chain")
        };
        Painter { gpu, chain, n: 0 }
    }

    fn paint(&mut self) {
        self.n += 1;
        let v = (self.n % 60) as f32 / 60.0;
        // SAFETY: the swap chain and its back buffer belong to `gpu`.
        unsafe {
            let back: ID3D11Texture2D = self.chain.GetBuffer(0).expect("buffer");
            let mut rtv = None;
            self.gpu
                .device()
                .CreateRenderTargetView(&back, None, Some(&mut rtv))
                .expect("view");
            self.gpu
                .context()
                .ClearRenderTargetView(&rtv.expect("view"), &[v, 1.0 - v, 0.25, 1.0]);
            let _ = self.chain.Present(0, DXGI_PRESENT(0));
        }
    }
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
                // Hard safety rule: never show the window unless it really is off the desktop.
                let mut r = RECT::default();
                let _ = GetWindowRect(hwnd, &mut r);
                if r.left < virtual_right() {
                    let _ = DestroyWindow(hwnd);
                    let _ = tx.send(0isize);
                    return;
                }
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let mut painter = Painter::new(hwnd);
                painter.paint();
                SetTimer(Some(hwnd), 1, 33, None);
                let _ = tx.send(hwnd.0 as isize);
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    if msg.message == WM_TIMER {
                        painter.paint();
                    }
                    let _ = DispatchMessageW(&msg);
                }
            }
        });
        let hwnd = rx
            .recv_timeout(Duration::from_secs(5))
            .ok()
            .filter(|h| *h != 0)?;
        // The guard owns the window from here on: any later failure still closes it.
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

/// One engine for the whole test process, used by one test at a time. A second `Engine` in the
/// same process (sequentially, after the first was dropped) crashes with an access violation
/// somewhere below the app (not investigated: the app creates exactly one engine).
fn shared_engine() -> std::sync::MutexGuard<'static, Option<Engine>> {
    static ENGINE: std::sync::OnceLock<std::sync::Mutex<Option<Engine>>> =
        std::sync::OnceLock::new();
    ENGINE
        .get_or_init(|| std::sync::Mutex::new(Engine::new().ok()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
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

fn offscreen(b: &together_overlay::CardBounds) -> bool {
    b.x >= virtual_right()
}

fn is_window(h: isize) -> bool {
    // SAFETY: query on a handle value.
    unsafe { IsWindow(Some(HWND(h as *mut _))).as_bool() }
}

#[test]
fn two_cards_receive_frames_then_stop_releases_everything() {
    let mut guard = shared_engine();
    let Some(engine) = guard.as_mut() else {
        eprintln!("SKIPPED: no usable GPU/overlay host");
        return;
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
    assert!(
        engine
            .card_bounds()
            .iter()
            .all(|b| b.as_ref().is_some_and(offscreen)),
        "cards are not off-screen: {:?}",
        engine.card_bounds()
    );

    // Both cards present frames and keep presenting (live update).
    assert!(
        wait_until(Duration::from_secs(8), || engine
            .card_presented()
            .iter()
            .all(|n| *n > 0)),
        "cards did not receive a first frame: {:?}",
        engine.card_presented()
    );
    // The source draws about 30 times a second; a card must follow it, not show a frame or two.
    let first = engine.card_presented();
    std::thread::sleep(Duration::from_secs(2));
    let shown: Vec<u64> = engine
        .card_presented()
        .iter()
        .zip(&first)
        .map(|(n, f)| n - f)
        .collect();
    assert!(
        shown.iter().all(|n| *n >= 30),
        "cards are not live: {shown:?} frames in 2 s"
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

#[test]
fn add_and_remove_a_card_keep_the_others_and_the_session() {
    let mut guard = shared_engine();
    let Some(engine) = guard.as_mut() else {
        eprintln!("SKIPPED: no usable GPU/overlay host");
        return;
    };
    let src = TestSource::spawn().expect("off-screen test window");
    let away = virtual_right() + 3000;
    let spec = |i: i32, r: RegionRect| CardSpec {
        position: (away + i * 300, 100),
        size: (160, 120),
        region: r,
    };
    let q = |x, y| RegionRect::new(x, y, 0.5, 0.5).unwrap();
    engine
        .start_cards(src.hwnd, &[spec(0, q(0.0, 0.0)), spec(1, q(0.5, 0.0))])
        .expect("start");
    let session = engine.session_id().expect("session");
    let (h0, h1) = (engine.card_hwnds()[0], engine.card_hwnds()[1]);
    let b0 = engine.card_bounds()[0];
    let b1 = engine.card_bounds()[1];

    engine.add_card(&spec(2, q(0.0, 0.5))).expect("add");
    let hw = engine.card_hwnds();
    assert_eq!(hw.len(), 3);
    assert_eq!((hw[0], hw[1]), (h0, h1), "existing cards were recreated");
    assert_eq!(engine.card_bounds()[0], b0);
    assert_eq!(engine.card_bounds()[1], b1);
    assert_eq!(engine.session_id(), Some(session), "session was recreated");
    assert!(wait_until(Duration::from_secs(8), || engine
        .card_presented()
        .iter()
        .all(|n| *n > 0)));

    // Remove the middle card: it is destroyed, the others stay untouched.
    assert!(engine.remove_card(1));
    assert!(!engine.remove_card(5));
    let hw = engine.card_hwnds();
    assert_eq!(hw.len(), 2);
    assert_eq!(hw[0], h0);
    assert_eq!(hw[1], engine.card_hwnds()[1]);
    assert!(wait_until(Duration::from_secs(3), || !is_window(h1)));
    assert_eq!(engine.card_bounds()[0], b0);
    assert_eq!(engine.session_id(), Some(session));
    assert!(engine.is_capturing());
    engine.stop_cards();
    assert!(engine.add_card(&spec(0, q(0.0, 0.0))).is_err());
}

#[test]
fn still_is_grabbed_from_a_new_and_from_the_running_session() {
    let mut guard = shared_engine();
    let Some(engine) = guard.as_mut() else {
        eprintln!("SKIPPED: no usable GPU/overlay host");
        return;
    };
    let src = TestSource::spawn().expect("off-screen test window");
    let (tx, rx) = mpsc::channel();
    let t2 = tx.clone();
    let _h = together::engine::spawn_still(&engine.gpu(), src.hwnd, move |r| {
        let _ = t2.send(r);
    })
    .expect("spawn");
    let still = rx
        .recv_timeout(Duration::from_secs(6))
        .expect("still result")
        .expect("still ok");
    assert_eq!((still.content.width, still.content.height), (640, 360));
    assert!(still.pixels.width() <= 960);

    // With cards running, the still comes from the same session (no second one starts).
    let away = virtual_right() + 3000;
    engine
        .start_cards(
            src.hwnd,
            &[CardSpec {
                position: (away, 100),
                size: (160, 120),
                region: RegionRect::new(0.0, 0.0, 0.5, 0.5).unwrap(),
            }],
        )
        .expect("start");
    let id = engine.session_id();
    let t3 = tx.clone();
    let _h2 = engine
        .spawn_active_still(move |r| {
            let _ = t3.send(r);
        })
        .expect("active still");
    let again = rx
        .recv_timeout(Duration::from_secs(6))
        .expect("active still result")
        .expect("active still ok");
    assert_eq!(again.content.width, 640);
    assert_eq!(engine.session_id(), id);
    engine.stop_cards();
    assert!(engine.spawn_active_still(|_| {}).is_none());
}
