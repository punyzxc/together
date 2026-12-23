//! Time of one look at a call window: `cargo run --release -p together-detect --example look_bench`.

use std::time::Instant;
use together_detect::{find_tiles, tile_at, FaceFinder, FrameRef, PictureFinder, RegionRect};

const W: usize = 1280;
const H: usize = 720;

fn main() {
    // Noise-like pictures on a plain, a changing and no background.
    let paint = |ground: u8, tiles: &[[usize; 4]], shift: usize| {
        let mut px = vec![255u8; W * H * 4];
        for (i, p) in px.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i % W, i / W);
            let inside = tiles
                .iter()
                .any(|t| x >= t[0] && x < t[0] + t[2] && y >= t[1] && y < t[1] + t[3]);
            let photo = 90 + ((x * 3 + y * 2 + shift) / 5 % 90) as u8;
            let wash = if ground == 0 { (x / 12) as u8 } else { 0 };
            p[..3].fill(if inside { photo } else { ground + wash });
        }
        px
    };
    let two = [[24, 160, 612, 344], [644, 160, 612, 344]];
    let scenes = [
        ("two tiles", 20, &two[..]),
        ("gradient", 0, &two[..]),
        ("no camera", 20, &[][..]),
        ("full window", 20, &[[0, 0, W, H]][..]),
    ];
    let (mut pictures, mut faces) = (PictureFinder::new(), FaceFinder::new());
    for (name, ground, tiles) in scenes {
        let frames = [paint(ground, tiles, 0), paint(ground, tiles, 40)];
        let f = |i: usize| FrameRef {
            width: W as u32,
            height: H as u32,
            stride: W * 4,
            bgra: &frames[i % 2],
        };
        let time = |mut one: Box<dyn FnMut(usize) + '_>| {
            (0..3).for_each(&mut one);
            let mut ms: Vec<f64> = (0..30)
                .map(|i| {
                    let t = Instant::now();
                    one(i);
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            ms.sort_by(f64::total_cmp);
            ms[15]
        };
        let region = RegionRect::new(24.0 / 1280.0, 160.0 / 720.0, 612.0 / 1280.0, 344.0 / 720.0);
        let region = region.expect("region");
        let tiles = time(Box::new(|i| {
            std::hint::black_box(find_tiles(f(i)));
        }));
        let stay = time(Box::new(|i| {
            std::hint::black_box(tile_at(f(i), region));
        }));
        let large = time(Box::new(|i| {
            std::hint::black_box(pictures.find(f(i), &mut faces));
        }));
        println!(
            "{name:12} tiles {tiles:6.2} ms   stay {stay:5.2} ms   large picture {large:6.2} ms"
        );
    }
}
