//! One-shot GPU to CPU readback of a single captured frame for the region picker.
//!
//! This is the documented low-frequency preview exception to "frames stay on the GPU": it runs
//! once per explicit user action, the result is downscaled to at most [`MAX_STILL_WIDTH`]
//! pixels wide, lives in memory only and is never written to disk.

use slint::{Rgba8Pixel, SharedPixelBuffer};
use together_capture::{FrameSnapshot, GpuDevice};
use together_core::ContentSize;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

pub const MAX_STILL_WIDTH: u32 = 960;

/// A downscaled RGBA snapshot plus the size of the source content it came from.
pub struct Still {
    pub pixels: SharedPixelBuffer<Rgba8Pixel>,
    pub content: ContentSize,
}

impl Still {
    pub fn aspect(&self) -> f32 {
        self.pixels.width() as f32 / self.pixels.height().max(1) as f32
    }
}

#[derive(Debug)]
pub enum StillError {
    EmptyContent,
    UnsupportedFormat,
    Windows(windows::core::Error),
}

impl From<windows::core::Error> for StillError {
    fn from(e: windows::core::Error) -> Self {
        StillError::Windows(e)
    }
}

/// Reads the valid content area of `snap` back to the CPU, downscaled to <= 960 px wide.
pub fn grab(gpu: &GpuDevice, snap: &FrameSnapshot) -> Result<Still, StillError> {
    let content = snap.content_size;
    if content.is_empty() {
        return Err(StillError::EmptyContent);
    }
    let mut src_desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: valid out pointer on a live texture.
    unsafe { snap.texture.GetDesc(&mut src_desc) };
    if src_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
        return Err(StillError::UnsupportedFormat);
    }
    let w = content.width.min(src_desc.Width);
    let h = content.height.min(src_desc.Height);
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
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging = None;
    // SAFETY: valid descriptor and out slot; the device is multithread-protected.
    unsafe {
        gpu.device()
            .CreateTexture2D(&desc, None, Some(&mut staging))?
    };
    let staging =
        staging.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER))?;
    let ctx = gpu.context();
    let bx = D3D11_BOX {
        left: 0,
        top: 0,
        front: 0,
        right: w,
        bottom: h,
        back: 1,
    };
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: copy within one device, then map the staging texture for reading; unmapped below.
    let (data, pitch) = unsafe {
        ctx.CopySubresourceRegion(&staging, 0, 0, 0, 0, &snap.texture, 0, Some(&bx));
        ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let len = map.RowPitch as usize * h as usize;
        let v = std::slice::from_raw_parts(map.pData as *const u8, len).to_vec();
        ctx.Unmap(&staging, 0);
        (v, map.RowPitch as usize)
    };
    let (rgba, ow, oh) = downscale_bgra_to_rgba(&data, pitch, w, h, MAX_STILL_WIDTH);
    let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, ow, oh);
    Ok(Still { pixels, content })
}

/// Box-filter downscale (never upscales) of tightly rows of BGRA with `pitch` bytes per row
/// into RGBA with opaque alpha. Returns (pixels, width, height).
pub fn downscale_bgra_to_rgba(
    src: &[u8],
    pitch: usize,
    w: u32,
    h: u32,
    max_w: u32,
) -> (Vec<u8>, u32, u32) {
    let ow = w.min(max_w).max(1);
    let oh = ((h as u64 * ow as u64 + w as u64 / 2) / w.max(1) as u64).max(1) as u32;
    let mut out = vec![255u8; ow as usize * oh as usize * 4];
    for oy in 0..oh {
        let y0 = (oy as u64 * h as u64 / oh as u64) as usize;
        let y1 = (((oy as u64 + 1) * h as u64 / oh as u64) as usize).clamp(y0 + 1, h as usize);
        for ox in 0..ow {
            let x0 = (ox as u64 * w as u64 / ow as u64) as usize;
            let x1 = (((ox as u64 + 1) * w as u64 / ow as u64) as usize).clamp(x0 + 1, w as usize);
            let (mut b, mut g, mut r, mut n) = (0u32, 0u32, 0u32, 0u32);
            for y in y0..y1 {
                let row = &src[y * pitch..y * pitch + w as usize * 4];
                for px in row[x0 * 4..x1 * 4].as_chunks::<4>().0 {
                    b += px[0] as u32;
                    g += px[1] as u32;
                    r += px[2] as u32;
                    n += 1;
                }
            }
            let o = (oy as usize * ow as usize + ox as usize) * 4;
            out[o] = (r / n) as u8;
            out[o + 1] = (g / n) as u8;
            out[o + 2] = (b / n) as u8;
        }
    }
    (out, ow, oh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swaps_channels_and_keeps_small_images() {
        // 2x1 BGRA, pitch padded to 16 bytes.
        let mut src = vec![0u8; 16];
        src[..4].copy_from_slice(&[10, 20, 30, 0]); // B G R A
        src[4..8].copy_from_slice(&[40, 50, 60, 0]);
        let (out, w, h) = downscale_bgra_to_rgba(&src, 16, 2, 1, 960);
        assert_eq!((w, h), (2, 1));
        assert_eq!(out, vec![30, 20, 10, 255, 60, 50, 40, 255]);
    }

    #[test]
    fn wide_images_are_downscaled_with_aspect() {
        let (w, h) = (1920u32, 1080u32);
        let src = vec![128u8; (w * h * 4) as usize];
        let (out, ow, oh) = downscale_bgra_to_rgba(&src, (w * 4) as usize, w, h, 960);
        assert_eq!((ow, oh), (960, 540));
        assert!(out.chunks(4).all(|p| p == [128, 128, 128, 255]));
    }
}
