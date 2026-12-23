//! Every shape, decoration and mask on a real card, saved as PNG for a human look:
//! `TOGETHER_LOOKS_DIR=<dir> TOGETHER_LOOKS_SOURCE=<rgb png with a face>
//!  cargo test -p together --test looks -- --ignored`

#[path = "../../crates/together-overlay/tests/common/mod.rs"]
mod common;

use common::*;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use together::app::look_of;
use together::decor::{Wardrobe, FRAMES, MASKS};
use together::light::LightMeter;
use together::pilot::head_pose;
use together_capture::SampleImage;
use together_core::Shape;
use together_detect::{FaceFinder, FrameRef, HeadTracker, MeshNet, Turn};
use together_overlay::{
    Costume, HeadPose, Hold, Light, Model, OverlayHost, Piece, Readback, HOLDS,
};
use together_system::settings::Shape as Saved;

#[test]
#[ignore = "writes PNGs; needs TOGETHER_LOOKS_DIR and TOGETHER_LOOKS_SOURCE"]
fn every_look_on_a_card() {
    let dir = std::env::var("TOGETHER_LOOKS_DIR").expect("TOGETHER_LOOKS_DIR");
    let src = std::env::var("TOGETHER_LOOKS_SOURCE").expect("TOGETHER_LOOKS_SOURCE");
    let file = std::io::BufReader::new(std::fs::File::open(src).expect("open source"));
    let mut reader = png::Decoder::new(file).read_info().expect("png");
    let mut px = vec![0; reader.output_buffer_size().expect("size")];
    let info = reader.next_frame(&mut px).expect("png");
    assert_eq!(info.color_type, png::ColorType::Rgb);
    let (w, h) = (info.width, info.height);

    let bgra: Vec<u8> = px.chunks(3).flat_map(|p| [p[2], p[1], p[0], 255]).collect();
    let faces = FaceFinder::new().find(&bgra, w, h, w as usize * 4);
    println!("faces: {}", faces.len());
    // As in the program.
    let view = FrameRef {
        width: w,
        height: h,
        stride: w as usize * 4,
        bgra: &bgra,
    };
    let mut head = HeadTracker::new();
    let head = head.update(&mut MeshNet::new(), &view, &faces, 1);
    let image = SampleImage {
        width: w,
        height: h,
        bgra: bgra.clone(),
        generation: 1,
    };
    let pose = head.map(|p| {
        let light = LightMeter::default().update(&image, p, 1.0);
        println!("light {light:.2?}, angles {:.0?}", p.fit.turn.angles());
        head_pose(p, (w as f32, h as f32), light)
    });

    let dev = device().expect("GPU");
    let host = OverlayHost::new(dev.clone()).expect("host");
    let mut wardrobe = Wardrobe::default();
    let shapes = [
        (Saved::Rounded, "soft", (640u32, 360u32)),
        (Saved::Circle, "circle", (360, 360)),
        (Saved::Heart, "heart", (360, 360)),
    ];
    for (shape, name, size) in shapes {
        for i in 0..FRAMES.len().max(MASKS.len()) {
            let cfg = config(&host, 0, size, Shape::Rect);
            let slot = cfg.frames.clone();
            let c = card(&host, cfg);
            slot.set(frame(&dev, (w, h), 1, |x, y| {
                let i = ((y * w + x) * 3) as usize;
                [px[i], px[i + 1], px[i + 2]]
            }));
            c.set_look(look_of(shape)).expect("look");
            c.set_frame(wardrobe.frame(i)).expect("frame");
            c.set_costume(wardrobe.mask(i)).expect("mask");
            c.set_head(pose, Instant::now()).expect("head");
            sync(&host);
            std::thread::sleep(Duration::from_millis(400));
            let r = c.readback().expect("readback");
            save(&dir, &format!("{name}-{i}"), &r);
        }
    }
}

fn save(dir: &str, name: &str, r: &Readback) {
    let path = Path::new(dir).join(format!("{name}.png"));
    let file = std::fs::File::create(path).expect("create");
    let mut e = png::Encoder::new(file, r.width, r.height);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    let plain = |p: &[u8]| {
        // Premultiplied on the card, plain in a PNG.
        let v = |c: u8| (u32::from(c) * 255 / u32::from(p[3]).max(1)).min(255) as u8;
        [v(p[2]), v(p[1]), v(p[0]), p[3]]
    };
    let flat: Vec<u8> = r.bgra.chunks(4).flat_map(plain).collect();
    e.write_header()
        .and_then(|mut w| w.write_image_data(&flat))
        .expect("write");
}

/// A dummy head turned to all sides under every mask, in daylight and in the evening.
#[test]
#[ignore = "writes PNGs; needs TOGETHER_LOOKS_DIR"]
fn every_mask_from_all_sides() {
    const HEAD: &[u8] = include_bytes!("../../crates/together-overlay/src/costume/head.mesh");
    let dir = std::env::var("TOGETHER_LOOKS_DIR").expect("TOGETHER_LOOKS_DIR");
    let dev = device().expect("GPU");
    let host = OverlayHost::new(dev.clone()).expect("host");
    let mut wardrobe = Wardrobe::default();
    let dummy = Piece {
        model: Arc::new(Model::parse(HEAD).expect("head")),
        hold: Hold::Head,
        at: [0.0; 3],
        scale: 1.0,
        tilt: 0.0,
    };
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let sides = [
        ("front", Turn::FRONT),
        ("left", Turn::around(y, -38.0)),
        ("right", Turn::around(y, 38.0)),
        ("down", Turn::around(x, 24.0)),
        ("up", Turn::around(x, -24.0)),
        ("tilt", Turn::around(z, 22.0)),
        ("evening", Turn::around(y, 20.0)),
    ];
    for i in 1..MASKS.len() {
        for (side, turn) in sides {
            let cfg = config(&host, 0, (560, 560), Shape::Rect);
            let slot = cfg.frames.clone();
            let c = card(&host, cfg);
            let evening = side == "evening";
            let wall = if evening {
                [16, 18, 26]
            } else {
                [96, 120, 150]
            };
            slot.set(frame(&dev, (560, 560), 1, |_, _| wall));
            let mut pieces = wardrobe.mask(i).expect("mask").pieces.clone();
            pieces.push(dummy.clone());
            let k = if evening { 0.18 } else { 1.0 };
            let light = Light {
                ambient: [0.5 * k, 0.5 * k, 0.55 * k],
                key: [0.9 * k; 3],
                from: if evening {
                    [0.80, 0.1, 0.59]
                } else {
                    [-0.37, 0.56, 0.74]
                },
            };
            let pose = HeadPose {
                turn: turn.0,
                centre: (0.5, 0.62),
                scale: 0.034,
                moves: [[0.0; 3]; HOLDS],
                light,
            };
            c.set_costume(Some(Arc::new(Costume { pieces })))
                .expect("mask");
            c.set_head(Some(pose), Instant::now()).expect("head");
            sync(&host);
            std::thread::sleep(Duration::from_millis(250));
            save(
                &dir,
                &format!("side-{i}-{side}"),
                &c.readback().expect("readback"),
            );
        }
    }
}
