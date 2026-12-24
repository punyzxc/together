//! The two windows of a card.
//!
//! * **visual**: DirectComposition content (video, shadow, decor), larger than the video rect.
//!   Always `WS_EX_TRANSPARENT | WS_EX_LAYERED`, so it never receives input. Measured in S-01:
//!   both bits are needed for a DComp window to be click-through.
//! * **grip**: the exact video rect, owned by the visual window (so it stays directly above),
//!   layered with alpha 1 (invisible but hit-testable) and clipped to the shape with a window
//!   region, so clicks outside the shape reach other processes. It owns drag, resize, wheel,
//!   double and right click. Its rectangle is the card's `bounds()`.
//!
//! The procedures never borrow the overlay state (they may run inside its `SetWindowPos`
//! calls); they work on [`CardState`]. Only the modal move/size loop reaches the overlay, through
//! [`crate::host::modal_pump`].

use crate::aspect::{lock_aspect, Edge};
use crate::costume::Costume;
use crate::decor::{self, Decor};
use crate::geom;
use crate::host::{CardBounds, EventSink};
use crate::mask;
use crate::{CardLook, OverlayError, OverlayEvent, Result};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use together_core::layout::Rect;
use together_core::{CardId, Shape};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    DeleteObject, ExtCreateRegion, GetMonitorInfoW, GetStockObject, MonitorFromRect, SetWindowRgn,
    BLACK_BRUSH, HBRUSH, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL,
    MONITOR_FROM_FLAGS, RDH_RECTANGLES, RGNDATAHEADER,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Smallest card size in pixels.
pub const MIN_CARD_SIZE: i32 = 64;
/// Resize grip size at 96 DPI.
const GRIP_96DPI: i32 = 14;
/// Quiet time after the last wheel notch before `Moved` is reported.
const WHEEL_DEBOUNCE: Duration = Duration::from_millis(300);
/// Wake-up of the overlay thread while Windows runs its modal move/size loop.
const MODAL_TIMER: usize = 1;
const MODAL_TICK_MS: u32 = 15;

/// Host-wide placement settings, owned by the overlay thread.
pub(crate) struct Settings {
    pub snap: Cell<bool>,
    pub reserved_bottom: Cell<f32>,
    /// Grip windows of all cards (for card-to-card snapping).
    pub grips: RefCell<Vec<isize>>,
}

/// Keeps [`crate::host::modal_pump`] running while the thread sits in a modal loop.
fn start_modal_timer(hwnd: HWND) {
    // SAFETY: a timer on our own window, killed by `stop_modal_timer`.
    unsafe { SetTimer(Some(hwnd), MODAL_TIMER, MODAL_TICK_MS, None) };
}

fn stop_modal_timer(hwnd: HWND) {
    // SAFETY: harmless when no timer runs.
    let _ = unsafe { KillTimer(Some(hwnd), MODAL_TIMER) };
}

/// Per-card state shared by the overlay thread and the window procedures (same thread).
pub(crate) struct CardState {
    pub id: CardId,
    pub visual: Cell<HWND>,
    pub grip: Cell<HWND>,
    pub look: Cell<CardLook>,
    pub frame: RefCell<Option<Arc<Decor>>>,
    pub mask: RefCell<Option<Arc<Decor>>>,
    /// Things worn on the head need the same room around the video as a mask.
    pub costume: RefCell<Option<Arc<Costume>>>,
    /// Locked width / height for mouse resizing; 0 = free.
    pub aspect: Cell<f32>,
    pub settings: Rc<Settings>,
    events: EventSink,
    /// Inside the modal move/size loop: the rectangle when it began.
    loop_start: Cell<Option<Rect>>,
    /// Cursor offset from the card origin while moving (so snapping does not drift).
    grab: Cell<Option<(i32, i32)>>,
    wheel_pending: Cell<i32>,
    pub wheel_deadline: Cell<Option<Instant>>,
    region_key: Cell<Option<(i32, i32, Shape)>>,
    /// Whether the card was on a monitor when it last moved; parked cards stay parked.
    on_monitor: Cell<bool>,
}

