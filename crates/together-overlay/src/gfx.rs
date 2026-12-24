//! D3D11 pipeline, sprite textures and per-card DirectComposition swap chain.

use crate::costume::stage::{Shot, Stage};
use crate::decor::{Quad, SpriteImage, SHADOW_ALPHA, SHADOW_BLUR, SHADOW_DY};
use crate::{CardLook, OverlayError, Result};
use std::cell::{Cell, RefCell};
use together_core::{Shape, SourceState};
use windows::core::{s, Interface};
use windows::Win32::Foundation::{E_POINTER, HWND};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

const HLSL: &str = include_str!("shader.hlsl");

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Cb {
    crop: [f32; 4],
    frame: [f32; 4],
    vshape: [f32; 4],
    bcolor: [f32; 4],
    params: [f32; 4],
    quad: [f32; 4],
    quad2: [f32; 4],
    extra: [f32; 4],
}

/// A decor layer ready to draw.
pub(crate) struct Sprite {
    pub srv: ID3D11ShaderResourceView,
    /// In video pixels.
    pub quad: Quad,
    pub alpha: f32,
    pub clip: bool,
}

/// What a card shows and how.
pub(crate) struct Scene<'a> {
    pub srv: Option<&'a ID3D11ShaderResourceView>,
    /// Crop rectangle in texture UV: x0, y0, x1, y1.
    pub uv: [f32; 4],
    pub video: (u32, u32),
    /// `[left, top, right, bottom]` of the surface around the video.
    pub margin: [u32; 4],
    pub dpi_scale: f32,
    pub look: CardLook,
    pub state: SourceState,
    pub behind: Vec<Sprite>,
    pub front: Vec<Sprite>,
    /// Things worn on the head: over the video, under the frame.
    pub costume: Option<Shot<'a>>,
}

/// Pixel data copied from a card's back buffer (BGRA, premultiplied alpha).
#[derive(Debug, Clone)]
pub struct Readback {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes, tightly packed, B G R A.
    pub bgra: Vec<u8>,
    /// `[left, top, right, bottom]` pixels of the surface around the video rect.
    pub margin: [u32; 4],
}

impl Readback {
    /// Returns `[b, g, r, a]` at (x, y); out-of-range coordinates give zeros.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        if x >= self.width || y >= self.height {
            return [0; 4];
        }
        let i = ((y * self.width + x) * 4) as usize;
        [
            self.bgra[i],
            self.bgra[i + 1],
            self.bgra[i + 2],
            self.bgra[i + 3],
        ]
    }

    /// Only the video rect (margins cut off).
    pub fn video(&self) -> Readback {
        let [l, t, r, b] = self.margin;
        let width = self.width.saturating_sub(l + r);
        let height = self.height.saturating_sub(t + b);
        let mut bgra = Vec::with_capacity((width * height * 4) as usize);
        for y in t..t + height {
            let i = ((y * self.width + l) * 4) as usize;
            bgra.extend_from_slice(&self.bgra[i..i + (width * 4) as usize]);
        }
        Readback {
            width,
            height,
            bgra,
            margin: [0; 4],
        }
    }
}

/// Shared pipeline objects of the overlay thread.
pub(crate) struct Pipeline {
    pub device: ID3D11Device,
    context: ID3D11DeviceContext,
    multithread: ID3D11Multithread,
    factory: IDXGIFactory2,
    dcomp: IDCompositionDevice,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cb: ID3D11Buffer,
    /// What `cb` currently holds, to skip identical uploads.
    cb_shadow: Cell<Option<Cb>>,
    sampler: ID3D11SamplerState,
    blend: ID3D11BlendState,
    raster: ID3D11RasterizerState,
    /// Draws costumes; created when the first one is worn.
    stage: RefCell<Option<Stage>>,
}

pub(crate) fn null_err() -> OverlayError {
    OverlayError::Windows(windows::core::Error::from(E_POINTER))
}

pub(crate) fn compile(
    source: &str,
    entry: windows::core::PCSTR,
    target: windows::core::PCSTR,
) -> Result<ID3DBlob> {
    let mut code = None;
    // SAFETY: the source slice is valid for the call; `code` is a valid out slot.
    unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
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
    }
    code.ok_or_else(null_err)
}

