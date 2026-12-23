//! `find_tiles` on synthetic call windows. Scenes are described in a 1280x720
//! design space and rendered at any size with anti-aliased edges, so tile
//! edges fall between pixels. Nothing is read from or written to disk.

use together_detect::{find_tiles, FrameRef, Tile};

type Rgb = [u8; 3];

#[derive(Clone, Copy)]
struct Theme {
    bg: Rgb,
    rail: Rgb,
    panel: Rgb,
    item: Rgb,
}

const DARK: Theme = Theme {
    bg: [17, 17, 20],
    rail: [30, 31, 34],
    panel: [43, 45, 49],
    item: [64, 66, 73],
};
const LIGHT: Theme = Theme {
    bg: [242, 243, 245],
    rail: [227, 229, 232],
    panel: [255, 255, 255],
    item: [200, 203, 208],
};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Video {
    /// Noisy photo-like content.
    Photo,
    /// Photo with near-black patches touching every edge.
    DarkEdges,
    /// Portrait phone video between black bars.
    Portrait,
    /// Camera off: flat colour, round avatar, name label.
    Off,
}

/// `(x, y, w, h)` in design units.
type Rect = (f32, f32, f32, f32);

#[derive(Clone, Copy)]
struct Spec {
    rect: Rect,
    video: Video,
    speaking: bool,
}

struct Scene {
    theme: Theme,
    tiles: Vec<Spec>,
    /// Disc, pill and square-cornered box that must not be reported.
    decoys: bool,
}

const RADIUS: f32 = 12.0;

fn in_rounded(x: f32, y: f32, r: Rect, rad: f32) -> bool {
    let (l, t, w, h) = r;
    if x < l || y < t || x >= l + w || y >= t + h {
        return false;
    }
    let cx = x.clamp(l + rad, l + w - rad);
    let cy = y.clamp(t + rad, t + h - rad);
    (x - cx).powi(2) + (y - cy).powi(2) <= rad * rad
}

fn disc(x: f32, y: f32, cx: f32, cy: f32, r: f32) -> bool {
    (x - cx).powi(2) + (y - cy).powi(2) <= r * r
}

fn hash(x: f32, y: f32) -> u32 {
    let n = ((x / 3.0) as u32)
        .wrapping_mul(374_761_393)
        .wrapping_add(((y / 3.0) as u32).wrapping_mul(668_265_263));
    (n ^ (n >> 13)).wrapping_mul(1_274_126_177) >> 16
}

/// Colour of a tile at design point `(x, y)`.
fn video(spec: &Spec, x: f32, y: f32) -> Rgb {
    let (l, t, w, h) = spec.rect;
    let (u, v) = ((x - l) / w, (y - t) / h);
    if spec.speaking && !in_rounded(x, y, (l + 3.0, t + 3.0, w - 6.0, h - 6.0), RADIUS - 3.0) {
        return [35, 165, 90];
    }
    let n = (hash(x, y) % 40) as u8;
    let photo = [
        60 + (u * 120.0) as u8 + n,
        50 + (v * 100.0) as u8 + n,
        90 + n,
    ];
    match spec.video {
        Video::Photo => photo,
        Video::DarkEdges => {
            let dark = (u < 0.06 && (0.3..0.6).contains(&v))
                || (u > 0.93 && v > 0.55)
                || (v < 0.1 && (0.2..0.45).contains(&u))
                || (v > 0.88 && u < 0.3);
            if dark {
                let n = n / 5;
                [12 + n, 12 + n, 14 + n]
            } else {
                photo
            }
        }
        Video::Portrait => {
            if (x - l - w / 2.0).abs() < h * 9.0 / 32.0 {
                photo
            } else {
                [0, 0, 0]
            }
        }
        Video::Off => {
            if disc(x, y, l + w / 2.0, t + h / 2.0, h * 0.24) {
                [88, 101, 242]
            } else if in_rounded(x, y, (l + 8.0, t + h - 26.0, w * 0.28, 18.0), 4.0) {
                [10, 10, 12]
            } else {
                [116, 72, 90]
            }
        }
    }
}

fn colour(scene: &Scene, x: f32, y: f32) -> Rgb {
    let th = scene.theme;
    // Server rail and channel list.
    if x < 72.0 {
        let k = (y / 64.0).floor();
        let icon = (12.0, k * 64.0 + 8.0, 48.0, 48.0);
        return if in_rounded(x, y, icon, 16.0) {
            th.item
        } else {
            th.rail
        };
    }
    if x < 312.0 {
        let k = (y / 40.0).floor();
        let row = (84.0, k * 40.0 + 10.0, 200.0, 22.0);
        let avatar = disc(x, y, 100.0, 690.0, 18.0);
        return if avatar || (k % 2.0 == 0.0 && y < 620.0 && in_rounded(x, y, row, 6.0)) {
            th.item
        } else {
            th.panel
        };
    }
    // Top bar.
    if y < 40.0 {
        return th.panel;
    }
    for spec in &scene.tiles {
        if in_rounded(x, y, spec.rect, RADIUS) {
            return video(spec, x, y);
        }
    }
    // Round call controls.
    for i in 0..5 {
        if disc(x, y, 660.0 + 68.0 * i as f32, 680.0, 24.0) {
            return if i == 4 { [218, 55, 60] } else { th.item };
        }
    }
    if scene.decoys {
        if disc(x, y, 560.0, 300.0, 150.0) {
            return [200, 120, 80];
        }
        if in_rounded(x, y, (760.0, 120.0, 420.0, 90.0), 45.0) {
            return th.item;
        }
        if in_rounded(x, y, (760.0, 280.0, 320.0, 180.0), 0.0) {
            return th.item;
        }
    }
    th.bg
}