fn rect_of(hwnd: HWND) -> Rect {
    let mut r = RECT::default();
    // SAFETY: out pointer is valid; a dead window leaves the zero rect.
    let _ = unsafe { GetWindowRect(hwnd, &mut r) };
    from_win(&r)
}

fn from_win(r: &RECT) -> Rect {
    Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
}

fn to_win(r: Rect) -> RECT {
    RECT {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    }
}

/// `(monitor, work area)` of `rect`; `None` when `flags` is `DEFAULTTONULL` and it is nowhere.
fn monitor_of(rect: Rect, flags: MONITOR_FROM_FLAGS) -> Option<(Rect, Rect)> {
    // SAFETY: valid rect pointer for the call.
    let m = unsafe { MonitorFromRect(&to_win(rect), flags) };
    if m.is_invalid() {
        return None;
    }
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: valid monitor handle and correctly sized out struct.
    unsafe { GetMonitorInfoW(m, &mut mi) }
        .as_bool()
        .then(|| (from_win(&mi.rcMonitor), from_win(&mi.rcWork)))
}

impl CardState {
    pub fn new(
        id: CardId,
        look: CardLook,
        settings: Rc<Settings>,
        events: EventSink,
    ) -> Rc<CardState> {
        Rc::new(CardState {
            id,
            visual: Cell::new(HWND::default()),
            grip: Cell::new(HWND::default()),
            look: Cell::new(look),
            frame: RefCell::new(None),
            mask: RefCell::new(None),
            costume: RefCell::new(None),
            aspect: Cell::new(0.0),
            settings,
            events,
            loop_start: Cell::new(None),
            grab: Cell::new(None),
            wheel_pending: Cell::new(0),
            wheel_deadline: Cell::new(None),
            region_key: Cell::new(None),
            on_monitor: Cell::new(false),
        })
    }

    /// The video rectangle (the grip window).
    pub fn video_rect(&self) -> Rect {
        rect_of(self.grip.get())
    }

    pub fn dpi_scale(&self) -> f32 {
        // SAFETY: plain query on our window.
        unsafe { GetDpiForWindow(self.grip.get()) }.max(96) as f32 / 96.0
    }

    pub fn margins(&self, video: (u32, u32)) -> [u32; 4] {
        let empty = self.costume.borrow().as_ref().map(|_| Decor::default());
        decor::margins(
            video,
            self.dpi_scale(),
            self.look.get().shadow,
            self.frame.borrow().as_deref(),
            self.mask.borrow().as_deref().or(empty.as_ref()),
        )
    }

    /// Positions the visual window around the grip and updates the grip region.
    pub fn sync(&self) {
        let v = self.video_rect();
        if v.w <= 0 || v.h <= 0 {
            return;
        }
        let [l, t, r, b] = self.margins((v.w as u32, v.h as u32)).map(|m| m as i32);
        // SAFETY: SetWindowPos on our own window without activation or z-order change.
        unsafe {
            let _ = SetWindowPos(
                self.visual.get(),
                None,
                v.x - l,
                v.y - t,
                v.w + l + r,
                v.h + t + b,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
            );
        }
        self.update_region(v.w, v.h);
    }

    fn update_region(&self, w: i32, h: i32) {
        let shape = self.look.get().shape;
        let key = (w, h, shape);
        if self.region_key.get() == Some(key) {
            return;
        }
        self.region_key.set(Some(key));
        let spans = mask::spans(shape, w, h);
        let header = std::mem::size_of::<RGNDATAHEADER>();
        let words = header / 4 + spans.len() * 4;
        // RGNDATA: header followed by RECTs, all 32-bit fields.
        let mut data = vec![0u32; words];
        data[0] = header as u32;
        data[1] = RDH_RECTANGLES;
        data[2] = spans.len() as u32;
        data[3] = (spans.len() * 16) as u32;
        data[6] = w as u32;
        data[7] = h as u32;
        for (i, &(y0, y1, x0, x1)) in spans.iter().enumerate() {
            let o = header / 4 + i * 4;
            data[o..o + 4].copy_from_slice(&[x0 as u32, y0 as u32, x1 as u32, y1 as u32]);
        }
        // SAFETY: `data` is a well-formed RGNDATA of the given byte size. On success the system
        // owns the region; otherwise it is deleted here.
        unsafe {
            let rgn = ExtCreateRegion(None, (words * 4) as u32, data.as_ptr().cast());
            if !rgn.is_invalid() && SetWindowRgn(self.grip.get(), Some(rgn), false) == 0 {
                let _ = DeleteObject(HGDIOBJ(rgn.0));
            }
        }
    }

