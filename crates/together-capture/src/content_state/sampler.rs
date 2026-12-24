//! GPU downscale of the captured region to a tiny luma grid with a non-blocking readback.
//!
//! Per sample: the content region of the frame is copied GPU-to-GPU into a mip-chained
//! texture, `GenerateMips` reduces it, and only the smallest level (at most 16x16 texels)
//! is copied to a staging texture. The staging texture is mapped with
//! `D3D11_MAP_FLAG_DO_NOT_WAIT`; if the GPU is not done, the call returns `None` and the
//! next call tries again. A full frame is never read back.

use super::detector::{LumaGrid, MAX_GRID_SIDE};
use crate::device::GpuDevice;
use crate::session::FrameSnapshot;
use together_core::ContentSize;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11ShaderResourceView, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ, D3D11_RESOURCE_MISC_GENERATE_MIPS,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;

fn e_pointer() -> windows::core::Error {
    windows::core::Error::from(windows::Win32::Foundation::E_POINTER)
}

fn tex_desc(w: u32, h: u32, mips: u32) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: mips,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        ..Default::default()
    }
}

/// Mip level whose longer side is at most [`MAX_GRID_SIDE`] and its size.
fn target_level(w: u32, h: u32) -> (u32, u32, u32) {
    let mut level = 0;
    while (w >> level).max(h >> level) > MAX_GRID_SIDE as u32 {
        level += 1;
    }
    (level, (w >> level).max(1), (h >> level).max(1))
}

struct Resources {
    size: ContentSize,
    mips: ID3D11Texture2D,
    mips_srv: ID3D11ShaderResourceView,
    staging: ID3D11Texture2D,
    level: u32,
    grid_w: u32,
    grid_h: u32,
    /// A copy into `staging` was issued and not yet read.
    pending: bool,
}

// SAFETY: free-threaded D3D11 resources of a multithread-protected device.
unsafe impl Send for Resources {}

impl Resources {
    fn new(gpu: &GpuDevice, size: ContentSize) -> windows::core::Result<Self> {
        let (level, grid_w, grid_h) = target_level(size.width, size.height);
        let mut d = tex_desc(size.width, size.height, level + 1);
        d.Usage = D3D11_USAGE_DEFAULT;
        d.BindFlags = (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32;
        d.MiscFlags = D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32;
        let mut mips = None;
        let mut srv = None;
        let mut staging = None;
        let mut sd = tex_desc(grid_w, grid_h, 1);
        sd.Usage = D3D11_USAGE_STAGING;
        sd.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        // SAFETY: valid descriptors and out pointers; the SRV is made from the texture just created.
        unsafe {
            gpu.device().CreateTexture2D(&d, None, Some(&mut mips))?;
            let mips = mips.ok_or_else(e_pointer)?;
            gpu.device()
                .CreateShaderResourceView(&mips, None, Some(&mut srv))?;
            gpu.device()
                .CreateTexture2D(&sd, None, Some(&mut staging))?;
            Ok(Self {
                size,
                mips,
                mips_srv: srv.ok_or_else(e_pointer)?,
                staging: staging.ok_or_else(e_pointer)?,
                level,
                grid_w,
                grid_h,
                pending: false,
            })
        }
    }
}

/// Produces luma grids from frame snapshots, one in flight at a time.
#[derive(Default)]
pub struct LumaSampler {
    res: Option<Resources>,
}

impl LumaSampler {
    pub fn new() -> Self {
        Self::default()
    }

    /// True while a readback is outstanding (poll it with [`Self::poll`]).
    pub fn pending(&self) -> bool {
        self.res.as_ref().is_some_and(|r| r.pending)
    }

    /// Drops the in-flight sample and the GPU resources.
    pub fn clear(&mut self) {
        self.res = None;
    }

    /// Issues the GPU downscale of `frame`'s content region. Cheap; no CPU wait.
    /// Does nothing if a previous sample is still pending.
    pub fn start(&mut self, gpu: &GpuDevice, frame: &FrameSnapshot) -> windows::core::Result<()> {
        let size = frame.content_size;
        if size.is_empty()
            || size.width > frame.texture_size.width
            || size.height > frame.texture_size.height
        {
            return Ok(());
        }
        if self.res.as_ref().is_some_and(|r| r.size != size) {
            self.res = None;
        }
        if self.res.is_none() {
            self.res = Some(Resources::new(gpu, size)?);
        }
        let Some(r) = self.res.as_mut() else {
            return Ok(());
        };
        if r.pending {
            return Ok(());
        }
        let region = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: size.width,
            bottom: size.height,
            back: 1,
        };
        let ctx = gpu.context();
        // SAFETY: all resources belong to `gpu`; the box lies inside the source texture
        // (checked above) and matches the destination size; level 0 / `r.level` exist.
        unsafe {
            ctx.CopySubresourceRegion(&r.mips, 0, 0, 0, 0, &frame.texture, 0, Some(&region));
            ctx.GenerateMips(&r.mips_srv);
            ctx.CopySubresourceRegion(&r.staging, 0, 0, 0, 0, &r.mips, r.level, None);
        }
        r.pending = true;
        Ok(())
    }

