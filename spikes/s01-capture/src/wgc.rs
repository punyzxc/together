//! WGC mode: one D3D11 device, one capture session, N DirectComposition card windows.
use crate::gpu::*;
use crate::overlay::*;
use crate::util::*;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{factory, Interface, IInspectable};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::*;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// WinRT capture objects are free-threaded (agile); the wrapper asserts that for the callback.
struct Sb<T>(T);
// SAFETY: Direct3D11CaptureFramePool/Frame/device are agile WinRT objects usable from any thread.
unsafe impl<T> Send for Sb<T> {}
impl<T> Sb<T> {
    fn get(&self) -> &T {
        &self.0
    }
    fn into_inner(self) -> T {
        self.0
    }
}

type Slot = Option<(Direct3D11CaptureFrame, u32, u32)>;

struct Shared {
    slot: Mutex<Slot>,
    arrived: AtomicU64,
    new_frame: AtomicBool,
    closed: AtomicBool,
    quit: AtomicBool,
}

struct Entry {
    win: CardWindow,
    gfx: CardGfx,
    region: Region,
    shape: u32,
    presented: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum Policy {
    Scale,
    Clamp,
}

/// Maps a region defined at `base` content size onto the current content size.
fn effective(r: Region, base: (u32, u32), cur: (u32, u32), p: Policy) -> Region {
    let (bw, bh, cw, ch) = (base.0 as i32, base.1 as i32, cur.0 as i32, cur.1 as i32);
    let mut e = match p {
        Policy::Scale => Region { x: r.x * cw / bw, y: r.y * ch / bh, w: r.w * cw / bw, h: r.h * ch / bh },
        Policy::Clamp => r,
    };
    e.x = e.x.clamp(0, cw - 1);
    e.y = e.y.clamp(0, ch - 1);
    e.w = e.w.clamp(1, cw - e.x);
    e.h = e.h.clamp(1, ch - e.y);
    e
}

fn make_persist(gpu: &Gpu, w: u32, h: u32) -> windows::core::Result<(ID3D11Texture2D, ID3D11ShaderResourceView)> {
    let d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default() };
    let mut t = None;
    let mut srv = None;
    // SAFETY: valid desc/out params.
    unsafe {
        gpu.dev.CreateTexture2D(&d, None, Some(&mut t))?;
        let t = t.unwrap();
        gpu.dev.CreateShaderResourceView(&t, None, Some(&mut srv))?;
        Ok((t, srv.unwrap()))
    }
}

fn frame_texture(f: &Direct3D11CaptureFrame) -> windows::core::Result<ID3D11Texture2D> {
    let acc: IDirect3DDxgiInterfaceAccess = f.Surface()?.cast()?;
    // SAFETY: the surface is backed by an ID3D11Texture2D on our device.
    unsafe { acc.GetInterface::<ID3D11Texture2D>() }
}

