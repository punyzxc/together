//! H.264 with the coders of Windows: the graphics card compresses, or the processor if the card
//! cannot. One picture in, one packet out: nothing waits for later pictures.
//!
//! Pictures are NV12: brightness, then blue and red side by side at a quarter of the size.

use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};
use windows::core::{Error, Interface, Result, GUID};
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::Variant::VARIANT;

/// How long a coder may think about one picture.
const PATIENCE: Duration = Duration::from_millis(250);

/// Bytes of a picture.
pub fn nv12_size(width: u32, height: u32) -> usize {
    (width * height) as usize * 3 / 2
}

/// COM and Media Foundation for the thread of a coder.
struct Media {
    com: bool,
}

impl Media {
    fn start() -> Result<Media> {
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

/// A transform of Media Foundation. Those of graphics cards work on their own and tell with
/// events what they need and have; the others answer at once.
struct Coder {
    mft: IMFTransform,
    events: Option<IMFMediaEventGenerator>,
    /// Pictures it asked for, and results it has.
    wants: usize,
    has: usize,
}

impl Coder {
    fn new(mft: IMFTransform) -> Result<Coder> {
        let mut events = None;
        // SAFETY: queries and settings on a live interface.
        unsafe {
            if let Ok(a) = mft.GetAttributes() {
                if a.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0 {
                    a.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                    events = Some(mft.cast()?);
                }
                let _ = a.SetUINT32(&MF_LOW_LATENCY, 1);
            }
        }
        Ok(Coder {
            mft,
            events,
            wants: 0,
            has: 0,
        })
    }

    fn begin(&self) -> Result<()> {
        // SAFETY: messages without a parameter.
        unsafe {
            self.mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            self.mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
        }
    }

    /// Takes the events that are there.
    fn listen(&mut self) -> Result<()> {
        let Some(events) = &self.events else {
            return Ok(());
        };
        // SAFETY: calls on live interfaces.
        while let Ok(e) = unsafe { events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
            // SAFETY: as above.
            match unsafe { e.GetType() }? as i32 {
                t if t == METransformNeedInput.0 => self.wants += 1,
                t if t == METransformHaveOutput.0 => self.has += 1,
                t if t == MEError.0 => return Err(E_FAIL.into()),
                _ => {}
            }
        }
        Ok(())
    }

    /// Waits until `ready` says so; false after [`PATIENCE`].
    fn until(&mut self, ready: impl Fn(&Coder) -> bool) -> Result<bool> {
        let begun = Instant::now();
        loop {
            self.listen()?;
            if ready(self) {
                return Ok(true);
            }
            if begun.elapsed() > PATIENCE {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_micros(500));
        }
    }

    fn put(&mut self, sample: &IMFSample) -> Result<()> {
        if self.events.is_some() {
            if !self.until(|c| c.wants > 0)? {
                return Err(E_FAIL.into());
            }
            self.wants -= 1;
        }
        // SAFETY: a live sample.
        unsafe { self.mft.ProcessInput(0, sample, 0) }
    }

    /// The next result, if there is one. `renew` chooses a new output type when the coder asks.
    fn take(&mut self, renew: impl Fn(&IMFTransform) -> Result<()>) -> Result<Option<IMFSample>> {
        if self.events.is_some() {
            if self.has == 0 {
                return Ok(None);
            }
            self.has -= 1;
        }
        loop {
            // SAFETY: a valid out structure whose objects are taken over below; a coder that
            // brings no buffers gets one of the size it wants.
            unsafe {
                let info = self.mft.GetOutputStreamInfo(0)?;
                let own =
                    MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0;
                let given = if info.dwFlags & own as u32 != 0 {
                    None
                } else {
                    let s = MFCreateSample()?;
                    s.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(1))?)?;
                    Some(s)
                };
                let mut out = [MFT_OUTPUT_DATA_BUFFER {
                    pSample: ManuallyDrop::new(given),
                    ..Default::default()
                }];
                let mut status = 0;
                let r = self.mft.ProcessOutput(0, &mut out, &mut status);
                let sample = ManuallyDrop::take(&mut out[0].pSample);
                ManuallyDrop::drop(&mut out[0].pEvents);
                match r {
                    Ok(()) => return Ok(sample),
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => renew(&self.mft)?,
                    Err(e) => return Err(e),
                }
            }
        }
    }
}

