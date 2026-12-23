//! Draws a costume with Direct3D 11. Everything is created on first use: cards without a
//! costume cost nothing.

use super::{Costume, HeadPose, Model, Part, VERTEX};
use crate::{OverlayError, Result};
use std::collections::HashMap;
use std::sync::{Arc, Weak};
use windows::core::{s, PCSTR};
use windows::Win32::Foundation::E_POINTER;
use windows::Win32::Graphics::Direct3D::{
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

const HLSL: &str = include_str!("stage.hlsl");
const HEAD: &[u8] = include_bytes!("head.mesh");
/// Distance of the camera in centimetres of the head.
const EYE: f32 = 58.0;
const COLOUR: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;
const SAMPLES: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy)]
struct View {
    turn: [f32; 4],
    place: [f32; 4],
    frame: [f32; 4],
    ambient: [f32; 4],
    key: [f32; 4],
    from: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Thing {
    at: [f32; 4],
    tilt: [f32; 4],
    colour: [f32; 4],
    surface: [f32; 4],
}

/// Where the head is on the surface of the card.
pub(crate) struct Shot<'a> {
    pub costume: &'a Costume,
    pub pose: HeadPose,
    /// Middle of the head and one centimetre, in pixels of the surface.
    pub centre: (f32, f32),
    pub cm: f32,
    /// How much of it is there, `0..=1`.
    pub strength: f32,
}

struct Buffers {
    vertices: ID3D11Buffer,
    indices: ID3D11Buffer,
    many: u32,
    thing: Thing,
}

/// Pictures of the size of one card.
struct Canvas {
    size: (u32, u32),
    colour: ID3D11Texture2D,
    colour_view: ID3D11RenderTargetView,
    depth_view: ID3D11DepthStencilView,
    flat: ID3D11Texture2D,
    flat_view: ID3D11ShaderResourceView,
    head_target: ID3D11RenderTargetView,
    head_view: ID3D11ShaderResourceView,
}

pub(crate) struct Stage {
    device: ID3D11Device,
    layout: ID3D11InputLayout,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    ps_head: ID3D11PixelShader,
    vs_full: ID3D11VertexShader,
    ps_full: ID3D11PixelShader,
    view: ID3D11Buffer,
    thing: ID3D11Buffer,
    over: ID3D11BlendState,
    nothing: ID3D11BlendState,
    solid: ID3D11DepthStencilState,
    glass: ID3D11DepthStencilState,
    off: ID3D11DepthStencilState,
    raster: ID3D11RasterizerState,
    sampler: ID3D11SamplerState,
    head: Vec<Buffers>,
    /// By address; the `Weak` keeps the address from being used again.
    models: HashMap<usize, (Weak<Model>, Vec<Buffers>)>,
    /// One per card size, with the number of the drawing that used it last.
    canvases: Vec<(Canvas, u64)>,
    drawings: u64,
}

fn missing() -> OverlayError {
    OverlayError::Windows(windows::core::Error::from(E_POINTER))
}

fn buffer(device: &ID3D11Device, bytes: &[u8], bind: D3D11_BIND_FLAG) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes.len() as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: bind.0 as u32,
        ..Default::default()
    };
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: bytes.as_ptr().cast(),
        ..Default::default()
    };
    let mut out = None;
    // SAFETY: `bytes` holds `ByteWidth` bytes for the call.
    unsafe { device.CreateBuffer(&desc, Some(&data), Some(&mut out))? };
    out.ok_or_else(missing)
}

fn constants<T>(device: &ID3D11Device) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: size_of::<T>() as u32,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        ..Default::default()
    };
    let mut out = None;
    // SAFETY: valid descriptor and out slot.
    unsafe { device.CreateBuffer(&desc, None, Some(&mut out))? };
    out.ok_or_else(missing)
}

fn upload(device: &ID3D11Device, part: &Part) -> Result<Buffers> {
    let m = &part.material;
    let indices: Vec<u8> = part.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
    Ok(Buffers {
        vertices: buffer(device, &part.vertices, D3D11_BIND_VERTEX_BUFFER)?,
        indices: buffer(device, &indices, D3D11_BIND_INDEX_BUFFER)?,
        many: part.indices.len() as u32,
        thing: Thing {
            at: [0.0, 0.0, 0.0, part.size],
            tilt: [0.0, 1.0, m.opacity, m.sheen],
            colour: [m.colour[0], m.colour[1], m.colour[2], m.roughness],
            surface: [m.metal, m.coat, 0.0, 0.0],
        },
    })
}

