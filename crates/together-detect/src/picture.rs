//! One large picture without rounded corners: a person opened to fill the call
//! area or a popped-out window, with or without bars around the picture.
//!
//! Corners say nothing here, so the evidence is a face in a picture that moves,
//! inside a box whose sides are straight colour edges with plain colour outside
//! (or the window border).

use together_core::RegionRect;

use crate::prep::frame_valid;
use crate::{FaceFinder, FrameRef};

/// Smallest share of the window a picture may have: smaller ones are pictures
/// in a chat, not a call.
const MIN_SHARE: f32 = 0.2;
/// Smallest width of a face in its picture.
const MIN_FACE: f32 = 0.05;
/// Shapes of pictures, from a phone held upright to a wide strip.
const ASPECT: std::ops::RangeInclusive<f32> = 0.45..=2.6;
/// Colour step of an edge, and tolerance of "one colour".
const STEP: u8 = 8;
const PLAIN: u8 = 6;
/// Distance of the points compared to see movement.
const GRID: usize = 8;
/// Edge candidates kept per side.
const LINES: usize = 8;

/// Pixel box, right and bottom exclusive.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Edges {
    l: usize,
    t: usize,
    r: usize,
    b: usize,
}

fn diff(a: [u8; 3], b: [u8; 3]) -> u8 {
    (0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap_or(0)
}

/// The frame read along columns or rows with the same code.
#[derive(Clone, Copy)]
struct Lines<'a> {
    f: FrameRef<'a>,
    rows: bool,
}

impl Lines<'_> {
    /// Number of lines.
    fn len(&self) -> usize {
        (if self.rows {
            self.f.height
        } else {
            self.f.width
        }) as usize
    }

    fn at(&self, line: usize, i: usize) -> [u8; 3] {
        let (x, y) = if self.rows { (i, line) } else { (line, i) };
        let p = y * self.f.stride + x * 4;
        [self.f.bgra[p], self.f.bgra[p + 1], self.f.bgra[p + 2]]
    }

    /// Points of a line between `from` and `to`, without the ends.
    fn points(from: usize, to: usize) -> impl Iterator<Item = usize> + Clone {
        let skip = (to - from) / 20 + 1;
        (from + skip..to.saturating_sub(skip)).step_by(3)
    }

    /// Does the line have one colour?
    fn plain(&self, line: usize, from: usize, to: usize) -> bool {
        let points = Self::points(from, to);
        let median: [u8; 3] = std::array::from_fn(|c| {
            let mut v: Vec<u8> = points.clone().map(|i| self.at(line, i)[c]).collect();
            if v.is_empty() {
                return 0;
            }
            let mid = v.len() / 2;
            *v.select_nth_unstable(mid).1
        });
        let (mut same, mut n) = (0, 0);
        for i in points {
            same += usize::from(diff(self.at(line, i), median) <= PLAIN);
            n += 1;
        }
        n > 0 && same * 100 >= n * 85
    }

    /// Share of the points where the colour changes between two lines.
    fn step(&self, a: usize, b: usize, from: usize, to: usize) -> f32 {
        let (mut hit, mut n) = (0, 0);
        for i in Self::points(from, to) {
            hit += usize::from(diff(self.at(a, i), self.at(b, i)) > STEP);
            n += 1;
        }
        hit as f32 / n.max(1) as f32
    }

    /// Is `at` the first (`low`) or the end line of a picture reaching
    /// `from..to` along the side?
    fn side(&self, at: usize, low: bool, from: usize, to: usize) -> bool {
        let border = if low { at == 0 } else { at == self.len() };
        if border {
            // The picture itself touches the border; a panel or a bar is plain.
            let inside = if low { 1 } else { self.len() - 2 };
            return !self.plain(inside, from, to);
        }
        let Some((inside, outside, far)) = self.around(at, low) else {
            return false;
        };
        self.step(inside, outside, from, to) >= 0.5
            && self.plain(outside, from, to)
            && self.plain(far, from, to)
    }

    /// Lines just inside, just outside and a little further outside of a side.
    fn around(&self, at: usize, low: bool) -> Option<(usize, usize, usize)> {
        if low {
            (at >= 4 && at + 1 < self.len()).then(|| (at + 1, at - 2, at - 4))
        } else {
            (at >= 2 && at + 3 < self.len()).then(|| (at - 2, at + 1, at + 3))
        }
    }

    /// Places a side may be at, going outward from `start`; the border is last.
    fn candidates(&self, start: usize, low: bool, from: usize, to: usize) -> Vec<usize> {
        let mut out: Vec<(usize, f32)> = Vec::new();
        let mut consider = |at: usize| -> bool {
            let Some((inside, outside, _)) = self.around(at, low) else {
                return true;
            };
            let s = self.step(inside, outside, from, to);
            // A face is full of small edges; only the ones with plain colour behind count.
            if s < 0.5 || !self.plain(outside, from, to) {
                return true;
            }
            // Neighbouring lines see the same edge: keep the sharpest one.
            let sharp = {
                let (a, b) = if low { (at, at - 1) } else { (at - 1, at) };
                self.step(a, b, from, to) + s
            };
            match out.last_mut() {
                Some(last) if last.0.abs_diff(at) <= 3 => {
                    if sharp > last.1 {
                        *last = (at, sharp);
                    }
                }
                _ => out.push((at, sharp)),
            }
            out.len() < LINES
        };
        if low {
            (1..=start).rev().all(&mut consider);
        } else {
            (start..self.len()).all(&mut consider);
        }
        let mut at: Vec<usize> = out.into_iter().map(|(at, _)| at).collect();
        at.push(if low { 0 } else { self.len() });
        at
    }
}

