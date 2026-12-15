//! `capture-bench adapters`: a privacy-safe report of DXGI adapters, their outputs and the
//! adapter Together's capture device lands on. Prints LUIDs, vendor ids, VRAM and desktop
//! rects only: never adapter names, monitor device names, user names or window titles.

use std::fmt::Write as _;
use std::time::Duration;
use together_capture::GpuDevice;
use windows::core::Interface;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIFactory7,
    DXGI_ADAPTER_FLAG_SOFTWARE,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

/// An adapter LUID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Luid {
    pub high: i32,
    pub low: u32,
}

/// A monitor rectangle in virtual-desktop coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesktopRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Debug, Clone)]
pub struct AdapterInfo {
    pub luid: Luid,
    pub vendor_id: u32,
    pub dedicated_vram_bytes: u64,
    pub software: bool,
    pub outputs: Vec<DesktopRect>,
}

#[derive(Debug, Clone)]
pub struct AdapterReport {
    pub adapters: Vec<AdapterInfo>,
    /// LUID of the adapter Together's capture device was created on, if it could be created.
    pub chosen: Option<Luid>,
    /// Whether `IDXGIFactory7` (needed for `RegisterAdaptersChangedEvent`) is available.
    pub factory7_available: bool,
}

pub fn format_luid(l: Luid) -> String {
    format!("{:x}:{:x}", l.high, l.low)
}

/// Pure formatter: no GPU access, no names.
pub fn format_report(r: &AdapterReport) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "DXGI adapters: {}", r.adapters.len());
    for (i, a) in r.adapters.iter().enumerate() {
        let mut tags = String::new();
        if a.software {
            tags.push_str(" [software]");
        }
        if r.chosen == Some(a.luid) {
            tags.push_str(" [CHOSEN: Together capture device]");
        }
        let _ = writeln!(
            s,
            "adapter {i}: luid={} vendor=0x{:04x} vram={} MiB{tags}",
            format_luid(a.luid),
            a.vendor_id,
            a.dedicated_vram_bytes / (1024 * 1024)
        );
        if a.outputs.is_empty() {
            let _ = writeln!(s, "  outputs: none");
        }
        for (j, o) in a.outputs.iter().enumerate() {
            let _ = writeln!(
                s,
                "  output {j}: rect=({}, {})-({}, {}) size={}x{}",
                o.left,
                o.top,
                o.right,
                o.bottom,
                o.right - o.left,
                o.bottom - o.top
            );
        }
    }
    match r.chosen {
        Some(l) => {
            let _ = writeln!(s, "Together capture device: luid={}", format_luid(l));
        }
        None => {
            let _ = writeln!(s, "Together capture device: could not be created");
        }
    }
    if r.factory7_available {
        let _ = writeln!(
            s,
            "RegisterAdaptersChangedEvent: IDXGIFactory7 available. An adapter change cannot be \
             simulated here; use --watch <secs> to wait for a real one."
        );
    } else {
        let _ = writeln!(
            s,
            "RegisterAdaptersChangedEvent: IDXGIFactory7 unavailable on this system, so adapter \
             change notifications cannot be checked. An adapter change cannot be simulated."
        );
    }
    let _ = writeln!(
        s,
        "Note: the call app's and DWM's adapters cannot be read without injecting into other \
         processes, which Together never does. DWM composes each monitor on the adapter that \
         owns that output; infer from the output rects above."
    );
    s
}

/// Enumerates adapters and creates Together's real capture device to learn its LUID.
pub fn collect() -> Result<AdapterReport, String> {
    // SAFETY: plain DXGI factory creation and enumeration on live COM objects.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| e.to_string())?;
        let factory7_available = factory.cast::<IDXGIFactory7>().is_ok();
        let mut adapters = Vec::new();
        let mut i = 0;
        while let Ok(adapter) = factory.EnumAdapters1(i) {
            i += 1;
            let desc = adapter.GetDesc1().map_err(|e| e.to_string())?;
            let mut outputs = Vec::new();
            let mut j = 0;
            while let Ok(out) = adapter.EnumOutputs(j) {
                j += 1;
                if let Ok(od) = out.GetDesc() {
                    let r = od.DesktopCoordinates;
                    outputs.push(DesktopRect {
                        left: r.left,
                        top: r.top,
                        right: r.right,
                        bottom: r.bottom,
                    });
                }
            }
            adapters.push(AdapterInfo {
                luid: Luid {
                    high: desc.AdapterLuid.HighPart,
                    low: desc.AdapterLuid.LowPart,
                },
                vendor_id: desc.VendorId,
                dedicated_vram_bytes: desc.DedicatedVideoMemory as u64,
                software: desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
                outputs,
            });
        }
        let chosen = chosen_luid();
        Ok(AdapterReport {
            adapters,
            chosen,
            factory7_available,
        })
    }
}

