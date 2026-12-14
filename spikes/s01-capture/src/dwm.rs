//! DWM thumbnail mode: N thumbnails (own rcSource each) of the same source in topmost borderless windows.
use crate::overlay::*;
use crate::util::*;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn heart_region(w: i32, h: i32) -> HRGN {
    let n = 96;
    let mut pts = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f64 / n as f64 * std::f64::consts::TAU;
        let x = 16.0 * t.sin().powi(3);
        let y = 13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos();
        // x in [-16,16], y in [-17,12] -> box
        let px = ((x + 16.0) / 32.0 * w as f64) as i32;
        let py = ((12.0 - y) / 29.0 * h as f64) as i32;
        pts.push(windows::Win32::Foundation::POINT { x: px, y: py });
    }
    // SAFETY: points slice valid for the call.
    unsafe { CreatePolygonRgn(&pts, ALTERNATE) }
}

/// Applies a window region for the shape. Ownership of the HRGN passes to the window on success.
fn apply_shape(hwnd: HWND, shape: u32, w: i32, h: i32) {
    // SAFETY: regions are created here and handed to the system by SetWindowRgn.
    unsafe {
        let rgn = match shape {
            1 => CreateEllipticRgn(0, 0, w + 1, h + 1),
            2 => heart_region(w, h),
            _ => CreateRoundRectRgn(0, 0, w + 1, h + 1, 48, 48),
        };
        let r = SetWindowRgn(hwnd, Some(rgn), true);
        println!("CLIP SetWindowRgn(shape {shape}) returned {r}");
    }
}

fn props(r: &Region, w: i32, h: i32, client_only: bool) -> DWM_THUMBNAIL_PROPERTIES {
    DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
        rcDestination: RECT { left: 0, top: 0, right: w, bottom: h },
        rcSource: RECT { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h },
        opacity: 255,
        fVisible: true.into(),
        fSourceClientAreaOnly: client_only.into(),
    }
}