    /// Tries to read the pending sample without waiting. `Ok(None)` if nothing is pending
    /// or the GPU is not done yet.
    pub fn poll(&mut self, gpu: &GpuDevice) -> windows::core::Result<Option<LumaGrid>> {
        let Some(r) = self.res.as_mut().filter(|r| r.pending) else {
            return Ok(None);
        };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: valid staging texture and out pointer; DO_NOT_WAIT never blocks.
        let res = unsafe {
            gpu.context().Map(
                &r.staging,
                0,
                D3D11_MAP_READ,
                D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                Some(&mut mapped),
            )
        };
        match res {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => return Ok(None),
            Err(e) => {
                r.pending = false;
                return Err(e);
            }
        }
        r.pending = false;
        let (w, h) = (r.grid_w as usize, r.grid_h as usize);
        let mut cells = Vec::with_capacity(w * h);
        // SAFETY: a successful Map gives `RowPitch * h` readable bytes at `pData`; each row has
        // at least `w * 4` bytes. Unmapped right after the copy.
        unsafe {
            let base = mapped.pData as *const u8;
            for y in 0..h {
                let row = std::slice::from_raw_parts(base.add(y * mapped.RowPitch as usize), w * 4);
                cells.extend(
                    row.as_chunks::<4>()
                        .0
                        .iter()
                        .map(|px| luma_bgra(px[0], px[1], px[2])),
                );
            }
            gpu.context().Unmap(&r.staging, 0);
        }
        Ok(LumaGrid::new(w, h, cells))
    }
}

/// Rec. 709 luma from 8-bit BGR.
fn luma_bgra(b: u8, g: u8, r: u8) -> u8 {
    ((u32::from(r) * 2126 + u32::from(g) * 7152 + u32::from(b) * 722) / 10_000) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::Win32::Graphics::Direct3D11::D3D11_SUBRESOURCE_DATA;

    #[test]
    fn target_level_fits_16() {
        assert_eq!(target_level(1920, 1080), (7, 15, 8));
        assert_eq!(target_level(16, 16), (0, 16, 16));
        assert_eq!(target_level(100, 3), (3, 12, 1));
        assert_eq!(target_level(1, 1), (0, 1, 1));
    }

    #[test]
    fn luma_values() {
        assert_eq!(luma_bgra(0, 0, 0), 0);
        assert_eq!(luma_bgra(255, 255, 255), 255);
    }

    /// Off-screen texture filled by the test; no window involved.
    fn snapshot(gpu: &GpuDevice, w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> FrameSnapshot {
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                data.extend_from_slice(&f(x, y));
            }
        }
        let mut d = tex_desc(w, h, 1);
        d.Usage = D3D11_USAGE_DEFAULT;
        d.BindFlags = D3D11_BIND_SHADER_RESOURCE.0 as u32;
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
                content_size: ContentSize::new(w, h),
                generation: 1,
                at: Instant::now(),
            }
        }
    }

    fn sample(gpu: &GpuDevice, s: &mut LumaSampler, f: &FrameSnapshot) -> LumaGrid {
        s.start(gpu, f).unwrap();
        assert!(s.pending());
        let t0 = Instant::now();
        loop {
            if let Some(g) = s.poll(gpu).unwrap() {
                assert!(!s.pending());
                return g;
            }
            assert!(t0.elapsed() < Duration::from_secs(5), "readback timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn downscales_offscreen_texture_to_small_grid() {
        let Ok(gpu) = GpuDevice::new() else {
            assert!(
                std::env::var_os("TOGETHER_REQUIRE_GPU").is_none(),
                "TOGETHER_REQUIRE_GPU is set but no hardware D3D11 device exists"
            );
            eprintln!("SKIPPED: no hardware D3D11 device, GPU sampler not exercised");
            return;
        };
        let mut s = LumaSampler::new();
        // Black frame -> all-zero grid of at most 16x16.
        let black = snapshot(&gpu, 640, 360, |_, _| [0, 0, 0, 255]);
        let g = sample(&gpu, &mut s, &black);
        assert!(g.width() <= 16 && g.height() <= 16);
        assert!(g.cells().iter().all(|&c| c == 0));
        // Left half white, right half black: mean about half, high variance.
        let split = snapshot(&gpu, 640, 360, |x, _| {
            if x < 320 {
                [255, 255, 255, 255]
            } else {
                [0, 0, 0, 255]
            }
        });
        let g = sample(&gpu, &mut s, &split);
        let (mean, var) = g.stats();
        assert!((100.0..160.0).contains(&mean), "mean {mean}");
        assert!(var > 5000.0, "var {var}");
        // Size change recreates resources; small frame needs no reduction.
        let small = snapshot(&gpu, 8, 8, |_, _| [128, 128, 128, 255]);
        let g = sample(&gpu, &mut s, &small);
        assert_eq!((g.width(), g.height()), (8, 8));
        assert!(g.cells().iter().all(|&c| (126..=129).contains(&c)));
        // Nothing pending -> poll returns None without error.
        assert!(s.poll(&gpu).unwrap().is_none());
    }
}
