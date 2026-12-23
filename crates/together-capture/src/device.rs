use crate::error::Result;
use windows::core::Interface;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;

/// The D3D11 device shared by capture sessions and overlay cards.
///
/// The immediate context is switched to multithread-protected mode because frame
/// copies happen on the WinRT thread pool while the overlay renders on its own thread.
pub struct GpuDevice {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    winrt: IDirect3DDevice,
}

// SAFETY: ID3D11Device is free-threaded; the immediate context is switched to
// multithread-protected mode in `new`; IDirect3DDevice is an agile WinRT object.
unsafe impl Send for GpuDevice {}
// SAFETY: see above; all methods hand out shared references to thread-safe COM objects.
unsafe impl Sync for GpuDevice {}

impl GpuDevice {
    /// Creates a hardware device with BGRA support (required by WGC and DirectComposition).
    pub fn new() -> Result<Self> {
        let mut device = None;
        let mut context = None;
        // SAFETY: out pointers are valid Option slots; default adapter.
        let mut create = |flags| unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                flags,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        };
        // Only the own camera needs the video part; a card without it still shows calls.
        let base = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        create(base | D3D11_CREATE_DEVICE_VIDEO_SUPPORT).or_else(|_| create(base))?;
        let (device, context) = match (device, context) {
            (Some(d), Some(c)) => (d, c),
            _ => {
                return Err(
                    windows::core::Error::from(windows::Win32::Foundation::E_POINTER).into(),
                )
            }
        };
        let mt: ID3D11Multithread = context.cast()?;
        // SAFETY: plain COM call on a live interface.
        unsafe {
            let _ = mt.SetMultithreadProtected(true);
        }
        let dxgi: IDXGIDevice = device.cast()?;
        // A game or a film goes first when the graphics card is busy.
        // SAFETY: plain COM call; a refusal changes nothing.
        let _ = unsafe { dxgi.SetGPUThreadPriority(-1) };
        // SAFETY: `dxgi` is a valid DXGI device; the result is a WinRT wrapper around it.
        let winrt: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
        Ok(Self {
            device,
            context,
            winrt,
        })
    }

    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }

    pub fn context(&self) -> &ID3D11DeviceContext {
        &self.context
    }

    pub(crate) fn winrt(&self) -> &IDirect3DDevice {
        &self.winrt
    }
}