/// The smallest picture around `seed`.
fn around(f: FrameRef<'_>, seed: Edges) -> Option<Edges> {
    let (cols, rows) = (Lines { f, rows: false }, Lines { f, rows: true });
    let total = (f.width as usize * f.height as usize) as f32;
    let left = cols.candidates(seed.l, true, seed.t, seed.b);
    let right = cols.candidates(seed.r, false, seed.t, seed.b);
    let top = rows.candidates(seed.t, true, seed.l, seed.r);
    let bottom = rows.candidates(seed.b, false, seed.l, seed.r);
    let mut boxes: Vec<(usize, Edges)> = Vec::new();
    for &l in &left {
        for &r in &right {
            for &t in &top {
                for &b in &bottom {
                    let (w, h) = (r - l, b - t);
                    let big = (w * h) as f32 >= MIN_SHARE * total;
                    let face = (seed.r - seed.l) as f32 >= MIN_FACE * w as f32;
                    if big && face && ASPECT.contains(&(w as f32 / h as f32)) {
                        boxes.push((w * h, Edges { l, t, r, b }));
                    }
                }
            }
        }
    }
    boxes.sort_by_key(|(area, _)| *area);
    boxes.into_iter().map(|(_, e)| e).find(|e| {
        cols.side(e.l, true, e.t, e.b)
            && cols.side(e.r, false, e.t, e.b)
            && rows.side(e.t, true, e.l, e.r)
            && rows.side(e.b, false, e.l, e.r)
    })
}

/// Finds large pictures. Remembers a coarse copy of the last frame to see what
/// moves, nothing else.
#[derive(Default)]
pub struct PictureFinder {
    last: Vec<[u8; 3]>,
    size: (u32, u32),
    half: Vec<u8>,
}

impl PictureFinder {
    /// New finder; the first look never finds anything, as nothing moved yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Pictures of people in this frame. `faces` is lent for the search.
    pub fn find(&mut self, f: FrameRef<'_>, faces: &mut FaceFinder) -> Vec<RegionRect> {
        if f.width < 64 || f.height < 64 || !frame_valid(&f) {
            self.last.clear();
            return Vec::new();
        }
        let (w, h) = (f.width as usize, f.height as usize);
        let px = Lines { f, rows: true };
        let now: Vec<[u8; 3]> = (0..h / GRID)
            .flat_map(|y| (0..w / GRID).map(move |x| (x * GRID + GRID / 2, y * GRID + GRID / 2)))
            .map(|(x, y)| px.at(y, x))
            .collect();
        let before = std::mem::replace(&mut self.last, now);
        if before.len() != self.last.len() || self.size != (f.width, f.height) {
            self.size = (f.width, f.height);
            return Vec::new();
        }
        let moved: Vec<bool> = before
            .iter()
            .zip(&self.last)
            .map(|(a, b)| diff(*a, *b) > 4)
            .collect();
        if moved.iter().filter(|m| **m).count() < 8 {
            return Vec::new();
        }
        // A face that fills a window is large: half the size is plenty.
        let (hw, hh) = (w / 2, h / 2);
        self.half.clear();
        self.half.reserve(hw * hh * 4);
        for y in 0..hh {
            for x in 0..hw {
                let p = |dx, dy| px.at(y * 2 + dy, x * 2 + dx);
                let four = [p(0, 0), p(1, 0), p(0, 1), p(1, 1)];
                for c in 0..3 {
                    let sum: u32 = four.iter().map(|p| u32::from(p[c])).sum();
                    self.half.push((sum / 4) as u8);
                }
                self.half.push(255);
            }
        }
        let mut out: Vec<Edges> = Vec::new();
        for face in faces.find(&self.half, hw as u32, hh as u32, hw * 4) {
            let b = face.bbox;
            let clip = |v: f32, max: usize| (v * 2.0).clamp(0.0, max as f32) as usize;
            let seed = Edges {
                l: clip(b.x, w),
                t: clip(b.y, h),
                r: clip(b.x + b.width, w),
                b: clip(b.y + b.height, h),
            };
            if seed.r < seed.l + 12 || seed.b < seed.t + 12 {
                continue;
            }
            let known =
                |e: &Edges| seed.l >= e.l && seed.r <= e.r && seed.t >= e.t && seed.b <= e.b;
            if out.iter().any(known) {
                continue;
            }
            let Some(e) = around(f, seed) else { continue };
            let alive = moved.iter().enumerate().filter(|(i, m)| {
                let (x, y) = (i % (w / GRID) * GRID, i / (w / GRID) * GRID);
                **m && (e.l..e.r).contains(&x) && (e.t..e.b).contains(&y)
            });
            if alive.count() >= 8 && !out.contains(&e) {
                out.push(e);
            }
        }
        out.into_iter()
            .filter_map(|e| {
                let (w, h) = (w as f32, h as f32);
                let size = ((e.r - e.l) as f32 / w, (e.b - e.t) as f32 / h);
                RegionRect::new(e.l as f32 / w, e.t as f32 / h, size.0, size.1).ok()
            })
            .collect()
    }
}
