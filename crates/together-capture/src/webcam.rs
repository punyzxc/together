//! The user's own camera (ADR-0009): opened only when the user turned it on, closed when the
//! last [`Webcam`] goes. Its pictures arrive on the graphics card in the same form as those of
//! a captured window, so everything behind works with both.

use crate::device::GpuDevice;
use crate::session::{create_persist, FrameCallback, FrameSnapshot, Persist};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use together_core::ContentSize;
use windows::core::{implement, Interface, Ref, GUID, HRESULT, PWSTR};
use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11DeviceContext, ID3D11Texture2D, D3D11_BOX, D3D11_TEXTURE2D_DESC,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
};

const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// Without a picture for this long the camera counts as gone.
const SILENT: Duration = Duration::from_secs(4);

/// A camera of this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebcamInfo {
    /// Stays the same as long as the camera is at the same port.
    pub id: String,
    pub name: String,
}

/// Why there is no picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebcamFault {
    /// There is no camera, or the chosen one is not connected.
    Missing,
    /// Windows does not let programs use the camera (privacy settings).
    Denied,
    /// Another program uses it.
    Busy,
    /// It was unplugged or stopped sending.
    Gone,
    Failed,
}

fn fault(e: &windows::core::Error) -> WebcamFault {
    const NO_RESOURCES: HRESULT = HRESULT(0x8007_05AA_u32 as i32);
    const SHARING: HRESULT = HRESULT(0x8007_0020_u32 as i32);
    match e.code() {
        E_ACCESSDENIED => WebcamFault::Denied,
        MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED
        | MF_E_HW_MFT_FAILED_START_STREAMING
        | NO_RESOURCES
        | SHARING => WebcamFault::Busy,
        MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED | MF_E_SHUTDOWN => WebcamFault::Gone,
        _ => WebcamFault::Failed,
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// COM and Media Foundation for one thread.
struct Media {
    com: bool,
}

impl Media {
    fn start() -> windows::core::Result<Media> {
        // SAFETY: balanced in Drop.
        unsafe {
            let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_LITE) {
                if com {
                    CoUninitialize();
                }
                return Err(e);
            }
            Ok(Media { com })
        }
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        // SAFETY: matches `start`.
        unsafe {
            let _ = MFShutdown();
            if self.com {
                CoUninitialize();
            }
        }
    }
}

fn text(a: &IMFActivate, key: &GUID) -> Option<String> {
    let (mut p, mut n) = (PWSTR::null(), 0);
    // SAFETY: valid out pointers; the text is freed after it was copied.
    unsafe {
        a.GetAllocatedString(key, &mut p, &mut n).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s
    }
}

fn devices() -> windows::core::Result<Vec<(WebcamInfo, IMFActivate)>> {
    // SAFETY: valid out pointers; the array is taken over element by element and freed.
    unsafe {
        let mut want = None;
        MFCreateAttributes(&mut want, 1)?;
        let want = want.ok_or_else(windows::core::Error::empty)?;
        want.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )?;
        let (mut list, mut n) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0u32);
        MFEnumDeviceSources(&want, &mut list, &mut n)?;
        let mut out = Vec::new();
        for i in 0..n as usize {
            let Some(a) = list.add(i).read() else {
                continue;
            };
            let id = text(&a, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK);
            let name = text(&a, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME);
            if let (Some(id), Some(name)) = (id, name) {
                out.push((WebcamInfo { id, name }, a));
            }
        }
        CoTaskMemFree(Some(list.cast()));
        // Programs add cameras too; the one people mean is at a port of the computer.
        out.sort_by_key(|(c, _)| !c.id.to_ascii_lowercase().contains("usb#"));
        Ok(out)
    }
}

/// The cameras of this computer. None is opened by this.
pub fn webcams() -> Vec<WebcamInfo> {
    let Ok(_media) = Media::start() else {
        return Vec::new();
    };
    let list = devices().unwrap_or_default();
    list.into_iter().map(|(info, _)| info).collect()
}

