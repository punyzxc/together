//! Card window: borderless, always on top, never activated, with drag / corner-resize
//! hit-testing, optional aspect lock and click-through.

use crate::{OverlayError, Result};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Smallest card size in pixels.
pub const MIN_CARD_SIZE: i32 = 64;
/// Resize grip size at 96 DPI.
const GRIP_96DPI: i32 = 14;

/// State shared between the window procedure and the overlay thread.
pub(crate) struct WndShared {
    pub width: AtomicU32,
    pub height: AtomicU32,
    pub size_dirty: AtomicBool,
    /// `f32::to_bits` of width / height; 0 = no aspect lock.
    pub aspect_bits: AtomicU32,
}

impl WndShared {
    pub fn new(w: u32, h: u32) -> Arc<WndShared> {
        Arc::new(WndShared {
            width: AtomicU32::new(w),
            height: AtomicU32::new(h),
            size_dirty: AtomicBool::new(false),
            aspect_bits: AtomicU32::new(0),
        })
    }
}

/// Hit-test code for point (`px`, `py`) inside a `w` x `h` card: corners resize, the rest drags.
pub(crate) fn hit_test_code(w: i32, h: i32, px: i32, py: i32, grip: i32) -> u32 {
    let (left, top) = (px < grip, py < grip);
    let (right, bottom) = (w - px <= grip, h - py <= grip);
    match (left, top, right, bottom) {
        (true, true, _, _) => HTTOPLEFT,
        (_, true, true, _) => HTTOPRIGHT,
        (true, _, _, true) => HTBOTTOMLEFT,
        (_, _, true, true) => HTBOTTOMRIGHT,
        _ => HTCAPTION,
    }
}

/// Adjusts a sizing rectangle to keep `ratio` (width / height) for the dragged `edge` (WMSZ_*).
pub(crate) fn apply_aspect(r: &mut RECT, edge: u32, ratio: f32) {
    if !(ratio.is_finite() && ratio > 0.0) {
        return;
    }
    let w = (r.right - r.left).max(MIN_CARD_SIZE);
    let h = (r.bottom - r.top).max(MIN_CARD_SIZE);
    match edge {
        WMSZ_LEFT | WMSZ_RIGHT => {
            let nh = (w as f32 / ratio).round() as i32;
            r.bottom = r.top + nh;
        }
        WMSZ_TOP | WMSZ_BOTTOM => {
            let nw = (h as f32 * ratio).round() as i32;
            r.right = r.left + nw;
        }
        WMSZ_TOPLEFT | WMSZ_TOPRIGHT => {
            let nh = (w as f32 / ratio).round() as i32;
            r.top = r.bottom - nh;
        }
        _ => {
            let nh = (w as f32 / ratio).round() as i32;
            r.bottom = r.top + nh;
        }
    }
}

unsafe extern "system" fn card_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: GWLP_USERDATA is either 0 or a pointer produced by Arc::into_raw in `create_card_window`
    // that stays valid until WM_NCDESTROY.
    let shared = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const WndShared;
    match msg {
        WM_NCCALCSIZE if wp.0 != 0 => LRESULT(0), // client area = whole window (no frame)
        WM_NCHITTEST => {
            let (x, y) = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
            let mut r = RECT::default();
            // SAFETY: out pointer is valid.
            let _ = unsafe { GetWindowRect(hwnd, &mut r) };
            // SAFETY: plain query on our window.
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
            let grip = GRIP_96DPI * dpi / 96;
            LRESULT(hit_test_code(
                r.right - r.left,
                r.bottom - r.top,
                x - r.left,
                y - r.top,
                grip,
            ) as isize)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_GETMINMAXINFO => {
            let mm = lp.0 as *mut MINMAXINFO;
            // SAFETY: for this message lParam points to a MINMAXINFO.
            unsafe { (*mm).ptMinTrackSize.x = MIN_CARD_SIZE };
            // SAFETY: as above.
            unsafe { (*mm).ptMinTrackSize.y = MIN_CARD_SIZE };
            LRESULT(0)
        }
        WM_SIZING if !shared.is_null() => {
            // SAFETY: `shared` is live until WM_NCDESTROY.
            let bits = unsafe { &*shared }.aspect_bits.load(Ordering::Relaxed);
            if bits != 0 {
                // SAFETY: for WM_SIZING lParam points to a RECT we may modify.
                apply_aspect(
                    unsafe { &mut *(lp.0 as *mut RECT) },
                    wp.0 as u32,
                    f32::from_bits(bits),
                );
                return LRESULT(1);
            }
            LRESULT(0)
        }
        WM_SIZE if !shared.is_null() => {
            let (w, h) = ((lp.0 & 0xffff) as u32, ((lp.0 >> 16) & 0xffff) as u32);
            if w > 0 && h > 0 {
                // SAFETY: `shared` is live until WM_NCDESTROY.
                let s = unsafe { &*shared };
                s.width.store(w, Ordering::SeqCst);
                s.height.store(h, Ordering::SeqCst);
                s.size_dirty.store(true, Ordering::SeqCst);
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            if !shared.is_null() {
                // SAFETY: reclaims the Arc leaked in `create_card_window`; the pointer is cleared right away.
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Arc::from_raw(shared));
                }
            }
            // SAFETY: default processing of the message.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        // SAFETY: default processing of the message.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Registers the window class; returns its UTF-16 name.
pub(crate) fn register_class(name: &str) -> Result<Vec<u16>> {
    let cls = wide(name);
    // SAFETY: standard class registration; `cls` outlives the call.
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let wc = WNDCLASSW {
            lpfnWndProc: Some(card_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(cls.as_ptr()),
            hCursor: LoadCursorW(None, IDC_SIZEALL)?,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(OverlayError::Windows(windows::core::Error::from_thread()));
        }
    }
    Ok(cls)
}

pub(crate) fn unregister_class(cls: &[u16]) {
    // SAFETY: called after all windows of the class are destroyed.
    unsafe {
        if let Ok(h) = GetModuleHandleW(None) {
            let _ = UnregisterClassW(PCWSTR(cls.as_ptr()), Some(h.into()));
        }
    }
}

/// Creates a hidden-then-shown (no activation) card window.
pub(crate) fn create_card_window(
    cls: &[u16],
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    shared: &Arc<WndShared>,
) -> Result<HWND> {
    let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
    // WS_THICKFRAME gives the system sizing behaviour; WM_NCCALCSIZE removes the visible frame.
    let style = WS_POPUP | WS_THICKFRAME;
    // SAFETY: standard window creation; the Arc leaked into GWLP_USERDATA is reclaimed in WM_NCDESTROY.
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let hwnd = CreateWindowExW(
            ex,
            PCWSTR(cls.as_ptr()),
            PCWSTR::null(),
            style,
            x,
            y,
            w as i32,
            h as i32,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Arc::into_raw(shared.clone()) as isize);
        strip_dwm_decoration(hwnd);
        Ok(hwnd)
    }
}

/// Asks DWM not to draw non-client decoration (border/shadow) or round the corners: the card
/// shape is drawn by our shader. Failures are ignored (older Windows builds lack the attribute).
/// What DWM really draws around such a window on screen is not verified by the off-screen tests.
fn strip_dwm_decoration(hwnd: HWND) {
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMNCRP_DISABLED, DWMWA_NCRENDERING_POLICY,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
    };
    let policy = DWMNCRP_DISABLED;
    let corner = DWMWCP_DONOTROUND;
    // SAFETY: each pointer refers to a live local of the size passed alongside it.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_NCRENDERING_POLICY,
            (&policy as *const windows::Win32::Graphics::Dwm::DWMNCRENDERINGPOLICY).cast(),
            std::mem::size_of_val(&policy) as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const windows::Win32::Graphics::Dwm::DWM_WINDOW_CORNER_PREFERENCE).cast(),
            std::mem::size_of_val(&corner) as u32,
        );
    }
}

