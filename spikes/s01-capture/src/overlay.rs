//! Borderless always-on-top card windows shared by the wgc and dwm modes:
//! hit-testing (drag / corner resize), click-through toggling, hotkey.
use crate::util::*;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

/// State shared between the window procedure (UI thread) and the owner of the card.
pub struct CardShared {
    pub w: AtomicU32,
    pub h: AtomicU32,
    pub dirty: AtomicBool,
}

pub struct CardWindow {
    pub hwnd: HWND,
    pub shared: Arc<CardShared>,
}

// SAFETY: HWND is only a handle value; Win32 calls on it are valid from any thread.
unsafe impl Send for CardWindow {}

const GRIP: i32 = 16;

unsafe extern "system" fn card_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: GWLP_USERDATA holds a pointer from Arc::into_raw (set in create_card), or 0 before that.
    let sh = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const CardShared;
    match msg {
        WM_NCHITTEST => {
            let x = (lp.0 & 0xffff) as i16 as i32;
            let y = ((lp.0 >> 16) & 0xffff) as i16 as i32;
            let r = window_rect(hwnd);
            let (l, t, rr, b) = (x - r.left < GRIP, y - r.top < GRIP, r.right - x <= GRIP, r.bottom - y <= GRIP);
            let ht = match (l, t, rr, b) {
                (true, true, _, _) => HTTOPLEFT,
                (_, true, true, _) => HTTOPRIGHT,
                (true, _, _, true) => HTBOTTOMLEFT,
                (_, _, true, true) => HTBOTTOMRIGHT,
                _ => HTCAPTION,
            };
            LRESULT(ht as isize)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_GETMINMAXINFO => {
            let mm = lp.0 as *mut MINMAXINFO;
            // SAFETY: lParam points to a MINMAXINFO for this message.
            unsafe { (*mm).ptMinTrackSize = POINT { x: 64, y: 64 } };
            LRESULT(0)
        }
        WM_SIZE if !sh.is_null() => {
            let w = (lp.0 & 0xffff) as u32;
            let h = ((lp.0 >> 16) & 0xffff) as u32;
            // SAFETY: sh is live until WM_NCDESTROY.
            let sh = unsafe { &*sh };
            sh.w.store(w, Ordering::SeqCst);
            sh.h.store(h, Ordering::SeqCst);
            sh.dirty.store(true, Ordering::SeqCst);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            if !sh.is_null() {
                // SAFETY: reclaims the Arc leaked in create_card; pointer cleared right after.
                unsafe {
                    drop(Arc::from_raw(sh));
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

pub fn create_card(class: &str, no_redirection: bool, x: i32, y: i32, w: i32, h: i32) -> CardWindow {
    let cls = wide(class);
    let shared = Arc::new(CardShared { w: AtomicU32::new(w as u32), h: AtomicU32::new(h as u32), dirty: AtomicBool::new(false) });
    // SAFETY: standard window class/creation; userdata pointer is released in WM_NCDESTROY.
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap();
        let wc = WNDCLASSW { lpfnWndProc: Some(card_proc), hInstance: hinst.into(), lpszClassName: pcw(&cls), hCursor: LoadCursorW(None, IDC_SIZEALL).unwrap(), ..Default::default() };
        RegisterClassW(&wc);
        let mut ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        if no_redirection {
            ex |= WS_EX_NOREDIRECTIONBITMAP;
        }
        let name = wide("S01 card");
        let hwnd = CreateWindowExW(ex, pcw(&cls), pcw(&name), WS_POPUP, x, y, w, h, None, None, Some(hinst.into()), None).unwrap();
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Arc::into_raw(shared.clone()) as isize);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        shared.dirty.store(false, Ordering::SeqCst);
        CardWindow { hwnd, shared }
    }
}

/// Click-through on/off. `layered` adds WS_EX_LAYERED besides WS_EX_TRANSPARENT.
pub fn set_click_through(hwnd: HWND, on: bool, layered: bool) {
    // SAFETY: style manipulation of our own window.
    unsafe {
        let mut ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let bits = WS_EX_TRANSPARENT.0 | if layered { WS_EX_LAYERED.0 } else { 0 };
        if on {
            ex |= bits;
        } else {
            ex &= !(WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0);
        }
        SetWindowLongW(hwnd, GWL_EXSTYLE, ex as i32);
        if on && layered {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        }
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    }
}

pub fn class_name_w(s: &str) -> PCWSTR {
    // leaked on purpose: tiny, process lifetime
    PCWSTR(Box::leak(wide(s).into_boxed_slice()).as_ptr())
}