fn sample(data: &[u8], at: i64, long: i64) -> Result<IMFSample> {
    // SAFETY: the buffer is as large as the data and locked while it is filled.
    unsafe {
        let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
        let mut p = std::ptr::null_mut();
        buffer.Lock(&mut p, None, None)?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(data.len() as u32)?;
        let s = MFCreateSample()?;
        s.AddBuffer(&buffer)?;
        s.SetSampleTime(at)?;
        s.SetSampleDuration(long)?;
        Ok(s)
    }
}

fn bytes(s: &IMFSample) -> Result<Vec<u8>> {
    // SAFETY: the buffer is locked while it is read; the length comes with it.
    unsafe {
        let buffer = s.ConvertToContiguousBuffer()?;
        let (mut p, mut n) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut p, None, Some(&mut n))?;
        let v = std::slice::from_raw_parts(p, n as usize).to_vec();
        buffer.Unlock()?;
        Ok(v)
    }
}

fn pair(a: u32, b: u32) -> u64 {
    u64::from(a) << 32 | u64::from(b)
}

fn video(sub: &GUID, (w, h): (u32, u32), fps: u32) -> Result<IMFMediaType> {
    // SAFETY: settings on a new object.
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pair(w, h))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pair(fps, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        Ok(t)
    }
}

/// One compressed picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    pub data: Vec<u8>,
    /// Can be shown without the ones before it.
    pub whole: bool,
}

pub struct Encoder {
    coder: Coder,
    api: Option<ICodecAPI>,
    size: (u32, u32),
    fps: u32,
    count: i64,
    hardware: bool,
    // Last: it is needed until the coder is gone.
    _media: Media,
}

// SAFETY: transforms of Media Foundation may move between threads (MTA); used by one at a time.
unsafe impl Send for Encoder {}