/// A kind of picture a camera can send.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Kind {
    width: u32,
    height: u32,
    fps: f32,
    /// Sent as it is, not as JPEG.
    plain: bool,
}

impl Kind {
    /// Smoothness first, then a height near 720, then no JPEG: that costs CPU time.
    fn worth(self) -> f32 {
        let smooth = (self.fps.min(30.0) / 30.0) * 100.0;
        let h = self.height as f32;
        let size = if h >= 720.0 {
            40.0 - (h - 720.0) / 720.0 * 15.0
        } else {
            40.0 * h / 720.0
        };
        let wide = self.width as f32 / h.max(1.0);
        smooth
            + size
            + if self.plain { 6.0 } else { 0.0 }
            + if wide > 1.5 { 10.0 } else { 0.0 }
            // Twice the pictures nobody looks at.
            - if self.fps > 31.0 { 4.0 } else { 0.0 }
    }
}

fn halves(v: u64) -> (u32, u32) {
    ((v >> 32) as u32, v as u32)
}

fn kind(t: &IMFMediaType) -> Option<Kind> {
    // SAFETY: queries on a live interface.
    unsafe {
        let (width, height) = halves(t.GetUINT64(&MF_MT_FRAME_SIZE).ok()?);
        let (n, d) = halves(t.GetUINT64(&MF_MT_FRAME_RATE).ok()?);
        let sub = t.GetGUID(&MF_MT_SUBTYPE).ok()?;
        Some(Kind {
            width,
            height,
            fps: n as f32 / d.max(1) as f32,
            plain: sub == MFVideoFormat_YUY2 || sub == MFVideoFormat_NV12,
        })
    }
}

#[derive(Default)]
struct Latest {
    persist: Option<Persist>,
    snapshot: Option<FrameSnapshot>,
    count: u64,
    last: Option<Instant>,
}

struct Shared {
    gpu: Arc<GpuDevice>,
    latest: Mutex<Latest>,
    on_frame: Mutex<Option<FrameCallback>>,
    min_nanos: AtomicU64,
    stop: AtomicBool,
}

/// What the thread of the camera waits for.
enum News {
    Picture(Free<IMFSample>),
    /// Answered without a picture; ask again.
    Nothing,
    End(WebcamFault),
    Stop,
}

/// Objects of Media Foundation may be used on every thread.
struct Free<T>(T);
// SAFETY: see above.
unsafe impl<T> Send for Free<T> {}

/// Passes the answers of the camera on. A direct, waiting read never came back when the camera
/// was turned off meanwhile, and so the camera stayed on.
#[implement(IMFSourceReaderCallback)]
struct Answers(Sender<News>);

impl IMFSourceReaderCallback_Impl for Answers_Impl {
    fn OnReadSample(
        &self,
        status: HRESULT,
        _: u32,
        flags: u32,
        _: i64,
        sample: Ref<IMFSample>,
    ) -> windows::core::Result<()> {
        let over = (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) as u32;
        let news = if let Err(e) = status.ok() {
            News::End(fault(&e))
        } else if flags & over != 0 {
            News::End(WebcamFault::Gone)
        } else {
            sample
                .cloned()
                .map_or(News::Nothing, |s| News::Picture(Free(s)))
        };
        let _ = self.0.send(news); // nobody listens any more: the camera is being closed
        Ok(())
    }

    fn OnFlush(&self, _: u32) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnEvent(&self, _: u32, _: Ref<IMFMediaEvent>) -> windows::core::Result<()> {
        Ok(())
    }
}

/// The open device. It is turned off on every way out.
struct Device(IMFMediaSource);

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: a call on a live interface.
        let _ = unsafe { self.0.Shutdown() };
    }
}

/// Tells what went wrong, at most once; there are no pictures after that.
pub type FaultCallback = Box<dyn FnOnce(WebcamFault) + Send>;

/// The open camera. Dropping it turns the camera off.
pub struct Webcam {
    shared: Arc<Shared>,
    news: Sender<News>,
    thread: Option<JoinHandle<()>>,
}

