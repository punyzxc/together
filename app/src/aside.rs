//! Keeps a covered call alive.
//!
//! Call applications stop drawing once other windows cover theirs completely, which is exactly
//! what a film or a game does. A window of which two pixels can be seen keeps drawing. So while
//! the call window is covered it is moved into a corner of the screen, on top, with two by two
//! pixels showing. When the user turns to it, it goes back to where it was.
//!
//! This is ordinary window placement, as a window manager does it. The old place is noted on the
//! window itself (a window property), so it is not lost if Together ends unexpectedly.

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HANDLE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgnIndirect, DeleteObject, EnumDisplayMonitors, COMPLEXREGION, HDC,
    HMONITOR, HRGN, NULLREGION, RGN_DIFF, RGN_OR,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Side of the corner that stays on the screen.
const CORNER: i32 = 2;
/// Name of the note on a moved window.
const NOTE: PCWSTR = w!("Together.Home");
/// Keeps the parts of the note positive.
const BASE: i64 = 1 << 24;
const TOP_FLAG: i64 = 1 << 62;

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
    solid: Vec<RECT>,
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
            front.solid.push(drawn);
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
        for s in &front.solid {
            let r = CreateRectRgnIndirect(s);
            left = CombineRgn(Some(rest), Some(rest), Some(r), RGN_DIFF);
            let _ = DeleteObject(r.into());
        }
        let _ = DeleteObject(rest.into());
        left == NULLREGION
    }
}

fn is_topmost(hwnd: HWND) -> bool {
    // SAFETY: a query.
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    WINDOW_EX_STYLE(style as u32).contains(WS_EX_TOPMOST)
}

/// Moves a window without resizing, activating or waiting for it.
fn place(hwnd: HWND, after: HWND, at: (i32, i32)) -> bool {
    let flags = SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS | SWP_NOOWNERZORDER;
    // SAFETY: plain window placement; fails harmlessly for a dead window.
    unsafe { SetWindowPos(hwnd, Some(after), at.0, at.1, 0, 0, flags) }.is_ok()
}

fn note(at: (i32, i32), topmost: bool) -> isize {
    let (x, y) = (i64::from(at.0) + BASE, i64::from(at.1) + BASE);
    ((x << 32) | y | if topmost { TOP_FLAG } else { 0 }) as isize
}

fn read_note(v: isize) -> ((i32, i32), bool) {
    let v = v as i64;
    let x = ((v & !TOP_FLAG) >> 32) - BASE;
    let y = (v & 0xFFFF_FFFF) - BASE;
    ((x as i32, y as i32), v & TOP_FLAG != 0)
}

/// Puts a window with a note back. `front`: the user turned to it.
fn bring_back(hwnd: HWND, front: bool) {
    // SAFETY: the note is a number, nothing is dereferenced.
    let v = unsafe { GetPropW(hwnd, NOTE) }.0 as isize;
    if v == 0 {
        return;
    }
    let (home, topmost) = read_note(v);
    // SAFETY: queries and a placement of a window handle; a dead window gives errors.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            // Moving a minimized window has no effect: change where it will open.
            let mut p = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            if GetWindowPlacement(hwnd, &mut p).is_ok() && !p.flags.contains(WPF_RESTORETOMAXIMIZED)
            {
                let r = &mut p.rcNormalPosition;
                (r.right, r.bottom) = (home.0 + r.right - r.left, home.1 + r.bottom - r.top);
                (r.left, r.top) = home;
                p.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
                let _ = SetWindowPlacement(hwnd, &p);
            }
        }
    }
    if !topmost {
        unpin(hwnd);
    }
    let after = match (topmost, front) {
        (true, _) => HWND_TOPMOST,
        (_, true) => HWND_NOTOPMOST,
        // Behind everything: nothing the user looks at is covered.
        _ => HWND_BOTTOM,
    };
    if place(hwnd, after, home) {
        // SAFETY: removes our own note.
        let _ = unsafe { RemovePropW(hwnd, NOTE) };
    }
}

/// Leaves a window where somebody else put it, but not on top of everything.
fn let_go(hwnd: HWND) {
    // SAFETY: reads and removes our own note.
    let v = unsafe { GetPropW(hwnd, NOTE) }.0 as isize;
    if v != 0 && !read_note(v).1 {
        unpin(hwnd);
    }
    // SAFETY: as above.
    let _ = unsafe { RemovePropW(hwnd, NOTE) };
}

