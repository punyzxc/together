//! Synthetic R-05 generator. Everything is rendered in memory; nothing is written anywhere.
#![allow(dead_code)]

use together_detect::{Detection, FrameRef, Region, RegionState};

pub const W: usize = 320;
pub const H: usize = 180;

/// `(x0, y0, x1, y1)`: left/top inclusive, right/bottom exclusive.
pub type Rect = (i32, i32, i32, i32);

pub const BG: [u8; 3] = [20, 22, 26];
pub const BAR: [u8; 3] = [32, 34, 38];
pub const FILL: [u8; 3] = [48, 52, 60];
pub const STROKE: [u8; 3] = [100, 104, 112];
pub const SQUARE: [u8; 3] = [180, 140, 120];
pub const PANEL: [u8; 3] = [36, 38, 42];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scene {
    Grid1,
    Grid2,
    Grid3,
    Grid4,
    Spotlight,
    Empty,
}

impl Scene {
    pub fn tiles(self) -> &'static [Rect] {
        match self {
            Scene::Grid1 => &[(80, 39, 240, 129)],
            Scene::Grid2 => &[(4, 45, 156, 131), (164, 45, 316, 131)],
            Scene::Grid3 => &[(4, 14, 156, 88), (164, 14, 316, 88), (84, 92, 236, 166)],
            Scene::Grid4 => &[
                (4, 14, 156, 88),
                (164, 14, 316, 88),
                (4, 92, 156, 166),
                (164, 92, 316, 166),
            ],
            Scene::Spotlight => &[
                (4, 14, 220, 166),
                (228, 14, 316, 62),
                (228, 66, 316, 114),
                (228, 118, 316, 166),
            ],
            Scene::Empty => &[],
        }
    }
}

pub fn shift(seed: u32) -> (i32, i32) {
    ((seed % 5) as i32 - 2, ((seed / 5) % 3) as i32 - 1)
}

pub fn shifted(r: Rect, seed: u32) -> Rect {
    let (dx, dy) = shift(seed);
    (r.0 + dx, r.1 + dy, r.2 + dx, r.3 + dy)
}

pub fn radius(seed: u32) -> i32 {
    [0, 4, 8][(seed % 3) as usize]
}

/// Ground-truth tiles of a scene for one seed.
pub fn truth(scene: Scene, seed: u32) -> Vec<Rect> {
    scene.tiles().iter().map(|r| shifted(*r, seed)).collect()
}

pub fn moving_square(r: Rect, seed: u32, i: usize, t: u32) -> (i32, i32) {
    let (w, h) = (r.2 - r.0, r.3 - r.1);
    let x = r.0 + 5 + ((seed + 17 * i as u32 + 3 * t) % (w - 19) as u32) as i32;
    let y = r.1 + 5 + ((seed + 11 * i as u32 + 2 * t) % (h - 19) as u32) as i32;
    (x, y)
}

/// RGB canvas, 320x180 by default.
#[derive(Clone)]
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    px: Vec<[u8; 3]>,
}

impl Canvas {
    pub fn new() -> Self {
        let mut c = Canvas {
            w: W,
            h: H,
            px: vec![BG; W * H],
        };
        for y in (0..12).chain(H - 12..H) {
            for x in 0..W {
                c.px[y * W + x] = BAR;
            }
        }
        c
    }

