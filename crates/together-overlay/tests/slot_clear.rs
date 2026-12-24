//! Clearing a frame slot must redraw every card that uses it, exactly once, into the no-frame
//! state, and the cards must go idle afterwards. Everything is off-screen and non-activating:
//! the card windows are created beyond the right edge of the virtual screen.

use std::time::{Duration, Instant};
use together_core::{Border, ContentSize, RegionRect, Shape};
use together_overlay::{CardConfig, CardHandle, FpsCap, FrameInput, FrameSlot, OverlayHost};
use windows::core::Interface;
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11Multithread, ID3D11Texture2D,
    D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, GetWindowRect, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN,
};

const CARD: (u32, u32) = (96, 64);

fn virtual_screen() -> RECT {
    // SAFETY: GetSystemMetrics has no preconditions.
    unsafe {
        let (x, y) = (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
        );
        RECT {
            left: x,
            top: y,
            right: x + GetSystemMetrics(SM_CXVIRTUALSCREEN),
            bottom: y + GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    }
}

fn fully_offscreen(r: &RECT) -> bool {
    let v = virtual_screen();
    r.right > r.left
        && r.bottom > r.top
        && (r.left >= v.right || r.right <= v.left || r.top >= v.bottom || r.bottom <= v.top)
}

/// Field order matters: cards are destroyed before the host goes away.
struct Rig {
    cards: Vec<CardHandle>,
    slot: FrameSlot,
    device: ID3D11Device,
    #[allow(dead_code)]
    host: OverlayHost,
}

/// None = no usable GPU (the caller prints SKIPPED).
fn rig(n_cards: usize) -> Option<Rig> {
    // SAFETY: process-wide DPI mode, set before any window exists (a repeat call is harmless).
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let (mut dev, mut ctx) = (None, None);
    // SAFETY: valid out slots.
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
            Some(&mut ctx),
        )
        .ok()?;
    }
    let (device, ctx) = (dev?, ctx?);
    let mt: ID3D11Multithread = ctx.cast().ok()?;
    // SAFETY: plain COM call on a live interface.
    unsafe {
        let _ = mt.SetMultithreadProtected(true);
    }
    let host = OverlayHost::new(device.clone()).ok()?;
    let slot = host.frame_slot();
    let ox = virtual_screen().right + 2000;
    let mut cards = Vec::new();
    for i in 0..n_cards {
        let pos = (ox + i as i32 * 200, 100);
        let planned = RECT {
            left: pos.0,
            top: pos.1,
            right: pos.0 + CARD.0 as i32,
            bottom: pos.1 + CARD.1 as i32,
        };
        assert!(fully_offscreen(&planned), "planned card rect is on-screen");
        let card = host
            .create_card(CardConfig {
                position: pos,
                size: CARD,
                region: RegionRect::FULL,
                shape: Shape::Rect,
                border: Border::NONE,
                fps: FpsCap::F60,
                aspect_lock: false,
                click_through: false,
                visible: true,
                frames: slot.clone(),
            })
            .ok()?;
        let mut r = RECT::default();
        // SAFETY: valid window and out pointer.
        unsafe {
            let _ = GetWindowRect(card.hwnd(), &mut r);
        }
        assert!(fully_offscreen(&r), "card window ended up on-screen");
        cards.push(card);
    }
    Some(Rig {
        host,
        device,
        slot,
        cards,
    })
}

