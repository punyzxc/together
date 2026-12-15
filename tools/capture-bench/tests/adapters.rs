//! Real DXGI enumeration through the library API. Creates no windows and captures nothing.

use capture_bench::adapters::{collect, format_report};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};

#[test]
fn real_report_has_one_chosen_and_no_names() {
    let report = collect().expect("enumeration");
    assert!(!report.adapters.is_empty());
    let out = format_report(&report);
    assert_eq!(out.matches("[CHOSEN").count(), 1, "output:\n{out}");

    // Descriptions are read here only to prove they never appear; they are never printed.
    // SAFETY: plain DXGI enumeration.
    let descs: Vec<String> = unsafe {
        let f: IDXGIFactory1 = CreateDXGIFactory1().unwrap();
        let mut v = Vec::new();
        let mut i = 0;
        while let Ok(a) = f.EnumAdapters1(i) {
            i += 1;
            let d = a.GetDesc1().unwrap();
            let n = d.Description.iter().position(|&c| c == 0).unwrap_or(128);
            v.push(String::from_utf16_lossy(&d.Description[..n]));
        }
        v
    };
    for d in descs {
        // Compare word-wise: any word of 4+ chars from a description must be absent.
        for w in d.split_whitespace().filter(|w| w.chars().count() >= 4) {
            assert!(!out.contains(w), "description fragment leaked into output");
        }
    }
}