impl Encoder {
    /// `bits` per second. The size must be even.
    pub fn new(size: (u32, u32), fps: u32, bits: u32) -> Result<Encoder> {
        let media = Media::start()?;
        let mut last = Error::from(E_INVALIDARG);
        for (mft, hardware) in encoders()? {
            match Self::set_up(&mft, size, fps, bits) {
                Ok((coder, api)) => {
                    let mut e = Encoder {
                        coder,
                        api,
                        size,
                        fps,
                        count: 0,
                        hardware,
                        _media: media,
                    };
                    // Some only show at the first picture that they cannot do it.
                    let grey = vec![128; nv12_size(size.0, size.1)];
                    match e.encode(&grey, true) {
                        Ok(_) => return Ok(e),
                        Err(x) => {
                            last = x;
                            return Self::software(size, fps, bits, e).map_err(|_| last);
                        }
                    }
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// The coder of the processor, after the one of the graphics card failed.
    fn software(size: (u32, u32), fps: u32, bits: u32, old: Encoder) -> Result<Encoder> {
        if !old.hardware {
            return Err(E_FAIL.into());
        }
        let Encoder { _media: media, .. } = old;
        // SAFETY: a documented class.
        let mft = unsafe { CoCreateInstance(&CMSH264EncoderMFT, None, CLSCTX_INPROC_SERVER) }?;
        let (coder, api) = Self::set_up(&mft, size, fps, bits)?;
        Ok(Encoder {
            coder,
            api,
            size,
            fps,
            count: 0,
            hardware: false,
            _media: media,
        })
    }

    fn set_up(
        mft: &IMFTransform,
        size: (u32, u32),
        fps: u32,
        bits: u32,
    ) -> Result<(Coder, Option<ICodecAPI>)> {
        let coder = Coder::new(mft.clone())?;
        let api: Option<ICodecAPI> = mft.cast().ok();
        let set = |key: &GUID, v: VARIANT| {
            if let Some(a) = &api {
                // SAFETY: a valid value; what a coder does not know it refuses.
                let _ = unsafe { a.SetValue(key, &v) };
            }
        };
        set(&CODECAPI_AVLowLatencyMode, VARIANT::from(true));
        let mode = eAVEncCommonRateControlMode_CBR.0 as u32;
        set(&CODECAPI_AVEncCommonRateControlMode, VARIANT::from(mode));
        set(&CODECAPI_AVEncCommonMeanBitRate, VARIANT::from(bits));
        set(&CODECAPI_AVEncMPVDefaultBPictureCount, VARIANT::from(0u32));
        // Whole pictures are large; they come when they are asked for, else once a minute.
        set(&CODECAPI_AVEncMPVGOPSize, VARIANT::from(fps * 60));
        let out = video(&MFVideoFormat_H264, size, fps)?;
        let input = video(&MFVideoFormat_NV12, size, fps)?;
        // SAFETY: valid media types; output first, as encoders demand.
        unsafe {
            out.SetUINT32(&MF_MT_AVG_BITRATE, bits)?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
            mft.SetOutputType(0, &out, 0)?;
            mft.SetInputType(0, &input, 0)?;
        }
        coder.begin()?;
        Ok((coder, api))
    }

    /// Does the graphics card do the work?
    pub fn hardware(&self) -> bool {
        self.hardware
    }

    /// Another number of bits a second from the next picture on. False: this coder cannot.
    pub fn set_bits(&mut self, bits: u32) -> bool {
        let Some(a) = &self.api else { return false };
        // SAFETY: a valid value.
        unsafe { a.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(bits)) }.is_ok()
    }

    /// Compresses a picture. `whole`: it must be readable without the ones before it.
    pub fn encode(&mut self, nv12: &[u8], whole: bool) -> Result<Vec<Packet>> {
        if nv12.len() != nv12_size(self.size.0, self.size.1) {
            return Err(E_INVALIDARG.into());
        }
        if let (true, Some(a)) = (whole, &self.api) {
            // SAFETY: a valid value.
            let _ = unsafe { a.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32)) };
        }
        let long = 10_000_000 / i64::from(self.fps);
        self.coder.put(&sample(nv12, self.count * long, long)?)?;
        self.count += 1;
        let mut out = Vec::new();
        if self.coder.events.is_some() && !self.coder.until(|c| c.has > 0)? {
            return Ok(out);
        }
        while let Some(s) = self.coder.take(|_| Err(E_FAIL.into()))? {
            // SAFETY: a query on a live sample.
            let clean = unsafe { s.GetUINT32(&MFSampleExtension_CleanPoint) };
            out.push(Packet {
                data: bytes(&s)?,
                whole: clean.unwrap_or(0) != 0,
            });
            self.coder.listen()?;
        }
        Ok(out)
    }
}

/// The encoders of this computer, those of graphics cards first.
fn encoders() -> Result<Vec<(IMFTransform, bool)>> {
    let kind = |sub| MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: sub,
    };
    let (from, to) = (kind(MFVideoFormat_NV12), kind(MFVideoFormat_H264));
    let mut all = Vec::new();
    // SAFETY: valid pointers; the array is taken over element by element and freed.
    unsafe {
        let (mut list, mut n) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0);
        let how = MFT_ENUM_FLAG(MFT_ENUM_FLAG_HARDWARE.0 | MFT_ENUM_FLAG_SORTANDFILTER.0);
        let category = MFT_CATEGORY_VIDEO_ENCODER;
        if MFTEnumEx(category, how, Some(&from), Some(&to), &mut list, &mut n).is_ok() {
            for i in 0..n as usize {
                if let Some(Ok(t)) = list.add(i).read().map(|a| a.ActivateObject()) {
                    all.push((t, true));
                }
            }
            CoTaskMemFree(Some(list.cast()));
        }
        let own = CoCreateInstance(&CMSH264EncoderMFT, None, CLSCTX_INPROC_SERVER);
        all.extend(own.ok().map(|t| (t, false)));
    }
    Ok(all)
}

/// A picture that was made from packets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// NV12 without gaps.
    pub nv12: Vec<u8>,
}

pub struct Decoder {
    coder: Coder,
    _media: Media,
}

// SAFETY: as for `Encoder`.
unsafe impl Send for Decoder {}

