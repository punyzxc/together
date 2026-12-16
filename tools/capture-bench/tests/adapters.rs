//! Real DXGI / PDH enumeration through the library API. Creates no windows, captures nothing.

use capture_bench::adapters::{
    collect, enumerate_engine_instances, find_pid_by_exe, format_report, parse_engine_instance,
};
use together_capture::GpuDevice;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};

#[test]
fn real_report_has_one_chosen_and_no_names() {
    if let Err(e) = GpuDevice::new() {
        println!("SKIPPED: no usable hardware device ({e})");
        return;
    }
    let report = collect(&[], 200).expect("enumeration");
    assert!(!report.adapters.is_empty());
    let out = format_report(&report);
    assert_eq!(out.matches("[CHOSEN").count(), 1, "output:\n{out}");

    // Descriptions are read here only to prove they never appear; they are never printed.
    let lower = out.to_lowercase();
    // SAFETY: plain DXGI enumeration on live COM objects.
    unsafe {
        let f: IDXGIFactory1 = CreateDXGIFactory1().unwrap();
        let mut i = 0;
        while let Ok(a) = f.EnumAdapters1(i) {
            i += 1;
            let d = a.GetDesc1().unwrap();
            let n = d.Description.iter().position(|&c| c == 0).unwrap_or(128);
            let desc = String::from_utf16_lossy(&d.Description[..n])
                .trim()
                .to_lowercase();
            if !desc.is_empty() {
                assert!(
                    !lower.contains(&desc),
                    "adapter description leaked into output"
                );
            }
        }
    }
}

#[test]
fn gpu_engine_instances_parse_and_dwm_pid_is_found() {
    let names = match enumerate_engine_instances() {
        Ok(n) => n,
        Err(e) => {
            println!("SKIPPED: GPU Engine counters unavailable ({e})");
            return;
        }
    };
    // Parse whatever is there; nothing is asserted about other processes.
    let parsed = names
        .iter()
        .filter_map(|n| parse_engine_instance(n))
        .count();
    println!("instances: {}, parsed: {parsed}", names.len());
    match find_pid_by_exe("dwm.exe") {
        Some(pid) => assert_ne!(pid, 0),
        None => println!("SKIPPED: dwm.exe not running in this session"),
    }
}