    pub fn set(&mut self, x: i32, y: i32, col: [u8; 3]) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            self.px[y as usize * self.w + x as usize] = col;
        }
    }

    pub fn fill_rect(&mut self, r: Rect, col: [u8; 3]) {
        for y in r.1..r.3 {
            for x in r.0..r.2 {
                self.set(x, y, col);
            }
        }
    }

    /// Filled tile with a 1 px inner stroke and rounded corners of radius `rad`.
    pub fn tile(&mut self, r: Rect, rad: i32) {
        let inner = (r.0 + 1, r.1 + 1, r.2 - 1, r.3 - 1);
        for y in r.1..r.3 {
            for x in r.0..r.2 {
                if inside(x, y, r, rad) {
                    let ring = !inside(x, y, inner, (rad - 1).max(0));
                    self.set(x, y, if ring { STROKE } else { FILL });
                }
            }
        }
    }

    pub fn square(&mut self, x: i32, y: i32, size: i32, col: [u8; 3]) {
        self.fill_rect((x, y, x + size, y + size), col);
    }

    pub fn circle(&mut self, cx: f64, cy: f64, r: f64, col: [u8; 3]) {
        for y in 0..self.h as i32 {
            for x in 0..self.w as i32 {
                let (dx, dy) = (f64::from(x) + 0.5 - cx, f64::from(y) + 0.5 - cy);
                if dx * dx + dy * dy <= r * r {
                    self.set(x, y, col);
                }
            }
        }
    }

    /// Each pixel repeated as a 2x2 block.
    pub fn upscale2(&self) -> Canvas {
        let (w, h) = (self.w * 2, self.h * 2);
        let mut px = vec![[0u8; 3]; w * h];
        for y in 0..h {
            for x in 0..w {
                px[y * w + x] = self.px[(y / 2) * self.w + x / 2];
            }
        }
        Canvas { w, h, px }
    }

    pub fn to_frame(&self) -> Bgra {
        let mut data = Vec::with_capacity(self.w * self.h * 4);
        for p in &self.px {
            data.extend_from_slice(&[p[2], p[1], p[0], 255]);
        }
        Bgra {
            w: self.w as u32,
            h: self.h as u32,
            data,
        }
    }
}

impl Default for Canvas {
    fn default() -> Self {
        Self::new()
    }
}

/// Pixel centre inside a rectangle with rounded corners.
fn inside(x: i32, y: i32, r: Rect, rad: i32) -> bool {
    if x < r.0 || x >= r.2 || y < r.1 || y >= r.3 {
        return false;
    }
    if rad == 0 {
        return true;
    }
    let (px, py) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
    let rr = f64::from(rad);
    let cx = if px < f64::from(r.0) + rr {
        f64::from(r.0) + rr
    } else if px > f64::from(r.2) - rr {
        f64::from(r.2) - rr
    } else {
        px
    };
    let cy = if py < f64::from(r.1) + rr {
        f64::from(r.1) + rr
    } else if py > f64::from(r.3) - rr {
        f64::from(r.3) - rr
    } else {
        py
    };
    (px - cx) * (px - cx) + (py - cy) * (py - cy) <= rr * rr
}

/// An owned BGRA frame.
pub struct Bgra {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

impl Bgra {
    pub fn frame(&self) -> FrameRef<'_> {
        FrameRef {
            width: self.w,
            height: self.h,
            stride: self.w as usize * 4,
            bgra: &self.data,
        }
    }
}

/// Base scene with moving squares.
pub fn render(scene: Scene, seed: u32, t: u32) -> Canvas {
    let mut c = Canvas::new();
    let rad = radius(seed);
    for (i, r) in scene.tiles().iter().enumerate() {
        let r = shifted(*r, seed);
        c.tile(r, rad);
        let (x, y) = moving_square(r, seed, i, t);
        c.square(x, y, 10, SQUARE);
    }
    c
}

/// Timestamp of sample `t` at 10 Hz.
pub fn ts(t: u32) -> u64 {
    1_000 + u64::from(t) * 100
}

// ---- variant series -------------------------------------------------------

/// Grid-2 with the second tile replaced by a side panel with list rows.
pub fn side_panel(seed: u32, t: u32) -> Canvas {
    let mut c = Canvas::new();
    let rad = radius(seed);
    let first = shifted(Scene::Grid2.tiles()[0], seed);
    c.tile(first, rad);
    let (x, y) = moving_square(first, seed, 0, t);
    c.square(x, y, 10, SQUARE);
    let (dx, dy) = shift(seed);
    c.fill_rect(shifted((164, 14, 316, 166), seed), PANEL);
    for i in 0..4 {
        let (rx, ry) = (172 + dx, 24 + 25 * i + dy);
        c.fill_rect((rx, ry, rx + 120, ry + 12), FILL);
        c.square(rx + (t % 8) as i32, ry + 2, 8, STROKE);
    }
    c
}

