//! Test-only source window: off-screen, non-activating, one solid colour presented through
//! its own swap chain (GDI drawing is clipped away off-screen).

use crate::GpuDevice;
use std::sync::mpsc;
use std::thread::JoinHandle;
use windows::core::{w, Interface};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: standard window procedure on the window the message is for; the brush is
    // deleted before returning.
    unsafe {
        match msg {
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

/// X coordinate right of every monitor.
fn offscreen_x() -> i32 {
    // SAFETY: plain metric query.
    unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN) + 2000 }
}

pub(crate) struct TestWindow {
    hwnd: isize,
    /// `None` for a minimized window, which is never painted.
    painter: Option<(GpuDevice, IDXGISwapChain1)>,
    thread: Option<JoinHandle<()>>,
}

// SAFETY: see the struct; DXGI swap chains may be presented from any thread.
unsafe impl Sync for TestWindow {}

impl TestWindow {
    /// `rgb` is `0x00BBGGRR` (a COLORREF).
    pub(crate) fn new(width: i32, height: i32, rgb: u32, minimized: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            // SAFETY: registers a class (a repeat is harmless), creates a window owned by
            // this thread and pumps its messages until it is closed. Never activated.
            unsafe {
                let hinst = GetModuleHandleW(None).unwrap();
                let class = w!("TogetherCaptureTest");
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(wndproc),
                    hInstance: hinst.into(),
                    lpszClassName: class,
                    ..Default::default()
                });
                let x = offscreen_x();
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    class,
                    w!("test"),
                    WS_POPUP,
                    x,
                    0,
                    width,
                    height,
                    None,
                    None,
                    Some(hinst.into()),
                    None,
                )
                .unwrap();
                if minimized {
                    let wp = WINDOWPLACEMENT {
                        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                        flags: WPF_SETMINPOSITION,
                        showCmd: SW_SHOWMINNOACTIVE.0 as u32,
                        ptMinPosition: POINT { x, y: 0 },
                        rcNormalPosition: RECT {
                            left: x,
                            top: 0,
                            right: x + width,
                            bottom: height,
                        },
                        ..Default::default()
                    };
                    SetWindowPlacement(hwnd, &wp).unwrap();
                } else {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
                tx.send(hwnd.0 as isize).unwrap();
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
        });
        let hwnd: isize = rx.recv().unwrap();
        let painter = (!minimized).then(|| swap_chain(HWND(hwnd as *mut _)));
        let window = Self {
            hwnd,
            painter,
            thread: Some(thread),
        };
        window.paint(rgb);
        window
    }

    pub(crate) fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    /// Presents one solid frame (no-op for a minimized window).
    pub(crate) fn paint(&self, rgb: u32) {
        let Some((gpu, chain)) = &self.painter else {
            return;
        };
        let channel = |shift: u32| ((rgb >> shift) & 0xFF) as f32 / 255.0;
        let colour = [channel(0), channel(8), channel(16), 1.0];
        // SAFETY: the swap chain and its back buffer belong to `gpu`.
        unsafe {
            let back: ID3D11Texture2D = chain.GetBuffer(0).unwrap();
            let mut rtv = None;
            gpu.device()
                .CreateRenderTargetView(&back, None, Some(&mut rtv))
                .unwrap();
            gpu.context().ClearRenderTargetView(&rtv.unwrap(), &colour);
            chain.Present(0, DXGI_PRESENT(0)).ok().unwrap();
        }
    }

    /// Resizes without moving or activating, then presents exactly one new frame.
    pub(crate) fn resize(&self, width: i32, height: i32, rgb: u32) {
        // SAFETY: our own window; no back-buffer views are alive between paints.
        unsafe {
            SetWindowPos(
                self.hwnd(),
                None,
                0,
                0,
                width,
                height,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .unwrap();
            if let Some((_, chain)) = &self.painter {
                chain
                    .ResizeBuffers(0, 0, 0, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SWAP_CHAIN_FLAG(0))
                    .unwrap();
            }
        }
        self.paint(rgb);
    }
}

fn swap_chain(hwnd: HWND) -> (GpuDevice, IDXGISwapChain1) {
    let gpu = GpuDevice::new().unwrap();
    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        ..Default::default()
    };
    // SAFETY: a live window of this process and a device on the default adapter.
    let chain = unsafe {
        let dxgi: IDXGIDevice = gpu.device().cast().unwrap();
        let factory: IDXGIFactory2 = dxgi.GetAdapter().unwrap().GetParent().unwrap();
        factory
            .CreateSwapChainForHwnd(gpu.device(), hwnd, &desc, None, None)
            .unwrap()
    };
    (gpu, chain)
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        self.painter = None;
        // SAFETY: asks our own window to close.
        unsafe {
            let _ = PostMessageW(Some(self.hwnd()), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