impl Webcam {
    /// Opens the camera `id`, or the first one. Only call this when the user asked for it.
    /// Returns at once; the camera may take a second to start.
    pub fn start(gpu: Arc<GpuDevice>, id: Option<String>, on_fault: FaultCallback) -> Webcam {
        let shared = Arc::new(Shared {
            gpu,
            latest: Mutex::default(),
            on_frame: Mutex::new(None),
            min_nanos: AtomicU64::new(0),
            stop: AtomicBool::new(false),
        });
        let (news, rx) = mpsc::channel();
        let (s, tx) = (shared.clone(), news.clone());
        let thread = std::thread::Builder::new()
            .name("together-webcam".into())
            .spawn(move || {
                let work = std::panic::AssertUnwindSafe(|| read(&s, id.as_deref(), tx, &rx));
                let end = std::panic::catch_unwind(work).unwrap_or(Err(WebcamFault::Failed));
                if let (Err(f), false) = (end, s.stop.load(Ordering::SeqCst)) {
                    on_fault(f);
                }
            })
            .ok();
        Webcam {
            shared,
            news,
            thread,
        }
    }

    /// A camera that is not there: `paint` gives its pictures (B G R A, `size`), about thirty
    /// a second. For tests, which must not turn the real one on.
    pub fn painted(
        gpu: Arc<GpuDevice>,
        size: (u32, u32),
        mut paint: impl FnMut(u64) -> Vec<u8> + Send + 'static,
    ) -> Webcam {
        let shared = Arc::new(Shared {
            gpu,
            latest: Mutex::default(),
            on_frame: Mutex::new(None),
            min_nanos: AtomicU64::new(0),
            stop: AtomicBool::new(false),
        });
        let (news, _) = mpsc::channel();
        let s = shared.clone();
        let thread = std::thread::Builder::new()
            .name("together-webcam".into())
            .spawn(move || {
                let mut next = Instant::now();
                for n in 0.. {
                    let _ = deliver(&s, ContentSize::new(size.0, size.1), |ctx, to| {
                        let p = paint(n);
                        assert_eq!(p.len(), (size.0 * size.1 * 4) as usize);
                        // SAFETY: the picture has the size of the texture.
                        unsafe {
                            ctx.UpdateSubresource(to, 0, None, p.as_ptr().cast(), size.0 * 4, 0);
                        }
                    });
                    // Sleeping is exact to a millisecond, waiting for news only to fifteen.
                    next = (next + Duration::from_nanos(33_333_333)).max(Instant::now());
                    std::thread::sleep(next.saturating_duration_since(Instant::now()));
                    if s.stop.load(Ordering::SeqCst) {
                        break;
                    }
                }
            })
            .ok();
        Webcam {
            shared,
            news,
            thread,
        }
    }

    pub fn latest(&self) -> Option<FrameSnapshot> {
        lock(&self.shared.latest).snapshot.clone()
    }

    /// Called for every picture, on the thread of the camera.
    pub fn set_on_frame(&self, cb: Option<FrameCallback>) {
        *lock(&self.shared.on_frame) = cb;
    }

    /// Passes on about one picture per `interval`; `None` = all.
    pub fn set_min_interval(&self, interval: Option<Duration>) {
        let n = interval.unwrap_or_default().as_nanos() as u64;
        self.shared.min_nanos.store(n, Ordering::SeqCst);
    }
}

