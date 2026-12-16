//! Card window: borderless, always on top, never activated, with drag / corner-resize
//! hit-testing, optional aspect lock and click-through.

use crate::aspect::{lock_aspect, Edge};
use crate::mask;
use crate::{OverlayError, Result};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use together_core::Shape;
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
    /// Shape id and rounded radius bits (see `mask::encode`), read by WM_NCHITTEST.
    pub shape_id: AtomicU32,
    pub radius_bits: AtomicU32,
}

impl WndShared {
    pub fn set_shape(&self, shape: Shape) {
        let (id, r) = mask::encode(shape);
        self.shape_id.store(id, Ordering::Relaxed);
        self.radius_bits.store(r.to_bits(), Ordering::Relaxed);
    }

    fn shape(&self) -> Shape {
        mask::decode(
            self.shape_id.load(Ordering::Relaxed),
            f32::from_bits(self.radius_bits.load(Ordering::Relaxed)),
        )
    }

    pub fn new(w: u32, h: u32) -> Arc<WndShared> {
        Arc::new(WndShared {
            width: AtomicU32::new(w),
            height: AtomicU32::new(h),
            size_dirty: AtomicBool::new(false),
            aspect_bits: AtomicU32::new(0),
            shape_id: AtomicU32::new(0),
            radius_bits: AtomicU32::new(0),
        })
    }
}

/// Result of hit-testing a point on a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hit {
    /// Outside the visible shape: the click goes to whatever is beneath (`HTTRANSPARENT`).
    PassThrough,
    Code(u32),
}

/// Hit-test for point (`px`, `py`) inside a `w` x `h` card of `shape`. Rectangular shapes resize
/// from the corner squares; round shapes resize from the rim (quadrant picks the corner code);
/// the rest drags. Points outside the shape pass through.
pub(crate) fn hit_test(shape: Shape, w: i32, h: i32, px: i32, py: i32, grip: i32) -> Hit {
    if !mask::contains(shape, w, h, px, py) {
        return Hit::PassThrough;
    }
    let rectangular = matches!(shape, Shape::Rect | Shape::Square | Shape::Rounded { .. });
    let (left, top, right, bottom);
    if rectangular {
        (left, top) = (px < grip, py < grip);
        (right, bottom) = (w - px <= grip, h - py <= grip);
        let corner = (left || right) && (top || bottom);
        if !corner {
            return Hit::Code(HTCAPTION);
        }
    } else {
        let d = mask::signed_distance(shape, w as f32, h as f32, px as f32 + 0.5, py as f32 + 0.5);
        if d < -(grip as f32) {
            return Hit::Code(HTCAPTION);
        }
        (left, top) = (px * 2 < w, py * 2 < h);
        (right, bottom) = (!left, !top);
    }
    Hit::Code(match (left, top, right, bottom) {
        (true, true, _, _) => HTTOPLEFT,
        (_, true, true, _) => HTTOPRIGHT,
        (true, _, _, true) => HTBOTTOMLEFT,
        _ => HTBOTTOMRIGHT,
    })
}

fn edge_of(wmsz: u32) -> Edge {
    match wmsz {
        WMSZ_LEFT => Edge::Left,
        WMSZ_RIGHT => Edge::Right,
        WMSZ_TOP => Edge::Top,
        WMSZ_BOTTOM => Edge::Bottom,
        WMSZ_TOPLEFT => Edge::TopLeft,
        WMSZ_TOPRIGHT => Edge::TopRight,
        WMSZ_BOTTOMLEFT => Edge::BottomLeft,
        _ => Edge::BottomRight,
    }
}

/// Adjusts a sizing rectangle to keep `ratio` (width / height) for the dragged `edge` (WMSZ_*).
pub(crate) fn apply_aspect(r: &mut RECT, edge: u32, ratio: f32) {
    let (l, t, rt, b) = lock_aspect(
        (r.left, r.top, r.right, r.bottom),
        edge_of(edge),
        ratio,
        MIN_CARD_SIZE,
    );
    *r = RECT {
        left: l,
        top: t,
        right: rt,
        bottom: b,
    };
}

