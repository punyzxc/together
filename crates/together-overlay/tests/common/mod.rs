//! Shared helpers. Every card is created beyond the right edge of the virtual screen, never
//! activated; no test moves the mouse, sends input or starts a real modal loop.

#![allow(dead_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};
use together_core::{Border, ContentSize, RegionRect, Shape};
use together_overlay::{CardConfig, CardHandle, FpsCap, FrameInput, OverlayHost, SpriteImage};
use windows::core::Interface;
use windows::Win32::Foundation::{HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, GetWindowRect, SM_CXVIRTUALSCREEN, SM_XVIRTUALSCREEN,
};

/// First x coordinate used for test windows.
pub fn offscreen_x() -> i32 {
    // SAFETY: GetSystemMetrics has no preconditions.
    unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN) + 3000 }
}

pub fn window_rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: valid out pointer.
    unsafe {
        let _ = GetWindowRect(hwnd, &mut r);
    }
    r
}

pub fn device() -> Option<ID3D11Device> {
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
    let mt: ID3D11Multithread = ctx?.cast().ok()?;
    // SAFETY: plain COM call on a live interface.
    unsafe {
        let _ = mt.SetMultithreadProtected(true);
    }
    dev
}

/// A texture filled by `rgb(x, y)`.
pub fn frame(
    device: &ID3D11Device,
    (w, h): (u32, u32),
    generation: u64,
    rgb: impl Fn(u32, u32) -> [u8; 3],
) -> FrameInput {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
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
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let [r, g, b] = rgb(x, y);
            px.extend_from_slice(&[b, g, r, 255]);
        }
    }
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: px.as_ptr().cast(),
        SysMemPitch: w * 4,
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
        texture_size: ContentSize::new(w, h),
        content_size: ContentSize::new(w, h),
        generation,
        at: std::time::Instant::now(),
    }
}

pub fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Arc<SpriteImage> {
    Arc::new(SpriteImage {
        width: w,
        height: h,
        rgba: rgba.repeat((w * h) as usize),
    })
}

pub fn config(host: &OverlayHost, x: i32, size: (u32, u32), shape: Shape) -> CardConfig {
    // Every card gets its own row, so tests running in parallel never cover each other (that
    // would fool `WindowFromPoint`).
    static ROW: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
    let y = 200 + 700 * ROW.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    CardConfig {
        position: (offscreen_x() + x, y),
        size,
        region: RegionRect::FULL,
        shape,
        border: Border::NONE,
        fps: FpsCap::F60,
        aspect_lock: false,
        click_through: false,
        visible: true,
        frames: host.frame_slot(),
    }
}

pub fn card(host: &OverlayHost, config: CardConfig) -> CardHandle {
    let card = host.create_card(config).expect("card");
    for hwnd in [card.hwnd(), card.visual_hwnd()] {
        // The visual window may reach left of the video rect by its margin only.
        assert!(
            window_rect(hwnd).left > offscreen_x() - 2500,
            "card window ended up near the screen"
        );
    }
    card
}

pub fn wait_until(mut cond: impl FnMut() -> bool) -> bool {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(5) {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    cond()
}

/// Returns after the overlay thread has handled every command sent before (a blocking round
/// trip that changes nothing: the region is rejected).
pub fn sync(host: &OverlayHost) {
    let mut c = config(host, 0, (64, 64), Shape::Rect);
    c.region.w = f32::NAN;
    assert!(host.create_card(c).is_err());
}
