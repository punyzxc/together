//! A synthetic call window outside the visible desktop and a watcher for the pilot's updates.
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use together::pilot::{Finder, Sink, State, Update};
use together_capture::discovery::{SourceCandidate, SourceKind};
use together_capture::GpuDevice;
use together_overlay::CardBounds;
use windows::core::{w, Interface};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const W: usize = 1280;
pub const H: usize = 720;

/// Pause between frames of the call window.
pub static FRAME_MS: AtomicU32 = AtomicU32::new(66);
/// What the call window shows: camera tiles as x, y, width, height.
pub static SCENE: AtomicU32 = AtomicU32::new(0);
const SCENES: [&[[usize; 4]]; 5] = [
    &[],
    &[[40, 170, 580, 326], [660, 170, 580, 326]],
    &[[320, 24, 560, 315], [320, 363, 560, 315]],
    &[[200, 110, 880, 495]],
    // One person fills the window.
    &[[0, 0, W, H]],
];
/// The scene with one person who fills the window.
pub const WHOLE: u32 = 4;
const PAINTING: &[u8] =
    include_bytes!("../../../crates/together-detect/tests/fixtures/painting_160x180.bgr");

pub fn virtual_right() -> i32 {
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

const PHASES: usize = 8;
/// Everybody sits still; the video goes on.
pub static SIT: AtomicBool = AtomicBool::new(false);

/// Draws the call window. A swap chain, because DWM clips GDI drawing outside the desktop
/// away: such a window never changes.
struct Painter {
    gpu: GpuDevice,
    chain: IDXGISwapChain1,
    /// Finished pictures by scene and phase: drawing must not dominate the measurements.
    ready: HashMap<(u32, usize), Vec<u8>>,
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
            ready: HashMap::new(),
            n: 0,
        }
    }

    fn draw(scene: u32, phase: usize) -> Vec<u8> {
        let mut pixels = vec![255; W * H * 4];
        let set = |px: &mut [u8], x: usize, y: usize, c: [u8; 3]| {
            px[(y * W + x) * 4..][..3].copy_from_slice(&c);
        };
        for y in 0..H {
            for x in 0..W {
                set(&mut pixels, x, y, [34, 31, 30]);
            }
        }
        for (i, t) in SCENES[scene as usize].iter().enumerate() {
            let [tx, ty, tw, th] = *t;
            for y in 0..th {
                for x in 0..tw {
                    // A lit wall with shelves and a person-like blob that moves a little.
                    // Rounded corners, as call applications draw them.
                    let cx = x.clamp(12, tw - 13) as f32 - x as f32;
                    let cy = y.clamp(12, th - 13) as f32 - y as f32;
                    if cx.hypot(cy) > 12.0 && scene != WHOLE {
                        continue;
                    }
                    let (u, v) = (x as f32 / tw as f32, y as f32 / th as f32);
                    let sway = (phase as f32 * std::f32::consts::TAU / PHASES as f32).sin() * 0.03;
                    let d = ((u - 0.5 - sway) * 1.8).hypot(v - 0.75);
                    // Everybody sits in a room of his own.
                    let shelf = match i {
                        0 => ((x / 37 + y / 29) % 3) as f32 * 22.0,
                        _ => ((x / 90 + y / 60) % 2) as f32 * 60.0,
                    };
                    let base = 90.0 + 70.0 * u + 40.0 * v + shelf;
                    let c = if d < 0.42 { 60.0 + 200.0 * d } else { base };
                    let c = c.clamp(0.0, 255.0) as u8;
                    set(
                        &mut pixels,
                        tx + x,
                        ty + y,
                        [c, c / 2 + 60, 200 - c / (2 + i as u8)],
                    );
                }
            }
        }
        // Everybody has a face (a painting, see the fixtures of together-detect).
        for (i, t) in SCENES[scene as usize].iter().enumerate() {
            // Nobody sits like the other.
            let (part, side) = [(0.55, 0), (0.62, 70)][i.min(1)];
            let k = (t[3] as f32 * part / 180.0).max(1.0);
            let (w, h) = ((160.0 * k) as usize, (180.0 * k) as usize);
            let (x0, y0) = (t[0] + (t[2] - w) / 2 + phase * 2 + side, t[1] + t[3] / 5);
            for y in 0..h {
                for x in 0..w {
                    let (u, v) = ((x as f32 / k) as usize, (y as f32 / k) as usize);
                    let i = (v.min(179) * 160 + u.min(159)) * 3;
                    set(
                        &mut pixels,
                        x0 + x,
                        y0 + y,
                        [PAINTING[i], PAINTING[i + 1], PAINTING[i + 2]],
                    );
                }
            }
        }
        pixels
    }

    fn paint(&mut self) {
        self.n += 1;
        let moment = if SIT.load(Ordering::SeqCst) {
            3
        } else {
            self.n
        };
        let (scene, phase) = (SCENE.load(Ordering::SeqCst), moment % PHASES);
        let pixels = self
            .ready
            .entry((scene, phase))
            .or_insert_with(|| Self::draw(scene, phase));
        // SAFETY: the swap chain and its back buffer belong to `gpu`; the pixels cover it.
        unsafe {
            let back: ID3D11Texture2D = self.chain.GetBuffer(0).expect("buffer");
            self.gpu.context().UpdateSubresource(
                &back,
                0,
                None,
                pixels.as_ptr().cast(),
                (W * 4) as u32,
                0,
            );
            let _ = self.chain.Present(0, DXGI_PRESENT(0));
        }
    }
}

