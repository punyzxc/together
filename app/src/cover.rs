//! Is a window hidden behind others, and which window does the user turn to? Only looks; no
//! window is ever moved.

use windows::core::BOOL;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgnIndirect, DeleteObject, EnumDisplayMonitors, GetMonitorInfoW,
    MonitorFromWindow, COMPLEXREGION, HDC, HMONITOR, HRGN, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    NULLREGION, RGN_DIFF, RGN_OR,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::*;

/// The monitors as rectangles.
pub fn screens() -> Vec<RECT> {
    unsafe extern "system" fn add(_: HMONITOR, _: HDC, r: *mut RECT, out: LPARAM) -> BOOL {
        // SAFETY: Windows passes a valid rectangle and our own pointer.
        unsafe { (*(out.0 as *mut Vec<RECT>)).push(*r) };
        true.into()
    }
    let mut out: Vec<RECT> = Vec::new();
    // SAFETY: the callback only runs during the call, while `out` lives.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM(&raw mut out as isize)) };
    out
}

fn overlap(a: &RECT, b: &RECT) -> i64 {
    let w = a.right.min(b.right) - a.left.max(b.left);
    let h = a.bottom.min(b.bottom) - a.top.max(b.top);
    i64::from(w.max(0)) * i64::from(h.max(0))
}

/// Where a window is, and the part of it that is drawn (without its invisible borders).
fn places(hwnd: HWND) -> Option<(RECT, RECT)> {
    let (mut whole, mut drawn) = (RECT::default(), RECT::default());
    // SAFETY: queries with valid out pointers; a dead window gives errors.
    unsafe {
        GetWindowRect(hwnd, &mut whole).ok()?;
        let size = size_of::<RECT>() as u32;
        let out = (&raw mut drawn).cast();
        if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, out, size).is_err() {
            drawn = whole;
        }
    }
    (drawn.right > drawn.left && drawn.bottom > drawn.top).then_some((whole, drawn))
}

/// Windows in front of `hwnd` that hide what is behind them.
struct Front {
    stop: HWND,
    solid: Vec<(HWND, RECT)>,
    reached: bool,
}

unsafe extern "system" fn in_front(hwnd: HWND, out: LPARAM) -> BOOL {
    // SAFETY: our own pointer; everything else is a query on a window handle.
    unsafe {
        let front = &mut *(out.0 as *mut Front);
        if hwnd == front.stop {
            front.reached = true;
            return false.into();
        }
        let style = WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32);
        if !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || style.contains(WS_EX_TRANSPARENT)
        {
            return true.into();
        }
        let mut cloaked = 0u32;
        let ask = (&raw mut cloaked).cast();
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, ask, 4);
        if cloaked != 0 {
            return true.into();
        }
        if style.contains(WS_EX_LAYERED) {
            let (mut key, mut alpha) = (COLORREF(0), 0u8);
            let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
            let known = GetLayeredWindowAttributes(
                hwnd,
                Some(&mut key),
                Some(&mut alpha),
                Some(&mut flags),
            );
            // Without attributes every pixel has its own transparency.
            if known.is_err() || flags.contains(LWA_COLORKEY) || alpha < 255 {
                return true.into();
            }
        }
        if let Some((_, drawn)) = places(hwnd) {
            front.solid.push((hwnd, drawn));
        }
        true.into()
    }
}

