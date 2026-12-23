//! The camera as a program sees it that reads it like WebRTC does (and so Discord): ask for the
//! formats, choose one, connect directly, run. Nothing is installed: the class is asked for the
//! camera without the registry. No window, no real camera.

#![allow(non_snake_case)] // names of Windows

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use together_camera::share::Sender;
use together_camera::{class_factory, PICTURE};
use windows::core::{
    implement, interface, IUnknown, IUnknown_Vtbl, Interface, Result, GUID, HRESULT,
};
use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::DirectShow::*;
use windows::Win32::Media::KernelStreaming::IKsPropertySet;
use windows::Win32::Media::MediaFoundation::{
    AMPROPSETID_Pin, CLSID_FilterGraph, FORMAT_VideoInfo, AM_MEDIA_TYPE, MEDIASUBTYPE_I420,
    MEDIASUBTYPE_YUY2, PIN_CATEGORY_CAPTURE, VIDEOINFOHEADER,
};
use windows::Win32::System::Com::*;

const SAMPLE_GRABBER: GUID = GUID::from_u128(0xc1f400a0_3f08_11d3_9f0b_006008039e37);
const NULL_RENDERER: GUID = GUID::from_u128(0xc1f400a4_3f08_11d3_9f0b_006008039e37);

#[interface("6B652FFF-11FE-4fce-92AD-0266B5D7C78F")]
unsafe trait ISampleGrabber: IUnknown {
    fn SetOneShot(&self, on: i32) -> HRESULT;
    fn SetMediaType(&self, t: *const AM_MEDIA_TYPE) -> HRESULT;
    fn GetConnectedMediaType(&self, t: *mut AM_MEDIA_TYPE) -> HRESULT;
    fn SetBufferSamples(&self, on: i32) -> HRESULT;
    fn GetCurrentBuffer(&self, size: *mut i32, to: *mut i32) -> HRESULT;
    fn GetCurrentSample(&self, s: *mut *mut std::ffi::c_void) -> HRESULT;
    fn SetCallback(&self, cb: *mut std::ffi::c_void, which: i32) -> HRESULT;
}

#[interface("0579154A-2B53-4994-B0D0-E773148EFF85")]
unsafe trait ISampleGrabberCB: IUnknown {
    fn SampleCB(&self, time: f64, sample: *mut std::ffi::c_void) -> HRESULT;
    fn BufferCB(&self, time: f64, data: *const u8, size: i32) -> HRESULT;
}

/// Time stamp in seconds, size, and the first and a middle byte of a picture.
type Got = (f64, usize, u8, u8);

#[implement(ISampleGrabberCB)]
struct Watch(Arc<Mutex<Vec<Got>>>);

impl ISampleGrabberCB_Impl for Watch_Impl {
    unsafe fn SampleCB(&self, _: f64, _: *mut std::ffi::c_void) -> HRESULT {
        S_OK
    }

    unsafe fn BufferCB(&self, time: f64, data: *const u8, size: i32) -> HRESULT {
        // SAFETY: the grabber passes `size` readable bytes.
        let d = unsafe { std::slice::from_raw_parts(data, size as usize) };
        let got = (time, d.len(), d[0], d[d.len() / 3]);
        self.0.lock().unwrap().push(got);
        S_OK
    }
}

fn pin(f: &IBaseFilter, dir: PIN_DIRECTION) -> IPin {
    // SAFETY: calls on live interfaces.
    unsafe {
        let all = f.EnumPins().unwrap();
        let mut p = [None];
        while all.Next(&mut p, None) == S_OK {
            let one = p[0].take().unwrap();
            if one.QueryDirection().unwrap() == dir {
                return one;
            }
        }
    }
    panic!("no such pin");
}