fn chosen_luid() -> Option<Luid> {
    let gpu = GpuDevice::new().ok()?;
    let dxgi: IDXGIDevice = gpu.device().cast().ok()?;
    // SAFETY: live COM objects.
    unsafe {
        let adapter: IDXGIAdapter1 = dxgi.GetAdapter().ok()?.cast().ok()?;
        let d = adapter.GetDesc1().ok()?;
        Some(Luid {
            high: d.AdapterLuid.HighPart,
            low: d.AdapterLuid.LowPart,
        })
    }
}

/// Registers `RegisterAdaptersChangedEvent` and waits (event handle, no polling) up to `secs`.
pub fn watch(secs: u64) -> String {
    // SAFETY: event handle and factory are created, used and released in this function.
    unsafe {
        let factory: IDXGIFactory1 = match CreateDXGIFactory1() {
            Ok(f) => f,
            Err(e) => return format!("watch: cannot create DXGI factory: {e}\n"),
        };
        let Ok(f7) = factory.cast::<IDXGIFactory7>() else {
            return "watch: IDXGIFactory7 unavailable, nothing to register\n".into();
        };
        let event: HANDLE = match CreateEventW(None, false, false, None) {
            Ok(h) => h,
            Err(e) => return format!("watch: cannot create event: {e}\n"),
        };
        let cookie = match f7.RegisterAdaptersChangedEvent(event) {
            Ok(c) => c,
            Err(e) => {
                let _ = CloseHandle(event);
                return format!("watch: RegisterAdaptersChangedEvent failed: {e}\n");
            }
        };
        let ms = Duration::from_secs(secs)
            .as_millis()
            .min(u32::MAX as u128 - 1) as u32;
        let res = WaitForSingleObject(event, ms);
        let _ = f7.UnregisterAdaptersChangedEvent(cookie);
        let _ = CloseHandle(event);
        if res == WAIT_OBJECT_0 {
            "watch: adapter change observed\n".into()
        } else {
            format!("watch: no change observed in {secs} s\n")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(chosen: Option<Luid>, f7: bool) -> AdapterReport {
        AdapterReport {
            adapters: vec![
                AdapterInfo {
                    luid: Luid {
                        high: 0,
                        low: 0xabcd,
                    },
                    vendor_id: 0x10de,
                    dedicated_vram_bytes: 8 * 1024 * 1024 * 1024,
                    software: false,
                    outputs: vec![DesktopRect {
                        left: 0,
                        top: 0,
                        right: 1920,
                        bottom: 1080,
                    }],
                },
                AdapterInfo {
                    luid: Luid { high: 1, low: 0x1f },
                    vendor_id: 0x1414,
                    dedicated_vram_bytes: 0,
                    software: true,
                    outputs: vec![],
                },
            ],
            chosen,
            factory7_available: f7,
        }
    }

    #[test]
    fn formats_luid_and_vram() {
        let out = format_report(&fake(None, true));
        assert!(out.contains("luid=0:abcd"));
        assert!(out.contains("luid=1:1f"));
        assert!(out.contains("vendor=0x10de"));
        assert!(out.contains("vram=8192 MiB"));
        assert!(out.contains("rect=(0, 0)-(1920, 1080)"));
    }

    #[test]
    fn marks_software_adapter() {
        let out = format_report(&fake(None, true));
        let line = out.lines().find(|l| l.starts_with("adapter 1")).unwrap();
        assert!(line.contains("[software]"));
        let l0 = out.lines().find(|l| l.starts_with("adapter 0")).unwrap();
        assert!(!l0.contains("[software]"));
    }

    #[test]
    fn marks_chosen_adapter_once() {
        let out = format_report(&fake(
            Some(Luid {
                high: 0,
                low: 0xabcd,
            }),
            true,
        ));
        assert_eq!(out.matches("[CHOSEN").count(), 1);
        let l0 = out.lines().find(|l| l.starts_with("adapter 0")).unwrap();
        assert!(l0.contains("[CHOSEN"));
    }

    #[test]
    fn reports_factory7_state() {
        assert!(format_report(&fake(None, false)).contains("IDXGIFactory7 unavailable"));
        let ok = format_report(&fake(None, true));
        assert!(ok.contains("IDXGIFactory7 available"));
        assert!(ok.contains("cannot be simulated"));
    }

    #[test]
    fn output_has_no_description_field() {
        // The data model has no name fields at all, so a name cannot reach the output.
        let out = format_report(&fake(None, true));
        assert!(!out.contains("NVIDIA") && !out.contains("Microsoft Basic Render"));
    }
}