fn choose_nv12(mft: &IMFTransform) -> Result<()> {
    for i in 0.. {
        // SAFETY: queries on live interfaces; the list ends with an error.
        unsafe {
            let t = mft.GetOutputAvailableType(0, i)?;
            if t.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12 {
                return mft.SetOutputType(0, &t, 0);
            }
        }
    }
    Err(E_FAIL.into())
}

impl Decoder {
    pub fn new() -> Result<Decoder> {
        let media = Media::start()?;
        // SAFETY: a documented class.
        let mft: IMFTransform =
            unsafe { CoCreateInstance(&CMSH264DecoderMFT, None, CLSCTX_INPROC_SERVER) }?;
        let coder = Coder::new(mft)?;
        // SAFETY: settings on live interfaces.
        unsafe {
            if let Ok(a) = coder.mft.GetAttributes() {
                let _ = a.SetUINT32(&CODECAPI_AVLowLatencyMode, 1);
            }
            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            coder.mft.SetInputType(0, &input, 0)?;
        }
        choose_nv12(&coder.mft)?;
        coder.begin()?;
        Ok(Decoder {
            coder,
            _media: media,
        })
    }

    /// The pictures that are finished with this packet, usually its own.
    pub fn decode(&mut self, packet: &[u8]) -> Result<Vec<Picture>> {
        self.coder.put(&sample(packet, 0, 0)?)?;
        let mut out = Vec::new();
        while let Some(s) = self.coder.take(choose_nv12)? {
            out.push(self.picture(&s)?);
        }
        Ok(out)
    }

