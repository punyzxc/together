//! Timing of `Detector::push` on synthetic Grid-4 frames (seed 20), single thread.
//! Frames are generated in memory before the timed loop; nothing is written anywhere.
//!
//! Run: `cargo run --release -p together-detect --example detect_bench`

#[path = "../tests/support/mod.rs"]
mod support;

use std::time::Instant;

use support::{render, ts, Scene};
use together_detect::Detector;

const RING: u32 = 30;
const WARMUP: u32 = 100;
const RUNS: u32 = 1000;
const TARGET_US: f64 = 5000.0;

fn main() {
    let total = WARMUP + RUNS;
    // Pre-generate a ring of frames (kept small for memory) outside the timed region.
    let frames: Vec<_> = (0..RING)
        .map(|i| render(Scene::Grid4, 20, i).to_frame())
        .collect();
    let mut det = Detector::new();
    let mut proposals = 0usize;

    for i in 0..WARMUP {
        let out = det.push(frames[(i % RING) as usize].frame(), ts(i));
        proposals += out.regions.len();
    }
    let mut micros: Vec<f64> = Vec::with_capacity(RUNS as usize);
    for i in WARMUP..total {
        let frame = frames[(i % RING) as usize].frame();
        let start = Instant::now();
        let out = det.push(frame, ts(i));
        let dt = start.elapsed();
        proposals += out.regions.len();
        micros.push(dt.as_secs_f64() * 1e6);
    }
    micros.sort_by(|a, b| a.total_cmp(b));
    let mean = micros.iter().sum::<f64>() / micros.len() as f64;
    let median = micros[micros.len() / 2];
    let p95 = micros[(micros.len() * 95 / 100).min(micros.len() - 1)];
    let max = micros[micros.len() - 1];
    let over = micros.iter().filter(|v| **v > TARGET_US).count();
    println!(
        "detect_bench: Grid-4 320x180, {RUNS} timed pushes after {WARMUP} warm-up, single thread"
    );
    println!("mean {mean:.1} us, median {median:.1} us, p95 {p95:.1} us, max {max:.1} us");
    println!("over {TARGET_US} us: {over} of {RUNS}");
    println!("(checksum: {proposals} regions)");
}
