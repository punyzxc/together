//! Times one face-detector run and one tile analysis on generated frames,
//! single thread. Prints the faces found in the fixture painting.
//!
//! Run: `cargo run --release -p together-detect --example face_bench`

use std::hint::black_box;
use std::time::Instant;

use together_detect::{find_tiles, FaceFinder, FrameRef};

const PAINTING: &[u8] = include_bytes!("../tests/fixtures/painting_160x180.bgr");
const RUNS: usize = 100;

/// The painting at its own size, centred on a grey frame.
fn frame(w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![60u8; w * h * 4];
    for y in 0..h.min(180) {
        for x in 0..w.min(160) {
            let dst = (y * w + x + (w - w.min(160)) / 2) * 4;
            out[dst..dst + 3].copy_from_slice(&PAINTING[(y * 160 + x) * 3..][..3]);
        }
    }
    out
}

fn median_ms(mut run: impl FnMut()) -> f64 {
    let mut ms: Vec<f64> = (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    ms.sort_by(f64::total_cmp);
    ms[RUNS / 2]
}

fn main() {
    let mut finder = FaceFinder::new();
    for (w, h) in [(320, 180), (160, 160)] {
        let bgra = frame(w, h);
        let faces = finder.find(&bgra, w as u32, h as u32, w * 4);
        let ms = median_ms(|| {
            black_box(finder.find(black_box(&bgra), w as u32, h as u32, w * 4));
        });
        println!("face {w}x{h}: median {ms:.2} ms, {faces:?}");
    }
    for (w, h) in [(1280, 720), (1920, 1080)] {
        let mut bgra = vec![20u8; w * h * 4];
        for (col, row) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let (tw, th) = (w * 2 / 5, h * 2 / 5);
            let (x0, y0) = (w / 15 + col * (tw + w / 80), h / 15 + row * (th + h / 80));
            for y in 0..th {
                for x in 0..tw {
                    let corner = x.min(tw - 1 - x) + y.min(th - 1 - y) < 6;
                    if !corner {
                        let i = ((y0 + y) * w + x0 + x) * 4;
                        bgra[i..i + 3].fill(80 + ((x * 7 + y * 13) % 120) as u8);
                    }
                }
            }
        }
        let tiles = || {
            find_tiles(FrameRef {
                width: w as u32,
                height: h as u32,
                stride: w * 4,
                bgra: &bgra,
            })
        };
        let found = tiles().len();
        let ms = median_ms(|| {
            black_box(tiles());
        });
        println!("tiles {w}x{h}: median {ms:.2} ms, {found} tiles");
    }
}