// SAFETY (contract): Windows calls this on the thread that created the window, with a valid `hwnd`
// and message parameters as documented for each message; pointers in `lp` are only dereferenced
// for the messages that define them (WM_GETMINMAXINFO, WM_SIZING).
unsafe extern "system" fn card_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: GWLP_USERDATA is either 0 or a pointer produced by Arc::into_raw in `create_card_window`
    // that stays valid until WM_NCDESTROY.
    let shared = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const WndShared;
    match msg {
        WM_NCCALCSIZE if wp.0 != 0 => LRESULT(0), // client area = whole window (no frame)
        WM_NCHITTEST => {
            if shared.is_null() {
                // SAFETY: default processing of the message.
                return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
            }
            let (x, y) = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
            let mut r = RECT::default();
            // SAFETY: out pointer is valid.
            let _ = unsafe { GetWindowRect(hwnd, &mut r) };
            // SAFETY: plain query on our window.
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
            let grip = GRIP_96DPI * dpi / 96;
            // SAFETY: `shared` is live until WM_NCDESTROY.
            let shape = unsafe { &*shared }.shape();
            match hit_test(
                shape,
                r.right - r.left,
                r.bottom - r.top,
                x - r.left,
                y - r.top,
                grip,
            ) {
                Hit::PassThrough => LRESULT(HTTRANSPARENT as isize),
                Hit::Code(c) => LRESULT(c as isize),
            }
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // R-08 only suggests re-asserting z-order on display changes and says the reaction must
        // still be verified experimentally; there is no timer-based re-raising.
        WM_DISPLAYCHANGE => {
            reassert_topmost(hwnd);
            // SAFETY: default processing of the message.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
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
        // R-08: explicit topmost placement without activation on creation.
        reassert_topmost(hwnd);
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

/// Re-asserts topmost without activating, moving or resizing.
pub(crate) fn reassert_topmost(hwnd: HWND) {
    // SAFETY: SetWindowPos on our own window.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// Best-effort exclusion of one card from screen capture (R-09): applies
/// `WDA_EXCLUDEFROMCAPTURE` or `WDA_NONE`. Returns the failure `HRESULT` on error; success
/// does not prove that every capture path honours it.
pub(crate) fn set_capture_exclusion(hwnd: HWND, excluded: bool) -> std::result::Result<(), i32> {
    let affinity = if excluded {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    // SAFETY: SetWindowDisplayAffinity on our own window from its owner thread.
    unsafe { SetWindowDisplayAffinity(hwnd, affinity) }.map_err(|e| e.code().0)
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

    const G: i32 = 14;

    #[test]
    fn hit_test_regions_for_rect() {
        let c = |x, y| hit_test(Shape::Rect, 200, 100, x, y, G);
        assert_eq!(c(2, 2), Hit::Code(HTTOPLEFT));
        assert_eq!(c(198, 2), Hit::Code(HTTOPRIGHT));
        assert_eq!(c(2, 98), Hit::Code(HTBOTTOMLEFT));
        assert_eq!(c(198, 98), Hit::Code(HTBOTTOMRIGHT));
        assert_eq!(c(100, 50), Hit::Code(HTCAPTION));
        assert_eq!(c(100, 2), Hit::Code(HTCAPTION));
        assert_eq!(c(200, 50), Hit::PassThrough);
    }

    #[test]
    fn circle_passes_clicks_outside_and_resizes_from_the_rim() {
        let c = |x, y| hit_test(Shape::Circle, 200, 200, x, y, G);
        assert_eq!(c(2, 2), Hit::PassThrough);
        assert_eq!(c(198, 198), Hit::PassThrough);
        assert_eq!(c(100, 100), Hit::Code(HTCAPTION));
        assert!(matches!(c(100, 3), Hit::Code(HTTOPLEFT | HTTOPRIGHT)));
        assert_eq!(c(150, 150), Hit::Code(HTCAPTION));
        assert_eq!(c(170, 170), Hit::Code(HTBOTTOMRIGHT));
        assert_eq!(c(30, 30), Hit::Code(HTTOPLEFT));
    }

    #[test]
    fn heart_notch_passes_through() {
        assert_eq!(
            hit_test(Shape::Heart, 200, 200, 100, 0, G),
            Hit::PassThrough
        );
        assert_eq!(
            hit_test(Shape::Heart, 200, 200, 100, 100, G),
            Hit::Code(HTCAPTION)
        );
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
