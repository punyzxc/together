//! The autopilot against a synthetic call window that lives entirely outside the visible
//! desktop (right of the virtual screen), never activates and never takes focus.
//! Needs a hardware D3D11 device; without one the test reports "skipped" and returns.
//! One #[test] only: the steps follow one call from "nothing there" to "hung up".

use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use together::pilot::{Cmd, Outfit, Pilot, Prefs, State, Update};
use together::spots::{Area, Arrange};
use together_capture::discovery::{SourceCandidate, SourceKind};
use together_capture::GpuDevice;
use together_core::{Border, RegionRect, Shape};
use together_overlay::{Anchor, CardBounds, CardLook, Decor, DecorLayer, FacePoint, SpriteImage};
use windows::core::{w, Interface};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

const W: usize = 1280;
const H: usize = 720;

/// What the call window shows: camera tiles as x, y, width, height.
static SCENE: AtomicU32 = AtomicU32::new(0);
const SCENES: [&[[usize; 4]]; 4] = [
    &[],
    &[[40, 170, 580, 326], [660, 170, 580, 326]],
    &[[320, 24, 560, 315], [320, 363, 560, 315]],
    &[[200, 110, 880, 495]],
];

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

/// Draws the call window. A swap chain, because DWM clips GDI drawing outside the desktop
/// away: such a window never changes.
struct Painter {
    gpu: GpuDevice,
    chain: IDXGISwapChain1,
    pixels: Vec<u8>,
    n: usize,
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
        Painter {
            gpu,
            chain,
            pixels: vec![255; W * H * 4],
            n: 0,
        }
    }

    fn paint(&mut self) {
        self.n += 1;
        let set = |px: &mut [u8], x: usize, y: usize, c: [u8; 3]| {
            px[(y * W + x) * 4..][..3].copy_from_slice(&c);
        };
        for y in 0..H {
            for x in 0..W {
                set(&mut self.pixels, x, y, [34, 31, 30]);
            }
        }
        for (i, t) in SCENES[SCENE.load(Ordering::SeqCst) as usize]
            .iter()
            .enumerate()
        {
            let [tx, ty, tw, th] = *t;
            for y in 0..th {
                for x in 0..tw {
                    // A lit wall with shelves and a person-like blob that moves a little.
                    // Rounded corners, as call applications draw them.
                    let cx = x.clamp(12, tw - 13) as f32 - x as f32;
                    let cy = y.clamp(12, th - 13) as f32 - y as f32;
                    if cx.hypot(cy) > 12.0 {
                        continue;
                    }
                    let (u, v) = (x as f32 / tw as f32, y as f32 / th as f32);
                    let sway = (self.n as f32 * 0.2).sin() * 0.03;
                    let d = ((u - 0.5 - sway) * 1.8).hypot(v - 0.75);
                    let shelf = ((x / 37 + y / 29) % 3) as f32 * 22.0;
                    let base = 90.0 + 70.0 * u + 40.0 * v + shelf;
                    let c = if d < 0.42 { 60.0 + 200.0 * d } else { base };
                    let c = c.clamp(0.0, 255.0) as u8;
                    set(
                        &mut self.pixels,
                        tx + x,
                        ty + y,
                        [c, c / 2 + 60, 200 - c / (2 + i as u8)],
                    );
                }
            }
        }
        // SAFETY: the swap chain and its back buffer belong to `gpu`; the pixels cover it.
        unsafe {
            let back: ID3D11Texture2D = self.chain.GetBuffer(0).expect("buffer");
            self.gpu.context().UpdateSubresource(
                &back,
                0,
                None,
                self.pixels.as_ptr().cast(),
                (W * 4) as u32,
                0,
            );
            let _ = self.chain.Present(0, DXGI_PRESENT(0));
        }
    }
}

/// An own window, off-screen, no-activate. Closed on drop.
struct CallWindow {
    hwnd: isize,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl CallWindow {
    fn open() -> Option<CallWindow> {
        let (tx, rx) = mpsc::channel();
        let x = virtual_right() + 2000;
        let thread = std::thread::spawn(move || {
            // SAFETY: plain Win32 window creation and message loop on this thread.
            unsafe {
                let inst = GetModuleHandleW(None).expect("module");
                let class = w!("TogetherTestCall");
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
                    W as i32,
                    H as i32,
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
                SetTimer(Some(hwnd), 1, 66, None);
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
        Some(CallWindow {
            hwnd,
            thread: Some(thread),
        })
    }
}

impl Drop for CallWindow {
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

#[derive(Default)]
struct Seen {
    state: State,
    cards: usize,
    spots: [Option<CardBounds>; 6],
    still: Option<(u32, u32)>,
}

fn wait(what: &str, seen: &Mutex<Seen>, limit: u64, f: impl Fn(&Seen) -> bool) {
    let t0 = Instant::now();
    loop {
        {
            let s = seen.lock().unwrap();
            if f(&s) {
                eprintln!("{what}: {} ms", t0.elapsed().as_millis());
                return;
            }
            assert!(
                t0.elapsed() < Duration::from_secs(limit),
                "{what}: still {:?} with {} cards after {limit} s",
                s.state,
                s.cards
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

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
        click_through: false,
    };
    let (s, c) = (seen.clone(), call.clone());
    let pilot = Pilot::with_finder(
        prefs.clone(),
        Box::new(move |u| {
            let mut s = s.lock().unwrap();
            match u {
                Update::State(v) => s.state = v,
                Update::Cards(n) => s.cards = n,
                Update::Moved { slot, bounds } => s.spots[slot] = Some(bounds),
                Update::Still(i) => s.still = i.map(|i| (i.width, i.height)),
                _ => {}
            }
        }),
        Box::new(move || {
            let hwnd = c.load(Ordering::SeqCst);
            (hwnd != 0)
                .then(|| SourceCandidate {
                    hwnd,
                    kind: SourceKind::Discord,
                    process_name: "Discord.exe".into(),
                    class_name: "Chrome_WidgetWin_1".into(),
                    size: (W as u32, H as u32),
                    score: 100,
                })
                .into_iter()
                .collect()
        }),
        false,
    )
    .expect("pilot");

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
}