    /// Moves/resizes the video rect (the visual window follows through the grip procedure).
    pub fn place(&self, pos: Option<(i32, i32)>, size: Option<(u32, u32)>) {
        let mut flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER;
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
            let _ = SetWindowPos(self.grip.get(), None, x, y, w as i32, h as i32, flags);
        }
    }

    /// Applies the reserved bottom area to a card that is on a monitor.
    pub fn apply_reserved(&self) {
        let v = self.video_rect();
        if let Some((monitor, _)) = monitor_of(v, MONITOR_DEFAULTTONULL) {
            let n = geom::keep_above_reserved(v, monitor, self.settings.reserved_bottom.get());
            if n != v {
                self.place(Some((n.x, n.y)), None);
            }
        }
    }

    fn emit_moved(&self) {
        let v = self.video_rect();
        self.events.emit(OverlayEvent::Moved {
            card: self.id,
            bounds: CardBounds {
                x: v.x,
                y: v.y,
                width: v.w.max(0) as u32,
                height: v.h.max(0) as u32,
            },
        });
    }

    /// Reports the end of a wheel resize once the wheel has been quiet.
    pub fn flush_wheel(&self, now: Instant) -> Option<Duration> {
        let due = self.wheel_deadline.get()?;
        if now < due {
            return Some(due - now);
        }
        self.wheel_deadline.set(None);
        self.emit_moved();
        None
    }

    fn wheel(&self, delta: i32) {
        // Precision touchpads send small deltas: collect at least a quarter notch.
        let total = self.wheel_pending.get() + delta;
        if total.abs() < 30 {
            self.wheel_pending.set(total);
            return;
        }
        self.wheel_pending.set(0);
        let v = self.video_rect();
        let work = monitor_of(v, MONITOR_DEFAULTTONEAREST).map(|(_, w)| w);
        let n = geom::wheel_resize(v, total as f32 / 120.0, MIN_CARD_SIZE, work);
        if (n.w, n.h) == (v.w, v.h) {
            return;
        }
        self.place(Some((n.x, n.y)), Some((n.w as u32, n.h as u32)));
        self.apply_reserved();
        self.wheel_deadline
            .set(Some(Instant::now() + WHEEL_DEBOUNCE));
    }

    /// Adjusts the rectangle proposed by the modal move loop (snapping, reserved area).
    fn moving(&self, proposed: &mut RECT) {
        let mut r = from_win(proposed);
        if let Some((dx, dy)) = self.grab.get() {
            let mut p = POINT::default();
            // SAFETY: valid out pointer.
            if unsafe { GetCursorPos(&mut p) }.is_ok() {
                (r.x, r.y) = (p.x - dx, p.y - dy);
            }
        }
        let monitor = monitor_of(r, MONITOR_DEFAULTTONULL);
        if self.settings.snap.get() {
            let own = self.grip.get().0 as isize;
            let others: Vec<Rect> = self
                .settings
                .grips
                .borrow()
                .iter()
                .filter(|&&g| g != own)
                .map(|&g| HWND(g as *mut _))
                // SAFETY: plain query; hidden (click-through) grips count, their card shows.
                .filter(|&g| {
                    unsafe { IsWindowVisible(GetWindow(g, GW_OWNER).unwrap_or(g)) }.as_bool()
                })
                .map(rect_of)
                .collect();
            r = geom::snap_card(r, &others, monitor.map(|m| m.1), self.dpi_scale());
        }
        if let Some((mon, _)) = monitor {
            r = geom::keep_above_reserved(r, mon, self.settings.reserved_bottom.get());
        }
        *proposed = to_win(r);
    }

    /// A monitor disappeared or the DPI changed: keep topmost and do not lose the card.
    fn keep_visible(&self) {
        reassert_topmost(self.visual.get());
        let v = self.video_rect();
        if self.on_monitor.get() && monitor_of(v, MONITOR_DEFAULTTONULL).is_none() {
            if let Some((_, work)) = monitor_of(v, MONITOR_DEFAULTTONEAREST) {
                let n = geom::fit_into(v, work);
                self.place(Some((n.x, n.y)), None);
            }
        }
        self.sync();
    }
}