impl Canvas {
    fn new(device: &ID3D11Device, (w, h): (u32, u32)) -> Result<Canvas> {
        let texture = |format, samples, bind: i32| -> Result<ID3D11Texture2D> {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: samples,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: bind as u32,
                ..Default::default()
            };
            let mut t = None;
            // SAFETY: valid descriptor and out slot.
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut t))? };
            t.ok_or_else(missing)
        };
        let (target, seen) = (D3D11_BIND_RENDER_TARGET.0, D3D11_BIND_SHADER_RESOURCE.0);
        let colour = texture(COLOUR, SAMPLES, target)?;
        let depth = texture(DXGI_FORMAT_D32_FLOAT, SAMPLES, D3D11_BIND_DEPTH_STENCIL.0)?;
        let flat = texture(COLOUR, 1, target | seen)?;
        let head = texture(DXGI_FORMAT_R8_UNORM, 1, target | seen)?;
        let (mut a, mut b, mut c, mut d, mut e) = (None, None, None, None, None);
        // SAFETY: views of the textures above, valid out slots.
        unsafe {
            device.CreateRenderTargetView(&colour, None, Some(&mut a))?;
            device.CreateDepthStencilView(&depth, None, Some(&mut b))?;
            device.CreateShaderResourceView(&flat, None, Some(&mut c))?;
            device.CreateRenderTargetView(&head, None, Some(&mut d))?;
            device.CreateShaderResourceView(&head, None, Some(&mut e))?;
        }
        Ok(Canvas {
            size: (w, h),
            colour,
            colour_view: a.ok_or_else(missing)?,
            depth_view: b.ok_or_else(missing)?,
            flat,
            flat_view: c.ok_or_else(missing)?,
            head_target: d.ok_or_else(missing)?,
            head_view: e.ok_or_else(missing)?,
        })
    }
}

