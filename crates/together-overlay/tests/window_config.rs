//! Card window configuration (T-69): styles, activation, z-order policy and capture exclusion.
//! Everything is off-screen and non-activating: the card windows are created beyond the right
//! edge of the virtual screen, nothing is captured and no foreground change is tolerated.

use std::time::{Duration, Instant};
use together_core::{Border, RegionRect, Shape};
use together_overlay::{CardConfig, CardHandle, FpsCap, OverlayEvent, OverlayHost};
use windows::Win32::Foundation::{HMODULE, LPARAM, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, GetWindowDisplayAffinity, GetWindowLongPtrW,
    GetWindowRect, SendMessageW, GWL_EXSTYLE, GWL_STYLE, MA_NOACTIVATE, SM_CXVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_MOUSEACTIVATE, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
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

/// None = no usable GPU (the caller prints SKIPPED).
fn rig(click_through: bool, exclude: bool) -> Option<Rig> {
    let host = OverlayHost::new(device()?).ok()?;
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
        .ok()?;
    let mut r = RECT::default();
    // SAFETY: valid window and out pointer.
    unsafe {
        let _ = GetWindowRect(card.hwnd(), &mut r);
    }
    assert!(r.left >= right, "card window ended up on-screen");
    Some(Rig { card, host })
}

fn style(r: &Rig) -> u32 {
    // SAFETY: plain query on our window.
    unsafe { GetWindowLongPtrW(r.card.hwnd(), GWL_STYLE) as u32 }
}

fn ex_style(r: &Rig) -> u32 {
    // SAFETY: plain query on our window.
    unsafe { GetWindowLongPtrW(r.card.hwnd(), GWL_EXSTYLE) as u32 }
}

fn affinity(r: &Rig) -> Result<u32, ()> {
    let mut a = 0u32;
    // SAFETY: valid window and out pointer.
    unsafe { GetWindowDisplayAffinity(r.card.hwnd(), &mut a) }
        .map(|()| a)
        .map_err(|_| ())
}

/// Waits for an overlay event matching `pred`.
fn wait_event(r: &Rig, pred: impl Fn(&OverlayEvent) -> bool) -> bool {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(5) {
        let left = Duration::from_secs(5).saturating_sub(t0.elapsed());
        match r.host.recv_event_timeout(left) {
            Some(ev) if pred(&ev) => return true,
            Some(_) => {}
            None => return false,
        }
    }
    false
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
    let (s, ex) = (style(&r), ex_style(&r));
    assert_ne!(s & WS_POPUP.0, 0, "WS_POPUP");
    assert_ne!(ex & WS_EX_TOOLWINDOW.0, 0, "WS_EX_TOOLWINDOW");
    assert_ne!(ex & WS_EX_NOACTIVATE.0, 0, "WS_EX_NOACTIVATE");
    assert_ne!(ex & WS_EX_TOPMOST.0, 0, "WS_EX_TOPMOST");
    assert_eq!(ex & WS_EX_LAYERED.0, 0, "LAYERED only in click-through");
    assert_eq!(
        ex & WS_EX_TRANSPARENT.0,
        0,
        "TRANSPARENT only in click-through"
    );
}

#[test]
fn click_through_adds_and_removes_layered_transparent() {
    let r = rig_or_skip!(false, true);
    let both = WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0;
    r.card.set_click_through(true).expect("on");
    let t0 = Instant::now();
    while ex_style(&r) & both != both && t0.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(ex_style(&r) & both, both, "both set in click-through");
    assert_ne!(ex_style(&r) & WS_EX_TOPMOST.0, 0, "still topmost");
    r.card.set_click_through(false).expect("off");
    let t0 = Instant::now();
    while ex_style(&r) & both != 0 && t0.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(ex_style(&r) & both, 0, "both gone after click-through off");
}

#[test]
fn click_through_from_config_has_layered_and_transparent() {
    let r = rig_or_skip!(true, true);
    let both = WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0;
    assert_eq!(ex_style(&r) & both, both);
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

#[test]
fn capture_exclusion_is_on_by_default_and_follows_the_setting() {
    let r = rig_or_skip!(false, true);
    let first = r
        .host
        .recv_event_timeout(Duration::from_secs(5))
        .expect("an event for the new card");
    if matches!(first, OverlayEvent::CaptureExclusionFailed { .. }) {
        // Older OS builds may refuse WDA_EXCLUDEFROMCAPTURE: the failure must be reported
        // and the window must stay capturable.
        assert_eq!(affinity(&r), Ok(WDA_NONE.0));
        return;
    }
    assert!(applied(true)(&first), "unexpected first event {first:?}");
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
}

#[test]
fn host_setting_off_before_creation_gives_wda_none() {
    let r = rig_or_skip!(false, false);
    assert!(wait_event(&r, applied(false)));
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

#[test]
fn no_timer_based_z_order_refresh() {
    for (name, src) in [
        ("window.rs", include_str!("../src/window.rs")),
        ("host.rs", include_str!("../src/host.rs")),
    ] {
        // Built at runtime so this file's own text does not matter; the sources are checked.
        let needle = ["Set", "Timer"].concat();
        assert!(!src.contains(&needle), "{name} must not use {needle}");
    }
}
