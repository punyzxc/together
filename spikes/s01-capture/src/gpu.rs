//! One D3D11 device, shaders, and per-card DirectComposition swap chain rendering.
use crate::util::Region;
use windows::core::{s, Interface};
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

const HLSL: &str = r#"
cbuffer CB : register(b0) {
  float4 crop;      // uv rect x0,y0,x1,y1 in source texture
  float2 size;      // card size in px
  float shape;      // 0 rounded, 1 circle, 2 heart
  float border;     // px
  float4 bcolor;    // border colour
  float radius;
  float3 pad;
};
Texture2D tex : register(t0);
SamplerState smp : register(s0);
struct VSO { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
VSO vs(uint id : SV_VertexID) {
  VSO o; float2 p = float2((id << 1) & 2, id & 2);
  o.uv = p; o.pos = float4(p * float2(2, -2) + float2(-1, 1), 0, 1); return o;
}
float dot2(float2 v) { return dot(v, v); }
float sdHeart(float2 p) {
  p.x = abs(p.x);
  if (p.y + p.x > 1.0) return sqrt(dot2(p - float2(0.25, 0.75))) - sqrt(2.0) / 4.0;
  return sqrt(min(dot2(p - float2(0.0, 1.0)), dot2(p - 0.5 * max(p.x + p.y, 0.0)))) * sign(p.x - p.y);
}
float sdRound(float2 p, float2 b, float r) {
  float2 q = abs(p) - b + r;
  return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
}
float4 ps(VSO i) : SV_Target {
  float2 p = (i.uv - 0.5) * size;
  float d;
  if (shape < 0.5) d = sdRound(p, size * 0.5, radius);
  else if (shape < 1.5) d = length(p) - min(size.x, size.y) * 0.5;
  else {
    float s = min(size.x, size.y) * 0.5 / 0.62;
    float2 q = float2(p.x, -p.y) / s + float2(0.0, 0.6);
    d = sdHeart(q) * s;
  }
  float a = saturate(0.5 - d);
  float2 uv = lerp(crop.xy, crop.zw, i.uv);
  float3 c = tex.SampleLevel(smp, uv, 0).rgb;
  float bm = saturate(d + border + 0.5);
  c = lerp(c, bcolor.rgb, bm);
  return float4(c * a, a);
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct Cb {
    crop: [f32; 4],
    size: [f32; 2],
    shape: f32,
    border: f32,
    bcolor: [f32; 4],
    radius: f32,
    pad: [f32; 3],
}

pub struct Gpu {
    pub dev: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub dxgi: IDXGIDevice,
    pub factory: IDXGIFactory2,
    pub dcomp: IDCompositionDevice,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cb: ID3D11Buffer,
    smp: ID3D11SamplerState,
}

fn compile(entry: windows::core::PCSTR, target: windows::core::PCSTR) -> windows::core::Result<ID3DBlob> {
    let mut code = None;
    let mut err = None;
    // SAFETY: source slice valid for the call; out params are valid Option slots.
    let r = unsafe { D3DCompile(HLSL.as_ptr() as *const _, HLSL.len(), None, None, None, entry, target, 0, 0, &mut code, Some(&mut err)) };
    if let Err(e) = r {
        if let Some(b) = err {
            // SAFETY: blob buffer is valid for GetBufferSize bytes.
            let m = unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()) };
            eprintln!("HLSL error: {}", String::from_utf8_lossy(m));
        }
        return Err(e);
    }
    Ok(code.unwrap())
}