pub fn run(args: &Args) -> windows::core::Result<()> {
    set_dpi_aware();
    let pid = args.get("pid").and_then(|p| p.parse().ok());
    let title = args.get("title");
    let src = find_window(pid, title.as_deref()).expect("source window not found");
    let sr = window_rect(src);
    let mut ext = RECT::default();
    // SAFETY: out buffer of the right size.
    unsafe { DwmGetWindowAttribute(src, DWMWA_EXTENDED_FRAME_BOUNDS, &mut ext as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32)? };
    println!("SOURCE hwnd={:#x} title={:?} rect={},{},{},{} extended_frame_bounds={},{},{},{}", src.0 as usize, window_title(src), sr.left, sr.top, sr.right, sr.bottom, ext.left, ext.top, ext.right, ext.bottom);
    let regions = parse_regions(&args.get("regions").expect("--regions required"));
    let shapes: Vec<u32> = args.get("shape").unwrap_or_else(|| "rounded".into()).split(',').map(|s| match s { "circle" => 1, "heart" => 2, _ => 0 }).collect();
    let layered = args.get("ct-mode").as_deref() != Some("transparent");
    let poss = args.get("pos").map(|p| parse_pos(&p)).unwrap_or_default();
    let no_clip = args.has("no-clip");

    // Region coordinates are in "WGC window space" (visible frame bounds). If the thumbnail source space is the
    // full window rect (incl. invisible resize borders) shift by the difference.
    let mut cards = Vec::new();
    let mut thumbs = Vec::new();
    let mut offs = (0, 0);
    for (i, r) in regions.iter().enumerate() {
        let (x, y) = poss.get(i).copied().unwrap_or((sr.right + 20 + i as i32 * 20, sr.top + i as i32 * (r.h + 20)));
        let win = create_card("S01Dwm", false, x, y, r.w, r.h);
        // SAFETY: both windows are valid; the handle is unregistered at exit.
        let th = unsafe { DwmRegisterThumbnail(win.hwnd, src)? };
        // SAFETY: handle from the call above.
        let ssz = unsafe { DwmQueryThumbnailSourceSize(th)? };
        if i == 0 {
            let full = (sr.right - sr.left, sr.bottom - sr.top);
            let vis = (ext.right - ext.left, ext.bottom - ext.top);
            offs = if (ssz.cx, ssz.cy) == full && full != vis { (ext.left - sr.left, ext.top - sr.top) } else { (0, 0) };
            println!("THUMB source size {}x{} (window rect {}x{}, frame bounds {}x{}) -> region offset {:?}", ssz.cx, ssz.cy, full.0, full.1, vis.0, vis.1, offs);
        }
        let rr = Region { x: r.x + offs.0, y: r.y + offs.1, ..*r };
        // SAFETY: valid thumbnail handle and property struct.
        let hr = unsafe { DwmUpdateThumbnailProperties(th, &props(&rr, r.w, r.h, false)) };
        println!("CARD {i} hwnd={:#x} at {x},{y} size {}x{} thumb={th:#x} update -> {:?}", win.hwnd.0 as usize, r.w, r.h, hr);
        if !no_clip {
            apply_shape(win.hwnd, shapes.get(i).copied().unwrap_or(0), r.w, r.h);
        }
        thumbs.push((th, rr));
        cards.push(win);
    }
    // SAFETY: hotkey on this thread's queue.
    let hk = unsafe { RegisterHotKey(None, 1, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, 0x58) };
    println!("HOTKEY Ctrl+Shift+X register -> {:?}", hk);
    let hotkey_ok = hk.is_ok();

    let start = Instant::now();
    let duration = args.get("duration").and_then(|d| d.parse::<f64>().ok()).map(Duration::from_secs_f64);
    let ct_timeout = Duration::from_secs(args.num("ct-timeout", 30u64));
    let mut ct_on = false;
    let mut ct_since = Instant::now();
    let mut stats = Stats::new();
    let (mut t_log, mut sec) = (Instant::now(), 0u32);
    let mut msg = MSG::default();
    'main: loop {
        // SAFETY: message loop on the owning thread.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'main;
                }
                if msg.message == WM_HOTKEY {
                    ct_on = !ct_on;
                    ct_since = Instant::now();
                    for c in &cards {
                        set_click_through(c.hwnd, ct_on, layered);
                    }
                    println!("CLICKTHROUGH {} (layered={layered})", if ct_on { "ON" } else { "OFF" });
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        for (i, c) in cards.iter().enumerate() {
            if c.shared.dirty.swap(false, Ordering::SeqCst) {
                let (w, h) = (c.shared.w.load(Ordering::SeqCst) as i32, c.shared.h.load(Ordering::SeqCst) as i32);
                // keep the crop, stretch to the new card size
                // SAFETY: valid handle.
                let hr = unsafe { DwmUpdateThumbnailProperties(thumbs[i].0, &props(&thumbs[i].1, w, h, false)) };
                if !no_clip {
                    apply_shape(c.hwnd, shapes.get(i).copied().unwrap_or(0), w, h);
                }
                println!("EVENT card {i} resized {w}x{h} update -> {:?}", hr);
            }
        }
        if ct_on && (!hotkey_ok || ct_since.elapsed() > ct_timeout) {
            ct_on = false;
            for c in &cards {
                set_click_through(c.hwnd, false, layered);
            }
            println!("CLICKTHROUGH auto-restored");
        }
        if t_log.elapsed() >= Duration::from_secs(1) {
            t_log = Instant::now();
            sec += 1;
            let s = stats.sample();
            // SAFETY: valid handles; errors are the data we want to see after the source closes.
            let (ssz, hr, alive) = unsafe { (DwmQueryThumbnailSourceSize(thumbs[0].0), DwmUpdateThumbnailProperties(thumbs[0].0, &props(&thumbs[0].1, cards[0].shared.w.load(Ordering::SeqCst) as i32, cards[0].shared.h.load(Ordering::SeqCst) as i32, false)), IsWindow(Some(src)).as_bool()) };
            let sz = ssz.map(|s| format!("{}x{}", s.cx, s.cy)).unwrap_or_else(|e| format!("ERR {e}"));
            println!("STAT t={sec} srcsize={sz} update={:?} src_alive={alive} ws={:.1} priv={:.1} peakws={:.1} peakpriv={:.1} cpu_all={:.2} cpu_core={:.2}", hr, s.ws_mb, s.private_mb, s.peak_ws_mb, s.peak_private_mb, s.cpu_all, s.cpu_core);
        }
        if duration.is_some_and(|d| start.elapsed() >= d) {
            break;
        }
        // SAFETY: wait for input or 50 ms.
        unsafe { MsgWaitForMultipleObjects(None, false, 50, QS_ALLINPUT) };
    }
    println!("EXIT cleaning up");
    // SAFETY: release thumbnails first, then windows and hotkey.
    unsafe {
        for (th, _) in &thumbs {
            let _ = DwmUnregisterThumbnail(*th);
        }
        let _ = UnregisterHotKey(None, 1);
        for c in &cards {
            let _ = DestroyWindow(c.hwnd);
        }
    }
    println!("EXIT done");
    Ok(())
}
