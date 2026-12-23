//! The finished picture of one person, video and costume, for other programs (ADR-0009). It is
//! drawn on the graphics card, turned into I420 there and only then read: one and a half bytes
//! a pixel, once a frame. Has its own thread, so that reading never delays a card.

use crate::costume::stage::{Shot, Stage};
use crate::costume::Wearer;
use crate::gfx::{blob_bytes, compile, lock_device, null_err};
use crate::{geom, Costume, FrameInput, HeadPose, Result};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::{s, Interface};
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;

const HLSL: &str = include_str!("feed.hlsl");
/// The graphics card may be busy with a game; a picture that takes longer is left out.
const PATIENCE: Duration = Duration::from_millis(60);

/// Gets every finished picture: I420, rows without gaps.
pub type FeedSink = Box<dyn FnMut(&[u8]) + Send>;

enum Msg {
    Frame(FrameInput),
    Head(Option<HeadPose>, Instant),
    Costume(Option<Arc<Costume>>),
    Stop,
}

/// Draws pictures of `size` until it is dropped.
pub struct Feed {
    tx: Sender<Msg>,
    thread: Option<JoinHandle<()>>,
}

/// Hands frames to a [`Feed`] from any thread.
#[derive(Clone)]
pub struct FeedInput(Sender<Msg>);

impl FeedInput {
    pub fn frame(&self, f: FrameInput) {
        let _ = self.0.send(Msg::Frame(f));
    }
}

impl Feed {
    /// `size` must be even in both directions.
    pub fn new(device: ID3D11Device, size: (u32, u32), sink: FeedSink) -> Result<Feed> {
        let mut painter = Painter::new(&device, size)?;
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("together-feed".into())
            .spawn(move || {
                let work = std::panic::AssertUnwindSafe(|| run(&mut painter, &rx, sink));
                let _ = std::panic::catch_unwind(work);
            })
            .map_err(|_| null_err())?;
        Ok(Feed {
            tx,
            thread: Some(thread),
        })
    }

    pub fn input(&self) -> FeedInput {
        FeedInput(self.tx.clone())
    }

    /// As [`crate::CardHandle::set_head`].
    pub fn set_head(&self, pose: Option<HeadPose>, at: Instant) {
        let pose = pose.filter(HeadPose::is_finite);
        let _ = self.tx.send(Msg::Head(pose, at));
    }

