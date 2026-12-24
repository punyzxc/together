//! Writes PNGs of every shape, the shadow, a frame decor and a mask decor, composited on
//! mid-grey, for a human look:
//! `TOGETHER_GALLERY_DIR=<dir> cargo test -p together-overlay --test render_gallery -- --ignored`
//! Set `TOGETHER_GALLERY_SOURCE` to a PNG to use it as the video.

mod common;

use common::*;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use together_core::{Border, Shape};
use together_overlay::{
    Anchor, CardLook, Decor, DecorLayer, FacePoint, FacePose, OverlayHost, Readback, SpriteImage,
};

/// A synthetic 640x360 "camera": gradient room, shoulders, head, eyes and mouth.
fn synthetic() -> (u32, u32, Vec<u8>) {
    let (w, h) = (640u32, 360u32);
    let mut px = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let (x, y) = (x as f32, y as f32);
            let disc = |cx: f32, cy: f32, rx: f32, ry: f32| {
                ((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2) <= 1.0
            };
            let mut c = [40.0 + x * 0.15, 70.0 + y * 0.2, 110.0 + (x + y) * 0.08];
            if disc(320.0, 390.0, 170.0, 130.0) {
                c = [60.0, 62.0, 70.0];
            }
            if disc(320.0, 160.0, 85.0, 108.0) {
                c = [226.0, 180.0, 152.0];
            }
            if disc(286.0, 140.0, 11.0, 8.0) || disc(354.0, 140.0, 11.0, 8.0) {
                c = [40.0, 30.0, 30.0];
            }
            if disc(320.0, 215.0, 30.0, 9.0) {
                c = [150.0, 70.0, 75.0];
            }
            px.extend(c.map(|v| v.min(255.0) as u8));
        }
    }
    (w, h, px)
}

fn load(path: &Path) -> (u32, u32, Vec<u8>) {
    let mut dec = png::Decoder::new(std::fs::File::open(path).expect("source png"));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = dec.read_info().expect("png header");
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).expect("png data");
    let channels = info.color_type.samples();
    let rgb = buf[..info.buffer_size()]
        .chunks_exact(channels)
        .flat_map(|p| {
            if channels < 3 {
                [p[0]; 3]
            } else {
                [p[0], p[1], p[2]]
            }
        })
        .collect();
    (info.width, info.height, rgb)
}

fn save(dir: &Path, name: &str, img: &Readback) {
    // Premultiplied BGRA over mid-grey.
    let rgb: Vec<u8> = img
        .bgra
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            let bg = 128 * (255 - u32::from(p[3])) / 255;
            [p[2], p[1], p[0]].map(|c| (u32::from(c) + bg).min(255) as u8)
        })
        .collect();
    let path = dir.join(format!("{name}.png"));
    let file = std::io::BufWriter::new(std::fs::File::create(&path).expect("create png"));
    let mut enc = png::Encoder::new(file, img.width, img.height);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .and_then(|mut w| w.write_image_data(&rgb))
        .expect("write png");
    println!("wrote {name}.png");
}

fn sprite(w: u32, h: u32, f: impl Fn(f32, f32) -> Option<[u8; 3]>) -> Arc<SpriteImage> {
    let mut rgba = Vec::new();
    for y in 0..h {
        for x in 0..w {
            // 4x4 supersampling for smooth edges; coordinates in -1..1.
            let (mut sum, mut n) = ([0u32; 3], 0);
            for i in 0..16 {
                let u = (x as f32 + (i % 4) as f32 / 4.0 + 0.125) / w as f32 * 2.0 - 1.0;
                let v = (y as f32 + (i / 4) as f32 / 4.0 + 0.125) / h as f32 * 2.0 - 1.0;
                if let Some(c) = f(u, v) {
                    n += 1;
                    for (s, c) in sum.iter_mut().zip(c) {
                        *s += u32::from(c);
                    }
                }
            }
            rgba.extend(sum.map(|s| (s / n.max(1)) as u8));
            rgba.push((n * 255 / 16) as u8);
        }
    }
    Arc::new(SpriteImage {
        width: w,
        height: h,
        rgba,
    })
}

