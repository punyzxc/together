//! The DirectShow side: a source filter with one output pin that delivers the pictures.

use crate::media::{free, placeholder, Format, FORMATS, FRAME, PICTURE};
use crate::share::{name, Receiver};
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::{implement, w, Error, IUnknown, Interface, Ref, Result, Weak, GUID, HRESULT};
use windows::core::{OutRef, BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Media::DirectShow::*;
use windows::Win32::Media::IReferenceClock;
use windows::Win32::Media::KernelStreaming::{IKsPropertySet, IKsPropertySet_Impl};
use windows::Win32::Media::MediaFoundation::{
    AMPROPSETID_Pin, CLSID_MemoryAllocator, AM_MEDIA_TYPE, PIN_CATEGORY_CAPTURE,
};
use windows::Win32::System::Com::*;
use windows_core::IUnknownImpl;

/// The class of the camera.
pub const CAMERA: GUID = GUID::from_u128(0x6f0a8e52_3c1d_4b7e_9a54_7d0c5b1e2f93);
/// The property set exists and can be read (KSPROPERTY_SUPPORT_GET).
const CAN_GET: u32 = 1;

static OBJECTS: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn in_use() -> bool {
    OBJECTS.load(Ordering::SeqCst) > 0
}

/// Keeps the library loaded while something of it is in use.
struct Alive;

impl Alive {
    fn new() -> Alive {
        OBJECTS.fetch_add(1, Ordering::SeqCst);
        Alive
    }
}

impl Drop for Alive {
    fn drop(&mut self) {
        OBJECTS.fetch_sub(1, Ordering::SeqCst);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// DirectShow filters are free-threaded: their interfaces may be used on every thread.
struct Free<T>(T);
// SAFETY: see above.
unsafe impl<T> Send for Free<T> {}

#[derive(Default)]
struct State {
    running: FILTER_STATE,
    /// The graph owns the filter; the filter must not own the graph.
    graph: Option<Free<*mut c_void>>,
    name: Vec<u16>,
    clock: Option<Free<IReferenceClock>>,
    /// Time of the clock at the start of the stream.
    start: i64,
    format: Option<(Format, i64)>,
    other: Option<Free<IPin>>,
    input: Option<Free<IMemInputPin>>,
    pool: Option<Free<IMemAllocator>>,
    work: Option<(Arc<AtomicBool>, JoinHandle<()>)>,
}

struct Inner {
    state: Mutex<State>,
    filter: Mutex<Option<Free<Weak<IBaseFilter>>>>,
    _alive: Alive,
}

impl Inner {
    fn format(&self) -> (Format, i64) {
        lock(&self.state).format.unwrap_or((FORMATS[0], FRAME))
    }

    fn filter(&self) -> Option<IBaseFilter> {
        lock(&self.filter).as_ref().and_then(|f| f.0.upgrade())
    }

    fn play(&self) -> Result<()> {
        let mut s = lock(&self.state);
        if s.work.is_some() {
            return Ok(());
        }
        let (Some(input), Some(pool)) = (&s.input, &s.pool) else {
            return Ok(()); // nobody is connected: nothing to deliver
        };
        // SAFETY: a call on a live interface.
        unsafe { pool.0.Commit() }?;
        let ends = Free((input.0.clone(), pool.0.clone()));
        let format = s.format.unwrap_or((FORMATS[0], FRAME));
        let stop = Arc::new(AtomicBool::new(false));
        let (told, alive) = (stop.clone(), Alive::new());
        let work = std::thread::Builder::new()
            .name("together-camera".into())
            .spawn(move || {
                let _alive = alive;
                let ends = ends;
                deliver(&ends.0 .0, &ends.0 .1, format, &told);
            })
            .map_err(|_| Error::from(E_OUTOFMEMORY))?;
        s.work = Some((stop, work));
        Ok(())
    }

    fn halt(&self) {
        let (work, pool) = {
            let mut s = lock(&self.state);
            s.running = State_Stopped;
            (s.work.take(), s.pool.as_ref().map(|p| p.0.clone()))
        };
        if let Some((stop, _)) = &work {
            stop.store(true, Ordering::SeqCst);
        }
        if let Some(p) = pool {
            // SAFETY: a call on a live interface; it frees a thread that waits for a buffer.
            let _ = unsafe { p.Decommit() };
        }
        if let Some((_, thread)) = work {
            let _ = thread.join();
        }
    }
}

/// Sends a picture for every new one of Together, and at least the last one again when none
/// comes, until it is told to stop or the receiver refuses.
fn deliver(
    input: &IMemInputPin,
    pool: &IMemAllocator,
    (format, frame): (Format, i64),
    stop: &AtomicBool,
) {
    // SAFETY: this thread only uses free-threaded objects; balanced below.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let from = Receiver::named(&name()).ok();
    let empty = placeholder();
    let mut picture = empty.clone();
    let start = Instant::now();
    let rate = Duration::from_nanos(frame as u64 * 100);
    let (mut seen, mut next) = (u64::MAX, start);
    while !stop.load(Ordering::SeqCst) {
        // The rate is a promise: never faster, and slower only by a little.
        while Instant::now() < next + rate / 2 && !stop.load(Ordering::SeqCst) {
            let count = from.as_ref().map_or(0, Receiver::count);
            if Instant::now() >= next && count != seen {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        next = (next + rate).max(Instant::now() - rate);
        seen = from.as_ref().map_or(0, Receiver::count);
        if !from.as_ref().is_some_and(|r| r.read(&mut picture)) {
            picture.copy_from_slice(&empty);
        }
        if send(input, pool, format, &picture, start, frame).is_err() {
            break;
        }
    }
    if com {
        // SAFETY: matches CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
}

fn send(
    input: &IMemInputPin,
    pool: &IMemAllocator,
    format: Format,
    picture: &[u8],
    start: Instant,
    frame: i64,
) -> Result<()> {
    debug_assert_eq!(picture.len(), PICTURE);
    // SAFETY: calls on live interfaces; the buffer is checked before it is filled.
    unsafe {
        let mut sample: Option<IMediaSample> = None;
        pool.GetBuffer(&mut sample, None, None, 0)?;
        let sample = sample.ok_or(E_FAIL)?;
        let size = format.bytes();
        let to = sample.GetPointer()?;
        if to.is_null() || (sample.GetSize() as usize) < size {
            return Err(E_FAIL.into());
        }
        format.convert(picture, std::slice::from_raw_parts_mut(to, size));
        let at = (start.elapsed().as_nanos() / 100) as i64;
        sample.SetActualDataLength(size as i32)?;
        sample.SetTime(Some(&at), Some(&(at + frame)))?;
        sample.SetSyncPoint(true)?;
        input.Receive(&sample)
    }
}

/// A text the caller frees with `CoTaskMemFree`.
fn text(s: PCWSTR) -> Result<PWSTR> {
    // SAFETY: the memory is checked and as long as the text with its end.
    unsafe {
        let s = s.as_wide();
        let p = CoTaskMemAlloc((s.len() + 1) * 2).cast::<u16>();
        if p.is_null() {
            return Err(E_OUTOFMEMORY.into());
        }
        std::ptr::copy_nonoverlapping(s.as_ptr(), p, s.len());
        *p.add(s.len()) = 0;
        Ok(PWSTR(p))
    }
}

fn fixed(s: &[u16]) -> [u16; 128] {
    let mut out = [0; 128];
    let n = s.len().min(127);
    out[..n].copy_from_slice(&s[..n]);
    out
}

#[implement(IBaseFilter)]
struct Camera {
    inner: Arc<Inner>,
    pin: IPin,
}

fn camera() -> IBaseFilter {
    let inner = Arc::new(Inner {
        state: Mutex::default(),
        filter: Mutex::new(None),
        _alive: Alive::new(),
    });
    let pin: IPin = Output(inner.clone()).into();
    let filter: IBaseFilter = Camera {
        inner: inner.clone(),
        pin,
    }
    .into();
    *lock(&inner.filter) = filter.downgrade().ok().map(Free);
    filter
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.inner.halt();
    }
}

impl IPersist_Impl for Camera_Impl {
    fn GetClassID(&self) -> Result<GUID> {
        Ok(CAMERA)
    }
}

impl IMediaFilter_Impl for Camera_Impl {
    fn Stop(&self) -> Result<()> {
        self.inner.halt();
        Ok(())
    }

    fn Pause(&self) -> Result<()> {
        self.inner.play()?;
        lock(&self.inner.state).running = State_Paused;
        Ok(())
    }

    fn Run(&self, start: i64) -> Result<()> {
        self.inner.play()?;
        let mut s = lock(&self.inner.state);
        (s.running, s.start) = (State_Running, start);
        Ok(())
    }

    fn GetState(&self, _: u32) -> Result<FILTER_STATE> {
        Ok(lock(&self.inner.state).running)
    }

    fn SetSyncSource(&self, clock: Ref<IReferenceClock>) -> Result<()> {
        lock(&self.inner.state).clock = clock.cloned().map(Free);
        Ok(())
    }

    fn GetSyncSource(&self) -> Result<IReferenceClock> {
        let s = lock(&self.inner.state);
        s.clock
            .as_ref()
            .map(|c| c.0.clone())
            .ok_or_else(Error::empty)
    }
}

impl IBaseFilter_Impl for Camera_Impl {
    fn EnumPins(&self) -> Result<IEnumPins> {
        Ok(Pins {
            pin: self.pin.clone(),
            done: AtomicBool::new(false),
        }
        .into())
    }

    fn FindPin(&self, id: &PCWSTR) -> Result<IPin> {
        // SAFETY: COM passes a text or null.
        let ours = !id.is_null() && unsafe { id.as_wide() == w!("Capture").as_wide() };
        ours.then(|| self.pin.clone())
            .ok_or_else(|| VFW_E_NOT_FOUND.into())
    }

    fn QueryFilterInfo(&self, info: *mut FILTER_INFO) -> Result<()> {
        if info.is_null() {
            return Err(E_POINTER.into());
        }
        let s = lock(&self.inner.state);
        let graph = s.graph.as_ref().and_then(|g| {
            // SAFETY: the graph tells us before it goes (`JoinFilterGraph` with null).
            unsafe { IFilterGraph::from_raw_borrowed(&g.0).cloned() }
        });
        // SAFETY: checked above; the caller releases the graph.
        unsafe {
            info.write(FILTER_INFO {
                achName: fixed(&s.name),
                pGraph: ManuallyDrop::new(graph),
            });
        }
        Ok(())
    }

    fn JoinFilterGraph(&self, graph: Ref<IFilterGraph>, name: &PCWSTR) -> Result<()> {
        let mut s = lock(&self.inner.state);
        s.graph = graph.as_ref().map(|g| Free(g.as_raw()));
        // SAFETY: COM passes a text or null.
        s.name = match name.is_null() {
            true => Vec::new(),
            false => unsafe { name.as_wide() }.to_vec(),
        };
        Ok(())
    }

    fn QueryVendorInfo(&self) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }
}

#[implement(IPin, IAMStreamConfig, IKsPropertySet)]
struct Output(Arc<Inner>);

impl Output {
    /// Agrees on a format and on buffers with the pin of the other filter.
    fn join(&self, me: &IPin, other: &IPin, format: (Format, i64)) -> Result<()> {
        let mut t = format.0.describe(format.1);
        // SAFETY: calls on live interfaces with a valid media type, freed afterwards.
        let agreed = unsafe {
            let r = other.ReceiveConnection(me, &t);
            free(&mut t);
            r
        };
        agreed?;
        let pool = || -> Result<(IMemInputPin, IMemAllocator)> {
            // SAFETY: calls on live interfaces.
            unsafe {
                let input: IMemInputPin = other.cast()?;
                let asked = input.GetAllocatorRequirements().unwrap_or_default();
                let want = ALLOCATOR_PROPERTIES {
                    cBuffers: asked.cBuffers.max(3),
                    cbBuffer: asked.cbBuffer.max(format.0.bytes() as i32),
                    cbAlign: asked.cbAlign.max(1),
                    cbPrefix: asked.cbPrefix.max(0),
                };
                let own = || CoCreateInstance(&CLSID_MemoryAllocator, None, CLSCTX_INPROC_SERVER);
                let pool: IMemAllocator = input.GetAllocator().or_else(|_| own())?;
                let got = pool.SetProperties(&want)?;
                if got.cbBuffer < want.cbBuffer {
                    return Err(VFW_E_NO_ALLOCATOR.into());
                }
                input.NotifyAllocator(&pool, false)?;
                Ok((input, pool))
            }
        };
        match pool() {
            Ok((input, pool)) => {
                let mut s = lock(&self.0.state);
                s.other = Some(Free(other.clone()));
                s.input = Some(Free(input));
                s.pool = Some(Free(pool));
                s.format = Some(format);
                Ok(())
            }
            Err(e) => {
                // SAFETY: undoes the agreement above.
                let _ = unsafe { other.Disconnect() };
                Err(e)
            }
        }
    }
}

impl IPin_Impl for Output_Impl {
    fn Connect(&self, other: Ref<IPin>, wish: *const AM_MEDIA_TYPE) -> Result<()> {
        let other = other.ok()?;
        {
            let s = lock(&self.0.state);
            if s.other.is_some() {
                return Err(VFW_E_ALREADY_CONNECTED.into());
            }
            if s.running != State_Stopped {
                return Err(VFW_E_NOT_STOPPED.into());
            }
        }
        // SAFETY: COM passes null or a media type. One without a format is no wish at all.
        let (some, wish) = unsafe {
            let some = wish
                .as_ref()
                .is_some_and(|t| t.formattype != GUID::zeroed());
            (some, Format::wanted(wish))
        };
        let me: IPin = self.to_interface();
        if some {
            let wish = wish.ok_or(VFW_E_TYPE_NOT_ACCEPTED)?;
            return self.join(&me, other, wish);
        }
        // The chosen format first, then whatever the other side takes.
        let (chosen, frame) = self.0.format();
        let rest = FORMATS.into_iter().filter(|f| *f != chosen);
        for f in std::iter::once(chosen).chain(rest) {
            if self.join(&me, other, (f, frame)).is_ok() {
                return Ok(());
            }
        }
        Err(VFW_E_NO_ACCEPTABLE_TYPES.into())
    }

    fn ReceiveConnection(&self, _: Ref<IPin>, _: *const AM_MEDIA_TYPE) -> Result<()> {
        Err(E_UNEXPECTED.into()) // only inputs are connected to
    }

    fn Disconnect(&self) -> Result<()> {
        let mut s = lock(&self.0.state);
        if s.running != State_Stopped {
            return Err(VFW_E_NOT_STOPPED.into());
        }
        let old = (s.other.take(), s.input.take(), s.pool.take());
        drop(s); // the others may call back while they go
        drop(old);
        Ok(())
    }

    fn ConnectedTo(&self) -> Result<IPin> {
        let s = lock(&self.0.state);
        let other = s.other.as_ref().map(|p| p.0.clone());
        other.ok_or_else(|| VFW_E_NOT_CONNECTED.into())
    }

    fn ConnectionMediaType(&self, out: *mut AM_MEDIA_TYPE) -> Result<()> {
        if out.is_null() {
            return Err(E_POINTER.into());
        }
        if lock(&self.0.state).other.is_none() {
            return Err(VFW_E_NOT_CONNECTED.into());
        }
        let (f, frame) = self.0.format();
        // SAFETY: checked above; the caller frees it.
        unsafe { out.write(f.describe(frame)) };
        Ok(())
    }

    fn QueryPinInfo(&self, out: *mut PIN_INFO) -> Result<()> {
        if out.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: checked above; the caller releases the filter.
        unsafe {
            out.write(PIN_INFO {
                pFilter: ManuallyDrop::new(self.0.filter()),
                dir: PINDIR_OUTPUT,
                achName: fixed(w!("Capture").as_wide()),
            });
        }
        Ok(())
    }

    fn QueryDirection(&self) -> Result<PIN_DIRECTION> {
        Ok(PINDIR_OUTPUT)
    }

    fn QueryId(&self) -> Result<PWSTR> {
        text(w!("Capture"))
    }

    fn QueryAccept(&self, t: *const AM_MEDIA_TYPE) -> HRESULT {
        // SAFETY: COM passes null or a media type.
        match unsafe { Format::wanted(t) } {
            Some(_) => S_OK,
            None => S_FALSE,
        }
    }

    fn EnumMediaTypes(&self) -> Result<IEnumMediaTypes> {
        let (first, frame) = self.0.format();
        let mut list = vec![first];
        list.extend(FORMATS.into_iter().filter(|f| *f != first));
        Ok(Types {
            list,
            frame,
            at: AtomicUsize::new(0),
        }
        .into())
    }

    fn QueryInternalConnections(&self, _: OutRef<IPin>, _: *mut u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn EndOfStream(&self) -> Result<()> {
        Err(E_UNEXPECTED.into())
    }

    fn BeginFlush(&self) -> Result<()> {
        Err(E_UNEXPECTED.into())
    }

    fn EndFlush(&self) -> Result<()> {
        Err(E_UNEXPECTED.into())
    }

    fn NewSegment(&self, _: i64, _: i64, _: f64) -> Result<()> {
        Ok(())
    }
}

impl IAMStreamConfig_Impl for Output_Impl {
    fn SetFormat(&self, t: *const AM_MEDIA_TYPE) -> Result<()> {
        let mut s = lock(&self.0.state);
        if s.running != State_Stopped {
            return Err(VFW_E_NOT_STOPPED.into());
        }
        // SAFETY: COM passes null or a media type. Null means: as at the beginning.
        let format = unsafe { Format::wanted(t) };
        if format.is_none() && !t.is_null() {
            return Err(VFW_E_INVALIDMEDIATYPE.into());
        }
        if s.other.is_some() && format != s.format {
            return Err(VFW_E_ALREADY_CONNECTED.into());
        }
        s.format = format;
        Ok(())
    }

    fn GetFormat(&self) -> Result<*mut AM_MEDIA_TYPE> {
        let (f, frame) = self.0.format();
        boxed(f.describe(frame))
    }

    fn GetNumberOfCapabilities(&self, count: *mut i32, size: *mut i32) -> Result<()> {
        if count.is_null() || size.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: checked above.
        unsafe {
            *count = FORMATS.len() as i32;
            *size = size_of::<VIDEO_STREAM_CONFIG_CAPS>() as i32;
        }
        Ok(())
    }

    fn GetStreamCaps(&self, i: i32, t: *mut *mut AM_MEDIA_TYPE, caps: *mut u8) -> Result<()> {
        let f = usize::try_from(i).ok().and_then(|i| FORMATS.get(i));
        let f = f.ok_or_else(|| Error::from(S_FALSE))?;
        if t.is_null() || caps.is_null() {
            return Err(E_POINTER.into());
        }
        let (w, h) = f.size();
        let size = SIZE {
            cx: w as i32,
            cy: h as i32,
        };
        let bits = f.header(FRAME).dwBitRate as i32;
        let all = VIDEO_STREAM_CONFIG_CAPS {
            guid: windows::Win32::Media::MediaFoundation::FORMAT_VideoInfo,
            InputSize: size,
            MinCroppingSize: size,
            MaxCroppingSize: size,
            CropGranularityX: 1,
            CropGranularityY: 1,
            CropAlignX: 1,
            CropAlignY: 1,
            MinOutputSize: size,
            MaxOutputSize: size,
            OutputGranularityX: 1,
            OutputGranularityY: 1,
            MinFrameInterval: FRAME,
            MaxFrameInterval: FRAME,
            MinBitsPerSecond: bits,
            MaxBitsPerSecond: bits,
            ..Default::default()
        };
        // SAFETY: the caller reserved the size it got from `GetNumberOfCapabilities`.
        unsafe {
            *t = boxed(f.describe(FRAME))?;
            caps.cast::<VIDEO_STREAM_CONFIG_CAPS>().write_unaligned(all);
        }
        Ok(())
    }
}

/// Memory for a media type that the caller frees.
fn boxed(mut t: AM_MEDIA_TYPE) -> Result<*mut AM_MEDIA_TYPE> {
    // SAFETY: the memory is checked and as large as the type.
    unsafe {
        let p = CoTaskMemAlloc(size_of::<AM_MEDIA_TYPE>()).cast::<AM_MEDIA_TYPE>();
        if p.is_null() || t.pbFormat.is_null() {
            CoTaskMemFree(Some(p.cast()));
            free(&mut t);
            return Err(E_OUTOFMEMORY.into());
        }
        p.write(t);
        Ok(p)
    }
}

/// The only question that is asked: what kind of pin this is.
impl IKsPropertySet_Impl for Output_Impl {
    fn Set(
        &self,
        _: *const GUID,
        _: u32,
        _: *const c_void,
        _: u32,
        _: *const c_void,
        _: u32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Get(
        &self,
        set: *const GUID,
        id: u32,
        _: *const c_void,
        _: u32,
        out: *mut c_void,
        size: u32,
        used: *mut u32,
    ) -> Result<()> {
        self.QuerySupported(set, id)?;
        if out.is_null() && used.is_null() {
            return Err(E_POINTER.into());
        }
        let need = size_of::<GUID>() as u32;
        // SAFETY: only written where the caller gave memory, and enough of it.
        unsafe {
            if !used.is_null() {
                *used = need;
            }
            if !out.is_null() {
                if size < need {
                    return Err(E_UNEXPECTED.into());
                }
                out.cast::<GUID>().write_unaligned(PIN_CATEGORY_CAPTURE);
            }
        }
        Ok(())
    }

    fn QuerySupported(&self, set: *const GUID, id: u32) -> Result<u32> {
        // SAFETY: COM passes null or an id.
        if unsafe { set.as_ref() } != Some(&AMPROPSETID_Pin) {
            return Err(HRESULT(0x8007_0492_u32 as i32).into()); // E_PROP_SET_UNSUPPORTED
        }
        if id != AMPROPERTY_PIN_CATEGORY.0 as u32 {
            return Err(HRESULT(0x8007_0490_u32 as i32).into()); // E_PROP_ID_UNSUPPORTED
        }
        Ok(CAN_GET)
    }
}

#[implement(IEnumPins)]
struct Pins {
    pin: IPin,
    done: AtomicBool,
}

impl IEnumPins_Impl for Pins_Impl {
    fn Next(&self, n: u32, out: *mut Option<IPin>, got: *mut u32) -> HRESULT {
        if out.is_null() || (got.is_null() && n != 1) {
            return E_POINTER;
        }
        let one = n > 0 && !self.done.swap(true, Ordering::SeqCst);
        // SAFETY: the caller has room for `n` pins; what is there is not a pin yet.
        unsafe {
            if one {
                out.write(Some(self.pin.clone()));
            }
            if !got.is_null() {
                *got = u32::from(one);
            }
        }
        if u32::from(one) == n {
            S_OK
        } else {
            S_FALSE
        }
    }

    fn Skip(&self, n: u32) -> Result<()> {
        if n > 0 && self.done.swap(true, Ordering::SeqCst) {
            return Err(S_FALSE.into());
        }
        Ok(())
    }

    fn Reset(&self) -> Result<()> {
        self.done.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn Clone(&self) -> Result<IEnumPins> {
        Ok(Pins {
            pin: self.pin.clone(),
            done: AtomicBool::new(self.done.load(Ordering::SeqCst)),
        }
        .into())
    }
}

#[implement(IEnumMediaTypes)]
struct Types {
    list: Vec<Format>,
    frame: i64,
    at: AtomicUsize,
}

impl IEnumMediaTypes_Impl for Types_Impl {
    fn Next(&self, n: u32, out: *mut *mut AM_MEDIA_TYPE, got: *mut u32) -> HRESULT {
        if out.is_null() || (got.is_null() && n != 1) {
            return E_POINTER;
        }
        let mut count = 0;
        while count < n {
            let i = self.at.fetch_add(1, Ordering::SeqCst);
            let Some(f) = self.list.get(i) else {
                self.at.store(self.list.len(), Ordering::SeqCst);
                break;
            };
            let Ok(t) = boxed(f.describe(self.frame)) else {
                break;
            };
            // SAFETY: the caller has room for `n` pointers.
            unsafe { *out.add(count as usize) = t };
            count += 1;
        }
        if !got.is_null() {
            // SAFETY: checked.
            unsafe { *got = count };
        }
        if count == n {
            S_OK
        } else {
            S_FALSE
        }
    }

    fn Skip(&self, n: u32) -> Result<()> {
        let at = self.at.fetch_add(n as usize, Ordering::SeqCst) + n as usize;
        if at > self.list.len() {
            return Err(S_FALSE.into());
        }
        Ok(())
    }

    fn Reset(&self) -> Result<()> {
        self.at.store(0, Ordering::SeqCst);
        Ok(())
    }

    fn Clone(&self) -> Result<IEnumMediaTypes> {
        Ok(Types {
            list: self.list.clone(),
            frame: self.frame,
            at: AtomicUsize::new(self.at.load(Ordering::SeqCst)),
        }
        .into())
    }
}

#[implement(IClassFactory)]
struct Factory(#[allow(dead_code)] Alive);

/// Makes cameras.
pub fn class_factory() -> IClassFactory {
    Factory(Alive::new()).into()
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        id: *const GUID,
        out: *mut *mut c_void,
    ) -> Result<()> {
        if out.is_null() || id.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: checked above.
        unsafe { *out = std::ptr::null_mut() };
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        // SAFETY: as above.
        unsafe { camera().query(id, out) }.ok()
    }

    fn LockServer(&self, on: BOOL) -> Result<()> {
        if on.as_bool() {
            OBJECTS.fetch_add(1, Ordering::SeqCst);
        } else {
            OBJECTS.fetch_sub(1, Ordering::SeqCst);
        }
        Ok(())
    }
}