/// What the camera behind tile `i` of a scene sees at moment `n`: its size and pixels.
pub fn tile(scene: u32, i: usize, n: u64) -> ((u32, u32), Vec<u8>) {
    let [x, y, w, h] = SCENES[scene as usize][i];
    let all = Painter::draw(scene, n as usize % PHASES);
    let rows = (y..y + h).flat_map(|r| &all[(r * W + x) * 4..(r * W + x + w) * 4]);
    ((w as u32, h as u32), rows.copied().collect())
}

/// An own window, off-screen, no-activate. Closed on drop.
pub struct CallWindow {
    pub hwnd: isize,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl CallWindow {
    pub fn open() -> Option<CallWindow> {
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
                SetTimer(Some(hwnd), 1, FRAME_MS.load(Ordering::SeqCst), None);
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
pub struct Seen {
    pub state: State,
    pub cards: usize,
    pub slots: Vec<usize>,
    pub spots: [Option<CardBounds>; 7],
    pub still: Option<(u32, u32)>,
    pub sleepy: bool,
    pub taken: usize,
}

pub fn wait(what: &str, seen: &Mutex<Seen>, limit: u64, f: impl Fn(&Seen) -> bool) {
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

/// Records what the pilot reports.
pub fn sink(seen: &Arc<Mutex<Seen>>) -> Sink {
    let seen = seen.clone();
    Box::new(move |u| {
        let mut s = seen.lock().unwrap();
        match u {
            Update::State(v) => s.state = v,
            Update::Cards(slots) => {
                s.cards = slots.len();
                s.slots = slots;
            }
            Update::Moved { slot, bounds } => s.spots[slot] = Some(bounds),
            Update::Sleepy(v) => s.sleepy = v,
            Update::Taken => s.taken += 1,
            Update::Still(i) => s.still = i.map(|i| (i.width, i.height)),
            _ => {}
        }
    })
}

/// Finds only our own window.
pub fn finder(call: &Arc<AtomicIsize>) -> Finder {
    let call = call.clone();
    Box::new(move || {
        let hwnd = call.load(Ordering::SeqCst);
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
    })
}

/// A plain window outside the desktop that hides what is behind it. Closed on drop.
pub struct Cover {
    pub hwnd: isize,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Cover {
    pub fn open(r: RECT) -> Option<Cover> {
        Self::with(r, WINDOW_EX_STYLE(0))
    }

    /// Like a game that fills the screen. It is made that way from the start: Windows does not
    /// always let a program in the background do it later.
    pub fn game(r: RECT) -> Option<Cover> {
        Self::with(r, WS_EX_TOPMOST)
    }

    fn with(r: RECT, more: WINDOW_EX_STYLE) -> Option<Cover> {
        if r.left < virtual_right() {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            // SAFETY: plain Win32 window creation and message loop on this thread.
            unsafe {
                let inst = GetModuleHandleW(None).expect("module");
                let class = w!("TogetherTestCover");
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(proc),
                    hInstance: inst.into(),
                    lpszClassName: class,
                    ..Default::default()
                };
                RegisterClassW(&wc);
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | more,
                    class,
                    w!(""),
                    WS_POPUP,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    None,
                    None,
                    Some(inst.into()),
                    None,
                );
                let hwnd = hwnd.unwrap_or_default();
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let _ = tx.send(hwnd.0 as isize);
                let mut msg = MSG::default();
                while !hwnd.is_invalid() && GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = DispatchMessageW(&msg);
                }
            }
        });
        let hwnd = rx.recv_timeout(Duration::from_secs(5)).ok()?;
        (hwnd != 0).then_some(Cover {
            hwnd,
            thread: Some(thread),
        })
    }

    /// The first among the windows that are always on top, for one that was opened as such.
    pub fn on_top(&self) {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let me = HWND(self.hwnd as *mut _);
        // SAFETY: our own window, which is outside the desktop.
        unsafe { SetWindowPos(me, Some(HWND_TOPMOST), 0, 0, 0, 0, flags) }.expect("on top");
    }

    /// In front of the other window, like a film that was started. Windows decides by itself
    /// where a window that is not activated appears, so the order is set here.
    pub fn raise_over(&self, other: isize) {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let (film, other) = (HWND(self.hwnd as *mut _), HWND(other as *mut _));
        // SAFETY: our own windows.
        unsafe { SetWindowPos(other, Some(film), 0, 0, 0, 0, flags) }.expect("raise");
    }
}

impl Drop for Cover {
    fn drop(&mut self) {
        let hwnd = HWND(self.hwnd as *mut _);
        // SAFETY: asks our own window to close.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