pub fn panel_truth(seed: u32) -> (Rect, Rect) {
    (
        shifted(Scene::Grid2.tiles()[0], seed),
        shifted((164, 14, 316, 166), seed),
    )
}

/// Dark static buttons on an empty background.
pub fn static_buttons(seed: u32) -> Canvas {
    let mut c = Canvas::new();
    for i in 0..4 {
        c.fill_rect(shifted((40 + 60 * i, 145, 88 + 60 * i, 159), seed), FILL);
    }
    c
}

/// Grid-2 whose second tile shows a static circle instead of the moving square.
pub fn static_camera(seed: u32, t: u32) -> Canvas {
    let mut c = Canvas::new();
    let rad = radius(seed);
    for (i, r) in Scene::Grid2.tiles().iter().enumerate() {
        let r = shifted(*r, seed);
        c.tile(r, rad);
        if i == 0 {
            let (x, y) = moving_square(r, seed, i, t);
            c.square(x, y, 10, SQUARE);
        } else {
            c.circle(
                f64::from(r.0 + r.2) / 2.0,
                f64::from(r.1 + r.3) / 2.0,
                8.0,
                STROKE,
            );
        }
    }
    c
}

/// Grid-1 tile without any motion.
pub fn static_tile(seed: u32) -> Canvas {
    let mut c = Canvas::new();
    c.tile(shifted(Scene::Grid1.tiles()[0], seed), radius(seed));
    c
}

/// Two 24x18 boxes whose centre pixel toggles every sample.
pub fn indicators(seed: u32, t: u32) -> Canvas {
    let mut c = Canvas::new();
    for r in [(40, 40, 64, 58), (68, 40, 92, 58)] {
        let r = shifted(r, seed);
        c.tile(r, 0);
        let col = if t.is_multiple_of(2) { STROKE } else { FILL };
        c.set((r.0 + r.2) / 2, (r.1 + r.3) / 2, col);
    }
    c
}

pub fn indicator_rects(seed: u32) -> [Rect; 2] {
    [
        shifted((40, 40, 64, 58), seed),
        shifted((68, 40, 92, 58), seed),
    ]
}

/// Grid-2 until `t=15`, Grid-4 afterwards (same source size).
pub fn switch_scene(seed: u32, t: u32) -> (Canvas, Scene) {
    let scene = if t < 15 { Scene::Grid2 } else { Scene::Grid4 };
    (render(scene, seed, t), scene)
}

/// Grid-1 moved right by 6 px per sample for `t=0..=8`, then still.
pub fn moving_tile(seed: u32, t: u32) -> (Canvas, Rect) {
    let mut c = Canvas::new();
    let (dx, _) = (6 * t.min(8) as i32, 0);
    let r0 = shifted(Scene::Grid1.tiles()[0], seed);
    let r = (r0.0 + dx, r0.1, r0.2 + dx, r0.3);
    c.tile(r, radius(seed));
    let (x, y) = moving_square(r, seed, 0, t);
    c.square(x, y, 10, SQUARE);
    (c, r)
}

// ---- reading results ------------------------------------------------------

pub fn proposals(d: &Detection) -> Vec<&Region> {
    d.regions
        .iter()
        .filter(|r| r.state == RegionState::Propose)
        .collect()
}

/// Region rectangle in 320x180 pixels (exact for these synthetic scenes).
pub fn region_rect(r: &Region) -> Rect {
    let p = r
        .rect
        .to_pixels(W as u32, H as u32)
        .expect("region inside frame");
    (p.left as i32, p.top as i32, p.right as i32, p.bottom as i32)
}

pub fn iou(a: Rect, b: Rect) -> f64 {
    let iw = (a.2.min(b.2) - a.0.max(b.0)).max(0) as i64;
    let ih = (a.3.min(b.3) - a.1.max(b.1)).max(0) as i64;
    let inter = iw * ih;
    let area = |r: Rect| ((r.2 - r.0).max(0) as i64) * ((r.3 - r.1).max(0) as i64);
    let union = area(a) + area(b) - inter;
    if union <= 0 {
        0.0
    } else {
        inter as f64 / union as f64
    }
}

