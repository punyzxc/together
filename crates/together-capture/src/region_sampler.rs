//! Small GPU-scaled copies of a captured region, read back without blocking.
//!
//! The requested region of the frame is drawn into a `width x height` render target with an
//! area (box) filter, copied to a staging texture and mapped with `DO_NOT_WAIT`. Only the
//! small copy ever reaches the CPU; nothing is written to disk.
//!
//! The immediate context is shared with the overlay renderer, so the whole multi-call
//! sequence runs under `ID3D11Multithread::Enter`/`Leave` and unbinds what it bound.
//! Do not call [`CaptureSession`](crate::CaptureSession) methods while holding that lock.

use crate::device::GpuDevice;
use crate::session::FrameSnapshot;
use std::sync::Arc;
use std::time::{Duration, Instant};
use together_core::RegionRect;
use windows::core::{s, Error, Interface, PCSTR};
use windows::Win32::Foundation::{E_INVALIDARG, E_POINTER};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;

/// Longest side of a sample. A larger request is scaled down keeping its aspect, so
/// [`SampleImage::width`]/[`SampleImage::height`] can be smaller than asked.
const MAX_SIDE: u32 = 1280;
/// Most filter taps per axis: every source pixel is covered up to a 32:1 reduction.
const MAX_TAPS: u32 = 16;

const HLSL: &str = r#"
cbuffer C : register(b0) { float2 origin; float2 scale; float2 lo; float2 hi; float2 inv_tex; int2 taps; };
Texture2D tex : register(t0);
SamplerState smp : register(s0);
float4 vs(uint id : SV_VertexID) : SV_Position {
    float2 uv = float2((id << 1) & 2, id & 2);
    return float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
}
float4 ps(float4 pos : SV_Position) : SV_Target {
    float2 cell = floor(pos.xy);
    float3 sum = 0;
    [loop] for (int y = 0; y < taps.y; y++) {
        [loop] for (int x = 0; x < taps.x; x++) {
            float2 p = origin + (cell + (float2(x, y) + 0.5) / float2(taps)) * scale;
            sum += tex.SampleLevel(smp, clamp(p, lo, hi) * inv_tex, 0).rgb;
        }
    }
    return float4(sum / float(taps.x * taps.y), 1);
}
"#;

/// Matches the HLSL constant buffer (all values in source texels).
#[repr(C)]
struct Cb {
    origin: [f32; 2],
    scale: [f32; 2],
    lo: [f32; 2],
    hi: [f32; 2],
    inv_tex: [f32; 2],
    taps: [i32; 2],
}

/// A small BGRA copy of a region.
#[derive(Debug, Clone)]
pub struct SampleImage {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes, tightly packed, B G R A with alpha 255.
    pub bgra: Vec<u8>,
    /// `generation` of the requested snapshot. The snapshot texture is shared with the
    /// session, so the pixels may already come from a newer frame.
    pub generation: u64,
}

fn e_pointer() -> Error {
    Error::from(E_POINTER)
}

fn compile(entry: PCSTR, target: PCSTR) -> windows::core::Result<Vec<u8>> {
    let mut code: Option<ID3DBlob> = None;
    // SAFETY: the source slice is valid for the call; `code` is a valid out slot; the blob
    // owns `GetBufferSize` bytes at `GetBufferPointer` while it is alive.
    unsafe {
        D3DCompile(
            HLSL.as_ptr().cast(),
            HLSL.len(),
            None,
            None,
            None,
            entry,
            target,
            0,
            0,
            &mut code,
            None,
        )?;
        let code = code.ok_or_else(e_pointer)?;
        Ok(
            std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
                .to_vec(),
        )
    }
}

/// Size-independent objects, created on the first request.
struct Pipeline {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cb: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    multithread: ID3D11Multithread,
}

