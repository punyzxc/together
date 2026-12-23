//! Every shape, decoration and mask on a real card, saved as PNG for a human look:
//! `TOGETHER_LOOKS_DIR=<dir> TOGETHER_LOOKS_SOURCE=<rgb png with a face>
//!  cargo test -p together --test looks -- --ignored`

#[path = "../../crates/together-overlay/tests/common/mod.rs"]
mod common;

use common::*;
use std::path::Path;
use std::time::Duration;
use together::app::look_of;
use together::decor::{Wardrobe, FRAMES, MASKS};
use together_core::Shape;
use together_detect::{FaceFinder, FaceTracker};
use together_overlay::OverlayHost;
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
    // As in the program: the first look of the tracker takes the main face.
    let face = FaceTracker::new()
        .update(&faces, 0)
        .map(|f| together::pilot::pose(&f, w, h));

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
            c.set_mask(wardrobe.mask(i)).expect("mask");
            c.set_face(face).expect("face");
            sync(&host);
            std::thread::sleep(Duration::from_millis(400));
            let r = c.readback().expect("readback");
            let path = Path::new(&dir).join(format!("{name}-{i}.png"));
            let mut e = png::Encoder::new(
                std::fs::File::create(path).expect("create"),
                r.width,
                r.height,
            );
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            // The card is premultiplied; the picture is laid on grey here.
            let flat: Vec<u8> = r
                .bgra
                .chunks(4)
                .flat_map(|p| {
                    let under = |v: u8| v.saturating_add((120 * (255 - p[3] as u32) / 255) as u8);
                    [under(p[2]), under(p[1]), under(p[0]), 255]
                })
                .collect();
            e.write_header()
                .and_then(|mut w| w.write_image_data(&flat))
                .expect("write");
        }
    }
}
