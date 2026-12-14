//! Own Win32 test source window: ~60 fps moving colour bars + big frame counter (GDI).
//! Also used as opaque backdrop / occluder (`--solid`), and counts left clicks in its title.
use crate::util::*;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HMODULE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

static SOLID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static CLICKS: AtomicU32 = AtomicU32::new(0);
static FRAME: AtomicU64 = AtomicU64::new(0);
static mut BASE_TITLE: String = String::new();

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            let n = CLICKS.fetch_add(1, Ordering::SeqCst) + 1;
            // SAFETY: BASE_TITLE is written once before the window exists, only read here (UI thread).
            let t = format!("{} [clicks={n}]", unsafe { (*std::ptr::addr_of!(BASE_TITLE)).clone() });
            let tw = wide(&t);
            let _ = unsafe { SetWindowTextW(hwnd, pcw(&tw)) };
            LRESULT(0)
        }
        WM_ERASEBKGND if !SOLID.load(Ordering::Relaxed) => LRESULT(1),
        WM_SYSCOMMAND => {
            let fg = unsafe { GetForegroundWindow() };
            println!("SYSCOMMAND {:#x} (fg class={:?} pid={})", wp.0 & 0xFFF0, window_class(fg), window_pid(fg));
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_CLOSE => {
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn draw_frame(px: &mut [u32], w: usize, h: usize, f: u64) {
    const COLS: [u32; 8] = [0xFFFFFF, 0xFFFF00, 0x00FFFF, 0x00FF00, 0xFF00FF, 0xFF0000, 0x0000FF, 0x202020];
    let bar = 100usize;
    let shift = (f as usize * 6) % (bar * 8);
    for y in 0..h {
        let row = &mut px[y * w..(y + 1) * w];
        for (x, p) in row.iter_mut().enumerate() {
            let i = ((x + shift) / bar) % 8;
            *p = COLS[i];
        }
    }
    // moving white horizontal line
    let ly = (f as usize * 4) % h;
    for x in 0..w {
        px[ly * w + x] = 0xFFFFFF;
    }
}

pub fn run(args: &Args) {
    set_dpi_aware();
    let title = args.get("title").unwrap_or_else(|| "S01 testsrc".into());
    // SAFETY: single-threaded initialisation before the window exists.
    unsafe { *std::ptr::addr_of_mut!(BASE_TITLE) = title.clone() };
    let (cw, ch) = (args.num("w", 800i32), args.num("h", 450i32));
    let (x, y) = (args.num("x", 20i32), args.num("y", 20i32));
    let solid = args.get("solid");
    SOLID.store(solid.is_some(), Ordering::Relaxed);
    let popup = args.has("popup") || solid.is_some();
    let style = if popup { WS_POPUP | WS_VISIBLE } else { WS_OVERLAPPEDWINDOW | WS_VISIBLE };
    let ex = if args.has("topmost") { WS_EX_TOPMOST } else { WINDOW_EX_STYLE(0) };
    // SAFETY: standard Win32 window creation; all pointers outlive the calls.
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap();
        let brush = match &solid {
            Some(c) => {
                let v: Vec<u32> = c.split(',').map(|n| n.parse().unwrap_or(0)).collect();
                CreateSolidBrush(COLORREF(v[0] | (v[1] << 8) | (v[2] << 16)))
            }
            None => HBRUSH::default(),
        };
        let cls = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: w!("S01Test"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap(), hbrBackground: brush, ..Default::default() };
        RegisterClassW(&cls);
        let mut r = windows::Win32::Foundation::RECT { left: 0, top: 0, right: cw, bottom: ch };
        let _ = AdjustWindowRectEx(&mut r, style, false, ex);
        let tw = wide(&title);
        let hwnd = CreateWindowExW(ex, w!("S01Test"), pcw(&tw), style, x, y, r.right - r.left, r.bottom - r.top, None, None, Some(hinst.into()), None).unwrap();
        let wr = window_rect(hwnd);
        println!("READY pid={} hwnd={:#x} rect={},{},{},{}", std::process::id(), hwnd.0 as usize, wr.left, wr.top, wr.right, wr.bottom);
        if solid.is_some() {
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            return;
        }
        timeBeginPeriod(1);
        // D3D11 flip-model swap chain on the HWND (like a game / Chromium), content rastered on CPU then uploaded.
        let mut dev = None;
        let mut ctx = None;
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx)).unwrap();
        let (dev, ctx) = (dev.unwrap(), ctx.unwrap());
        let factory: IDXGIFactory2 = CreateDXGIFactory1().unwrap();
        let desc = DXGI_SWAP_CHAIN_DESC1 { Width: cw as u32, Height: ch as u32, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD, ..Default::default() };
        let sc = factory.CreateSwapChainForHwnd(&dev, hwnd, &desc, None, None).unwrap();
        let _ = factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
        let (mut cw, mut ch) = (cw, ch);
        let hdc = GetDC(Some(hwnd));
        let mem = CreateCompatibleDC(Some(hdc));
        let mk_dib = |w: i32, h: i32| {
            let bmi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: 0, ..Default::default() }, ..Default::default() };
            let mut bits = std::ptr::null_mut();
            let dib = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            (dib, bits)
        };
        let (mut dib, mut bits) = mk_dib(cw, ch);
        let old = SelectObject(mem, dib.into());
        let font = CreateFontW(150, 0, 0, 0, 700, 0, 0, 0, Default::default(), Default::default(), Default::default(), Default::default(), 0, w!("Consolas"));
        SelectObject(mem, font.into());
        SetBkMode(mem, TRANSPARENT);
        let small = CreateFontW(18, 0, 0, 0, 400, 0, 0, 0, Default::default(), Default::default(), Default::default(), Default::default(), 0, w!("Consolas"));
        let t0 = Instant::now();
        let frame_dt = Duration::from_micros(16_667);
        let mut next = t0;
        let mut msg = MSG::default();
        let mut last_log = (Instant::now(), 0u64);
        'outer: loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'outer;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let now = Instant::now();
            if now < next {
                let left = next - now;
                if left > Duration::from_millis(2) {
                    std::thread::sleep(left - Duration::from_millis(1));
                }
                continue;
            }
            next += frame_dt;
            if next < now {
                next = now + frame_dt;
            }
            // follow client size (scenario "source resized")
            let mut cr = windows::Win32::Foundation::RECT::default();
            let _ = GetClientRect(hwnd, &mut cr);
            let (nw, nh) = (cr.right - cr.left, cr.bottom - cr.top);
            if nw < 16 || nh < 16 {
                continue; // minimized: nothing to draw
            }
            if (nw, nh) != (cw, ch) {
                SelectObject(mem, old);
                let _ = DeleteObject(dib.into());
                (cw, ch) = (nw, nh);
                (dib, bits) = mk_dib(cw, ch);
                SelectObject(mem, dib.into());
                let _ = sc.ResizeBuffers(0, cw as u32, ch as u32, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0));
            }
            let (wu, hu) = (cw as usize, ch as usize);
            let f = FRAME.fetch_add(1, Ordering::Relaxed);
            draw_frame(std::slice::from_raw_parts_mut(bits as *mut u32, wu * hu), wu, hu, f);
            let rc = windows::Win32::Foundation::RECT { left: 20, top: 120, right: 20 + 560, bottom: 120 + 170 };
            FillRect(mem, &rc, HBRUSH(GetStockObject(BLACK_BRUSH).0));
            SelectObject(mem, font.into());
            SetTextColor(mem, COLORREF(0x00FFFFFF));
            let txt: Vec<u16> = format!("F{f:06}").encode_utf16().collect();
            let _ = TextOutW(mem, 30, 125, &txt);
            SelectObject(mem, small.into());
            SetTextColor(mem, COLORREF(0x00000000));
            for gx in (0..cw).step_by(100) {
                for gy in (0..ch).step_by(100) {
                    let l: Vec<u16> = format!("{gx},{gy}").encode_utf16().collect();
                    let _ = TextOutW(mem, gx + 2, gy + 2, &l);
                }
            }
            let ms: Vec<u16> = format!("t={:.2}s {cw}x{ch}", t0.elapsed().as_secs_f64()).encode_utf16().collect();
            let _ = TextOutW(mem, 30, ch - 30, &ms);
            let _ = GdiFlush();
            if let Ok(back) = sc.GetBuffer::<ID3D11Texture2D>(0) {
                ctx.UpdateSubresource(&back, 0, None, bits as *const _, (cw * 4) as u32, 0);
            }
            let _ = sc.Present(0, DXGI_PRESENT(0));
            if last_log.0.elapsed() >= Duration::from_secs(1) {
                println!("SRC drawn_fps={:.1}", (f - last_log.1) as f64 / last_log.0.elapsed().as_secs_f64());
                last_log = (Instant::now(), f);
            }
        }
        SelectObject(mem, old);
        let _ = DeleteObject(font.into());
        let _ = DeleteObject(small.into());
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem);
        ReleaseDC(Some(hwnd), hdc);
        timeEndPeriod(1);
    }
}