/// Runs the camera in the format number `i` for `long`.
fn watch(i: i32, long: Duration, during: impl FnOnce(&Mutex<Vec<Got>>)) -> Result<Vec<Got>> {
    // SAFETY: calls on live interfaces in the order WebRTC makes them; sizes as asked for.
    unsafe {
        let camera: IBaseFilter = class_factory().CreateInstance(None)?;
        let graph: IGraphBuilder =
            CoCreateInstance(&CLSID_FilterGraph, None, CLSCTX_INPROC_SERVER)?;
        let control: IMediaControl = graph.cast()?;
        graph.AddFilter(&camera, windows::core::w!("VideoCaptureFilter"))?;
        let out = pin(&camera, PINDIR_OUTPUT);

        // It must say that it is a capture pin.
        let (mut kind, mut used) = (GUID::zeroed(), 0);
        out.cast::<IKsPropertySet>()?.Get(
            &AMPROPSETID_Pin,
            AMPROPERTY_PIN_CATEGORY.0 as u32,
            std::ptr::null(),
            0,
            (&raw mut kind).cast(),
            16,
            &mut used,
        )?;
        assert_eq!((kind, used), (PIN_CATEGORY_CAPTURE, 16));

        let config: IAMStreamConfig = out.cast()?;
        let (mut count, mut size) = (0, 0);
        config.GetNumberOfCapabilities(&mut count, &mut size)?;
        assert_eq!(size as usize, size_of::<VIDEO_STREAM_CONFIG_CAPS>());
        assert!(i < count);
        let (mut t, mut caps) = (std::ptr::null_mut(), VIDEO_STREAM_CONFIG_CAPS::default());
        config.GetStreamCaps(i, &mut t, (&raw mut caps).cast())?;
        assert_eq!((*t).formattype, FORMAT_VideoInfo);
        let head = (*t).pbFormat.cast::<VIDEOINFOHEADER>().read_unaligned();
        assert_eq!(head.AvgTimePerFrame, 333_333);
        config.SetFormat(t)?;

        let grab: IBaseFilter = CoCreateInstance(&SAMPLE_GRABBER, None, CLSCTX_INPROC_SERVER)?;
        let end: IBaseFilter = CoCreateInstance(&NULL_RENDERER, None, CLSCTX_INPROC_SERVER)?;
        graph.AddFilter(&grab, None)?;
        graph.AddFilter(&end, None)?;
        let got = Arc::new(Mutex::new(Vec::new()));
        let grabber: ISampleGrabber = grab.cast()?;
        let cb: ISampleGrabberCB = Watch(got.clone()).into();
        grabber.SetCallback(cb.as_raw(), 1).ok()?;
        graph.ConnectDirect(&out, &pin(&grab, PINDIR_INPUT), None)?;
        graph.ConnectDirect(&pin(&grab, PINDIR_OUTPUT), &pin(&end, PINDIR_INPUT), None)?;
        let mut agreed = AM_MEDIA_TYPE::default();
        grabber.GetConnectedMediaType(&mut agreed).ok()?;
        assert_eq!(
            (agreed.subtype, agreed.lSampleSize),
            ((*t).subtype, (*t).lSampleSize)
        );
        CoTaskMemFree(Some(agreed.pbFormat.cast()));
        CoTaskMemFree(Some((*t).pbFormat.cast()));
        CoTaskMemFree(Some(t.cast()));

        control.Pause()?;
        control.Run()?;
        during(&got);
        std::thread::sleep(long);
        let stop = Instant::now();
        control.Stop()?;
        assert!(stop.elapsed() < Duration::from_secs(1), "slow to stop");
        // Twice: as when somebody turns the camera off and on again.
        control.Run()?;
        std::thread::sleep(Duration::from_millis(150));
        control.Stop()?;
        grabber.SetCallback(std::ptr::null_mut(), 1).ok()?;
        graph.RemoveFilter(&camera)?;
        assert!(pin(&camera, PINDIR_OUTPUT).ConnectedTo().is_err());
        let r = std::mem::take(&mut *got.lock().unwrap());
        Ok(r)
    }
}