#[allow(clippy::too_many_arguments)]
fn render_loop(gpu: Gpu, mut cards: Vec<Entry>, sh: Arc<Shared>, fps: f64, base: (u32, u32), policy: Policy) {
    // SAFETY: COM init for this thread.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        timeBeginPeriod(1);
    }
    let interval = Duration::from_secs_f64(1.0 / fps);
    let mut next = Instant::now();
    let mut persist: Option<(ID3D11Texture2D, ID3D11ShaderResourceView, (u32, u32))> = None;
    let mut content = base;
    let mut stats = Stats::new();
    let (mut t_log, mut sec) = (Instant::now(), 0u32);
    let (mut last_arrived, mut last_pres) = (0u64, vec![0u64; cards.len()]);
    let mut first = true;
    while !sh.quit.load(Ordering::SeqCst) {
        let now = Instant::now();
        if now < next {
            let left = next - now;
            if left > Duration::from_millis(2) {
                std::thread::sleep(left - Duration::from_millis(1));
            }
            continue;
        }
        next += interval;
        if next < now {
            next = now + interval;
        }
        let newf = sh.new_frame.swap(false, Ordering::SeqCst);
        let mut redraw = newf || first;
        for c in cards.iter_mut() {
            if c.win.shared.dirty.swap(false, Ordering::SeqCst) {
                let (w, h) = (c.win.shared.w.load(Ordering::SeqCst), c.win.shared.h.load(Ordering::SeqCst));
                match c.gfx.resize(w, h) {
                    Ok(()) => println!("EVENT card resized to {w}x{h}"),
                    Err(e) => println!("ERROR card resize: {e}"),
                }
                redraw = true;
            }
        }
        if newf {
            let taken = sh.slot.lock().unwrap().take();
            if let Some((frame, cw, ch)) = taken {
                if let Ok(tex) = frame_texture(&frame) {
                    let mut d = D3D11_TEXTURE2D_DESC::default();
                    // SAFETY: valid out pointer.
                    unsafe { tex.GetDesc(&mut d) };
                    if persist.as_ref().map(|p| p.2) != Some((d.Width, d.Height)) {
                        match make_persist(&gpu, d.Width, d.Height) {
                            Ok((t, s)) => persist = Some((t, s, (d.Width, d.Height))),
                            Err(e) => println!("ERROR persist: {e}"),
                        }
                    }
                    if let Some(p) = &persist {
                        // GPU-to-GPU copy of the whole frame; never touches the CPU.
                        // SAFETY: same device, matching size/format.
                        unsafe { gpu.ctx.CopyResource(&p.0, &tex) };
                    }
                }
                if (cw, ch) != content {
                    println!("EVENT content size {}x{} -> {}x{} (policy {}) regions:", content.0, content.1, cw, ch, if policy == Policy::Scale { "scale" } else { "clamp" });
                    for c in &cards {
                        let e = effective(c.region, base, (cw, ch), policy);
                        println!("EVENT   region {:?} -> {:?}", c.region, e);
                    }
                    content = (cw, ch);
                }
                drop(frame);
            }
        }
        if redraw {
            if let Some(p) = &persist {
                for c in cards.iter_mut() {
                    let e = effective(c.region, base, content, policy);
                    match c.gfx.draw(&gpu, &p.1, p.2, e, c.shape, 2.0) {
                        Ok(()) => c.presented += 1,
                        Err(e) => println!("ERROR draw: {e}"),
                    }
                }
                first = false;
            }
        }
        if t_log.elapsed() >= Duration::from_secs(1) {
            t_log = Instant::now();
            sec += 1;
            let s = stats.sample();
            let arr = sh.arrived.load(Ordering::SeqCst);
            let pres: Vec<String> = cards.iter().zip(last_pres.iter_mut()).map(|(c, l)| {
                let d = c.presented - *l;
                *l = c.presented;
                d.to_string()
            }).collect();
            println!("STAT t={sec} arrived={} presented={} content={}x{} ws={:.1} priv={:.1} peakws={:.1} peakpriv={:.1} cpu_all={:.2} cpu_core={:.2} closed={}", arr - last_arrived, pres.join(","), content.0, content.1, s.ws_mb, s.private_mb, s.peak_ws_mb, s.peak_private_mb, s.cpu_all, s.cpu_core, sh.closed.load(Ordering::SeqCst));
            last_arrived = arr;
        }
    }
    // release everything on the render thread: cards (swap chains, DComp), then the GPU
    drop(persist);
    for c in cards {
        // SAFETY: window belongs to this process; destroyed from another thread via PostMessage is not
        // possible for DestroyWindow, so ask the owner thread with WM_CLOSE-less cleanup in main.
        drop(c.gfx);
        let _ = c.win;
    }
    // SAFETY: matches the CoInitializeEx / timeBeginPeriod above.
    unsafe {
        gpu.ctx.ClearState();
        gpu.ctx.Flush();
        timeEndPeriod(1);
        CoUninitialize();
    }
}

fn toggle_hint(on: bool, mode_layered: bool) -> String {
    format!("CLICKTHROUGH {} (layered={mode_layered})", if on { "ON" } else { "OFF" })
}