    pub fn set_costume(&self, costume: Option<Arc<Costume>>) {
        let _ = self.tx.send(Msg::Costume(costume));
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(painter: &mut Painter, rx: &Receiver<Msg>, mut sink: FeedSink) {
    let mut wearer = Wearer::default();
    let mut costume: Option<Arc<Costume>> = None;
    let mut last: Option<Instant> = None;
    while let Ok(first) = rx.recv() {
        let mut frame = None;
        // Only the newest frame counts.
        for m in std::iter::once(first).chain(rx.try_iter()) {
            match m {
                Msg::Frame(f) => frame = Some(f),
                Msg::Head(p, at) => wearer.see(p, at),
                Msg::Costume(c) => costume = c,
                Msg::Stop => return,
            }
        }
        let Some(f) = frame else { continue };
        let dt = last.map_or(1.0, |t| f.at.saturating_duration_since(t).as_secs_f32());
        last = Some(f.at);
        let pose = wearer.step(dt, f.at);
        if costume.is_none() {
            painter.stage = None; // gives the memory back
        }
        let worn = costume.as_deref().zip(pose);
        // A lost graphics card ends the feed; its owner builds everything anew.
        match painter.draw(&f, worn, wearer.alpha()) {
            Ok(Some(picture)) => sink(picture),
            Ok(None) => {}
            Err(_) => return,
        }
    }
}

struct Painter {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    multithread: ID3D11Multithread,
    size: (u32, u32),
    vs: ID3D11VertexShader,
    video: ID3D11PixelShader,
    i420: ID3D11PixelShader,
    cb: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    raster: ID3D11RasterizerState,
    picture: (ID3D11RenderTargetView, ID3D11ShaderResourceView),
    planes: (ID3D11Texture2D, ID3D11RenderTargetView),
    staging: ID3D11Texture2D,
    stage: Option<Stage>,
    out: Vec<u8>,
}

// SAFETY: only used by one thread at a time; the objects are free-threaded or behind the lock.
unsafe impl Send for Painter {}

impl Painter {
    fn new(device: &ID3D11Device, size: (u32, u32)) -> Result<Painter> {
        let (w, h) = size;
        if w == 0 || h == 0 || w % 2 + h % 4 != 0 {
            return Err(null_err());
        }
        let vsb = compile(HLSL, s!("vs"), s!("vs_5_0"))?;
        let videob = compile(HLSL, s!("video"), s!("ps_5_0"))?;
        let i420b = compile(HLSL, s!("i420"), s!("ps_5_0"))?;
        let texture = |w, h, format, usage, bind: i32, cpu| -> Result<ID3D11Texture2D> {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: usage,
                BindFlags: bind as u32,
                CPUAccessFlags: cpu,
                MiscFlags: 0,
            };
            let mut t = None;
            // SAFETY: a valid descriptor and out slot.
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut t)) }?;
            t.ok_or_else(null_err)
        };
        let (target, input) = (D3D11_BIND_RENDER_TARGET.0, D3D11_BIND_SHADER_RESOURCE.0);
        let read = D3D11_CPU_ACCESS_READ.0 as u32;
        let (bgra, byte) = (DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8_UNORM);
        let picture = texture(w, h, bgra, D3D11_USAGE_DEFAULT, target | input, 0)?;
        let planes = texture(w, h * 3 / 2, byte, D3D11_USAGE_DEFAULT, target, 0)?;
        let staging = texture(w, h * 3 / 2, byte, D3D11_USAGE_STAGING, 0, read)?;
        let (mut vs, mut video, mut i420, mut cb) = (None, None, None, None);
        let (mut sampler, mut raster) = (None, None);
        let (mut rtv, mut srv, mut rtv2) = (None, None, None);
        let bd = D3D11_BUFFER_DESC {
            ByteWidth: 32,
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
        let rd = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            ..Default::default()
        };
        // SAFETY: the byte code lives for the calls; all out parameters are valid slots.
        let context = unsafe {
            device.CreateVertexShader(blob_bytes(&vsb), None, Some(&mut vs))?;
            device.CreatePixelShader(blob_bytes(&videob), None, Some(&mut video))?;
            device.CreatePixelShader(blob_bytes(&i420b), None, Some(&mut i420))?;
            device.CreateBuffer(&bd, None, Some(&mut cb))?;
            device.CreateSamplerState(&sd, Some(&mut sampler))?;
            device.CreateRasterizerState(&rd, Some(&mut raster))?;
            device.CreateRenderTargetView(&picture, None, Some(&mut rtv))?;
            device.CreateShaderResourceView(&picture, None, Some(&mut srv))?;
            device.CreateRenderTargetView(&planes, None, Some(&mut rtv2))?;
            device.GetImmediateContext()?
        };
        Ok(Painter {
            device: device.clone(),
            multithread: context.cast()?,
            context,
            size,
            vs: vs.ok_or_else(null_err)?,
            video: video.ok_or_else(null_err)?,
            i420: i420.ok_or_else(null_err)?,
            cb: cb.ok_or_else(null_err)?,
            sampler: sampler.ok_or_else(null_err)?,
            raster: raster.ok_or_else(null_err)?,
            picture: (rtv.ok_or_else(null_err)?, srv.ok_or_else(null_err)?),
            planes: (planes, rtv2.ok_or_else(null_err)?),
            staging,
            stage: None,
            out: vec![0; (w * h * 3 / 2) as usize],
        })
    }

    /// `None` if the graphics card was too busy.
    fn draw(
        &mut self,
        f: &FrameInput,
        worn: Option<(&Costume, HeadPose)>,
        strength: f32,
    ) -> Result<Option<&[u8]>> {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let (cw, ch) = (f.content_size.width as f32, f.content_size.height as f32);
        let crop = geom::fill_crop([0.0, 0.0, cw, ch], w / h, (0.5, 0.5));
        let (tw, th) = (
            f.texture_size.width.max(1) as f32,
            f.texture_size.height.max(1) as f32,
        );
        let cb: [f32; 8] = [
            crop[0] / tw,
            crop[1] / th,
            (crop[0] + crop[2]) / tw,
            (crop[1] + crop[3]) / th,
            w,
            h,
            0.0,
            0.0,
        ];
        let shot = worn.map(|(costume, pose)| {
            let k = h / crop[3];
            Shot {
                costume,
                pose,
                centre: (
                    (pose.centre.0 * cw - crop[0]) * k,
                    (pose.centre.1 * ch - crop[1]) * k,
                ),
                cm: pose.scale * ch * k,
                strength,
            }
        });
        let ctx = &self.context;
        {
            let _lock = lock_device(&self.multithread);
            // SAFETY: all objects belong to one device whose lock is held; what is bound is
            // unbound again; `cb` has the size of the buffer.
            unsafe {
                ctx.UpdateSubresource(&self.cb, 0, None, cb.as_ptr().cast(), 0, 0);
                self.pass(&self.picture.0, h, &self.video, &f.srv);
                if let Some(shot) = &shot {
                    if self.stage.is_none() {
                        self.stage = Some(Stage::new(&self.device)?);
                    }
                    if let Some(s) = &mut self.stage {
                        s.draw(ctx, &self.picture.0, self.size, shot)?;
                    }
                }
                self.pass(&self.planes.1, h * 1.5, &self.i420, &self.picture.1);
                ctx.CopyResource(&self.staging, &self.planes.0);
                ctx.Flush();
            }
        }
        if !self.fetch()? {
            return Ok(None);
        }
        Ok(Some(&self.out))
    }

    /// One pass over a whole target.
    ///
    /// # Safety
    /// The device lock must be held.
    unsafe fn pass(
        &self,
        to: &ID3D11RenderTargetView,
        height: f32,
        ps: &ID3D11PixelShader,
        from: &ID3D11ShaderResourceView,
    ) {
        let ctx = &self.context;
        ctx.OMSetRenderTargets(Some(&[Some(to.clone())]), None);
        ctx.OMSetBlendState(None, None, u32::MAX);
        ctx.RSSetState(&self.raster);
        ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: self.size.0 as f32,
            Height: height,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }]));
        ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ctx.VSSetShader(&self.vs, None);
        ctx.PSSetShader(ps, None);
        ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
        ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
        ctx.PSSetShaderResources(0, Some(&[Some(from.clone())]));
        ctx.Draw(3, 0);
        ctx.PSSetShaderResources(0, Some(&[None]));
        ctx.OMSetRenderTargets(None, None);
    }

    /// Copies the finished picture into `out` without making the graphics card wait.
    fn fetch(&mut self) -> Result<bool> {
        let begun = Instant::now();
        let (w, rows) = (self.size.0 as usize, self.size.1 as usize * 3 / 2);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        loop {
            let flag = D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32;
            // SAFETY: a staging texture and a valid out pointer.
            let r = unsafe {
                self.context
                    .Map(&self.staging, 0, D3D11_MAP_READ, flag, Some(&mut map))
            };
            match r {
                Ok(()) => break,
                Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => {
                    if begun.elapsed() > PATIENCE {
                        return Ok(false);
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(e) => return Err(e.into()),
            }
        }
        for (y, row) in self.out.chunks_exact_mut(w).enumerate().take(rows) {
            // SAFETY: the map holds `rows` rows of `RowPitch` bytes, at least `w` each.
            let from = unsafe {
                let p = map.pData.cast::<u8>().add(y * map.RowPitch as usize);
                std::slice::from_raw_parts(p, w)
            };
            row.copy_from_slice(from);
        }
        // SAFETY: mapped above.
        unsafe { self.context.Unmap(&self.staging, 0) };
        Ok(true)
    }
}