/// Is every visible pixel of the window behind other windows? False for a minimized or hidden
/// one and for the window the user works in.
pub fn covered(hwnd: isize, screens: &[RECT]) -> bool {
    let hwnd = HWND(hwnd as *mut _);
    // SAFETY: queries on window handles; the regions are deleted below.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || GetForegroundWindow() == hwnd
        {
            return false;
        }
        let Some((_, drawn)) = places(hwnd) else {
            return false;
        };
        let mut front = Front {
            stop: hwnd,
            solid: Vec::new(),
            reached: false,
        };
        let _ = EnumWindows(Some(in_front), LPARAM(&raw mut front as isize));
        if !front.reached {
            return false; // gone meanwhile
        }
        let rest: HRGN = CreateRectRgnIndirect(&RECT::default());
        for s in screens {
            let part = RECT {
                left: drawn.left.max(s.left),
                top: drawn.top.max(s.top),
                right: drawn.right.min(s.right),
                bottom: drawn.bottom.min(s.bottom),
            };
            if part.left < part.right && part.top < part.bottom {
                let r = CreateRectRgnIndirect(&part);
                CombineRgn(Some(rest), Some(rest), Some(r), RGN_OR);
                let _ = DeleteObject(r.into());
            }
        }
        // A window outside every screen counts as covered: it is not drawn either.
        let mut left = NULLREGION;
        if screens.iter().any(|s| overlap(s, &drawn) > 0) {
            left = COMPLEXREGION;
        }
        for (_, s) in &front.solid {
            let r = CreateRectRgnIndirect(s);
            left = CombineRgn(Some(rest), Some(rest), Some(r), RGN_DIFF);
            let _ = DeleteObject(r.into());
        }
        let _ = DeleteObject(rest.into());
        left == NULLREGION
    }
}

/// Parts of Windows that may fill the screen for a moment and need it for themselves.
const SYSTEM: [&str; 8] = [
    "explorer.exe",
    "lockapp.exe",
    "logonui.exe",
    "screenclippinghost.exe",
    "searchhost.exe",
    "shellexperiencehost.exe",
    "snippingtool.exe",
    "startmenuexperiencehost.exe",
];

/// The file name is only compared, never kept.
fn is_system(hwnd: HWND) -> bool {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let mut pid = 0;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: queries with valid buffers; the handle is closed.
    let read = unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let text = PWSTR(buf.as_mut_ptr());
        let read = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, text, &mut len);
        let _ = CloseHandle(p);
        read
    };
    if read.is_err() {
        return false;
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]).to_lowercase();
    let name = path.rsplit('\\').next().unwrap_or("");
    SYSTEM.contains(&name)
}

fn fills(r: &RECT, screen: &RECT) -> bool {
    r.left <= screen.left
        && r.top <= screen.top
        && r.right >= screen.right
        && r.bottom >= screen.bottom
}

/// Is a window that fills a whole screen in front of this card? Smaller ones do not count: a
/// message or a menu may be on top of a card.
pub fn under_full_screen(card: isize, screens: &[RECT]) -> bool {
    let card = HWND(card as *mut _);
    let mut front = Front {
        stop: card,
        solid: Vec::new(),
        reached: false,
    };
    // SAFETY: the callback only runs during the call, while `front` lives.
    let _ = unsafe { EnumWindows(Some(in_front), LPARAM(&raw mut front as isize)) };
    let Some((_, place)) = places(card).filter(|_| front.reached) else {
        return false;
    };
    let mine = |s: &&RECT| overlap(s, &place) > 0;
    let over = |r: &RECT| screens.iter().filter(mine).any(|s| fills(r, s));
    front.solid.iter().any(|(h, r)| over(r) && !is_system(*h))
}

/// Does this window fill the monitor it is on?
fn fills_monitor(hwnd: HWND) -> bool {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: queries with a valid out pointer.
    let known = unsafe {
        let m = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(m, &mut info).as_bool()
    };
    known && places(hwnd).is_some_and(|(_, drawn)| fills(&drawn, &info.rcMonitor))
}

/// Reports every window the user turns to, and when that window begins to fill the screen.
/// Dropping it ends the thread.
pub struct FrontWatcher {
    thread: u32,
    join: Option<std::thread::JoinHandle<()>>,
}

type Tell = Box<dyn Fn(isize) + Send>;

thread_local! {
    static TELL: std::cell::RefCell<Option<Tell>> = const { std::cell::RefCell::new(None) };
}

