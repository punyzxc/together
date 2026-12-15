use std::{
    env,
    error::Error,
    fs::{self, OpenOptions},
    io::BufWriter,
    path::PathBuf,
};

#[derive(Clone, Copy)]
struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    video: bool,
}
fn rect(x: u32, y: u32, w: u32, h: u32, video: bool) -> Rect {
    Rect { x, y, w, h, video }
}
fn layouts() -> Vec<(&'static str, Vec<Rect>)> {
    vec![
        ("grid-1", vec![rect(240, 120, 800, 450, true)]),
        (
            "grid-2",
            vec![
                rect(80, 190, 548, 308, true),
                rect(652, 190, 548, 308, true),
            ],
        ),
        (
            "grid-3",
            vec![
                rect(80, 40, 548, 308, true),
                rect(652, 40, 548, 308, true),
                rect(366, 372, 548, 308, true),
            ],
        ),
        (
            "grid-4",
            vec![
                rect(80, 40, 548, 308, true),
                rect(652, 40, 548, 308, true),
                rect(80, 372, 548, 308, true),
                rect(652, 372, 548, 308, true),
            ],
        ),
        (
            "spotlight",
            vec![
                rect(40, 70, 876, 580, true),
                rect(936, 70, 304, 180, true),
                rect(936, 270, 304, 180, true),
                rect(936, 470, 304, 180, true),
            ],
        ),
        (
            "sidebar",
            vec![
                rect(40, 185, 470, 264, true),
                rect(526, 185, 470, 264, true),
            ],
        ),
        (
            "camera-off",
            vec![
                rect(80, 190, 548, 308, true),
                rect(652, 190, 548, 308, false),
            ],
        ),
    ]
}
// Map a logical coordinate to the first physical pixel whose floor-mapped
// coordinate reaches it. This preserves the original 1.5x rasterization.
fn physical(v: u32, extent: u32, logical: u32) -> u32 {
    (v * extent).div_ceil(logical)
}
fn static_image(kind: &str, tiles: &[Rect], width: u32, height: u32) -> Vec<u8> {
    let mut pixels = vec![0; (width * height * 3) as usize];
    for y in 0..height {
        let py = y * 720 / height;
        for x in 0..width {
            let px = x * 1280 / width;
            let mut color = if !(28..690).contains(&py) {
                [28, 29, 34]
            } else {
                [21, 22, 27]
            };
            if kind == "sidebar" && px >= 1020 {
                color = if py % 55 < 3 {
                    [62, 63, 70]
                } else {
                    [36, 37, 43]
                };
            }
            for t in tiles {
                if px >= t.x && px < t.x + t.w && py >= t.y && py < t.y + t.h {
                    let edge = px == t.x || py == t.y || px == t.x + t.w - 1 || py == t.y + t.h - 1;
                    if edge {
                        color = [91, 93, 103];
                    } else if !t.video {
                        let dx = px as i64 - (t.x + t.w / 2) as i64;
                        let dy = py as i64 - (t.y + t.h / 2) as i64;
                        color = if dx * dx + dy * dy < 1600 {
                            [93, 95, 105]
                        } else {
                            [43, 44, 51]
                        };
                    }
                    break;
                }
            }
            let i = ((y * width + x) * 3) as usize;
            pixels[i..i + 3].copy_from_slice(&color);
        }
    }
    pixels
}
fn mix_seed(seed: u64) -> u64 {
    seed ^ (seed >> 7) ^ (seed >> 17) ^ (seed >> 31) ^ (seed >> 47)
}
fn draw_video(pixels: &mut [u8], tiles: &[Rect], width: u32, height: u32, seed: u64, frame: u32) {
    let mixed = mix_seed(seed);
    for (index, t) in tiles.iter().enumerate().filter(|(_, t)| t.video) {
        let left = physical(t.x + 1, width, 1280);
        let right = physical(t.x + t.w - 1, width, 1280);
        let top = physical(t.y + 1, height, 720);
        let bottom = physical(t.y + t.h - 1, height, 720);
        for y in top..bottom {
            let py = y * 720 / height;
            for x in left..right {
                let px = x * 1280 / width;
                let value =
                    ((px / 8 + py / 8 + frame * 17 + index as u32 * 29 + (mixed % 251) as u32)
                        % 100) as u8;
                let i = ((y * width + x) * 3) as usize;
                pixels[i..i + 3].copy_from_slice(&[40 + value, 55 + value, 75 + value]);
            }
        }
    }
}
fn run() -> Result<(), Box<dyn Error>> {
    let mut out = None;
    let mut seed = 1u64;
    let mut frames = 1u32;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => {
                if out.is_some() {
                    return Err("duplicate --out".into());
                }
                out = Some(PathBuf::from(args.next().ok_or("missing --out value")?));
            }
            "--seed" => seed = args.next().ok_or("missing --seed value")?.parse()?,
            "--frames" => {
                frames = args.next().ok_or("missing --frames value")?.parse()?;
                if frames == 0 || frames > 10000 {
                    return Err("frames must be 1..10000".into());
                }
            }
            _ => return Err(format!("unknown argument {arg}").into()),
        }
    }
    let out = out.ok_or("--out is required")?;
    fs::create_dir_all(&out)?;
    if fs::read_dir(&out)?.next().is_some() {
        return Err("output directory must be empty".into());
    }
    for (width, height) in [(1280u32, 720u32), (1920, 1080)] {
        for (kind, tiles) in layouts() {
            let mut pixels = static_image(kind, &tiles, width, height);
            for frame in 0..frames {
                draw_video(&mut pixels, &tiles, width, height, seed, frame);
                let stem = format!("{kind}-{width}x{height}-{frame:04}");
                let file = BufWriter::new(
                    OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(out.join(format!("{stem}.png")))?,
                );
                let mut enc = png::Encoder::new(file, width, height);
                enc.set_color(png::ColorType::Rgb);
                enc.set_depth(png::BitDepth::Eight);
                let mut writer = enc.write_header()?;
                writer.write_image_data(&pixels)?;
                writer.finish()?;
                let mut json=format!("{{\n  \"layout\": \"{kind}\",\n  \"width\": {width},\n  \"height\": {height},\n  \"frame\": {frame},\n  \"tiles\": [\n");
                for (i, t) in tiles.iter().enumerate() {
                    if i > 0 {
                        json.push_str(",\n")
                    }
                    json.push_str(&format!("    {{\"x\": {:.9}, \"y\": {:.9}, \"width\": {:.9}, \"height\": {:.9}, \"video\": {}}}",t.x as f64/1280.0,t.y as f64/720.0,t.w as f64/1280.0,t.h as f64/720.0,t.video));
                }
                json.push_str("\n  ]\n}\n");
                use std::io::Write;
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(out.join(format!("{stem}.json")))?;
                file.write_all(json.as_bytes())?;
            }
        }
    }
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("layout-synth: {e}");
        std::process::exit(1)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn seed_mixing_distinguishes_previous_collision() {
        assert_ne!(super::mix_seed(1) % 251, super::mix_seed(252) % 251);
    }
}