impl Gpu {
    pub fn new() -> windows::core::Result<Gpu> {
        let mut dev = None;
        let mut ctx = None;
        // SAFETY: out params valid; default adapter, BGRA support needed for DComp/WinRT interop.
        unsafe {
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, Some(&[D3D_FEATURE_LEVEL_11_0]), D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx))?;
        }
        let dev = dev.unwrap();
        let ctx = ctx.unwrap();
        let mt: ID3D11Multithread = ctx.cast()?;
        // SAFETY: the device is shared between the capture callback thread and the render thread.
        unsafe {
            let _ = mt.SetMultithreadProtected(true);
        }
        let dxgi: IDXGIDevice = dev.cast()?;
        // SAFETY: DXGI/DComp factory calls with valid device.
        let (factory, dcomp): (IDXGIFactory2, IDCompositionDevice) = unsafe { (CreateDXGIFactory1()?, DCompositionCreateDevice(&dxgi)?) };
        let vsb = compile(s!("vs"), s!("vs_5_0"))?;
        let psb = compile(s!("ps"), s!("ps_5_0"))?;
        // SAFETY: blobs live for the call; out params valid.
        unsafe {
            let vsc = std::slice::from_raw_parts(vsb.GetBufferPointer() as *const u8, vsb.GetBufferSize());
            let psc = std::slice::from_raw_parts(psb.GetBufferPointer() as *const u8, psb.GetBufferSize());
            let mut vs = None;
            let mut ps = None;
            dev.CreateVertexShader(vsc, None, Some(&mut vs))?;
            dev.CreatePixelShader(psc, None, Some(&mut ps))?;
            let bd = D3D11_BUFFER_DESC { ByteWidth: std::mem::size_of::<Cb>() as u32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
            let mut cb = None;
            dev.CreateBuffer(&bd, None, Some(&mut cb))?;
            let sd = D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxLOD: f32::MAX, ..Default::default() };
            let mut smp = None;
            dev.CreateSamplerState(&sd, Some(&mut smp))?;
            Ok(Gpu { dev, ctx, dxgi, factory, dcomp, vs: vs.unwrap(), ps: ps.unwrap(), cb: cb.unwrap(), smp: smp.unwrap() })
        }
    }
}

/// A card: composition swap chain bound to a window through DirectComposition.
pub struct CardGfx {
    pub sc: IDXGISwapChain1,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    pub w: u32,
    pub h: u32,
}

impl CardGfx {
    pub fn new(gpu: &Gpu, hwnd: HWND, w: u32, h: u32) -> windows::core::Result<CardGfx> {
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w,
            Height: h,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
            ..Default::default()
        };
        // SAFETY: valid device/desc; DComp objects are kept alive in the struct.
        unsafe {
            let sc = gpu.factory.CreateSwapChainForComposition(&gpu.dev, &desc, None)?;
            let target = gpu.dcomp.CreateTargetForHwnd(hwnd, true)?;
            let visual = gpu.dcomp.CreateVisual()?;
            visual.SetContent(&sc)?;
            target.SetRoot(&visual)?;
            gpu.dcomp.Commit()?;
            Ok(CardGfx { sc, _target: target, _visual: visual, w, h })
        }
    }

    pub fn resize(&mut self, w: u32, h: u32) -> windows::core::Result<()> {
        if w == 0 || h == 0 || (w == self.w && h == self.h) {
            return Ok(());
        }
        // SAFETY: no outstanding references to the back buffer (RTV is per-frame and released).
        unsafe { self.sc.ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))? };
        self.w = w;
        self.h = h;
        Ok(())
    }

    /// Draws `crop` (in source texture pixels) of `srv` with the given shape. Present(0) without vsync.
    pub fn draw(&self, gpu: &Gpu, srv: &ID3D11ShaderResourceView, tex_dim: (u32, u32), crop: Region, shape: u32, border_px: f32) -> windows::core::Result<()> {
        let (tw, th) = (tex_dim.0 as f32, tex_dim.1 as f32);
        let cb = Cb {
            crop: [crop.x as f32 / tw, crop.y as f32 / th, (crop.x + crop.w) as f32 / tw, (crop.y + crop.h) as f32 / th],
            size: [self.w as f32, self.h as f32],
            shape: shape as f32,
            border: border_px,
            bcolor: [1.0, 1.0, 1.0, 1.0],
            radius: 24.0,
            pad: [0.0; 3],
        };
        // SAFETY: all D3D objects belong to gpu.dev; the cb pointer is valid for the call.
        unsafe {
            let back: ID3D11Texture2D = self.sc.GetBuffer(0)?;
            let mut rtv = None;
            gpu.dev.CreateRenderTargetView(&back, None, Some(&mut rtv))?;
            let c = &gpu.ctx;
            c.UpdateSubresource(&gpu.cb, 0, None, &cb as *const _ as *const _, 0, 0);
            c.OMSetRenderTargets(Some(&[rtv]), None);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: self.w as f32, Height: self.h as f32, MinDepth: 0.0, MaxDepth: 1.0 }]));
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&gpu.vs, None);
            c.PSSetShader(&gpu.ps, None);
            c.PSSetConstantBuffers(0, Some(&[Some(gpu.cb.clone())]));
            c.PSSetShaderResources(0, Some(&[Some(srv.clone())]));
            c.PSSetSamplers(0, Some(&[Some(gpu.smp.clone())]));
            c.Draw(3, 0);
            c.OMSetRenderTargets(None, None);
            self.sc.Present(0, DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }
}