pub(crate) fn blob_bytes(b: &ID3DBlob) -> &[u8] {
    // SAFETY: the blob owns `GetBufferSize` readable bytes at `GetBufferPointer` while borrowed.
    unsafe { std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize()) }
}

impl Pipeline {
    pub fn new(device: &ID3D11Device) -> Result<Pipeline> {
        let dxgi: IDXGIDevice = device.cast()?;
        // SAFETY: adapter/factory/context queries on live interfaces.
        let (factory, context, dcomp) = unsafe {
            let adapter = dxgi.GetAdapter()?;
            let factory: IDXGIFactory2 = adapter.GetParent()?;
            let ctx = device.GetImmediateContext()?;
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            (factory, ctx, dcomp)
        };
        let multithread: ID3D11Multithread = context.cast()?;
        let vsb = compile(HLSL, s!("vs"), s!("vs_5_0"))?;
        let psb = compile(HLSL, s!("ps"), s!("ps_5_0"))?;
        let (mut vs, mut ps, mut cb, mut sampler) = (None, None, None, None);
        let (mut blend, mut raster) = (None, None);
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
        // Premultiplied "over".
        let mut bl = D3D11_BLEND_DESC::default();
        bl.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let rd = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            ..Default::default()
        };
        // SAFETY: bytecode slices live for the calls; out params are valid Option slots.
        unsafe {
            device.CreateVertexShader(blob_bytes(&vsb), None, Some(&mut vs))?;
            device.CreatePixelShader(blob_bytes(&psb), None, Some(&mut ps))?;
            device.CreateBuffer(&bd, None, Some(&mut cb))?;
            device.CreateSamplerState(&sd, Some(&mut sampler))?;
            device.CreateBlendState(&bl, Some(&mut blend))?;
            device.CreateRasterizerState(&rd, Some(&mut raster))?;
        }
        Ok(Pipeline {
            device: device.clone(),
            context,
            multithread,
            factory,
            dcomp,
            vs: vs.ok_or_else(null_err)?,
            ps: ps.ok_or_else(null_err)?,
            cb: cb.ok_or_else(null_err)?,
            cb_shadow: Cell::new(None),
            sampler: sampler.ok_or_else(null_err)?,
            blend: blend.ok_or_else(null_err)?,
            raster: raster.ok_or_else(null_err)?,
            stage: RefCell::new(None),
        })
    }

    /// Uploads a sprite as a premultiplied, mipmapped texture.
    pub fn upload(&self, img: &SpriteImage) -> Result<ID3D11ShaderResourceView> {
        if !img.is_valid() {
            return Err(OverlayError::InvalidImage);
        }
        let mut px = img.rgba.clone();
        for p in px.as_chunks_mut::<4>().0 {
            let a = u32::from(p[3]);
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * a + 127) / 255) as u8;
            }
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: img.width,
            Height: img.height,
            MipLevels: 0,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
            ..Default::default()
        };
        let _lock = DeviceLock::new(&self.multithread);
        let (mut tex, mut srv) = (None, None);
        // SAFETY: valid descriptor and out slots; `px` holds `height` rows of `width * 4` bytes
        // for the top mip level written by UpdateSubresource.
        unsafe {
            self.device.CreateTexture2D(&desc, None, Some(&mut tex))?;
            let tex: ID3D11Texture2D = tex.ok_or_else(null_err)?;
            self.context
                .UpdateSubresource(&tex, 0, None, px.as_ptr().cast(), img.width * 4, 0);
            self.device
                .CreateShaderResourceView(&tex, None, Some(&mut srv))?;
            let srv: ID3D11ShaderResourceView = srv.ok_or_else(null_err)?;
            self.context.GenerateMips(&srv);
            Ok(srv)
        }
    }

    /// Frees what no costume uses any more; all of it if `none` is worn.
    pub fn sweep_costumes(&self, none: bool) {
        let mut stage = self.stage.borrow_mut();
        if none {
            *stage = None;
        } else if let Some(s) = stage.as_mut() {
            s.sweep();
        }
    }

    /// True once the device was removed or reset.
    pub fn device_lost(&self) -> bool {
        // SAFETY: plain query on a live device.
        unsafe { self.device.GetDeviceRemovedReason() }.is_err()
    }

    /// # Safety
    /// The device lock must be held and the pipeline state bound.
    unsafe fn quad(&self, cb: Cb, srv: Option<&ID3D11ShaderResourceView>) {
        if self.cb_shadow.get() != Some(cb) {
            self.context
                .UpdateSubresource(&self.cb, 0, None, (&cb as *const Cb).cast(), 0, 0);
            self.cb_shadow.set(Some(cb));
        }
        self.context.PSSetShaderResources(0, Some(&[srv.cloned()]));
        self.context.Draw(4, 0);
    }
}