    fn picture(&self, s: &IMFSample) -> Result<Picture> {
        // SAFETY: queries on live interfaces.
        let (size, stride, part) = unsafe {
            let t = self.coder.mft.GetOutputCurrentType(0)?;
            let size = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let mut part = [0u8; 16];
            let known = t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut part, None);
            let stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(0);
            (size, stride, known.ok().map(|()| part))
        };
        let (mut width, mut height) = ((size >> 32) as usize, size as u32 as usize);
        let stride = (stride as i32).unsigned_abs().max(width as u32) as usize;
        // Coded are blocks of sixteen lines; this part of them is the picture. An `MFVideoArea`:
        // two offsets of four bytes, then width and height. Ours begins at the corner.
        if let Some([0, 0, 0, 0, 0, 0, 0, 0, a, b, c, d, e, f, g, h]) = part {
            let (w, l) = ([a, b, c, d], [e, f, g, h]);
            width = width.min(u32::from_le_bytes(w) as usize);
            height = height.min(u32::from_le_bytes(l) as usize);
        }
        let all = bytes(s)?;
        // Coders round the height up to sixteen lines.
        let lines = all.len() * 2 / 3 / stride;
        if width == 0 || height == 0 || lines < height {
            return Err(E_FAIL.into());
        }
        let mut nv12 = Vec::with_capacity(width * height * 3 / 2);
        for y in 0..height {
            nv12.extend_from_slice(&all[y * stride..][..width]);
        }
        for y in 0..height / 2 {
            nv12.extend_from_slice(&all[(lines + y) * stride..][..width]);
        }
        Ok(Picture {
            width: width as u32,
            height: height as u32,
            nv12,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 1280;
    const H: usize = 720;

    /// A room with somebody who moves, and some noise.
    fn picture(n: usize) -> Vec<u8> {
        let mut p = Vec::with_capacity(nv12_size(W as u32, H as u32));
        let mut seed = n as u32 | 1;
        for i in 0..W * H {
            let (x, y) = (i % W, i / W);
            let (dx, dy) = (x as i32 - 600 - (n as i32 * 7) % 200, y as i32 - 380);
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let v = if dx * dx + dy * dy < 160 * 160 {
                170 + dx / 8
            } else {
                60 + ((x / 90 + y / 60) % 3) as i32 * 25
            };
            p.push((v + (seed >> 30) as i32) as u8);
        }
        p.extend((0..W * H / 4).flat_map(|i| [120 + (i % 16) as u8, 135]));
        p
    }

    fn loss(a: &[u8], b: &[u8]) -> f64 {
        let sum: f64 = a
            .iter()
            .zip(b)
            .map(|(a, b)| (f64::from(*a) - f64::from(*b)).powi(2))
            .sum();
        10.0 * (255.0 * 255.0 / (sum / a.len() as f64).max(1e-6)).log10()
    }

    #[test]
    fn pictures_arrive_as_they_were_and_at_once() {
        let mut e = Encoder::new((W as u32, H as u32), 30, 2_500_000).expect("an encoder");
        let mut d = Decoder::new().expect("a decoder");
        let (mut to, mut from, mut size, mut worst) = (vec![], vec![], 0, 99.0f64);
        for n in 0..90 {
            let p = picture(n);
            let t = Instant::now();
            let packets = e.encode(&p, n == 0 || n == 45).expect("a packet");
            to.push(t.elapsed());
            assert_eq!(packets.len(), 1, "one in, one out");
            assert!(packets[0].whole || (n != 0 && n != 45));
            size += packets[0].data.len();
            // Two packets are lost before the second whole picture.
            if n == 43 || n == 44 {
                continue;
            }
            let t = Instant::now();
            let got = d.decode(&packets[0].data).expect("a picture");
            from.push(t.elapsed());
            assert_eq!(got.len(), 1, "one in, one out, {n}");
            assert_eq!((got[0].width, got[0].height), (W as u32, H as u32));
            if n > 5 {
                worst = worst.min(loss(&p, &got[0].nv12));
            }
        }
        to.sort();
        from.sort();
        eprintln!(
            "graphics card {}, {} kbit/s, worst {worst:.1} dB, compress {:?} (at most {:?}), show {:?} (at most {:?})",
            e.hardware(),
            size * 8 / 3 / 1000,
            to[45],
            to[89],
            from[44],
            from[87]
        );
        assert!(worst > 30.0, "{worst} dB");
        assert!(size * 8 / 3 < 4_000_000);
    }

    #[test]
    fn the_bits_follow_without_a_whole_picture() {
        let mut e = Encoder::new((W as u32, H as u32), 30, 2_500_000).expect("an encoder");
        let mut d = Decoder::new().expect("a decoder");
        let ready: Vec<_> = (0..30).map(picture).collect();
        let mut sizes = vec![];
        for (part, bits) in [2_500_000, 500_000, 2_500_000].into_iter().enumerate() {
            assert!(e.set_bits(bits));
            let mut size = 0;
            for n in 0..60 {
                let p = &e.encode(&ready[n % 30], part + n == 0).expect("a packet")[0];
                assert!(!p.whole || part + n == 0, "whole at {part} {n}");
                assert_eq!(d.decode(&p.data).expect("a picture").len(), 1);
                size += if n >= 30 { p.data.len() * 8 / 1000 } else { 0 };
            }
            sizes.push(size);
        }
        eprintln!("kbit/s {sizes:?}, graphics card {}", e.hardware());
        assert!(sizes[1] < 800 && sizes[2] > sizes[1] * 2, "{sizes:?}");
    }

    #[test]
    fn the_size_may_change_on_the_way() {
        let mut d = Decoder::new().expect("a decoder");
        for (w, h) in [(1280, 720), (640, 360), (1280, 720)] {
            let mut e = Encoder::new((w, h), 30, 400_000).expect("an encoder");
            let mut p = vec![90; nv12_size(w, h)];
            p[..(w * h / 2) as usize].fill(180); // the upper half is light
            let mut last = None;
            for n in 0..10 {
                for packet in e.encode(&p, n == 0).expect("a packet") {
                    last = d.decode(&packet.data).expect("a picture").pop().or(last);
                }
            }
            let last = last.expect("a picture of the new size");
            assert_eq!((last.width, last.height), (w, h));
            assert!(loss(&p, &last.nv12) > 30.0, "{w} x {h}");
        }
    }

    #[test]
    fn rubbish_does_no_harm() {
        let mut d = Decoder::new().expect("a decoder");
        for n in [0usize, 1, 5, 400] {
            let r = d.decode(&vec![0xA7; n]);
            assert!(r.map_or(true, |p| p.is_empty()));
        }
        assert!(Encoder::new((64, 64), 30, 100_000)
            .and_then(|mut e| e.encode(&[0; 10], true))
            .is_err());
    }
}