pub(crate) fn show_no_activate(hwnd: HWND, visible: bool) {
    // SAFETY: ShowWindow on our own window.
    unsafe {
        let _ = ShowWindow(hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
    }
}

pub(crate) fn destroy(hwnd: HWND) {
    // SAFETY: must run on the thread that created the window (the overlay thread).
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

pub(crate) fn move_resize(hwnd: HWND, pos: Option<(i32, i32)>, size: Option<(u32, u32)>) {
    let mut flags = SWP_NOACTIVATE | SWP_NOZORDER;
    if pos.is_none() {
        flags |= SWP_NOMOVE;
    }
    if size.is_none() {
        flags |= SWP_NOSIZE;
    }
    let (x, y) = pos.unwrap_or((0, 0));
    let (w, h) = size.unwrap_or((0, 0));
    // SAFETY: SetWindowPos on our own window without activation.
    unsafe {
        let _ = SetWindowPos(hwnd, None, x, y, w as i32, h as i32, flags);
    }
}

/// Click-through on/off.
///
/// Measured in S-01: `WS_EX_TRANSPARENT` alone does NOT make a DirectComposition window
/// click-through (the click still lands on the card). `WS_EX_TRANSPARENT | WS_EX_LAYERED`
/// does (layered window with alpha 255 and DComp content keeps rendering normally).
pub(crate) fn set_click_through(hwnd: HWND, on: bool) {
    // SAFETY: style manipulation of our own window from its owner thread.
    unsafe {
        let mut ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let bits = WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0;
        if on {
            ex |= bits;
        } else {
            ex &= !bits;
        }
        SetWindowLongW(hwnd, GWL_EXSTYLE, ex as i32);
        if on {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        }
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_test_regions() {
        assert_eq!(hit_test_code(200, 100, 2, 2, 14), HTTOPLEFT);
        assert_eq!(hit_test_code(200, 100, 198, 2, 14), HTTOPRIGHT);
        assert_eq!(hit_test_code(200, 100, 2, 98, 14), HTBOTTOMLEFT);
        assert_eq!(hit_test_code(200, 100, 198, 98, 14), HTBOTTOMRIGHT);
        assert_eq!(hit_test_code(200, 100, 100, 50, 14), HTCAPTION);
        assert_eq!(hit_test_code(200, 100, 100, 2, 14), HTCAPTION);
    }

    #[test]
    fn aspect_lock_adjusts_dragged_axis() {
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 400,
            bottom: 100,
        };
        apply_aspect(&mut r, WMSZ_BOTTOMRIGHT, 2.0);
        assert_eq!((r.right - r.left, r.bottom - r.top), (400, 200));
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 100,
            bottom: 300,
        };
        apply_aspect(&mut r, WMSZ_BOTTOM, 2.0);
        assert_eq!((r.right - r.left, r.bottom - r.top), (600, 300));
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 100,
            bottom: 300,
        };
        apply_aspect(&mut r, WMSZ_TOPLEFT, 0.0);
        assert_eq!((r.right - r.left, r.bottom - r.top), (100, 300));
    }
}