/// Holds the device lock for the duration of a multi-call pipeline sequence.
pub(crate) struct DeviceLock<'a>(&'a ID3D11Multithread);

pub(crate) fn lock_device(m: &ID3D11Multithread) -> DeviceLock<'_> {
    DeviceLock::new(m)
}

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

/// A card's composition swap chain bound to its visual window.
pub(crate) struct CardSurface {
    swap_chain: IDXGISwapChain1,
    /// View of buffer 0, reused until the buffers are resized.
    rtv: Option<ID3D11RenderTargetView>,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    pub width: u32,
    pub height: u32,
}

impl CardSurface {
    pub fn new(p: &Pipeline, hwnd: HWND, width: u32, height: u32) -> Result<CardSurface> {
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            ..Default::default()
        };
        // SAFETY: valid device/descriptor; DComp objects are kept alive in the returned struct.
        unsafe {
            let swap_chain = p
                .factory
                .CreateSwapChainForComposition(&p.device, &desc, None)?;
            let target = p.dcomp.CreateTargetForHwnd(hwnd, true)?;
            let visual = p.dcomp.CreateVisual()?;
            visual.SetContent(&swap_chain)?;
            target.SetRoot(&visual)?;
            p.dcomp.Commit()?;
            Ok(CardSurface {
                swap_chain,
                rtv: None,
                _target: target,
                _visual: visual,
                width,
                height,
            })
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        if width == 0 || height == 0 || (width == self.width && height == self.height) {
            return Ok(());
        }
        self.rtv = None;
        // SAFETY: the only back-buffer view was released above.
        unsafe {
            self.swap_chain.ResizeBuffers(
                0,
                width,
                height,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )?;
        }
        self.width = width;
        self.height = height;
        Ok(())
    }