/// One-to-one matching: maximize pairs with IoU >= 0.5, then the IoU sum.
/// Returns `(tp, iou_sum_of_matched)`.
pub fn match_tiles(truth: &[Rect], preds: &[Rect]) -> (usize, f64) {
    fn go(
        truth: &[Rect],
        preds: &[Rect],
        i: usize,
        used: &mut Vec<bool>,
        tp: usize,
        sum: f64,
        best: &mut (usize, f64),
    ) {
        if i == truth.len() {
            if tp > best.0 || (tp == best.0 && sum > best.1) {
                *best = (tp, sum);
            }
            return;
        }
        go(truth, preds, i + 1, used, tp, sum, best);
        for j in 0..preds.len() {
            if used[j] {
                continue;
            }
            let v = iou(truth[i], preds[j]);
            if v >= 0.5 {
                used[j] = true;
                go(truth, preds, i + 1, used, tp + 1, sum + v, best);
                used[j] = false;
            }
        }
    }
    let mut best = (0usize, 0.0f64);
    go(
        truth,
        preds,
        0,
        &mut vec![false; preds.len()],
        0,
        0.0,
        &mut best,
    );
    best
}

// ---- ambiguous-content probes --------------------------------------------

/// How the video inside the tile is divided in `divided_tile`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Divider {
    /// A 1 px full-height line down the middle.
    Line,
    /// The right half is brighter (a door frame like step).
    Step,
}

/// Grid-1 tile whose video has a full-height edge in the middle and motion on both sides.
pub fn divided_tile(seed: u32, t: u32, kind: Divider) -> Canvas {
    let mut c = Canvas::new();
    let r = shifted(Scene::Grid1.tiles()[0], seed);
    c.tile(r, radius(seed));
    let cx = (r.0 + r.2) / 2;
    match kind {
        Divider::Line => c.fill_rect((cx, r.1 + 1, cx + 1, r.3 - 1), STROKE),
        Divider::Step => c.fill_rect((cx, r.1 + 1, r.2 - 1, r.3 - 1), [70, 76, 86]),
    }
    let h = r.3 - r.1;
    let span = (h - 19) as u32;
    c.square(
        r.0 + 10 + ((seed + 3 * t) % 50) as i32,
        r.1 + 5 + ((seed + 2 * t) % span) as i32,
        10,
        SQUARE,
    );
    c.square(
        cx + 10 + ((seed + 5 * t) % 50) as i32,
        r.1 + 5 + ((seed + 3 * t) % span) as i32,
        10,
        SQUARE,
    );
    c
}

/// Outer tile (the truth) holding two bordered inner boxes with moving content.
pub fn nested_boxes(seed: u32, t: u32) -> Canvas {
    let mut c = Canvas::new();
    let r = shifted(Scene::Grid1.tiles()[0], seed);
    c.tile(r, radius(seed));
    for (i, inner) in [(90, 50, 155, 118), (165, 50, 230, 118)]
        .into_iter()
        .enumerate()
    {
        let inner = shifted(inner, seed);
        c.tile(inner, 0);
        let (x, y) = moving_square(inner, seed, i, t);
        c.square(x, y, 10, SQUARE);
    }
    c
}

/// Tile with a pillarboxed 4:3 video (darker, edge to edge in height) and moving content.
pub fn pillarbox(seed: u32, t: u32) -> (Canvas, Rect) {
    let mut c = Canvas::new();
    let r = shifted(Scene::Grid1.tiles()[0], seed);
    c.tile(r, radius(seed));
    let video = (r.0 + 18, r.1 + 1, r.2 - 22, r.3 - 1);
    c.fill_rect(video, [24, 26, 30]);
    let (x, y) = moving_square(video, seed, 0, t);
    c.square(x, y, 10, SQUARE);
    (c, r)
}