/// Takes "always on top" away and changes nothing else. Also works while the window is
/// minimized, when moving it to the bottom is ignored.
fn unpin(hwnd: HWND) {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS | SWP_NOOWNERZORDER;
    // SAFETY: plain window placement; fails harmlessly for a dead window.
    let _ = unsafe { SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags) };
}

/// Puts back what an earlier run left in the corner.
pub fn recover() {
    unsafe extern "system" fn each(hwnd: HWND, _: LPARAM) -> BOOL {
        bring_back(hwnd, false);
        true.into()
    }
    // SAFETY: the callback has no state.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(0)) };
}

/// A window that waits in the corner. Dropping it puts the window back behind the others.
pub struct Aside {
    hwnd: isize,
    /// Where it was put; `None` until it arrived there.
    corner: (i32, i32),
    arrived: bool,
    /// The window is no longer ours to move.
    released: bool,
}

impl Aside {
    /// Moves the window into a corner of its screen, or of another one if that one has a
    /// neighbour there.
    pub fn start(hwnd: isize, screens: &[RECT]) -> Option<Aside> {
        let window = HWND(hwnd as *mut _);
        let (whole, drawn) = places(window)?;
        let (w, h) = (drawn.right - drawn.left, drawn.bottom - drawn.top);
        let mut order: Vec<&RECT> = screens.iter().collect();
        order.sort_by_key(|s| std::cmp::Reverse(overlap(s, &drawn)));
        let spots = order.into_iter().flat_map(|s| {
            let (right, left) = (s.right - CORNER, s.left + CORNER - w);
            let (bottom, top) = (s.bottom - CORNER, s.top + CORNER - h);
            [(right, bottom), (left, bottom), (right, top), (left, top)]
        });
        let seen = |&(x, y): &(i32, i32)| -> i64 {
            let r = RECT {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            };
            screens.iter().map(|s| overlap(s, &r)).sum()
        };
        let spot = spots.min_by_key(seen)?;
        // More would be in the way of what covers the call.
        if seen(&spot) > 4 * i64::from(CORNER * CORNER) {
            return None;
        }
        let corner = (
            spot.0 - (drawn.left - whole.left),
            spot.1 - (drawn.top - whole.top),
        );
        let home = note((whole.left, whole.top), is_topmost(window));
        // SAFETY: a note on the window; removed when it goes back or closes.
        unsafe { SetPropW(window, NOTE, Some(HANDLE(home as *mut _))) }.ok()?;
        if !place(window, HWND_TOPMOST, corner) {
            let_go(window);
            return None;
        }
        Some(Aside {
            hwnd,
            corner,
            arrived: false,
            released: false,
        })
    }

    pub fn hwnd(&self) -> isize {
        self.hwnd
    }

    /// Checks on the window. False once somebody else moved it: then it is left alone.
    pub fn keep(&mut self, screens: &[RECT]) -> bool {
        let window = HWND(self.hwnd as *mut _);
        // SAFETY: a query. Opened again, the window comes to the front and goes back.
        if unsafe { IsIconic(window) }.as_bool() {
            return true;
        }
        let Some((whole, _)) = places(window) else {
            self.released = true;
            return false;
        };
        if (whole.left, whole.top) == self.corner {
            self.arrived = true;
        } else if self.arrived {
            let_go(window);
            self.released = true;
            return false;
        }
        if covered(self.hwnd, screens) {
            place(window, HWND_TOPMOST, self.corner);
        }
        true
    }

    /// The user turned to the window: back to its place, in front.
    pub fn to_front(mut self) {
        self.released = true;
        bring_back(HWND(self.hwnd as *mut _), true);
    }
}

impl Drop for Aside {
    fn drop(&mut self) {
        if !self.released {
            bring_back(HWND(self.hwnd as *mut _), false);
        }
    }
}

/// Reports every window the user turns to. Dropping it ends the thread.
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
    TELL.with(|t| {
        if let Some(tell) = t.borrow().as_ref() {
            tell(hwnd.0 as isize);
        }
    });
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
                    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                        DispatchMessageW(&msg);
                    }
                    let _ = UnhookWinEvent(hook);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_note_keeps_the_place() {
        for at in [(0, 0), (-8, -8), (1910, -1200), (-3840, 2160)] {
            for topmost in [false, true] {
                let v = note(at, topmost);
                assert_ne!(v, 0);
                assert_eq!(read_note(v), (at, topmost));
            }
        }
    }
}
