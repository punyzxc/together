//! capture-bench: runs capture + overlay scenarios entirely OFF-SCREEN against an own test
//! source and verifies by reading back each card's back buffer (no screenshots, no frames on disk).
//!
//! Usage: `capture-bench run [--metrics-secs N]` (orchestrator) or `capture-bench source ...` (internal).

use capture_bench::{scenarios, source};
use std::time::Duration;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

/// Hard limit for the whole run (the child sources have their own 50 s watchdog).
const TOTAL_BUDGET: Duration = Duration::from_secs(55);

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter()
        .position(|a| a == key)
        .and_then(|i| args.get(i + 1).cloned())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("source") => {
            let n = |k: &str, d: i32| arg(&args, k).and_then(|v| v.parse().ok()).unwrap_or(d);
            let solid = arg(&args, "--solid").and_then(|v| v.parse().ok());
            let code = source::run(source::SourceArgs {
                d3d: !args.iter().any(|a| a == "--gdi"),
                x: n("--x", 0),
                y: n("--y", 0),
                w: n("--w", 640),
                h: n("--h", 400),
                solid,
            });
            std::process::exit(code);
        }
        Some("adapters") => {
            match capture_bench::adapters::collect() {
                Ok(r) => print!("{}", capture_bench::adapters::format_report(&r)),
                Err(e) => {
                    eprintln!("ERROR: {e}");
                    std::process::exit(1);
                }
            }
            if let Some(secs) = arg(&args, "--watch").and_then(|v| v.parse::<u64>().ok()) {
                print!("{}", capture_bench::adapters::watch(secs));
            }
        }
        Some("run") => {
            // SAFETY: process-wide DPI mode set before any window exists.
            unsafe {
                let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            }
            // Watchdog: never outlive the time budget. Exiting closes the kill-on-close job.
            std::thread::spawn(|| {
                std::thread::sleep(TOTAL_BUDGET);
                eprintln!("WATCHDOG: time budget exceeded, exiting");
                std::process::exit(2);
            });
            let secs = arg(&args, "--metrics-secs")
                .and_then(|v| v.parse().ok())
                .unwrap_or(10u64);
            match scenarios::run(secs, args.iter().any(|a| a == "--probe")) {
                Ok(failed) => std::process::exit(i32::from(failed > 0)),
                Err(e) => {
                    eprintln!("ERROR: {e}");
                    std::process::exit(1);
                }
            }
        }
        _ => {
            eprintln!("usage: capture-bench run [--metrics-secs N] | adapters [--watch SECS]");
            std::process::exit(64);
        }
    }
}
