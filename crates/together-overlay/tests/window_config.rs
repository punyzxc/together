//! Card window configuration (T-69): styles, activation, z-order policy and capture exclusion.
//! Everything is off-screen and non-activating: the card windows are created beyond the right
//! edge of the virtual screen, nothing is captured and no foreground change is tolerated.

use std::time::{Duration, Instant};
use together_core::{Border, RegionRect, Shape};
use together_overlay::{CardConfig, CardHandle, FpsCap, OverlayEvent, OverlayHost};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, GetWindowDisplayAffinity, GetWindowLongPtrW,
    GetWindowRect, IsWindowVisible, SendMessageW, GWL_EXSTYLE, GWL_STYLE, MA_NOACTIVATE,
    SM_CXVIRTUALSCREEN, SM_XVIRTUALSCREEN, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOW_LONG_PTR_INDEX,
    WM_MOUSEACTIVATE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const CARD: (u32, u32) = (96, 64);

fn device() -> Option<ID3D11Device> {
    // SAFETY: process-wide DPI mode, set before any window exists (a repeat call is harmless).
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let mut dev = None;
    // SAFETY: valid out slot.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            None,
        )
        .ok()?;
    }
    dev
}

/// Field order matters: the card is destroyed before the host goes away.
struct Rig {
    card: CardHandle,
    host: OverlayHost,
}

/// None only when there is no hardware D3D11 device (the caller prints SKIPPED). Every other
/// failure (host start, card creation) fails the test.
fn rig(click_through: bool, exclude: bool) -> Option<Rig> {
    let host = OverlayHost::new(device()?).expect("overlay host must start with a device");
    if !exclude {
        assert_eq!(host.set_exclude_from_capture_all(false).ok(), Some(0));
    }
    let slot = host.frame_slot();
    // SAFETY: GetSystemMetrics has no preconditions.
    let right =
        unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    let pos = (right + 2000, 100);
    let card = host
        .create_card(CardConfig {
            position: pos,
            size: CARD,
            region: RegionRect::FULL,
            shape: Shape::Rect,
            border: Border::NONE,
            fps: FpsCap::F30,
            aspect_lock: false,
            click_through,
            visible: true,
            frames: slot,
        })
        .expect("card creation must succeed");
    let mut r = RECT::default();
    // SAFETY: valid window and out pointer.
    unsafe {
        let _ = GetWindowRect(card.hwnd(), &mut r);
    }
    assert!(r.left >= right, "card window ended up on-screen");
    Some(Rig { card, host })
}

fn style_of(hwnd: HWND, index: WINDOW_LONG_PTR_INDEX) -> u32 {
    // SAFETY: plain query on our window.
    unsafe { GetWindowLongPtrW(hwnd, index) as u32 }
}

fn ex_style(r: &Rig) -> u32 {
    style_of(r.card.hwnd(), GWL_EXSTYLE)
}

/// The affinity of both card windows; they must agree.
fn affinity(r: &Rig) -> Result<u32, ()> {
    let of = |hwnd| {
        let mut a = 0u32;
        // SAFETY: valid window and out pointer.
        unsafe { GetWindowDisplayAffinity(hwnd, &mut a) }
            .map(|()| a)
            .map_err(|_| ())
    };
    let (grip, visual) = (of(r.card.hwnd())?, of(r.card.visual_hwnd())?);
    assert_eq!(grip, visual, "grip and visual affinity differ");
    Ok(visual)
}

/// Polls for an overlay event matching `pred` (other events are skipped).
fn wait_event(r: &Rig, pred: impl Fn(&OverlayEvent) -> bool) -> bool {
    next_event(r, pred).is_some()
}