    /// Renders one frame and presents it. With `readback`, the back buffer is copied to the
    /// CPU *before* `Present` (after a flip-model present buffer 0 holds older content).
    pub fn draw(
        &mut self,
        p: &Pipeline,
        sc: &Scene<'_>,
        readback: bool,
    ) -> Result<Option<Readback>> {
        let (shape_id, radius) = match sc.look.shape {
            Shape::Rect | Shape::Square => (0.0, 0.0),
            Shape::Rounded { radius } => (0.0, radius.max(0.0)),
            Shape::Circle => (1.0, 0.0),
            Shape::Oval => (2.0, 0.0),
            Shape::Heart => (3.0, 0.0),
        };
        let mode = match (sc.state, sc.srv.is_some()) {
            (_, false) => 3.0,
            (SourceState::Live, true) => 0.0,
            (SourceState::Paused, true) => 1.0,
            (SourceState::Lost, true) => 2.0,
        };
        let c = sc.look.border.rgba;
        let (sw, sh) = (self.width as f32, self.height as f32);
        let (vw, vh) = (sc.video.0 as f32, sc.video.1 as f32);
        let (ox, oy) = (sc.margin[0] as f32, sc.margin[1] as f32);
        let k = sc.dpi_scale;
        let base = Cb {
            crop: sc.uv,
            frame: [sw, sh, ox + vw * 0.5, oy + vh * 0.5],
            vshape: [vw, vh, shape_id, radius],
            bcolor: c.map(|v| f32::from(v) / 255.0),
            params: [sc.look.border.width.max(0.0), mode, sc.look.opacity, 1.0],
            quad: [ox + vw * 0.5, oy + vh * 0.5, vw * 0.5, 0.0],
            quad2: [0.0, vh * 0.5, 0.0, 1.0],
            extra: [SHADOW_BLUR * k, SHADOW_DY * k, SHADOW_ALPHA, k.max(1.0)],
        };
        let _lock = DeviceLock::new(&p.multithread);
        let ctx = &p.context;
        // SAFETY: all objects belong to `p.device`; the device lock is held; `rtv` is a view of
        // this swap chain's buffer 0, released before any ResizeBuffers.
        unsafe {
            let back: ID3D11Texture2D = self.swap_chain.GetBuffer(0)?;
            if self.rtv.is_none() {
                let mut rtv = None;
                p.device
                    .CreateRenderTargetView(&back, None, Some(&mut rtv))?;
                self.rtv = rtv;
            }
            let rtv = self.rtv.clone().ok_or_else(null_err)?;
            ctx.ClearRenderTargetView(&rtv, &[0.0; 4]);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: sw,
                Height: sh,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            let bind = || {
                ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
                ctx.OMSetBlendState(&p.blend, None, u32::MAX);
                ctx.RSSetState(&p.raster);
                ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                ctx.VSSetShader(&p.vs, None);
                ctx.VSSetConstantBuffers(0, Some(&[Some(p.cb.clone())]));
                ctx.PSSetShader(&p.ps, None);
                ctx.PSSetConstantBuffers(0, Some(&[Some(p.cb.clone())]));
                ctx.PSSetSamplers(0, Some(&[Some(p.sampler.clone())]));
            };
            bind();
            if sc.look.shadow {
                let mut cb = base;
                cb.params[3] = 0.0;
                cb.quad = [sw * 0.5, sh * 0.5, sw * 0.5, 0.0];
                cb.quad2 = [0.0, sh * 0.5, 0.0, 1.0];
                p.quad(cb, None);
            }
            let sprite = |s: &Sprite| {
                let mut cb = base;
                cb.params[3] = 2.0;
                cb.quad = [
                    ox + s.quad.center.0,
                    oy + s.quad.center.1,
                    s.quad.ax.0,
                    s.quad.ax.1,
                ];
                cb.quad2 = [
                    s.quad.ay.0,
                    s.quad.ay.1,
                    f32::from(u8::from(s.clip)),
                    s.alpha,
                ];
                p.quad(cb, Some(&s.srv));
            };
            sc.behind.iter().for_each(sprite);
            p.quad(base, sc.srv);
            if let Some(shot) = &sc.costume {
                let mut stage = p.stage.borrow_mut();
                if stage.is_none() {
                    *stage = Some(Stage::new(&p.device)?);
                }
                if let Some(s) = stage.as_mut() {
                    s.draw(ctx, &rtv, (self.width, self.height), shot)?;
                }
                bind();
            }
            sc.front.iter().for_each(sprite);
            ctx.PSSetShaderResources(0, Some(&[None]));
            ctx.OMSetRenderTargets(None, None);
            let image = if readback {
                Some(self.read_back(p, &back, sc.margin)?)
            } else {
                None
            };
            self.swap_chain.Present(0, DXGI_PRESENT(0)).ok()?;
            Ok(image)
        }
    }

    /// # Safety
    /// `back` must be this swap chain's buffer on `p.device` and the device lock must be held.
    unsafe fn read_back(
        &self,
        p: &Pipeline,
        back: &ID3D11Texture2D,
        margin: [u32; 4],
    ) -> Result<Readback> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        back.GetDesc(&mut desc);
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        desc.MiscFlags = 0;
        let mut staging = None;
        p.device.CreateTexture2D(&desc, None, Some(&mut staging))?;
        let staging = staging.ok_or_else(null_err)?;
        p.context.CopyResource(&staging, back);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        p.context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let (w, h) = (desc.Width as usize, desc.Height as usize);
        let mut bgra = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            let row = std::slice::from_raw_parts(
                (map.pData as *const u8).add(y * map.RowPitch as usize),
                w * 4,
            );
            bgra.extend_from_slice(row);
        }
        p.context.Unmap(&staging, 0);
        Ok(Readback {
            width: desc.Width,
            height: desc.Height,
            bgra,
            margin,
        })
    }
}