unsafe extern "system" fn on_front(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    tell(hwnd);
    follow(hwnd);
}

fn tell(hwnd: HWND) {
    TELL.with(|t| {
        if let Some(tell) = t.borrow().as_ref() {
            tell(hwnd.0 as isize);
        }
    });
}

/// The window in front, the hook on its thread, and whether it filled the screen just now.
struct Followed {
    hwnd: HWND,
    hook: HWINEVENTHOOK,
    full: bool,
}

thread_local! {
    static FOLLOWED: std::cell::RefCell<Option<Followed>> =
        const { std::cell::RefCell::new(None) };
}

/// Listens to the moves of this one window. Those of all windows would come with every move of
/// the mouse, and that is no work to do during a game.
fn follow(hwnd: HWND) {
    let full = fills_monitor(hwnd);
    // SAFETY: an out-of-context hook on the thread that owns the window; the old one goes.
    let hook = unsafe {
        let mut pid = 0;
        let thread = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if thread == 0 {
            HWINEVENTHOOK::default() // zero would mean every thread
        } else {
            SetWinEventHook(
                EVENT_OBJECT_LOCATIONCHANGE,
                EVENT_OBJECT_LOCATIONCHANGE,
                None,
                Some(on_move),
                pid,
                thread,
                WINEVENT_OUTOFCONTEXT,
            )
        }
    };
    let new = (!hook.is_invalid()).then_some(Followed { hwnd, hook, full });
    leave(FOLLOWED.with(|f| f.replace(new)));
}

fn leave(old: Option<Followed>) {
    if let Some(old) = old {
        // SAFETY: a hook of this thread.
        let _ = unsafe { UnhookWinEvent(old.hook) };
    }
}

unsafe extern "system" fn on_move(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object != OBJID_WINDOW.0 || child != 0 {
        return;
    }
    let begins = FOLLOWED.with(|f| {
        let mut f = f.borrow_mut();
        let Some(f) = f.as_mut().filter(|f| f.hwnd == hwnd) else {
            return false;
        };
        let was = std::mem::replace(&mut f.full, fills_monitor(hwnd));
        f.full && !was
    });
    if begins {
        tell(hwnd);
    }
}

impl FrontWatcher {
    pub fn start(tell: Tell) -> Option<FrontWatcher> {
        use windows::Win32::System::Threading::GetCurrentThreadId;
        let (tx, rx) = std::sync::mpsc::channel();
        let join = std::thread::Builder::new()
            .name("together-front".into())
            .spawn(move || {
                TELL.with(|t| *t.borrow_mut() = Some(tell));
                let mut msg = MSG::default();
                // SAFETY: an out-of-context hook delivers to this thread's message loop; the
                // peek creates the queue before the thread id is handed out.
                unsafe {
                    let _ = PeekMessageW(&mut msg, None, WM_QUIT, WM_QUIT, PM_NOREMOVE);
                    let hook = SetWinEventHook(
                        EVENT_SYSTEM_FOREGROUND,
                        EVENT_SYSTEM_FOREGROUND,
                        None,
                        Some(on_front),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT,
                    );
                    let _ = tx.send((!hook.is_invalid()).then(|| GetCurrentThreadId()));
                    if hook.is_invalid() {
                        return;
                    }
                    follow(GetForegroundWindow());
                    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                        DispatchMessageW(&msg);
                    }
                    let _ = UnhookWinEvent(hook);
                    leave(FOLLOWED.with(|f| f.take()));
                }
            })
            .ok()?;
        match rx.recv() {
            Ok(Some(thread)) => Some(FrontWatcher {
                thread,
                join: Some(join),
            }),
            _ => {
                let _ = join.join();
                None
            }
        }
    }
}

impl Drop for FrontWatcher {
    fn drop(&mut self) {
        use windows::Win32::Foundation::WPARAM;
        // SAFETY: the queue of the thread exists.
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}
