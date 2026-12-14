//! Child process: an own, off-screen, no-activate test window that shows the known pattern
//! (colour bars + two counter strips). The parent drives it with plain Win32 calls
//! (resize / minimize / close); the child never touches any other window.

use crate::offscreen::{fully_offscreen, window_rect};
use crate::pattern::{encode, Strip, CELLS, STRIP_A, STRIP_B};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::*;

const BARS: [u32; 8] = [
    0xFFFFFF, 0xFFFF00, 0x00FFFF, 0x00FF00, 0xFF00FF, 0xFF0000, 0x0000FF, 0x808080,
];
/// Hard self-exit so a stuck test can never outlive its time budget.
const WATCHDOG: Duration = Duration::from_secs(50);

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

fn fill_pattern(px: &mut [u32], w: usize, h: usize, counter: u32) {
    let bar = (w / 8).max(1);
    let shift = (counter as usize * 5) % (bar * 8);
    for row in px.chunks_mut(w).take(h) {
        for (x, p) in row.iter_mut().enumerate() {
            *p = 0xFF00_0000 | BARS[((x + shift) / bar) % 8];
        }
    }
    for strip in [STRIP_A, STRIP_B] {
        draw_strip(px, w, h, strip, counter);
    }
}

fn draw_strip(px: &mut [u32], w: usize, h: usize, s: Strip, counter: u32) {
    let bits = encode(counter);
    let (x0, x1) = ((s.x0 * w as f32) as usize, (s.x1 * w as f32) as usize);
    let (y0, y1) = ((s.y0 * h as f32) as usize, (s.y1 * h as f32) as usize);
    // Mid-grey frame around the strip so cell edges never blend with coloured bars.
    for y in y0.saturating_sub(4)..(y1 + 4).min(h) {
        for x in x0.saturating_sub(4)..(x1 + 4).min(w) {
            px[y * w + x] = 0xFF40_4040;
        }
    }
    for y in y0..y1.min(h) {
        for x in x0..x1.min(w) {
            let cell = ((x - x0) * CELLS / (x1 - x0).max(1)).min(CELLS - 1);
            px[y * w + x] = if bits[cell] { 0xFFFF_FFFF } else { 0xFF00_0000 };
        }
    }
}

/// Flip-model D3D11 swap chain on the window (like a game or Chromium) instead of GDI.
struct D3dPresenter {
    ctx: windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
    sc: windows::Win32::Graphics::Dxgi::IDXGISwapChain1,
    size: (u32, u32),
}

impl D3dPresenter {
    fn new(hwnd: HWND, w: u32, h: u32) -> Option<D3dPresenter> {
        use windows::Win32::Foundation::HMODULE;
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
        use windows::Win32::Graphics::Direct3D11::*;
        use windows::Win32::Graphics::Dxgi::Common::*;
        use windows::Win32::Graphics::Dxgi::*;
        // SAFETY: standard device / swap chain creation with valid descriptors and out slots.
        unsafe {
            let (mut dev, mut ctx) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )
            .ok()?;
            let dev = dev?;
            let factory: IDXGIFactory2 = CreateDXGIFactory1().ok()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w,
                Height: h,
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
            let sc = factory
                .CreateSwapChainForHwnd(&dev, hwnd, &desc, None, None)
                .ok()?;
            Some(D3dPresenter {
                ctx: ctx?,
                sc,
                size: (w, h),
            })
        }
    }

    fn present(&mut self, px: &[u32], w: u32, h: u32) {
        use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
        use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN;
        use windows::Win32::Graphics::Dxgi::{DXGI_PRESENT, DXGI_SWAP_CHAIN_FLAG};
        // SAFETY: the back buffer is released before ResizeBuffers; `px` holds w*h pixels.
        unsafe {
            if self.size != (w, h) {
                let _ =
                    self.sc
                        .ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0));
                self.size = (w, h);
            }
            if let Ok(back) = self.sc.GetBuffer::<ID3D11Texture2D>(0) {
                self.ctx
                    .UpdateSubresource(&back, 0, None, px.as_ptr().cast(), w * 4, 0);
            }
            let _ = self.sc.Present(0, DXGI_PRESENT(0));
        }
    }
}

pub struct SourceArgs {
    pub d3d: bool,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub solid: Option<u32>,
}