impl Stage {
    pub fn new(device: &ID3D11Device) -> Result<Stage> {
        let compile = |entry: PCSTR, target: PCSTR| crate::gfx::compile(HLSL, entry, target);
        let (vsb, psb) = (
            compile(s!("vs"), s!("vs_5_0"))?,
            compile(s!("ps"), s!("ps_5_0"))?,
        );
        let headb = compile(s!("ps_head"), s!("ps_5_0"))?;
        let (vfb, pfb) = (
            compile(s!("vs_full"), s!("vs_5_0"))?,
            compile(s!("ps_full"), s!("ps_5_0"))?,
        );
        let bytes = crate::gfx::blob_bytes;
        let element = |name, format, at| D3D11_INPUT_ELEMENT_DESC {
            SemanticName: name,
            Format: format,
            AlignedByteOffset: at,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            ..Default::default()
        };
        let elements = [
            element(s!("POSITION"), DXGI_FORMAT_R16G16B16A16_SNORM, 0),
            element(s!("NORMAL"), DXGI_FORMAT_R8G8B8A8_SNORM, 8),
        ];
        let mut over = D3D11_BLEND_DESC::default();
        over.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let nothing = D3D11_BLEND_DESC::default();
        let depth = |test: bool, write: bool| D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: test.into(),
            DepthWriteMask: if write {
                D3D11_DEPTH_WRITE_MASK_ALL
            } else {
                D3D11_DEPTH_WRITE_MASK_ZERO
            },
            DepthFunc: D3D11_COMPARISON_LESS_EQUAL,
            ..Default::default()
        };
        let raster = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            DepthClipEnable: true.into(),
            MultisampleEnable: true.into(),
            ..Default::default()
        };
        let sampler = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        let (mut layout, mut vs, mut ps, mut ph, mut vf, mut pf) = Default::default();
        let (mut b0, mut b1, mut d0, mut d1, mut d2, mut rs, mut sm) = Default::default();
        // SAFETY: byte code and descriptors live for the calls; all out slots are valid.
        unsafe {
            device.CreateInputLayout(&elements, bytes(&vsb), Some(&mut layout))?;
            device.CreateVertexShader(bytes(&vsb), None, Some(&mut vs))?;
            device.CreatePixelShader(bytes(&psb), None, Some(&mut ps))?;
            device.CreatePixelShader(bytes(&headb), None, Some(&mut ph))?;
            device.CreateVertexShader(bytes(&vfb), None, Some(&mut vf))?;
            device.CreatePixelShader(bytes(&pfb), None, Some(&mut pf))?;
            device.CreateBlendState(&over, Some(&mut b0))?;
            device.CreateBlendState(&nothing, Some(&mut b1))?;
            device.CreateDepthStencilState(&depth(true, true), Some(&mut d0))?;
            device.CreateDepthStencilState(&depth(true, false), Some(&mut d1))?;
            device.CreateDepthStencilState(&depth(false, false), Some(&mut d2))?;
            device.CreateRasterizerState(&raster, Some(&mut rs))?;
            device.CreateSamplerState(&sampler, Some(&mut sm))?;
        }
        let head = Model::parse(HEAD).ok_or(OverlayError::InvalidImage)?;
        let head = head.parts.iter().map(|p| upload(device, p));
        Ok(Stage {
            device: device.clone(),
            layout: layout.ok_or_else(missing)?,
            vs: vs.ok_or_else(missing)?,
            ps: ps.ok_or_else(missing)?,
            ps_head: ph.ok_or_else(missing)?,
            vs_full: vf.ok_or_else(missing)?,
            ps_full: pf.ok_or_else(missing)?,
            view: constants::<View>(device)?,
            thing: constants::<Thing>(device)?,
            over: b0.ok_or_else(missing)?,
            nothing: b1.ok_or_else(missing)?,
            solid: d0.ok_or_else(missing)?,
            glass: d1.ok_or_else(missing)?,
            off: d2.ok_or_else(missing)?,
            raster: rs.ok_or_else(missing)?,
            sampler: sm.ok_or_else(missing)?,
            head: head.collect::<Result<_>>()?,
            models: HashMap::new(),
            canvases: Vec::new(),
            drawings: 0,
        })
    }

    /// Frees the models nobody wears any more.
    pub fn sweep(&mut self) {
        self.canvases.clear();
        self.models.retain(|_, (m, _)| m.strong_count() > 0);
    }

    /// Uploads what is new; returns the place of the canvas.
    fn prepare(&mut self, costume: &Costume, size: (u32, u32)) -> Result<usize> {
        for p in &costume.pieces {
            let key = Arc::as_ptr(&p.model) as usize;
            if let std::collections::hash_map::Entry::Vacant(e) = self.models.entry(key) {
                let parts = p.model.parts.iter().map(|p| upload(&self.device, p));
                e.insert((Arc::downgrade(&p.model), parts.collect::<Result<_>>()?));
            }
        }
        self.drawings += 1;
        let now = self.drawings;
        // While a card is being resized every size is used only once.
        self.canvases
            .retain(|(c, used)| c.size == size || now - used < 60);
        if let Some(i) = self.canvases.iter().position(|(c, _)| c.size == size) {
            self.canvases[i].1 = now;
            return Ok(i);
        }
        while self.canvases.len() >= crate::MAX_CANVASES {
            self.canvases.remove(0);
        }
        self.canvases.push((Canvas::new(&self.device, size)?, now));
        Ok(self.canvases.len() - 1)
    }

    /// Draws the costume and lays it over `target`, which has `size` pixels.
    ///
    /// # Safety
    /// The device lock must be held. Pipeline state is changed: the caller binds its own again.
    pub unsafe fn draw(
        &mut self,
        ctx: &ID3D11DeviceContext,
        target: &ID3D11RenderTargetView,
        size: (u32, u32),
        shot: &Shot<'_>,
    ) -> Result<()> {
        let at = self.prepare(shot.costume, size)?;
        let canvas = &self.canvases[at].0;
        let l = shot.pose.light;
        let [w, x, y, z] = shot.pose.turn;
        let four = |v: [f32; 3]| [v[0], v[1], v[2], 0.0];
        let view = View {
            turn: [x, y, z, w],
            place: [shot.centre.0, shot.centre.1, shot.cm, EYE],
            frame: [size.0 as f32, size.1 as f32, shot.strength, 0.0],
            ambient: four(l.ambient),
            key: four(l.key),
            from: four(l.from),
        };
        let set = |b: &ID3D11Buffer, data: *const core::ffi::c_void| {
            // SAFETY: `data` points to a structure of the size of `b`.
            unsafe { ctx.UpdateSubresource(b, 0, None, data, 0, 0) }
        };
        let draw = |b: &Buffers, thing: Thing| {
            set(&self.thing, (&raw const thing).cast());
            // SAFETY: buffers of this device; the arrays live for the calls.
            unsafe {
                ctx.IASetVertexBuffers(
                    0,
                    1,
                    Some(&Some(b.vertices.clone())),
                    Some(&(VERTEX as u32)),
                    Some(&0),
                );
                ctx.IASetIndexBuffer(&b.indices, DXGI_FORMAT_R16_UINT, 0);
                ctx.DrawIndexed(b.many, 0, 0);
            }
        };
        set(&self.view, (&raw const view).cast());
        let buffers = [Some(self.view.clone()), Some(self.thing.clone())];
        // SAFETY: all objects belong to this device and live for the calls.
        unsafe {
            ctx.IASetInputLayout(&self.layout);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&self.vs, None);
            ctx.VSSetConstantBuffers(0, Some(&buffers));
            ctx.PSSetConstantBuffers(0, Some(&buffers));
            ctx.PSSetShaderResources(0, Some(&[None, None]));
            ctx.RSSetState(&self.raster);
            // The outline of the head, for the shadow.
            ctx.ClearRenderTargetView(&canvas.head_target, &[0.0; 4]);
            ctx.OMSetRenderTargets(Some(&[Some(canvas.head_target.clone())]), None);
            ctx.OMSetBlendState(&self.nothing, None, u32::MAX);
            ctx.OMSetDepthStencilState(&self.off, 0);
            ctx.PSSetShader(&self.ps_head, None);
            self.head.iter().for_each(|b| draw(b, b.thing));
            // Its depth hides what is behind it.
            ctx.ClearRenderTargetView(&canvas.colour_view, &[0.0; 4]);
            ctx.ClearDepthStencilView(&canvas.depth_view, D3D11_CLEAR_DEPTH.0, 1.0, 0);
            ctx.OMSetRenderTargets(None, &canvas.depth_view);
            ctx.OMSetDepthStencilState(&self.solid, 0);
            ctx.PSSetShader(None, None);
            self.head.iter().for_each(|b| draw(b, b.thing));
            let colour = Some(canvas.colour_view.clone());
            ctx.OMSetRenderTargets(Some(&[colour]), &canvas.depth_view);
            ctx.OMSetBlendState(&self.over, None, u32::MAX);
            ctx.PSSetShader(&self.ps, None);
        }
        for glass in [false, true] {
            // SAFETY: as above.
            unsafe {
                let state = if glass { &self.glass } else { &self.solid };
                ctx.OMSetDepthStencilState(state, 0);
            }
            for p in &shot.costume.pieces {
                let Some((_, parts)) = self.models.get(&(Arc::as_ptr(&p.model) as usize)) else {
                    continue;
                };
                let (sin, cos) = p.tilt.to_radians().sin_cos();
                let m = shot.pose.moves[p.hold as usize];
                for b in parts.iter().filter(|b| (b.thing.tilt[2] < 1.0) == glass) {
                    let mut t = b.thing;
                    t.at = [
                        p.at[0] + m[0],
                        p.at[1] + m[1],
                        p.at[2] + m[2],
                        t.at[3] * p.scale,
                    ];
                    (t.tilt[0], t.tilt[1]) = (sin, cos);
                    draw(b, t);
                }
            }
        }
        // SAFETY: as above; the targets are unbound before they are read.
        unsafe {
            ctx.OMSetRenderTargets(None, None);
            ctx.ResolveSubresource(&canvas.flat, 0, &canvas.colour, 0, COLOUR);
            ctx.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            ctx.OMSetDepthStencilState(&self.off, 0);
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            ctx.VSSetShader(&self.vs_full, None);
            ctx.PSSetShader(&self.ps_full, None);
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            let seen = [
                Some(canvas.flat_view.clone()),
                Some(canvas.head_view.clone()),
            ];
            ctx.PSSetShaderResources(0, Some(&seen));
            ctx.Draw(4, 0);
            ctx.PSSetShaderResources(0, Some(&[None, None]));
            ctx.OMSetDepthStencilState(None, 0);
        }
        Ok(())
    }
}