impl Drop for Webcam {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.set_on_frame(None);
        let _ = self.news.send(News::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn read(
    s: &Shared,
    id: Option<&str>,
    tx: Sender<News>,
    rx: &Receiver<News>,
) -> Result<(), WebcamFault> {
    let of = |e: windows::core::Error| fault(&e);
    let _media = Media::start().map_err(of)?;
    let list = devices().map_err(of)?;
    let chosen = match id {
        Some(id) => list.into_iter().find(|(c, _)| c.id == id),
        None => list.into_iter().next(),
    };
    let (_, activate) = chosen.ok_or(WebcamFault::Missing)?;
    // SAFETY: a call on a live interface; this turns the camera on.
    let device = Device(unsafe { activate.ActivateObject() }.map_err(of)?);
    let reader = open(s, &device.0, tx).map_err(of)?;
    // SAFETY: as documented for a reader with a callback: no out pointers.
    let ask = || unsafe { reader.ReadSample(STREAM, 0, None, None, None, None) }.map_err(of);
    ask()?;
    let mut last = Instant::now();
    loop {
        if s.stop.load(Ordering::SeqCst) {
            return Ok(());
        }
        match rx.recv_timeout(SILENT) {
            Ok(News::Picture(Free(p))) => {
                last = Instant::now();
                publish(s, &p).map_err(of)?;
                ask()?;
            }
            Ok(News::Nothing) if last.elapsed() < SILENT => ask()?,
            Ok(News::Nothing) | Err(_) => return Err(WebcamFault::Gone),
            Ok(News::End(f)) => return Err(f),
            Ok(News::Stop) => return Ok(()),
        }
    }
}

fn open(
    s: &Shared,
    source: &IMFMediaSource,
    tx: Sender<News>,
) -> windows::core::Result<IMFSourceReader> {
    let none = windows::core::Error::empty;
    // SAFETY: calls on live interfaces with valid out pointers.
    unsafe {
        let (mut token, mut manager) = (0, None);
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.ok_or_else(none)?;
        manager.ResetDevice(s.gpu.device(), token)?;
        let mut how = None;
        MFCreateAttributes(&mut how, 5)?;
        let how = how.ok_or_else(none)?;
        how.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager)?;
        how.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        how.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        how.SetUINT32(&MF_LOW_LATENCY, 1)?;
        let answers: IMFSourceReaderCallback = Answers(tx).into();
        how.SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, &answers)?;
        let reader = MFCreateSourceReaderFromMediaSource(source, &how)?;
        let mut best: Option<(f32, IMFMediaType)> = None;
        for i in 0.. {
            let Ok(t) = reader.GetNativeMediaType(STREAM, i) else {
                break;
            };
            if let Some(w) = kind(&t).map(Kind::worth) {
                if best.as_ref().is_none_or(|b| w > b.0) {
                    best = Some((w, t));
                }
            }
        }
        let (_, native) = best.ok_or_else(none)?;
        reader.SetCurrentMediaType(STREAM, None, &native)?;
        let out = MFCreateMediaType()?;
        out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_ARGB32)?;
        out.SetUINT64(&MF_MT_FRAME_SIZE, native.GetUINT64(&MF_MT_FRAME_SIZE)?)?;
        reader.SetCurrentMediaType(STREAM, None, &out)?;
        Ok(reader)
    }
}

fn publish(s: &Shared, sample: &IMFSample) -> windows::core::Result<()> {
    // SAFETY: calls on live interfaces with valid out pointers; the picture is copied before
    // the sample goes.
    unsafe {
        let buffer = sample.GetBufferByIndex(0)?;
        let dxgi: IMFDXGIBuffer = buffer.cast()?;
        let mut raw = std::ptr::null_mut();
        dxgi.GetResource(&ID3D11Texture2D::IID, &mut raw)?;
        let from = ID3D11Texture2D::from_raw(raw);
        let part = dxgi.GetSubresourceIndex()?;
        let mut d = D3D11_TEXTURE2D_DESC::default();
        from.GetDesc(&mut d);
        let all = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: d.Width,
            bottom: d.Height,
            back: 1,
        };
        deliver(s, ContentSize::new(d.Width, d.Height), |ctx, to| {
            ctx.CopySubresourceRegion(to, 0, 0, 0, 0, &from, part, Some(&all));
        })
    }
}