fn next_event(r: &Rig, pred: impl Fn(&OverlayEvent) -> bool) -> Option<OverlayEvent> {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(5) {
        match r.host.try_recv_event() {
            Some(ev) if pred(&ev) => return Some(ev),
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    None
}

fn applied(excluded: bool) -> impl Fn(&OverlayEvent) -> bool {
    move |e| matches!(e, OverlayEvent::CaptureExclusionApplied { excluded: x, .. } if *x == excluded)
}

macro_rules! rig_or_skip {
    ($($arg:expr),*) => {
        match rig($($arg),*) {
            Some(r) => r,
            None => {
                eprintln!("SKIPPED: no usable GPU or overlay host");
                return;
            }
        }
    };
}

#[test]
fn card_styles_are_popup_toolwindow_noactivate_topmost() {
    let r = rig_or_skip!(false, true);
    for hwnd in [r.card.hwnd(), r.card.visual_hwnd()] {
        let (s, ex) = (style_of(hwnd, GWL_STYLE), style_of(hwnd, GWL_EXSTYLE));
        assert_ne!(s & WS_POPUP.0, 0, "WS_POPUP");
        assert_ne!(ex & WS_EX_TOOLWINDOW.0, 0, "WS_EX_TOOLWINDOW");
        assert_ne!(ex & WS_EX_NOACTIVATE.0, 0, "WS_EX_NOACTIVATE");
        assert_ne!(ex & WS_EX_TOPMOST.0, 0, "WS_EX_TOPMOST");
        assert_ne!(ex & WS_EX_LAYERED.0, 0, "WS_EX_LAYERED");
    }
    // Only the visual window ignores input; the grip takes it.
    let through = WS_EX_TRANSPARENT.0 | WS_EX_NOREDIRECTIONBITMAP.0;
    assert_eq!(
        style_of(r.card.visual_hwnd(), GWL_EXSTYLE) & through,
        through
    );
    assert_eq!(ex_style(&r) & through, 0);
}

#[test]
fn click_through_hides_and_shows_the_grip() {
    let r = rig_or_skip!(false, true);
    let shown = |want: bool| {
        let t0 = Instant::now();
        // SAFETY: plain query on our window.
        while unsafe { IsWindowVisible(r.card.hwnd()) }.as_bool() != want {
            assert!(
                t0.elapsed() < Duration::from_secs(5),
                "grip shown != {want}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    shown(true);
    r.card.set_click_through(true).expect("on");
    shown(false);
    // SAFETY: plain query on our window.
    assert!(unsafe { IsWindowVisible(r.card.visual_hwnd()) }.as_bool());
    assert_ne!(ex_style(&r) & WS_EX_TOPMOST.0, 0, "still topmost");
    r.card.set_click_through(false).expect("off");
    shown(true);
}

#[test]
fn click_through_from_config_hides_the_grip() {
    let r = rig_or_skip!(true, true);
    // SAFETY: plain queries on our windows.
    unsafe {
        assert!(!IsWindowVisible(r.card.hwnd()).as_bool());
        assert!(IsWindowVisible(r.card.visual_hwnd()).as_bool());
    }
}

#[test]
fn mouse_activate_returns_no_activate() {
    let r = rig_or_skip!(false, true);
    // SAFETY: sends a message to our own window; the window procedure runs on the overlay
    // thread, which is alive while `r.host` exists.
    let res = unsafe { SendMessageW(r.card.hwnd(), WM_MOUSEACTIVATE, None, Some(LPARAM(0))) };
    assert_eq!(res.0, MA_NOACTIVATE as isize);
}

#[test]
fn creating_a_card_does_not_change_the_foreground_window() {
    // SAFETY: plain query.
    let before = unsafe { GetForegroundWindow() };
    let r = rig_or_skip!(false, true);
    // SAFETY: plain query.
    let after = unsafe { GetForegroundWindow() };
    assert_eq!(before, after, "foreground window changed");
    assert_ne!(
        after,
        r.card.hwnd(),
        "the card must never become foreground"
    );
}

/// True when the OS accepted `WDA_EXCLUDEFROMCAPTURE` for the first card event; false when it
/// reported a failure (then the failure must name this card and the affinity stays `WDA_NONE`).
fn first_event_accepted(r: &Rig) -> bool {
    let first = next_event(r, |_| true).expect("an event for the new card");
    match first {
        OverlayEvent::CaptureExclusionApplied { card, excluded } => {
            eprintln!("branch: applied (excluded={excluded})");
            assert_eq!(card, r.card.id());
            assert!(excluded, "the default is exclusion");
            true
        }
        OverlayEvent::CaptureExclusionFailed {
            card,
            code,
            requested,
        } => {
            eprintln!("branch: failed (code={code:#x}, requested={requested})");
            assert_eq!(card, r.card.id());
            assert!(requested);
            assert_eq!(affinity(r), Ok(WDA_NONE.0));
            false
        }
        other => panic!("unexpected event {other:?}"),
    }
}

#[test]
fn capture_exclusion_is_on_by_default_and_follows_the_setting() {
    let r = rig_or_skip!(false, true);
    if !first_event_accepted(&r) {
        return;
    }
    assert_eq!(affinity(&r), Ok(WDA_EXCLUDEFROMCAPTURE.0), "default");
    r.card.set_exclude_from_capture(false).expect("off");
    assert!(wait_event(&r, applied(false)), "no applied event for off");
    assert_eq!(affinity(&r), Ok(WDA_NONE.0), "after off");
    assert_eq!(r.host.set_exclude_from_capture_all(true).ok(), Some(1));
    assert!(
        wait_event(&r, applied(true)),
        "no applied event for all(true)"
    );
    assert_eq!(
        affinity(&r),
        Ok(WDA_EXCLUDEFROMCAPTURE.0),
        "after all(true)"
    );
    assert_eq!(r.host.dropped_events(), 0);
}

#[test]
fn click_through_card_keeps_and_changes_its_affinity() {
    let r = rig_or_skip!(true, true);
    if !first_event_accepted(&r) {
        return;
    }
    let ex = ex_style(&r);
    assert_ne!(ex & WS_EX_LAYERED.0, 0, "layered click-through card");
    assert_eq!(
        affinity(&r),
        Ok(WDA_EXCLUDEFROMCAPTURE.0),
        "layered, default"
    );
    r.card.set_exclude_from_capture(false).expect("off");
    assert!(wait_event(&r, applied(false)));
    assert_eq!(affinity(&r), Ok(WDA_NONE.0), "layered, off");
    r.card.set_click_through(false).expect("click-through off");
    r.card.set_exclude_from_capture(true).expect("on");
    assert!(wait_event(&r, applied(true)));
    assert_eq!(
        affinity(&r),
        Ok(WDA_EXCLUDEFROMCAPTURE.0),
        "after layered removed"
    );
}

#[test]
fn hidden_card_follows_the_setting() {
    let r = rig_or_skip!(false, true);
    if !first_event_accepted(&r) {
        return;
    }
    r.card.set_visible(false).expect("hide");
    assert_eq!(r.host.set_exclude_from_capture_all(false).ok(), Some(1));
    assert!(wait_event(&r, applied(false)));
    assert_eq!(affinity(&r), Ok(WDA_NONE.0), "hidden, off");
    assert_eq!(r.host.set_exclude_from_capture_all(true).ok(), Some(1));
    assert!(wait_event(&r, applied(true)));
    assert_eq!(affinity(&r), Ok(WDA_EXCLUDEFROMCAPTURE.0), "hidden, on");
    r.card.set_visible(true).expect("show");
    r.card.reassert_topmost().expect("topmost");
    assert_eq!(affinity(&r), Ok(WDA_EXCLUDEFROMCAPTURE.0), "shown again");
    assert_ne!(ex_style(&r) & WS_EX_TOPMOST.0, 0);
}

#[test]
fn host_setting_off_before_creation_gives_wda_none() {
    let r = rig_or_skip!(false, false);
    let first = next_event(&r, |_| true).expect("an event for the new card");
    eprintln!("branch: {first:?}");
    assert!(applied(false)(&first));
    assert!(
        matches!(first, OverlayEvent::CaptureExclusionApplied { card, .. } if card == r.card.id())
    );
    assert_eq!(affinity(&r), Ok(WDA_NONE.0));
}

#[test]
fn capture_session_never_includes_secondary_windows() {
    let src = include_str!("../../together-capture/src/session.rs");
    assert!(
        !src.contains("SetIncludeSecondaryWindows"),
        "the capture session must not touch IncludeSecondaryWindows (default is off)"
    );
    assert!(!src.contains("IncludeSecondaryWindows"));
}

/// The only timer is the one that keeps frames coming inside the modal move/size loop; it is
/// killed when the loop ends and never re-raises windows.
#[test]
fn no_timer_based_z_order_refresh() {
    // Built at runtime so this file's own text does not matter; the sources are checked.
    let needle = ["Set", "Timer("].concat();
    assert!(!include_str!("../src/host.rs").contains(&needle));
    let window = include_str!("../src/window.rs");
    assert_eq!(window.matches(&needle).count(), 1);
    assert!(window.contains("KillTimer(Some(hwnd), MODAL_TIMER)"));
    let handler = window.split("WM_TIMER if").nth(1).expect("timer handler");
    let handler = &handler[..handler.find("WM_MOVING").expect("next arm")];
    assert!(!handler.contains("topmost"));
}