#[test]
fn a_program_like_discord_can_use_the_camera() {
    let name = format!("Local\\Together-Graph-{}", std::process::id());
    std::env::set_var("TOGETHER_CAMERA_MEMORY", &name);
    // SAFETY: balanced by the end of the process.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.unwrap();

    // Together is not running: the placeholder, dark and still.
    let got = watch(0, Duration::from_millis(500), |_| {}).expect("a graph");
    assert!(got.len() >= 10, "{} pictures", got.len());
    assert!(got.iter().all(|g| g.1 == PICTURE && g.2 == 30));

    // It runs: every picture arrives, in every format, in time.
    let mut sender = Sender::named(&name).unwrap();
    for (i, (kind, bytes)) in [
        (MEDIASUBTYPE_I420, 1280 * 720 * 3 / 2),
        (MEDIASUBTYPE_YUY2, 1280 * 720 * 2),
        (MEDIASUBTYPE_I420, 640 * 360 * 3 / 2),
        (MEDIASUBTYPE_YUY2, 640 * 360 * 2),
    ]
    .into_iter()
    .enumerate()
    {
        let got = watch(i as i32, Duration::ZERO, |_| {
            for n in 0..30u8 {
                sender.send(&vec![100 + n; PICTURE]);
                std::thread::sleep(Duration::from_millis(33));
            }
            assert!(
                sender.watched(),
                "Together must know that the camera is used"
            );
        })
        .expect("a graph");
        assert!(got.iter().all(|g| g.1 == bytes), "{kind:?}");
        let mut shades: Vec<u8> = got.iter().map(|g| g.2).filter(|v| *v >= 100).collect();
        shades.dedup();
        assert!(shades.len() >= 25, "{kind:?}: only {shades:?}");
        assert!(
            got.iter().all(|g| g.2 == g.3 || g.2 < 100),
            "a torn picture"
        );
        let steps: Vec<f64> = got.windows(2).map(|w| w[1].0 - w[0].0).collect();
        let forward = steps.iter().filter(|s| **s > 0.0).count();
        assert!(forward + 1 >= steps.len(), "time went back: {steps:?}");
    }

    // It ends: no old picture stays.
    drop(sender);
    let got = watch(0, Duration::from_millis(300), |_| {}).expect("a graph");
    assert!(got.iter().all(|g| g.2 == 30));
}

/// The whole way through Windows: installed for this user, found in the list of cameras, loaded
/// from the library. Changes the registry of the user for a moment, so it runs only when asked.
#[test]
#[ignore = "installs the camera for a moment"]
fn windows_lists_the_installed_camera() {
    use together_camera::install;
    use windows::Win32::Media::MediaFoundation::{
        CLSID_SystemDeviceEnum, CLSID_VideoInputDeviceCategory,
    };
    use windows::Win32::System::Com::StructuredStorage::IPropertyBag;
    use windows::Win32::System::Variant::VARIANT;
    assert_eq!(install::installed(), None, "leave a real one alone");
    let library = std::env::var("TOGETHER_CAMERA_LIBRARY").expect("path of the library");
    install::install(std::path::Path::new(&library)).unwrap();
    let find = || -> Result<Vec<(String, bool)>> {
        // SAFETY: calls on live interfaces.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let all: ICreateDevEnum =
                CoCreateInstance(&CLSID_SystemDeviceEnum, None, CLSCTX_INPROC_SERVER)?;
            let mut list = None;
            all.CreateClassEnumerator(&CLSID_VideoInputDeviceCategory, &mut list, 0)?;
            let (mut out, mut one) = (Vec::new(), [None]);
            while let Some(l) = list.as_ref().filter(|l| l.Next(&mut one, None) == S_OK) {
                let _ = l;
                let m: IMoniker = one[0].take().unwrap();
                let bag: IPropertyBag = m.BindToStorage(None, None)?;
                let mut v = VARIANT::default();
                bag.Read(windows::core::w!("FriendlyName"), &mut v, None)?;
                let name = v.to_string();
                // Only ours is opened: the real cameras stay off.
                let works = name == install::NAME && {
                    let f: IBaseFilter = m.BindToObject(None, None)?;
                    pin(&f, PINDIR_OUTPUT).cast::<IAMStreamConfig>().is_ok()
                };
                out.push((name, works));
            }
            Ok(out)
        }
    };
    let found = find();
    install::remove().unwrap();
    let found = found.unwrap();
    eprintln!("{} cameras", found.len());
    assert!(found.contains(&(install::NAME.into(), true)), "{found:?}");
    assert_eq!(install::installed(), None);
}
