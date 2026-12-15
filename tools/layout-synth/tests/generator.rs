use std::{fs, process::Command};
#[test]
fn output_is_deterministic_and_decodable() {
    let root = std::env::temp_dir().join(format!(
        "layout-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let a = root.join("a");
    let b = root.join("b");
    for dir in [&a, &b] {
        assert!(Command::new(env!("CARGO_BIN_EXE_layout-synth"))
            .args([
                "--out",
                dir.to_str().unwrap(),
                "--seed",
                "1",
                "--frames",
                "2"
            ])
            .status()
            .unwrap()
            .success());
    }
    let files: Vec<_> = fs::read_dir(&a)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(files.len(), 64);
    for f in &files {
        assert_eq!(fs::read(a.join(f)).unwrap(), fs::read(b.join(f)).unwrap());
    }
    for resolution in ["1280x720", "1920x1080"] {
        for (layout, count) in [
            ("grid-1", 1),
            ("grid-2", 2),
            ("grid-3", 3),
            ("grid-4", 4),
            ("spotlight", 4),
            ("sidebar", 2),
            ("camera-off", 2),
            ("ui-only", 0),
        ] {
            let stem = format!("{layout}-{resolution}");
            let j: serde_json::Value =
                serde_json::from_slice(&fs::read(a.join(format!("{stem}-0000.json"))).unwrap())
                    .unwrap();
            assert_eq!(j["layout"], layout);
            let tiles = j["tiles"].as_array().unwrap();
            assert_eq!(tiles.len(), count);
            for t in tiles {
                let x = t["x"].as_f64().unwrap();
                let y = t["y"].as_f64().unwrap();
                let w = t["width"].as_f64().unwrap();
                let h = t["height"].as_f64().unwrap();
                assert!(x >= 0.0 && y >= 0.0 && w > 0.0 && h > 0.0 && x + w <= 1.0 && y + h <= 1.0);
            }
            let decode = |n| {
                let f = fs::File::open(a.join(format!("{stem}-{n:04}.png"))).unwrap();
                let mut r = png::Decoder::new(f).read_info().unwrap();
                let mut p = vec![0; r.output_buffer_size()];
                let info = r.next_frame(&mut p).unwrap();
                assert_eq!(
                    (info.width, info.height),
                    if resolution == "1280x720" {
                        (1280, 720)
                    } else {
                        (1920, 1080)
                    }
                );
                p
            };
            let p = decode(0);
            let q = decode(1);
            if layout == "ui-only" {
                assert_eq!(p, q);
                let width = if resolution == "1280x720" {
                    1280usize
                } else {
                    1920usize
                };
                let x = 200 * width / 1280;
                let y = 600 * width / 1280;
                let i = (y * width + x) * 3;
                assert_eq!(&p[i..i + 3], &[48, 52, 60]);
            }
            let next: serde_json::Value =
                serde_json::from_slice(&fs::read(a.join(format!("{stem}-0001.json"))).unwrap())
                    .unwrap();
            assert_eq!(j["tiles"], next["tiles"]);
            let width = if resolution == "1280x720" {
                1280usize
            } else {
                1920usize
            };
            let height = width * 9 / 16;
            let mut rects = Vec::new();
            for t in tiles {
                let edge = |key: &str, size: usize| {
                    (t[key].as_f64().unwrap() * size as f64).round() as usize
                };
                let x = edge("x", width);
                let y = edge("y", height);
                let w = edge("width", width);
                let h = edge("height", height);
                assert!(x + w <= width && y + h <= height);
                for &(ox, oy, ow, oh) in &rects {
                    assert!(x + w <= ox || ox + ow <= x || y + h <= oy || oy + oh <= y);
                }
                rects.push((x, y, w, h));
                for (xx, yy) in [
                    (x, y),
                    (x + w - 1, y),
                    (x, y + h - 1),
                    (x + w - 1, y + h - 1),
                ] {
                    let i = (yy * width + xx) * 3;
                    assert_eq!(&p[i..i + 3], &[91, 93, 103], "{stem} {xx},{yy}");
                }
            }
            assert_eq!(&p[..3], &q[..3]);
            for t in tiles.iter().filter(|t| t["video"].as_bool().unwrap()) {
                let width = if resolution == "1280x720" {
                    1280usize
                } else {
                    1920usize
                };
                let height = width * 9 / 16;
                let x = ((t["x"].as_f64().unwrap() + t["width"].as_f64().unwrap() / 2.0)
                    * width as f64) as usize;
                let y = ((t["y"].as_f64().unwrap() + t["height"].as_f64().unwrap() / 2.0)
                    * height as f64) as usize;
                let i = (y * width + x) * 3;
                assert_ne!(&p[i..i + 3], &q[i..i + 3]);
            }
            let width = if resolution == "1280x720" {
                1280usize
            } else {
                1920usize
            };
            let height = width * 9 / 16;
            let video_rects: Vec<_> = tiles
                .iter()
                .filter(|t| t["video"].as_bool().unwrap())
                .map(|t| {
                    let x = t["x"].as_f64().unwrap();
                    let y = t["y"].as_f64().unwrap();
                    (
                        x,
                        y,
                        x + t["width"].as_f64().unwrap(),
                        y + t["height"].as_f64().unwrap(),
                    )
                })
                .collect();
            for y in 0..height {
                for x in 0..width {
                    let nx = x as f64 / width as f64;
                    let ny = y as f64 / height as f64;
                    let in_video = video_rects
                        .iter()
                        .any(|&(l, t, r, b)| nx >= l && nx < r && ny >= t && ny < b);
                    if !in_video {
                        let i = (y * width + x) * 3;
                        assert_eq!(
                            &p[i..i + 3],
                            &q[i..i + 3],
                            "static pixel {x},{y} in {layout}"
                        );
                    }
                }
            }
        }
    }
    assert!(!Command::new(env!("CARGO_BIN_EXE_layout-synth"))
        .args(["--out", a.to_str().unwrap()])
        .status()
        .unwrap()
        .success());
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn rejects_invalid_arguments() {
    for args in [
        vec![],
        vec!["--out", "x", "--seed", "no"],
        vec!["--out", "x", "--frames", "0"],
        vec!["--unknown"],
    ] {
        assert!(!Command::new(env!("CARGO_BIN_EXE_layout-synth"))
            .args(args)
            .status()
            .unwrap()
            .success());
    }
}
#[test]
fn seeds_vary_geometry_and_ui_only_exists() {
    let a = std::env::temp_dir().join(format!(
        "synth-seed-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&a).unwrap();
    for seed in ["1", "18446744073709551615"] {
        let out = a.join(seed);
        assert!(
            std::process::Command::new(env!("CARGO_BIN_EXE_layout-synth"))
                .args(["--out", out.to_str().unwrap(), "--seed", seed])
                .status()
                .unwrap()
                .success()
        );
    }
    let read = |seed: &str, name: &str| std::fs::read(a.join(seed).join(name)).unwrap();
    assert_ne!(
        read("1", "grid-1-1280x720-0000.json"),
        read("18446744073709551615", "grid-1-1280x720-0000.json")
    );
    let j: serde_json::Value =
        serde_json::from_slice(&read("1", "ui-only-1280x720-0000.json")).unwrap();
    assert_eq!(j["tiles"].as_array().unwrap().len(), 0);
    std::fs::remove_dir_all(a).unwrap();
}