pub fn run(args: &Args) -> windows::core::Result<()> {
    // SAFETY: MTA for the capture / render pipeline.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    set_dpi_aware();
    let pid = args.get("pid").and_then(|p| p.parse().ok());
    let title = args.get("title");
    let src = find_window(pid, title.as_deref()).expect("source window not found");
    let sr = window_rect(src);
    println!("SOURCE hwnd={:#x} title={:?} rect={},{},{},{}", src.0 as usize, window_title(src), sr.left, sr.top, sr.right, sr.bottom);
    let regions = parse_regions(&args.get("regions").expect("--regions required"));
    let fps: f64 = args.num("fps", 30.0);
    let shapes: Vec<u32> = args.get("shape").unwrap_or_else(|| "rounded".into()).split(',').map(|s| match s { "circle" => 1, "heart" => 2, _ => 0 }).collect();
    let policy = if args.get("on-resize").as_deref() == Some("clamp") { Policy::Clamp } else { Policy::Scale };
    let layered = args.get("ct-mode").as_deref() != Some("transparent");
    println!("SUPPORTED={}", GraphicsCaptureSession::IsSupported()?);

    let gpu = Gpu::new()?;
    let dev: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&gpu.dxgi)? }.cast()?;
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    // SAFETY: src is a valid top-level window handle.
    let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(src)? };
    let size = item.Size()?;
    let base = (size.Width as u32, size.Height as u32);
    println!("ITEM size={}x{} name={:?}", size.Width, size.Height, item.DisplayName()?.to_string());

    let fmt = DirectXPixelFormat::B8G8R8A8UIntNormalized;
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&dev, fmt, 3, size)?;
    let session = pool.CreateCaptureSession(&item)?;
    let _ = session.SetIsCursorCaptureEnabled(false);
    if !args.has("no-borderless") {
        match GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless).and_then(|o| o.join()) {
            Ok(st) => println!("BORDER RequestAccessAsync(Borderless) -> status {}", st.0),
            Err(e) => println!("BORDER RequestAccessAsync(Borderless) failed: {e}"),
        }
        match session.SetIsBorderRequired(false) {
            Ok(()) => println!("BORDER SetIsBorderRequired(false) -> OK, IsBorderRequired now {:?}", session.IsBorderRequired()),
            Err(e) => println!("BORDER SetIsBorderRequired(false) -> {e}"),
        }
    } else {
        println!("BORDER not requested (--no-borderless)");
    }

    let sh = Arc::new(Shared { slot: Mutex::new(None), arrived: AtomicU64::new(0), new_frame: AtomicBool::new(false), closed: AtomicBool::new(false), quit: AtomicBool::new(false) });
    let pool_size = Arc::new(Mutex::new(size));
    let tok_frame = {
        let cap = Sb((sh.clone(), pool.clone(), dev.clone(), pool_size.clone()));
        pool.FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |_, _| {
            let (sh, pool2, dev2, ps) = cap.get();
            while let Ok(frame) = pool2.TryGetNextFrame() {
                sh.arrived.fetch_add(1, Ordering::SeqCst);
                let cs = frame.ContentSize()?;
                let mut cur = ps.lock().unwrap();
                if cs.Width != cur.Width || cs.Height != cur.Height {
                    println!("EVENT ContentSize changed {}x{} -> {}x{}: pool.Recreate", cur.Width, cur.Height, cs.Width, cs.Height);
                    pool2.Recreate(dev2, fmt, 3, cs)?;
                    *cur = SizeInt32 { Width: cs.Width, Height: cs.Height };
                }
                // newest frame wins; the replaced frame goes back to the pool when dropped
                *sh.slot.lock().unwrap() = Some((frame, cs.Width as u32, cs.Height as u32));
                sh.new_frame.store(true, Ordering::SeqCst);
            }
            Ok(())
        }))?
    };
    let tok_closed = {
        let sh = Sb(sh.clone());
        item.Closed(&TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
            sh.get().closed.store(true, Ordering::SeqCst);
            println!("EVENT GraphicsCaptureItem.Closed fired");
            Ok(())
        }))?
    };

    // cards
    let poss = args.get("pos").map(|p| parse_pos(&p)).unwrap_or_default();
    let mut entries = Vec::new();
    let mut hwnds: Vec<HWND> = Vec::new();
    for (i, r) in regions.iter().enumerate() {
        let (x, y) = poss.get(i).copied().unwrap_or((sr.right + 20 + i as i32 * 20, sr.top + i as i32 * (r.h + 20)));
        let win = create_card("S01Card", true, x, y, r.w, r.h);
        let gfx = CardGfx::new(&gpu, win.hwnd, r.w as u32, r.h as u32)?;
        println!("CARD {i} hwnd={:#x} at {x},{y} size {}x{} shape={}", win.hwnd.0 as usize, r.w, r.h, shapes.get(i).copied().unwrap_or(0));
        hwnds.push(win.hwnd);
        entries.push(Entry { win, gfx, region: *r, shape: shapes.get(i).copied().unwrap_or(0), presented: 0 });
    }
    if args.has("ct-start") {
        for h in &hwnds {
            set_click_through(*h, true, layered);
        }
        println!("{}", toggle_hint(true, layered));
    }
    // SAFETY: global hotkey bound to this thread's message queue.
    let hk = unsafe { RegisterHotKey(None, 1, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, 0x58) };
    println!("HOTKEY Ctrl+Shift+X register -> {:?}", hk);
    let hotkey_ok = hk.is_ok();

    let render_in = Sb((gpu, entries, sh.clone()));
    let render = std::thread::spawn(move || {
        let (gpu, entries, sh) = render_in.into_inner();
        render_loop(gpu, entries, sh, fps, base, policy)
    });
    session.StartCapture()?;
    println!("CAPTURE started fps={fps} policy={}", if policy == Policy::Scale { "scale" } else { "clamp" });

    let start = Instant::now();
    let duration = args.get("duration").and_then(|d| d.parse::<f64>().ok()).map(Duration::from_secs_f64);
    let ct_timeout = Duration::from_secs(args.num("ct-timeout", 30u64));
    let mut ct_on = args.has("ct-start");
    let mut ct_since = Instant::now();
    let mut msg = MSG::default();
    'main: loop {
        // SAFETY: standard message loop on the thread that owns the windows.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'main;
                }
                if msg.message == WM_HOTKEY {
                    ct_on = !ct_on;
                    ct_since = Instant::now();
                    for h in &hwnds {
                        set_click_through(*h, ct_on, layered);
                    }
                    println!("{}", toggle_hint(ct_on, layered));
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if ct_on && (!hotkey_ok || ct_since.elapsed() > ct_timeout) {
            ct_on = false;
            for h in &hwnds {
                set_click_through(*h, false, layered);
            }
            println!("CLICKTHROUGH auto-restored (hotkey_ok={hotkey_ok}, timeout {}s)", ct_timeout.as_secs());
        }
        if duration.is_some_and(|d| start.elapsed() >= d) {
            break;
        }
        // SAFETY: wait for any input or 50 ms.
        unsafe { MsgWaitForMultipleObjects(None, false, 50, QS_ALLINPUT) };
    }
    println!("EXIT cleaning up");
    sh.quit.store(true, Ordering::SeqCst);
    let _ = render.join();
    let _ = pool.RemoveFrameArrived(tok_frame);
    let _ = item.RemoveClosed(tok_closed);
    let _ = session.Close();
    let _ = pool.Close();
    *sh.slot.lock().unwrap() = None;
    // SAFETY: tear-down of our own windows/hotkey.
    unsafe {
        let _ = UnregisterHotKey(None, 1);
        for h in hwnds {
            let _ = DestroyWindow(h);
        }
        let _ = PostMessageW(None, WM_NULL, WPARAM(0), LPARAM(0));
        CoUninitialize();
    }
    println!("EXIT done");
    Ok(())
}