impl Pipeline {
    fn new(gpu: &GpuDevice) -> windows::core::Result<Self> {
        let vsb = compile(s!("vs"), s!("vs_5_0"))?;
        let psb = compile(s!("ps"), s!("ps_5_0"))?;
        let bd = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<Cb>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let sd = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        let (mut vs, mut ps, mut cb, mut sampler) = (None, None, None, None);
        // SAFETY: bytecode and descriptors live for the calls; out params are valid slots.
        unsafe {
            gpu.device().CreateVertexShader(&vsb, None, Some(&mut vs))?;
            gpu.device().CreatePixelShader(&psb, None, Some(&mut ps))?;
            gpu.device().CreateBuffer(&bd, None, Some(&mut cb))?;
            gpu.device().CreateSamplerState(&sd, Some(&mut sampler))?;
        }
        Ok(Self {
            vs: vs.ok_or_else(e_pointer)?,
            ps: ps.ok_or_else(e_pointer)?,
            cb: cb.ok_or_else(e_pointer)?,
            sampler: sampler.ok_or_else(e_pointer)?,
            multithread: gpu.context().cast()?,
        })
    }
}

/// Holds the device lock for a multi-call sequence on the immediate context.
struct DeviceLock<'a>(&'a ID3D11Multithread);

impl<'a> DeviceLock<'a> {
    fn new(m: &'a ID3D11Multithread) -> Self {
        // SAFETY: balanced with `Leave` in Drop.
        unsafe { m.Enter() };
        Self(m)
    }
}

impl Drop for DeviceLock<'_> {
    fn drop(&mut self) {
        // SAFETY: matches the `Enter` in `new`.
        unsafe { self.0.Leave() };
    }
}

/// Render target and staging texture of one output size.
struct Target {
    width: u32,
    height: u32,
    texture: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    staging: ID3D11Texture2D,
}

impl Target {
    fn new(gpu: &GpuDevice, width: u32, height: u32) -> windows::core::Result<Self> {
        let mut d = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        let (mut texture, mut rtv, mut staging) = (None, None, None);
        // SAFETY: valid descriptors and out pointers; the view is made from the new texture.
        unsafe {
            gpu.device().CreateTexture2D(&d, None, Some(&mut texture))?;
            let texture = texture.ok_or_else(e_pointer)?;
            gpu.device()
                .CreateRenderTargetView(&texture, None, Some(&mut rtv))?;
            d.Usage = D3D11_USAGE_STAGING;
            d.BindFlags = 0;
            d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            gpu.device().CreateTexture2D(&d, None, Some(&mut staging))?;
            Ok(Self {
                width,
                height,
                texture,
                rtv: rtv.ok_or_else(e_pointer)?,
                staging: staging.ok_or_else(e_pointer)?,
            })
        }
    }
}

/// Output size limited to [`MAX_SIDE`], keeping the aspect.
fn clamp_size(width: u32, height: u32) -> (u32, u32) {
    let long = width.max(height);
    if long <= MAX_SIDE {
        return (width, height);
    }
    let scale = |v: u32| {
        ((u64::from(v) * u64::from(MAX_SIDE) + u64::from(long) / 2) / u64::from(long)).max(1) as u32
    };
    (scale(width), scale(height))
}

/// Constants for drawing `region` of the frame's content into `width x height`.
fn constants(frame: &FrameSnapshot, region: RegionRect, width: u32, height: u32) -> Cb {
    let (cw, ch) = (
        frame.content_size.width as f32,
        frame.content_size.height as f32,
    );
    let origin = [region.x * cw, region.y * ch];
    let size = [region.w * cw, region.h * ch];
    let scale = [size[0] / width as f32, size[1] / height as f32];
    // Taps stay on texel centres inside the region, so neighbours never bleed in.
    let lo = [origin[0].floor() + 0.5, origin[1].floor() + 0.5];
    let hi = [
        ((origin[0] + size[0]).ceil().min(cw) - 0.5).max(lo[0]),
        ((origin[1] + size[1]).ceil().min(ch) - 0.5).max(lo[1]),
    ];
    let taps = |ratio: f32| ((ratio - 0.01).ceil().max(1.0) as u32).min(MAX_TAPS) as i32;
    Cb {
        origin,
        scale,
        lo,
        hi,
        inv_tex: [
            1.0 / frame.texture_size.width as f32,
            1.0 / frame.texture_size.height as f32,
        ],
        taps: [taps(scale[0]), taps(scale[1])],
    }
}