/// Runs the source window; prints one `READY pid=<n> hwnd=<n>` line. Returns the exit code.
pub fn run(a: SourceArgs) -> i32 {
    // SAFETY: process-wide DPI mode, set before any window exists.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    // Refuse to create anything that could be visible.
    let planned = RECT {
        left: a.x,
        top: a.y,
        right: a.x + a.w,
        bottom: a.y + a.h,
    };
    if !fully_offscreen(&planned) {
        eprintln!("REFUSED: planned window rect is not off-screen");
        return 3;
    }
    // SAFETY: standard window creation; all pointers outlive the calls.
    unsafe {
        let Ok(hinst) = GetModuleHandleW(None) else {
            return 4;
        };
        let brush = match a.solid {
            Some(c) => CreateSolidBrush(COLORREF(c)),
            None => HBRUSH::default(),
        };
        let cls = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: hinst.into(),
            lpszClassName: w!("TogetherBenchSource"),
            hbrBackground: brush,
            ..Default::default()
        };
        RegisterClassW(&cls);
        let ex = WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE
            | if a.solid.is_some() {
                WS_EX_TOPMOST
            } else {
                WINDOW_EX_STYLE(0)
            };
        let Ok(hwnd) = CreateWindowExW(
            ex,
            w!("TogetherBenchSource"),
            w!(""),
            WS_POPUP,
            a.x,
            a.y,
            a.w,
            a.h,
            None,
            None,
            Some(hinst.into()),
            None,
        ) else {
            return 5;
        };
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        println!("READY pid={} hwnd={}", std::process::id(), hwnd.0 as isize);
        if !fully_offscreen(&window_rect(hwnd)) {
            eprintln!("REFUSED: window ended up on-screen");
            let _ = DestroyWindow(hwnd);
            return 3;
        }
        message_loop(hwnd, a.solid.is_some(), a.d3d);
        if !brush.is_invalid() {
            let _ = DeleteObject(brush.into());
        }
    }
    0
}

/// # Safety
/// `hwnd` must be a window created on the calling thread.
unsafe fn message_loop(hwnd: HWND, solid: bool, d3d: bool) {
    let mut presenter: Option<D3dPresenter> = None;
    // 1 ms timer resolution so the 30 fps pacing is not quantised to 15.6 ms ticks.
    timeBeginPeriod(1);
    let start = Instant::now();
    let frame = Duration::from_millis(33);
    let mut next = start;
    let mut counter = 0u32;
    let mut dib: Option<(HBITMAP, *mut u32, usize, usize)> = None;
    let hdc_win = GetDC(Some(hwnd));
    let mem = CreateCompatibleDC(Some(hdc_win));
    let mut msg = MSG::default();
    'outer: loop {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                break 'outer;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if start.elapsed() > WATCHDOG {
            break;
        }
        let now = Instant::now();
        if solid || now < next {
            let left = if solid {
                Duration::from_millis(200)
            } else {
                next - now
            };
            windows::Win32::UI::WindowsAndMessaging::MsgWaitForMultipleObjects(
                None,
                false,
                left.as_millis().max(1) as u32,
                QS_ALLINPUT,
            );
            continue;
        }
        next = (next + frame).max(now);
        if IsIconic(hwnd).as_bool() {
            continue; // like real apps: nothing is drawn while minimized
        }
        let mut cr = RECT::default();
        let _ = GetClientRect(hwnd, &mut cr);
        let (w, h) = (
            (cr.right - cr.left).max(0) as usize,
            (cr.bottom - cr.top).max(0) as usize,
        );
        if w < 16 || h < 16 {
            continue;
        }
        if dib.as_ref().is_none_or(|d| d.2 != w || d.3 != h) {
            if let Some((old, ..)) = dib.take() {
                SelectObject(mem, HGDIOBJ::default());
                let _ = DeleteObject(old.into());
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: 0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(Some(hdc_win), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                break;
            };
            SelectObject(mem, bmp.into());
            dib = Some((bmp, bits.cast::<u32>(), w, h));
        }
        if let Some((_, bits, w, h)) = dib.as_ref() {
            // SAFETY (caller contract of the DIB): `bits` points to w*h u32 pixels owned by the DIB section.
            let px = std::slice::from_raw_parts_mut(*bits, w * h);
            fill_pattern(px, *w, *h, counter);
            let _ = GdiFlush();
            if d3d {
                if presenter.is_none() {
                    presenter = D3dPresenter::new(hwnd, *w as u32, *h as u32);
                }
                if let Some(p) = presenter.as_mut() {
                    p.present(px, *w as u32, *h as u32);
                }
            }
            let r = if d3d {
                Ok(())
            } else {
                BitBlt(
                    hdc_win,
                    0,
                    0,
                    *w as i32,
                    *h as i32,
                    Some(mem),
                    0,
                    0,
                    SRCCOPY,
                )
            };
            if counter == 0 || counter == 60 {
                eprintln!(
                    "SRC frame {counter}: {w}x{h} bitblt_ok={} dib_px0={:#x}",
                    r.is_ok(),
                    px[0]
                );
            }
        }
        counter = counter.wrapping_add(1);
    }
    if let Some((bmp, ..)) = dib.take() {
        SelectObject(mem, HGDIOBJ::default());
        let _ = DeleteObject(bmp.into());
    }
    let _ = DeleteDC(mem);
    ReleaseDC(Some(hwnd), hdc_win);
    timeEndPeriod(1);
}