/// Result of hit-testing a point on a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hit {
    /// Outside the visible shape.
    PassThrough,
    Code(u32),
}

/// Hit-test for point (`px`, `py`) inside a `w` x `h` card of `shape`. Rectangular shapes resize
/// from the corner squares; round shapes resize from the rim (quadrant picks the corner code);
/// the rest drags.
pub(crate) fn hit_test(shape: Shape, w: i32, h: i32, px: i32, py: i32, grip: i32) -> Hit {
    if !mask::contains(shape, w, h, px, py) {
        return Hit::PassThrough;
    }
    let rectangular = matches!(shape, Shape::Rect | Shape::Square | Shape::Rounded { .. });
    let (left, top, right, bottom);
    if rectangular {
        // A large corner radius cuts the corner off: widen the square so it stays reachable.
        let g = match shape {
            Shape::Rounded { radius } => {
                grip.max(radius.min(w.min(h) as f32 * 0.5) as i32 / 2 + grip / 2)
            }
            _ => grip,
        };
        (left, top) = (px < g, py < g);
        (right, bottom) = (w - px <= g, h - py <= g);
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

fn point_of(lp: LPARAM) -> (i32, i32) {
    (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32)
}

// SAFETY (contract): Windows calls this on the thread that created the window, with a valid `hwnd`
// and message parameters as documented for each message; pointers in `lp` are only dereferenced
// for the messages that define them (WM_GETMINMAXINFO, WM_SIZING, WM_MOVING, WM_WINDOWPOSCHANGED).
unsafe extern "system" fn grip_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: GWLP_USERDATA is either 0 or a pointer produced by Rc::into_raw on this thread.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const CardState;
    if ptr.is_null() {
        // SAFETY: default processing of the message.
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    // An own reference, so the state survives a destroy that happens during a modal loop.
    // SAFETY: the pointer holds one strong count until WM_NCDESTROY.
    let s = unsafe {
        Rc::increment_strong_count(ptr);
        Rc::from_raw(ptr)
    };
    match msg {
        WM_NCCALCSIZE if wp.0 != 0 => LRESULT(0), // client area = whole window (no frame)
        WM_NCHITTEST => {
            let (x, y) = point_of(lp);
            let r = s.video_rect();
            let grip = (GRIP_96DPI as f32 * s.dpi_scale()) as i32;
            match hit_test(s.look.get().shape, r.w, r.h, x - r.x, y - r.y, grip) {
                Hit::PassThrough => LRESULT(HTTRANSPARENT as isize),
                Hit::Code(c) => LRESULT(c as isize),
            }
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEWHEEL => {
            s.wheel(i32::from((wp.0 >> 16) as u16 as i16));
            LRESULT(0)
        }
        // The default would maximize the card.
        WM_NCLBUTTONDBLCLK => {
            s.events.emit(OverlayEvent::Activated { card: s.id });
            LRESULT(0)
        }
        WM_NCRBUTTONDOWN => LRESULT(0),
        WM_NCRBUTTONUP => {
            let (x, y) = point_of(lp);
            s.events
                .emit(OverlayEvent::ContextMenu { card: s.id, x, y });
            LRESULT(0)
        }
        WM_SYSCOMMAND if (wp.0 & 0xfff0) == SC_MAXIMIZE as usize => LRESULT(0),
        WM_NCLBUTTONDOWN => {
            // Above the other cards; never activates.
            reassert_topmost(s.visual.get());
            // Windows may already block here before the loop is entered.
            start_modal_timer(hwnd);
            // SAFETY: default processing starts the modal move/size loop.
            let result = unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
            stop_modal_timer(hwnd);
            result
        }
        WM_ENTERSIZEMOVE => {
            s.loop_start.set(Some(s.video_rect()));
            s.grab.set(None);
            let mut p = POINT::default();
            // SAFETY: valid out pointer.
            if unsafe { GetCursorPos(&mut p) }.is_ok() {
                let r = s.video_rect();
                s.grab.set(Some((p.x - r.x, p.y - r.y)));
            }
            start_modal_timer(hwnd);
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => {
            stop_modal_timer(hwnd);
            s.grab.set(None);
            if let Some(start) = s.loop_start.take() {
                s.apply_reserved();
                if s.video_rect() != start {
                    s.emit_moved();
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wp.0 == MODAL_TIMER => {
            crate::host::modal_pump();
            LRESULT(0)
        }
        WM_MOVING => {
            // SAFETY: for this message lParam points to a RECT we may modify.
            s.moving(unsafe { &mut *(lp.0 as *mut RECT) });
            LRESULT(1)
        }
        WM_SIZING => {
            let ratio = s.aspect.get();
            if ratio > 0.0 {
                // SAFETY: for WM_SIZING lParam points to a RECT we may modify.
                apply_aspect(unsafe { &mut *(lp.0 as *mut RECT) }, wp.0 as u32, ratio);
                return LRESULT(1);
            }
            LRESULT(0)
        }
        WM_WINDOWPOSCHANGED => {
            // SAFETY: for this message lParam points to a WINDOWPOS.
            let flags = unsafe { (*(lp.0 as *const WINDOWPOS)).flags };
            if !flags.contains(SWP_NOMOVE) || !flags.contains(SWP_NOSIZE) {
                s.on_monitor
                    .set(monitor_of(s.video_rect(), MONITOR_DEFAULTTONULL).is_some());
                s.sync();
                if s.loop_start.get().is_some() {
                    crate::host::modal_pump();
                }
            }
            LRESULT(0)
        }
        // R-08 only suggests re-asserting z-order on display changes; there is no periodic
        // re-raising.
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            s.keep_visible();
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let mm = lp.0 as *mut MINMAXINFO;
            // SAFETY: for this message lParam points to a MINMAXINFO.
            unsafe {
                (*mm).ptMinTrackSize.x = MIN_CARD_SIZE;
                (*mm).ptMinTrackSize.y = MIN_CARD_SIZE;
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            // SAFETY: releases the reference leaked at creation; the pointer is cleared first.
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Rc::from_raw(ptr));
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
        // SAFETY: default processing of the message.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

// SAFETY (contract): as for any window procedure; no pointers are dereferenced.
unsafe extern "system" fn visual_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        // SAFETY: default processing of the message.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// UTF-16 names of the two window classes.
pub(crate) struct Classes {
    visual: Vec<u16>,
    grip: Vec<u16>,
}

pub(crate) fn register_classes(name: &str) -> Result<Classes> {
    let classes = Classes {
        visual: wide(&format!("{name}Visual")),
        grip: wide(&format!("{name}Grip")),
    };
    // SAFETY: standard class registration; the names outlive the calls; the stock brush is
    // never deleted.
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let visual = WNDCLASSW {
            lpfnWndProc: Some(visual_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(classes.visual.as_ptr()),
            ..Default::default()
        };
        let grip = WNDCLASSW {
            lpfnWndProc: Some(grip_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(classes.grip.as_ptr()),
            hCursor: LoadCursorW(None, IDC_SIZEALL)?,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            ..Default::default()
        };
        if RegisterClassW(&visual) == 0 || RegisterClassW(&grip) == 0 {
            return Err(OverlayError::Windows(windows::core::Error::from_thread()));
        }
    }
    Ok(classes)
}

pub(crate) fn unregister_classes(classes: &Classes) {
    for cls in [&classes.visual, &classes.grip] {
        // SAFETY: called after all windows of the class are destroyed.
        unsafe {
            if let Ok(h) = GetModuleHandleW(None) {
                let _ = UnregisterClassW(PCWSTR(cls.as_ptr()), Some(h.into()));
            }
        }
    }
}

/// Creates both (still hidden) windows of a card and stores them in `state`.
pub(crate) fn create_card_windows(
    cls: &Classes,
    state: &Rc<CardState>,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
) -> Result<()> {
    let common = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED;
    // SAFETY: standard window creation; the Rc leaked into GWLP_USERDATA is reclaimed in
    // WM_NCDESTROY.
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let visual = CreateWindowExW(
            common | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT,
            PCWSTR(cls.visual.as_ptr()),
            PCWSTR::null(),
            WS_POPUP,
            x,
            y,
            w as i32,
            h as i32,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;
        state.visual.set(visual);
        let _ = SetLayeredWindowAttributes(visual, COLORREF(0), 255, LWA_ALPHA);
        // WS_THICKFRAME gives the system sizing behaviour; WM_NCCALCSIZE removes the frame.
        let grip = CreateWindowExW(
            common,
            PCWSTR(cls.grip.as_ptr()),
            PCWSTR::null(),
            WS_POPUP | WS_THICKFRAME,
            x,
            y,
            w as i32,
            h as i32,
            Some(visual),
            None,
            Some(hinst.into()),
            None,
        );
        let grip = match grip {
            Ok(g) => g,
            Err(e) => {
                let _ = DestroyWindow(visual);
                return Err(e.into());
            }
        };
        state.grip.set(grip);
        let _ = SetLayeredWindowAttributes(grip, COLORREF(0), 1, LWA_ALPHA);
        SetWindowLongPtrW(grip, GWLP_USERDATA, Rc::into_raw(state.clone()) as isize);
        state.settings.grips.borrow_mut().push(grip.0 as isize);
        for hwnd in [visual, grip] {
            strip_dwm_decoration(hwnd);
        }
        // Apply the new non-client calculation, then place the pair.
        let _ = SetWindowPos(
            grip,
            None,
            x,
            y,
            w as i32,
            h as i32,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
        );
        // R-08: explicit topmost placement without activation on creation.
        reassert_topmost(visual);
    }
    state.sync();
    // The call above may not report a move, so this is set explicitly.
    state
        .on_monitor
        .set(monitor_of(state.video_rect(), MONITOR_DEFAULTTONULL).is_some());
    Ok(())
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

/// Shows/hides the pair: the grip is hidden while the card is click-through.
pub(crate) fn show(state: &CardState, visible: bool, click_through: bool) {
    let cmd = |on: bool| if on { SW_SHOWNOACTIVATE } else { SW_HIDE };
    // SAFETY: ShowWindow on our own windows.
    unsafe {
        let _ = ShowWindow(state.visual.get(), cmd(visible));
        let _ = ShowWindow(state.grip.get(), cmd(visible && !click_through));
    }
}

/// Re-asserts topmost without activating, moving or resizing. The owned grip follows.
pub(crate) fn reassert_topmost(visual: HWND) {
    // SAFETY: SetWindowPos on our own window.
    unsafe {
        let _ = SetWindowPos(
            visual,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// Best-effort exclusion of one window from screen capture (R-09): applies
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

pub(crate) fn destroy(state: &CardState) {
    let grip = state.grip.get();
    state
        .settings
        .grips
        .borrow_mut()
        .retain(|&g| g != grip.0 as isize);
    // SAFETY: must run on the thread that created the windows (the overlay thread).
    unsafe {
        let _ = DestroyWindow(grip);
        let _ = DestroyWindow(state.visual.get());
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
    fn strongly_rounded_corners_still_resize() {
        let s = Shape::Rounded { radius: 60.0 };
        assert_eq!(hit_test(s, 300, 200, 20, 20, G), Hit::Code(HTTOPLEFT));
        assert_eq!(hit_test(s, 300, 200, 150, 100, G), Hit::Code(HTCAPTION));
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