/// Lets `copy` fill the texture everybody looks at, and tells them.
fn deliver(
    s: &Shared,
    size: ContentSize,
    copy: impl FnOnce(&ID3D11DeviceContext, &ID3D11Texture2D),
) -> windows::core::Result<()> {
    let now = Instant::now();
    let min = Duration::from_nanos(s.min_nanos.load(Ordering::SeqCst));
    let snapshot = {
        let mut l = lock(&s.latest);
        // An eighth of slack: the clock of the camera is not ours.
        if l.last.is_some_and(|t| now.duration_since(t) < min * 7 / 8) {
            return Ok(());
        }
        if l.persist.as_ref().is_none_or(|p| p.size != size) {
            l.persist = Some(create_persist(&s.gpu, size)?);
        }
        let Some(p) = &l.persist else { return Ok(()) };
        copy(s.gpu.context(), &p.texture);
        let snapshot = FrameSnapshot {
            texture: p.texture.clone(),
            srv: p.srv.clone(),
            texture_size: size,
            content_size: size,
            generation: l.count + 1,
            at: now,
        };
        l.count += 1;
        l.last = Some(now);
        l.snapshot = Some(snapshot.clone());
        snapshot
    };
    let cb = lock(&s.on_frame).clone();
    if let Some(cb) = cb {
        cb(&snapshot);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smooth_picture_is_worth_more_than_a_large_one() {
        let k = |width, height, fps, plain| Kind {
            width,
            height,
            fps,
            plain,
        };
        let best = |list: &[Kind]| {
            let best = list.iter().max_by(|a, b| a.worth().total_cmp(&b.worth()));
            *best.unwrap()
        };
        let hd = k(1280, 720, 30.0, false);
        let all = [
            k(1920, 1080, 5.0, true),
            k(1280, 720, 10.0, true),
            hd,
            k(1920, 1080, 30.0, false),
            k(640, 480, 30.0, true),
            k(1280, 720, 60.0, false),
        ];
        assert_eq!(best(&all), hd);
        assert_eq!(
            best(&[k(640, 480, 30.0, true), k(1280, 720, 5.0, true)]).height,
            480
        );
        assert_eq!(
            best(&[k(1280, 720, 30.0, true), hd]),
            k(1280, 720, 30.0, true)
        );
    }

    #[test]
    fn a_camera_that_is_not_there_is_reported() {
        let gpu = Arc::new(GpuDevice::new().expect("graphics"));
        let (tx, rx) = std::sync::mpsc::channel();
        let told = Box::new(move |f| tx.send(f).unwrap());
        let cam = Webcam::start(gpu, Some("no such camera".into()), told);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(WebcamFault::Missing)
        );
        assert!(cam.latest().is_none());
    }

    /// Opens the real camera for some seconds and prints numbers; no picture is kept.
    #[test]
    #[ignore = "turns the camera on"]
    fn the_real_camera_runs() {
        println!("{} cameras", webcams().len());
        let gpu = Arc::new(GpuDevice::new().expect("graphics"));
        let start = Instant::now();
        let cam = Webcam::start(gpu, None, Box::new(|f| println!("fault: {f:?}")));
        while cam.latest().is_none() && start.elapsed() < Duration::from_secs(8) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let Some(first) = cam.latest() else { return };
        println!(
            "first picture after {:?}: {:?}",
            start.elapsed(),
            first.content_size
        );
        let t = Instant::now();
        std::thread::sleep(Duration::from_secs(5));
        let n = cam.latest().unwrap().generation - first.generation;
        println!(
            "{:.1} pictures a second",
            n as f32 / t.elapsed().as_secs_f32()
        );
        let t = Instant::now();
        drop(cam);
        println!("off after {:?}", t.elapsed());
        // At once again, and off before the first picture.
        let gpu = Arc::new(GpuDevice::new().expect("graphics"));
        let cam = Webcam::start(gpu, None, Box::new(|f| println!("fault: {f:?}")));
        std::thread::sleep(Duration::from_millis(300));
        let t = Instant::now();
        drop(cam);
        println!("off while starting after {:?}", t.elapsed());
    }
}