/// BGRA rendering at `w` x `h`; boundary pixels are averaged over 4x4 samples.
fn render(scene: &Scene, w: usize, h: usize) -> Vec<u8> {
    let (sx, sy) = (1280.0 / w as f32, 720.0 / h as f32);
    let at = |x: f32, y: f32| colour(scene, x * sx, y * sy);
    let mut out = vec![255u8; w * h * 4];
    // Pixel corners are shared between neighbours, which halves the work.
    let row = |y: usize| -> Vec<Rgb> { (0..=w).map(|x| at(x as f32, y as f32)).collect() };
    let mut top = row(0);
    for y in 0..h {
        let bottom = row(y + 1);
        for x in 0..w {
            let (fx, fy) = (x as f32, y as f32);
            let probes = [
                top[x],
                top[x + 1],
                bottom[x],
                bottom[x + 1],
                at(fx + 0.5, fy + 0.5),
            ];
            let flat = probes.iter().all(|p| *p == probes[0]);
            let c = if flat {
                probes[0]
            } else {
                let mut sum = [0u32; 3];
                for j in 0..4 {
                    for i in 0..4 {
                        let p = at(fx + (i as f32 + 0.5) / 4.0, fy + (j as f32 + 0.5) / 4.0);
                        for (s, v) in sum.iter_mut().zip(p) {
                            *s += u32::from(v);
                        }
                    }
                }
                sum.map(|s| ((s + 8) / 16) as u8)
            };
            out[(y * w + x) * 4..][..3].copy_from_slice(&[c[2], c[1], c[0]]);
        }
        top = bottom;
    }
    out
}

fn run(bgra: &[u8], w: usize, h: usize) -> Vec<Tile> {
    find_tiles(FrameRef {
        width: w as u32,
        height: h as u32,
        stride: w * 4,
        bgra,
    })
}

fn spec(rect: Rect, video: Video) -> Spec {
    Spec {
        rect,
        video,
        speaking: false,
    }
}

/// Discord-like layouts inside the call area `x 312..1280, y 40..640`.
fn layouts() -> Vec<(&'static str, Vec<Spec>)> {
    use Video::{DarkEdges, Off, Photo, Portrait};
    let grid = |cols: usize, rows: usize, videos: &[Video]| {
        let w = (944.0 - 8.0 * (cols - 1) as f32) / cols as f32;
        let h = w * 9.0 / 16.0;
        let top = 340.0 - (h * rows as f32 + 8.0 * (rows - 1) as f32) / 2.0;
        (0..cols * rows)
            .map(|i| {
                let x = 324.0 + (w + 8.0) * (i % cols) as f32;
                let y = top + (h + 8.0) * (i / cols) as f32;
                spec((x, y, w, h), videos[i % videos.len()])
            })
            .collect::<Vec<_>>()
    };
    let mut speaking = grid(2, 1, &[Photo]);
    speaking[0].speaking = true;
    let mut focused = vec![spec((420.0, 52.0, 751.0, 422.4), Photo)];
    for (i, v) in [Photo, Off, DarkEdges].into_iter().enumerate() {
        let x = 500.0 + 200.0 * i as f32;
        focused.push(spec((x, 490.0, 192.0, 108.0), v));
    }
    vec![
        ("one", grid(1, 1, &[Photo])),
        ("one dark-edged", grid(1, 1, &[DarkEdges])),
        ("one camera off", grid(1, 1, &[Off])),
        ("two", grid(2, 1, &[Photo, DarkEdges])),
        ("two speaking", speaking),
        ("two with portrait", grid(2, 1, &[Portrait, Off])),
        ("grid 2x2", grid(2, 2, &[Photo, Off, DarkEdges, Portrait])),
        ("grid 3x3", grid(3, 3, &[Photo, DarkEdges, Off])),
        ("all off", grid(2, 2, &[Off])),
        ("focused", focused),
    ]
}

const SIZES: [(usize, usize); 6] = [
    (480, 270),
    (800, 450),
    (1280, 720),
    (1366, 768),
    (1536, 864),
    (1920, 1080),
];

/// Exact tile box in pixels `(x0, y0, x1, y1)`.
fn truth(r: Rect, w: usize, h: usize) -> [f32; 4] {
    let (sx, sy) = (w as f32 / 1280.0, h as f32 / 720.0);
    [r.0 * sx, r.1 * sy, (r.0 + r.2) * sx, (r.1 + r.3) * sy]
}

