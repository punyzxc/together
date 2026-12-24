//! Test-only helpers: a D3D11 device and textures filled by the test; no window involved.

use crate::{FrameSnapshot, GpuDevice};
use std::sync::Arc;
use together_core::ContentSize;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

pub(crate) fn gpu() -> Option<Arc<GpuDevice>> {
    match GpuDevice::new() {
        Ok(g) => Some(Arc::new(g)),
        Err(_) => {
            assert!(
                std::env::var_os("TOGETHER_REQUIRE_GPU").is_none(),
                "TOGETHER_REQUIRE_GPU is set but no hardware D3D11 device exists"
            );
            eprintln!("SKIPPED: no hardware D3D11 device");
            None
        }
    }
}

pub(crate) fn snapshot(
    gpu: &GpuDevice,
    texture: (u32, u32),
    content: (u32, u32),
    f: impl Fn(u32, u32) -> [u8; 4],
) -> FrameSnapshot {
    let (w, h) = texture;
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            data.extend_from_slice(&f(x, y));
        }
    }
    let d = D3D11_TEXTURE2D_DESC {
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
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: data.as_ptr().cast(),
        SysMemPitch: w * 4,
        SysMemSlicePitch: 0,
    };
    let (mut tex, mut srv) = (None, None);
    // SAFETY: valid descriptor, initial data outlives the call.
    unsafe {
        gpu.device()
            .CreateTexture2D(&d, Some(&init), Some(&mut tex))
            .unwrap();
        let tex = tex.unwrap();
        gpu.device()
            .CreateShaderResourceView(&tex, None, Some(&mut srv))
            .unwrap();
        FrameSnapshot {
            texture: tex,
            srv: srv.unwrap(),
            texture_size: ContentSize::new(w, h),
            content_size: ContentSize::new(content.0, content.1),
            generation: 1,
            at: std::time::Instant::now(),
        }
    }
}