/// A solid red frame; `generation` is chosen by the caller.
fn red_frame(device: &ID3D11Device, generation: u64) -> FrameInput {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 64,
        Height: 64,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let px: Vec<u8> = [0u8, 0, 255, 255].repeat(64 * 64);
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: px.as_ptr().cast(),
        SysMemPitch: 64 * 4,
        SysMemSlicePitch: 0,
    };
    let (mut tex, mut srv): (Option<ID3D11Texture2D>, _) = (None, None);
    // SAFETY: valid descriptor, initial data outlives the call, valid out slots.
    unsafe {
        device
            .CreateTexture2D(&desc, Some(&init), Some(&mut tex))
            .expect("texture");
        device
            .CreateShaderResourceView(tex.as_ref().expect("texture"), None, Some(&mut srv))
            .expect("srv");
    }
    FrameInput {
        srv: srv.expect("srv"),
        texture_size: ContentSize::new(64, 64),
        content_size: ContentSize::new(64, 64),
        generation,
        at: std::time::Instant::now(),
    }
}

fn wait_until(timeout: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let t0 = Instant::now();
    while t0.elapsed() < timeout {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    cond()
}

fn presented(r: &Rig) -> Vec<u64> {
    r.cards.iter().map(CardHandle::presented).collect()
}

/// Waits until no card presented anything for 200 ms.
fn settle(r: &Rig) {
    let mut last = presented(r);
    let mut since = Instant::now();
    let t0 = Instant::now();
    while since.elapsed() < Duration::from_millis(200) {
        assert!(t0.elapsed() < Duration::from_secs(5), "cards never idle");
        std::thread::sleep(Duration::from_millis(10));
        let now = presented(r);
        if now != last {
            last = now;
            since = Instant::now();
        }
    }
}

fn center_red(card: &CardHandle) -> u8 {
    let img = card.readback().expect("readback");
    img.pixel(img.width / 2, img.height / 2)[2]
}

#[test]
fn clear_invalidates_every_consumer_once() {
    let Some(r) = rig(2) else {
        println!("SKIPPED: no usable D3D11 hardware device");
        return;
    };
    r.slot.set(red_frame(&r.device, 1));
    settle(&r);
    for c in &r.cards {
        assert!(center_red(c) > 200, "live frame is not shown");
    }
    settle(&r);
    let before = presented(&r);
    r.slot.clear();
    assert!(
        wait_until(Duration::from_secs(2), || presented(&r)
            .iter()
            .zip(&before)
            .all(|(a, b)| a > b)),
        "a card was not redrawn after the slot was cleared: {before:?} -> {:?}",
        presented(&r)
    );
    std::thread::sleep(Duration::from_millis(300));
    let after = presented(&r);
    for (a, b) in after.iter().zip(&before) {
        assert_eq!(
            *a,
            b + 1,
            "each card redraws exactly once: {before:?} -> {after:?}"
        );
    }
    for c in &r.cards {
        assert!(center_red(c) < 100, "stale live frame is still shown");
    }
}

#[test]
fn cleared_cards_go_idle() {
    let Some(r) = rig(2) else {
        println!("SKIPPED: no usable D3D11 hardware device");
        return;
    };
    r.slot.set(red_frame(&r.device, 1));
    settle(&r);
    r.slot.clear();
    settle(&r);
    let p0 = presented(&r);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(presented(&r), p0, "cards keep presenting while idle");
    // Clearing an already empty slot is not an invalidation.
    r.slot.clear();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(presented(&r), p0, "clearing an empty slot redrew a card");
}

#[test]
fn frame_with_reused_generation_after_clear_is_drawn() {
    let Some(r) = rig(2) else {
        println!("SKIPPED: no usable D3D11 hardware device");
        return;
    };
    r.slot.set(red_frame(&r.device, 7));
    settle(&r);
    r.slot.clear();
    settle(&r);
    for c in &r.cards {
        assert!(center_red(c) < 100);
    }
    settle(&r);
    let before = presented(&r);
    r.slot.set(red_frame(&r.device, 7));
    assert!(
        wait_until(Duration::from_secs(2), || presented(&r)
            .iter()
            .zip(&before)
            .all(|(a, b)| a > b)),
        "the new frame (same generation) was not drawn"
    );
    settle(&r);
    for c in &r.cards {
        assert!(center_red(c) > 200, "new live frame is not shown");
    }
}