fn pixels(t: &Tile, w: usize, h: usize) -> [f32; 4] {
    let r = t.region;
    let (w, h) = (w as f32, h as f32);
    [r.x * w, r.y * h, (r.x + r.w) * w, (r.y + r.h) * h]
}

fn iou(a: [f32; 4], b: [f32; 4]) -> f32 {
    let area = |r: [f32; 4]| (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0);
    let i = area([
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ]);
    i / (area(a) + area(b) - i)
}

/// Checks every tile of one rendering and returns the worst IoU.
fn check(name: &str, scene: &Scene, w: usize, h: usize) -> f32 {
    let got = run(&render(scene, w, h), w, h);
    assert_eq!(got.len(), scene.tiles.len(), "{name} {w}x{h}: {got:?}");
    let mut worst = 1.0f32;
    // Specs are listed in reading order, so tiles must come back in it.
    for (spec, tile) in scene.tiles.iter().zip(&got) {
        let v = iou(truth(spec.rect, w, h), pixels(tile, w, h));
        worst = worst.min(v);
        assert!(v >= 0.95, "{name} {w}x{h}: IoU {v} for {tile:?}");
        assert_eq!(
            tile.camera_off,
            spec.video == Video::Off,
            "{name} {w}x{h}: {tile:?}"
        );
        assert!((0.5..=1.0).contains(&tile.confidence), "{tile:?}");
    }
    worst
}

fn all_layouts(theme_name: &str, theme: Theme) {
    for (w, h) in SIZES {
        let mut worst = 1.0f32;
        for (name, tiles) in layouts() {
            let scene = Scene {
                theme,
                tiles,
                decoys: false,
            };
            worst = worst.min(check(name, &scene, w, h));
        }
        eprintln!(
            "{theme_name} {w}x{h}: worst IoU {worst:.4} over {} layouts",
            layouts().len()
        );
    }
}

#[test]
fn every_tile_of_every_layout_dark_theme() {
    all_layouts("dark", DARK);
}

#[test]
fn every_tile_of_every_layout_light_theme() {
    all_layouts("light", LIGHT);
}

#[test]
fn panels_controls_and_shapes_are_not_tiles() {
    for theme in [DARK, LIGHT] {
        for (w, h) in SIZES {
            for decoys in [false, true] {
                let scene = Scene {
                    theme,
                    tiles: Vec::new(),
                    decoys,
                };
                let got = run(&render(&scene, w, h), w, h);
                assert!(got.is_empty(), "{w}x{h} decoys {decoys}: {got:?}");
            }
        }
    }
}

#[test]
fn a_call_area_without_side_panels_works() {
    // A browser-like window: only the background around two tiles.
    let (w, h) = (1000, 600);
    let mut bgra = vec![32u8; w * h * 4];
    for x0 in [20, 510] {
        for y in 150..414 {
            for x in x0..x0 + 470 {
                let corner = (x - x0).min(x0 + 469 - x) + (y - 150).min(413 - y) < 7;
                if !corner {
                    bgra[(y * w + x) * 4..][..3].fill(90 + ((x * 3 + y) % 100) as u8);
                }
            }
        }
    }
    let got = run(&bgra, w, h);
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(iou(pixels(&got[0], w, h), [20.0, 150.0, 490.0, 414.0]) >= 0.97);
    assert!(iou(pixels(&got[1], w, h), [510.0, 150.0, 980.0, 414.0]) >= 0.97);
}

#[test]
fn row_padding_and_a_short_last_row_change_nothing() {
    let (w, h) = (800, 450);
    let (_, tiles) = layouts().swap_remove(6);
    let scene = Scene {
        theme: DARK,
        tiles,
        decoys: false,
    };
    let tight = render(&scene, w, h);
    let stride = w * 4 + 48;
    let mut padded = vec![200u8; stride * (h - 1) + w * 4];
    for y in 0..h {
        padded[y * stride..][..w * 4].copy_from_slice(&tight[y * w * 4..][..w * 4]);
    }
    let got = find_tiles(FrameRef {
        width: w as u32,
        height: h as u32,
        stride,
        bgra: &padded,
    });
    assert_eq!(got.len(), 4);
    assert_eq!(got, run(&tight, w, h));
}

#[test]
fn flat_noisy_malformed_and_tiny_frames_give_nothing() {
    for (w, h) in [(1, 1), (2, 2), (63, 200), (64, 64), (640, 360)] {
        assert!(run(&vec![17u8; w * h * 4], w, h).is_empty(), "{w}x{h}");
        let mut seed = 1u32;
        let noise: Vec<u8> = (0..w * h * 4)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            })
            .collect();
        assert!(run(&noise, w, h).is_empty(), "noise {w}x{h}");
    }
    let buf = [0u8; 64];
    for (width, height, stride) in [
        (0, 0, 0),
        (640, 360, 2560),
        (640, 360, 1),
        (u32::MAX, u32::MAX, usize::MAX),
    ] {
        let f = FrameRef {
            width,
            height,
            stride,
            bgra: &buf,
        };
        assert!(find_tiles(f).is_empty());
    }
}