/// Produces small images of frame regions, one in flight at a time.
pub struct RegionSampler {
    gpu: Arc<GpuDevice>,
    pipeline: Option<Pipeline>,
    target: Option<Target>,
    /// Generation of the sample copied into `staging` and not yet read.
    pending: Option<u64>,
}

// SAFETY: the COM objects are free-threaded D3D11 resources of a device whose immediate
// context is multithread-protected; every method needs `&mut self`.
unsafe impl Send for RegionSampler {}

impl RegionSampler {
    pub fn new(gpu: Arc<GpuDevice>) -> Self {
        Self {
            gpu,
            pipeline: None,
            target: None,
            pending: None,
        }
    }

    /// True while a sample is outstanding.
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Drops the in-flight sample and the GPU resources.
    pub fn clear(&mut self) {
        self.pending = None;
        self.target = None;
        self.pipeline = None;
    }

    /// Issues a GPU draw of `region` (normalized to the content) scaled to `width x height`
    /// (see [`MAX_SIDE`]: longest side 1280). No CPU wait. `Ok(false)` if a sample is still
    /// pending. `frame` must belong to the sampler's device.
    pub fn request(
        &mut self,
        frame: &FrameSnapshot,
        region: RegionRect,
        width: u32,
        height: u32,
    ) -> windows::core::Result<bool> {
        if self.pending.is_some() {
            return Ok(false);
        }
        let invalid = || Error::from(E_INVALIDARG);
        let region =
            RegionRect::new(region.x, region.y, region.w, region.h).map_err(|_| invalid())?;
        let content = frame.content_size;
        if width == 0
            || height == 0
            || content.is_empty()
            || content.width > frame.texture_size.width
            || content.height > frame.texture_size.height
        {
            return Err(invalid());
        }
        let (width, height) = clamp_size(width, height);
        let p = match &mut self.pipeline {
            Some(p) => p,
            slot => slot.insert(Pipeline::new(&self.gpu)?),
        };
        if self
            .target
            .as_ref()
            .is_some_and(|t| (t.width, t.height) != (width, height))
        {
            self.target = None;
        }
        let t = match &mut self.target {
            Some(t) => t,
            slot => slot.insert(Target::new(&self.gpu, width, height)?),
        };
        let cb = constants(frame, region, width, height);
        let ctx = self.gpu.context();
        {
            let _lock = DeviceLock::new(&p.multithread);
            // SAFETY: all objects belong to `self.gpu`; `cb` is valid for the update call and
            // has the buffer's size; every bound resource is unbound before the lock is left.
            unsafe {
                ctx.UpdateSubresource(&p.cb, 0, None, (&cb as *const Cb).cast(), 0, 0);
                ctx.OMSetRenderTargets(Some(&[Some(t.rtv.clone())]), None);
                ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: width as f32,
                    Height: height as f32,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                }]));
                ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                ctx.VSSetShader(&p.vs, None);
                ctx.PSSetShader(&p.ps, None);
                ctx.PSSetConstantBuffers(0, Some(&[Some(p.cb.clone())]));
                ctx.PSSetShaderResources(0, Some(&[Some(frame.srv.clone())]));
                ctx.PSSetSamplers(0, Some(&[Some(p.sampler.clone())]));
                ctx.Draw(3, 0);
                ctx.PSSetShaderResources(0, Some(&[None]));
                ctx.PSSetSamplers(0, Some(&[None]));
                ctx.PSSetConstantBuffers(0, Some(&[None]));
                ctx.VSSetShader(None, None);
                ctx.PSSetShader(None, None);
                ctx.OMSetRenderTargets(None, None);
                ctx.CopyResource(&t.staging, &t.texture);
                // Submit now, so a later non-blocking map can succeed on an idle context.
                ctx.Flush();
            }
        }
        self.pending = Some(frame.generation);
        Ok(true)
    }

    /// Reads the pending sample if the GPU is done. Never blocks.
    pub fn poll(&mut self) -> windows::core::Result<Option<SampleImage>> {
        let (Some(generation), Some(t)) = (self.pending, self.target.as_ref()) else {
            return Ok(None);
        };
        let ctx = self.gpu.context();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: valid staging texture and out pointer; DO_NOT_WAIT never blocks.
        let res = unsafe {
            ctx.Map(
                &t.staging,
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
                self.pending = None;
                return Err(e);
            }
        }
        self.pending = None;
        let row = t.width as usize * 4;
        let mut bgra = Vec::with_capacity(row * t.height as usize);
        // SAFETY: a successful Map gives `RowPitch` bytes per row, at least `row` of them
        // used, for `height` rows; unmapped right after the copy.
        unsafe {
            let base = mapped.pData as *const u8;
            for y in 0..t.height as usize {
                bgra.extend_from_slice(std::slice::from_raw_parts(
                    base.add(y * mapped.RowPitch as usize),
                    row,
                ));
            }
            ctx.Unmap(&t.staging, 0);
        }
        Ok(Some(SampleImage {
            width: t.width,
            height: t.height,
            bgra,
            generation,
        }))
    }

    /// For worker threads: polls with short sleeps until done or `timeout`. `Ok(None)` on
    /// timeout (the sample stays pending) or if nothing is pending.
    pub fn wait(&mut self, timeout: Duration) -> windows::core::Result<Option<SampleImage>> {
        let t0 = Instant::now();
        while self.pending() {
            if let Some(image) = self.poll()? {
                return Ok(Some(image));
            }
            if t0.elapsed() >= timeout {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{gpu, snapshot};

    const RED: [u8; 4] = [0, 0, 255, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const BLUE: [u8; 4] = [255, 0, 0, 255];
    const GREY: [u8; 4] = [128, 128, 128, 0]; // alpha 0: the sample must still be opaque
    const WHITE: [u8; 4] = [255, 255, 255, 255];
    const WAIT: Duration = Duration::from_secs(5);

    /// Four coloured quadrants and a 2 px white border.
    fn quadrants(w: u32, h: u32) -> impl Fn(u32, u32) -> [u8; 4] {
        move |x, y| {
            if x < 2 || y < 2 || x >= w - 2 || y >= h - 2 {
                return WHITE;
            }
            match (x < w / 2, y < h / 2) {
                (true, true) => RED,
                (false, true) => GREEN,
                (true, false) => BLUE,
                (false, false) => GREY,
            }
        }
    }

    fn px(i: &SampleImage, x: u32, y: u32) -> [u8; 4] {
        let o = ((y * i.width + x) * 4) as usize;
        [i.bgra[o], i.bgra[o + 1], i.bgra[o + 2], i.bgra[o + 3]]
    }

    fn assert_near(actual: [u8; 4], expected: [u8; 4]) {
        for c in 0..3 {
            assert!(
                actual[c].abs_diff(expected[c]) <= 2,
                "{actual:?} != {expected:?}"
            );
        }
        assert_eq!(actual[3], 255);
    }

    fn sample(
        s: &mut RegionSampler,
        f: &FrameSnapshot,
        r: RegionRect,
        w: u32,
        h: u32,
    ) -> SampleImage {
        assert!(s.request(f, r, w, h).unwrap());
        s.wait(WAIT).unwrap().expect("sample timed out")
    }

    #[test]
    fn colours_orientation_and_thin_borders_survive_downscale() {
        let Some(gpu) = gpu() else { return };
        let f = snapshot(&gpu, (1920, 1080), (1920, 1080), quadrants(1920, 1080));
        let mut s = RegionSampler::new(gpu);
        let i = sample(&mut s, &f, RegionRect::FULL, 640, 360);
        assert_eq!((i.width, i.height, i.generation), (640, 360, 1));
        assert_eq!(i.bgra.len(), 640 * 360 * 4);
        assert_near(px(&i, 160, 90), RED);
        assert_near(px(&i, 480, 90), GREEN);
        assert_near(px(&i, 160, 270), BLUE);
        assert_near(px(&i, 480, 270), [128, 128, 128, 255]);
        // 2 white + 1 red source column average into the first output column.
        assert_near(px(&i, 0, 90), [170, 170, 255, 255]);
        assert_near(px(&i, 160, 0), [170, 170, 255, 255]);
        assert_near(px(&i, 1, 90), RED);
        assert!(!s.pending());
        assert!(s.poll().unwrap().is_none());
    }

    #[test]
    fn region_ignores_neighbours_and_stale_texels() {
        let Some(gpu) = gpu() else { return };
        // The texture is larger than the content, as after a window shrank.
        let pattern = quadrants(640, 360);
        let f = snapshot(&gpu, (800, 480), (640, 360), |x, y| {
            if x < 640 && y < 360 {
                pattern(x, y)
            } else {
                WHITE
            }
        });
        let mut s = RegionSampler::new(gpu);
        // Top-right quadrant without the border: pure green up to the edges.
        let r = RegionRect::new(0.5, 2.0 / 360.0, 318.0 / 640.0, 178.0 / 360.0).unwrap();
        for (w, h) in [(64, 36), (318, 178), (640, 360)] {
            let i = sample(&mut s, &f, r, w, h);
            assert_eq!((i.width, i.height), (w, h));
            for (x, y) in [
                (0, 0),
                (w - 1, 0),
                (0, h - 1),
                (w - 1, h - 1),
                (w / 2, h / 2),
            ] {
                assert_near(px(&i, x, y), GREEN);
            }
        }
    }

    #[test]
    fn size_is_clamped_pending_refused_and_bad_input_rejected() {
        let Some(gpu) = gpu() else { return };
        assert_eq!(clamp_size(2560, 1440), (1280, 720));
        assert_eq!(clamp_size(10, 5000), (3, 1280));
        let f = snapshot(&gpu, (64, 64), (64, 64), |_, _| RED);
        let mut s = RegionSampler::new(gpu);
        assert!(s.wait(WAIT).unwrap().is_none());
        assert!(s.request(&f, RegionRect::FULL, 0, 8).is_err());
        assert!(s.request(&f, RegionRect::FULL, 2560, 1440).unwrap());
        assert!(s.pending());
        assert!(!s.request(&f, RegionRect::FULL, 8, 8).unwrap());
        let i = s.wait(WAIT).unwrap().unwrap();
        assert_eq!((i.width, i.height), (1280, 720));
        s.clear();
        assert!(!s.pending());
        assert_near(px(&sample(&mut s, &f, RegionRect::FULL, 8, 8), 7, 7), RED);
    }

    #[test]
    fn two_samplers_in_parallel_do_not_disturb_each_other() {
        let Some(gpu) = gpu() else { return };
        let f = snapshot(&gpu, (640, 360), (640, 360), quadrants(640, 360));
        let workers: Vec<_> = [
            (0.1, 0.1, RED, 64),
            (0.6, 0.1, GREEN, 96),
            (0.1, 0.6, BLUE, 80),
        ]
        .into_iter()
        .map(|(x, y, colour, side)| {
            let (gpu, f) = (gpu.clone(), f.clone());
            std::thread::spawn(move || {
                let mut s = RegionSampler::new(gpu);
                let r = RegionRect::new(x, y, 0.3, 0.3).unwrap();
                for _ in 0..100 {
                    let i = sample(&mut s, &f, r, side, side);
                    assert_near(px(&i, 0, 0), colour);
                    assert_near(px(&i, side / 2, side / 2), colour);
                    assert_near(px(&i, side - 1, side - 1), colour);
                }
            })
        })
        .collect();
        for w in workers {
            w.join().unwrap();
        }
        // SAFETY: plain query on a live device.
        unsafe { gpu.device().GetDeviceRemovedReason() }.unwrap();
    }

    #[test]
    fn measure_640x360() {
        let Some(gpu) = gpu() else { return };
        let f = snapshot(&gpu, (1920, 1080), (1920, 1080), quadrants(1920, 1080));
        let mut s = RegionSampler::new(gpu);
        sample(&mut s, &f, RegionRect::FULL, 640, 360); // compile + allocate
        let (mut request, mut total): (Vec<_>, Vec<_>) = (0..50)
            .map(|_| {
                let t0 = Instant::now();
                assert!(s.request(&f, RegionRect::FULL, 640, 360).unwrap());
                let issued = t0.elapsed();
                s.wait(WAIT).unwrap().unwrap();
                (issued, t0.elapsed())
            })
            .unzip();
        request.sort();
        total.sort();
        println!(
            "640x360 from 1920x1080, median of 50: request {:?}, request to image {:?} (max {:?})",
            request[25], total[25], total[49]
        );
    }
}
