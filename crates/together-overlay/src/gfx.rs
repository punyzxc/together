//! D3D11 pipeline and per-card DirectComposition swap chain.

use crate::{OverlayError, Result};
use together_core::{Border, PixelRect, Shape, SourceState};
use windows::core::{s, Interface};
use windows::Win32::Foundation::{E_POINTER, HWND};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

const HLSL: &str = include_str!("shader.hlsl");

#[repr(C)]
#[derive(Clone, Copy)]
struct Cb {
    crop: [f32; 4],
    size: [f32; 2],
    shape: f32,
    border: f32,
    bcolor: [f32; 4],
    radius: f32,
    mode: f32,
    pad: [f32; 2],
}

/// What a card shows and how.
pub(crate) struct DrawParams<'a> {
    pub srv: Option<&'a ID3D11ShaderResourceView>,
    /// Allocated texture size (for UV) in pixels.
    pub tex_size: (u32, u32),
    /// Crop rectangle in texture pixels.
    pub crop: PixelRect,
    pub shape: Shape,
    pub border: Border,
    pub state: SourceState,
}

/// Pixel data copied from a card's back buffer (BGRA, premultiplied alpha).
#[derive(Debug, Clone)]
pub struct Readback {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes, tightly packed, B G R A.
    pub bgra: Vec<u8>,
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
}

/// Shared pipeline objects of the overlay thread.
pub(crate) struct Pipeline {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    multithread: ID3D11Multithread,
    factory: IDXGIFactory2,
    pub dcomp: IDCompositionDevice,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cb: ID3D11Buffer,
    sampler: ID3D11SamplerState,
}

fn null_err() -> OverlayError {
    OverlayError::Windows(windows::core::Error::from(E_POINTER))
}

fn compile(entry: windows::core::PCSTR, target: windows::core::PCSTR) -> Result<ID3DBlob> {
    let mut code = None;
    // SAFETY: the source slice is valid for the call; `code` is a valid out slot.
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
    }
    code.ok_or_else(null_err)
}

fn blob_bytes(b: &ID3DBlob) -> &[u8] {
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
        let vsb = compile(s!("vs"), s!("vs_5_0"))?;
        let psb = compile(s!("ps"), s!("ps_5_0"))?;
        let (mut vs, mut ps, mut cb, mut sampler) = (None, None, None, None);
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
        // SAFETY: bytecode slices live for the calls; out params are valid Option slots.
        unsafe {
            device.CreateVertexShader(blob_bytes(&vsb), None, Some(&mut vs))?;
            device.CreatePixelShader(blob_bytes(&psb), None, Some(&mut ps))?;
            device.CreateBuffer(&bd, None, Some(&mut cb))?;
            device.CreateSamplerState(&sd, Some(&mut sampler))?;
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
            sampler: sampler.ok_or_else(null_err)?,
        })
    }
}

/// Holds the device lock for the duration of a multi-call pipeline sequence.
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

/// A card's composition swap chain bound to its window.
pub(crate) struct CardSurface {
    swap_chain: IDXGISwapChain1,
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
        // SAFETY: no back-buffer views are alive between draws (RTVs are per call).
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
    /// CPU *before* `Present` (after a flip-model present buffer 0 is a different, older buffer).
    pub fn draw(
        &self,
        p: &Pipeline,
        dp: &DrawParams<'_>,
        readback: bool,
    ) -> Result<Option<Readback>> {
        let (shape_id, radius) = match dp.shape {
            Shape::Rect | Shape::Square => (0.0, 0.0),
            Shape::Rounded { radius } => (0.0, radius.max(0.0)),
            Shape::Circle => (1.0, 0.0),
            Shape::Oval => (2.0, 0.0),
            Shape::Heart => (3.0, 0.0),
        };
        let (tw, th) = (dp.tex_size.0.max(1) as f32, dp.tex_size.1.max(1) as f32);
        let mode = match (dp.state, dp.srv.is_some()) {
            (_, false) => 3.0,
            (SourceState::Live, true) => 0.0,
            (SourceState::Paused, true) => 1.0,
            (SourceState::Lost, true) => 2.0,
        };
        let c = dp.border.rgba;
        let cb = Cb {
            crop: [
                dp.crop.x as f32 / tw,
                dp.crop.y as f32 / th,
                (dp.crop.x + dp.crop.width) as f32 / tw,
                (dp.crop.y + dp.crop.height) as f32 / th,
            ],
            size: [self.width as f32, self.height as f32],
            shape: shape_id,
            border: dp.border.width.max(0.0),
            bcolor: [
                c[0] as f32 / 255.0,
                c[1] as f32 / 255.0,
                c[2] as f32 / 255.0,
                c[3] as f32 / 255.0,
            ],
            radius,
            mode,
            pad: [0.0; 2],
        };
        let _lock = DeviceLock::new(&p.multithread);
        let ctx = &p.context;
        // SAFETY: all objects belong to `p.device`; `cb` is valid for the UpdateSubresource call;
        // the render target view is dropped before Present.
        unsafe {
            let back: ID3D11Texture2D = self.swap_chain.GetBuffer(0)?;
            let mut rtv = None;
            p.device
                .CreateRenderTargetView(&back, None, Some(&mut rtv))?;
            let rtv = rtv.ok_or_else(null_err)?;
            ctx.UpdateSubresource(&p.cb, 0, None, (&cb as *const Cb).cast(), 0, 0);
            ctx.OMSetRenderTargets(Some(&[Some(rtv)]), None);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: self.width as f32,
                Height: self.height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&p.vs, None);
            ctx.PSSetShader(&p.ps, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(p.cb.clone())]));
            ctx.PSSetShaderResources(0, Some(&[dp.srv.cloned()]));
            ctx.PSSetSamplers(0, Some(&[Some(p.sampler.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&[None]));
            ctx.OMSetRenderTargets(None, None);
            let image = if readback {
                Some(self.read_back(p, &back)?)
            } else {
                None
            };
            self.swap_chain.Present(0, DXGI_PRESENT(0)).ok()?;
            Ok(image)
        }
    }

    /// # Safety
    /// `back` must be this swap chain's buffer on `p.device` and the device lock must be held.
    unsafe fn read_back(&self, p: &Pipeline, back: &ID3D11Texture2D) -> Result<Readback> {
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
        })
    }
}