fn frame_decor() -> Arc<Decor> {
    // A cat ear (pink inside, cream outside) and a small heart.
    let ear = sprite(128, 128, |x, y| {
        let tri = |s: f32| y < s && y > -s + (x.abs() / s) * 2.0 * s;
        if tri(0.62) {
            Some([255, 160, 185])
        } else if tri(0.95) {
            Some([255, 240, 232])
        } else {
            None
        }
    });
    let heart = sprite(128, 128, |x, y| {
        let (x, y) = (x * 1.3, -y * 1.3 + 0.2);
        ((x * x + y * y - 1.0).powi(3) - x * x * y * y * y <= 0.0).then_some([255, 105, 140])
    });
    let at = |image: &Arc<SpriteImage>, u, v, width, rotation_deg| DecorLayer {
        image: image.clone(),
        anchor: Anchor::Card { u, v },
        offset: (0.0, 0.0),
        width,
        rotation_deg,
        behind: false,
        clip: false,
    };
    let mut left = at(&ear, 0.2, 0.02, 0.34, -18.0);
    let mut right = at(&ear, 0.8, 0.02, 0.34, 18.0);
    (left.behind, right.behind) = (true, true);
    Arc::new(Decor {
        layers: vec![left, right, at(&heart, 0.95, 0.9, 0.22, 12.0)],
    })
}

fn mask_decor() -> Arc<Decor> {
    let glasses = sprite(256, 96, |x, y| {
        let (x, y) = (x * 2.667, y);
        let r = ((x.abs() - 1.33).powi(2) + y * y).sqrt();
        let ring = (0.72..0.95).contains(&r);
        let bridge = x.abs() < 0.62 && (y + 0.15).abs() < 0.1;
        (ring || bridge).then_some([35, 25, 45])
    });
    let nose = sprite(64, 48, |x, y| {
        (x * x + y * y < 0.95).then_some([255, 120, 150])
    });
    let face = |image, point, width| DecorLayer {
        image,
        anchor: Anchor::Face { point },
        offset: (0.0, 0.0),
        width,
        rotation_deg: 0.0,
        behind: false,
        clip: false,
    };
    Arc::new(Decor {
        layers: vec![
            face(glasses, FacePoint::EyesCenter, 2.0),
            face(nose, FacePoint::Nose, 0.34),
        ],
    })
}

#[test]
#[ignore = "writes PNGs; needs TOGETHER_GALLERY_DIR"]
fn render_gallery() {
    let dir = std::env::var_os("TOGETHER_GALLERY_DIR").expect("set TOGETHER_GALLERY_DIR");
    let dir = Path::new(&dir);
    std::fs::create_dir_all(dir).expect("gallery dir");
    let (w, h, px) =
        std::env::var_os("TOGETHER_GALLERY_SOURCE").map_or_else(synthetic, |p| load(Path::new(&p)));
    let dev = device().expect("GPU");
    let host = OverlayHost::new(dev.clone()).expect("host");
    let video = |g| {
        frame(&dev, (w, h), g, |x, y| {
            let i = ((y * w + x) * 3) as usize;
            [px[i], px[i + 1], px[i + 2]]
        })
    };
    let rounded = Shape::Rounded { radius: 28.0 };
    let none = Border::NONE;
    let pink = Border {
        width: 6.0,
        rgba: [255, 170, 195, 255],
    };
    let cases: [(&str, Shape, Border, bool, bool); 9] = [
        ("rect", Shape::Rect, none, false, false),
        ("rounded", rounded, none, false, false),
        ("square", Shape::Square, none, false, false),
        ("circle", Shape::Circle, none, false, false),
        ("oval", Shape::Oval, none, false, false),
        ("heart", Shape::Heart, none, false, false),
        ("frame", rounded, pink, true, false),
        ("mask", rounded, none, false, true),
        ("circle-frame-mask", Shape::Circle, pink, true, true),
    ];
    for (name, shape, border, framed, masked) in cases {
        let cfg = config(&host, 0, (400, 226), rounded);
        let slot = cfg.frames.clone();
        let c = card(&host, cfg);
        slot.set(video(1));
        c.set_look(CardLook {
            shape,
            border,
            shadow: true,
            opacity: 1.0,
        })
        .expect("look");
        if framed {
            c.set_frame(Some(frame_decor())).expect("frame");
        }
        if masked {
            c.set_mask(Some(mask_decor())).expect("mask");
            c.set_face(Some(FacePose {
                left_eye: (286.0 / 640.0, 140.0 / 360.0),
                right_eye: (354.0 / 640.0, 140.0 / 360.0),
                nose: (0.5, 178.0 / 360.0),
                mouth: (0.5, 215.0 / 360.0),
            }))
            .expect("face");
            sync(&host);
            std::thread::sleep(Duration::from_millis(500));
        }
        save(dir, name, &c.readback().expect("readback"));
    }
}
