//! Camera tiles from one frame, without history.
//!
//! The call area has a flat background. For each plausible background colour
//! the other pixels are grouped into connected components; a component is a
//! tile when its box has rounded corners, four supported sides, a camera-like
//! shape and a minimum size. When in doubt the tile is left out.

use together_core::RegionRect;

use crate::prep::frame_valid;
use crate::FrameRef;

/// A pixel within this distance (largest channel difference) is background.
const BG_TOL: u8 = 4;
/// Tolerance of "same colour" inside a camera-off tile.
const FLAT_TOL: u8 = 6;
/// Background colours tried, and the smallest share of the frame each needs.
const BG_TRIES: usize = 4;
const BG_SHARE: f32 = 0.03;
/// Frame sides outside this range are not analysed.
const MIN_FRAME: usize = 64;
const MAX_FRAME: usize = 8192;
/// Camera tile shapes, about 1:1 to 2.1:1.
const ASPECT: std::ops::RangeInclusive<f32> = 0.93..=2.15;

/// One camera tile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    /// Place in the frame, normalized.
    pub region: RegionRect,
    /// Heuristic quality in `0..=1`; ranks tiles, not a probability.
    pub confidence: f32,
    /// Flat colour with at most a round avatar: nothing to look for inside.
    pub camera_off: bool,
}

/// Pixel box, right and bottom exclusive.
#[derive(Clone, Copy)]
struct Bx {
    l: usize,
    t: usize,
    r: usize,
    b: usize,
}

impl Bx {
    fn w(&self) -> usize {
        self.r - self.l
    }

    fn h(&self) -> usize {
        self.b - self.t
    }

    fn area(&self) -> usize {
        self.w() * self.h()
    }

    /// Share of `self` covered by `o`.
    fn inside(&self, o: &Bx) -> f32 {
        let w = self.r.min(o.r).saturating_sub(self.l.max(o.l));
        let h = self.b.min(o.b).saturating_sub(self.t.max(o.t));
        (w * h) as f32 / self.area() as f32
    }
}

#[derive(Clone, Copy)]
struct Found {
    bx: Bx,
    confidence: f32,
}

fn pixel(f: &FrameRef<'_>, x: usize, y: usize) -> [u8; 3] {
    let i = y * f.stride + x * 4;
    [f.bgra[i], f.bgra[i + 1], f.bgra[i + 2]]
}

fn diff(a: [u8; 3], b: [u8; 3]) -> u8 {
    a[0].abs_diff(b[0])
        .max(a[1].abs_diff(b[1]))
        .max(a[2].abs_diff(b[2]))
}

fn bin(p: [u8; 3]) -> usize {
    (usize::from(p[0] >> 3) << 10) | (usize::from(p[1] >> 3) << 5) | usize::from(p[2] >> 3)
}

/// Most frequent colour of the sampled pixels of `bx`, and its share.
fn frequent_colours(f: &FrameRef<'_>, bx: Bx, step: usize, limit: usize) -> Vec<([u8; 3], f32)> {
    let mut count = vec![0u32; 1 << 15];
    let mut sum = vec![[0u64; 3]; 1 << 15];
    let mut total = 0u32;
    for y in (bx.t..bx.b).step_by(step) {
        for x in (bx.l..bx.r).step_by(step) {
            let p = pixel(f, x, y);
            let k = bin(p);
            count[k] += 1;
            total += 1;
            for c in 0..3 {
                sum[k][c] += u64::from(p[c]);
            }
        }
    }
    let mut bins: Vec<usize> = (0..count.len()).filter(|&k| count[k] > 0).collect();
    bins.sort_by_key(|&k| std::cmp::Reverse(count[k]));
    bins.iter()
        .take(limit)
        .map(|&k| {
            let n = u64::from(count[k]);
            let mean = sum[k].map(|s| ((s + n / 2) / n) as u8);
            (mean, count[k] as f32 / total.max(1) as f32)
        })
        .collect()
}

/// Buffers reused between background candidates.
struct Scratch {
    /// Distance from the background colour.
    dist: Vec<u8>,
    /// Component of each foreground pixel, 0 on the background.
    label: Vec<u32>,
    /// Horizontal foreground runs `(row, start, end)`.
    runs: Vec<(u32, u32, u32)>,
    /// Union-find parent of each run.
    parent: Vec<u32>,
}

fn root(parent: &mut [u32], mut i: usize) -> usize {
    while parent[i] as usize != i {
        parent[i] = parent[parent[i] as usize];
        i = parent[i] as usize;
    }
    i
}

/// Boxes of the 4-connected non-background components, found run by run.
fn components(s: &mut Scratch, w: usize, h: usize) -> Vec<(u32, Bx)> {
    s.runs.clear();
    s.parent.clear();
    let mut above = 0..0;
    for y in 0..h {
        let row = &s.dist[y * w..(y + 1) * w];
        let first = s.runs.len();
        let mut x = 0;
        let mut up = above.start;
        while x < w {
            if row[x] <= BG_TOL {
                x += 1;
                continue;
            }
            let start = x;
            while x < w && row[x] > BG_TOL {
                x += 1;
            }
            let id = s.runs.len();
            s.runs.push((y as u32, start as u32, x as u32));
            s.parent.push(id as u32);
            while up < above.end && (s.runs[up].2 as usize) <= start {
                up += 1;
            }
            let mut j = up;
            while j < above.end && (s.runs[j].1 as usize) < x {
                let (a, b) = (root(&mut s.parent, j), root(&mut s.parent, id));
                s.parent[a.max(b)] = a.min(b) as u32;
                j += 1;
            }
        }
        above = first..s.runs.len();
    }
    s.label.clear();
    s.label.resize(w * h, 0);
    let mut boxes: Vec<(u32, Bx)> = Vec::new();
    let mut slot = vec![0u32; s.runs.len()];
    for i in 0..s.runs.len() {
        let (y, l, r) = s.runs[i];
        let (y, l, r) = (y as usize, l as usize, r as usize);
        // A root is the smallest run of its component, so it comes first.
        let top = root(&mut s.parent, i);
        if top == i {
            boxes.push((
                boxes.len() as u32 + 1,
                Bx {
                    l,
                    t: y,
                    r,
                    b: y + 1,
                },
            ));
            slot[i] = boxes.len() as u32;
        }
        let id = slot[top];
        let bx = &mut boxes[id as usize - 1].1;
        bx.l = bx.l.min(l);
        bx.r = bx.r.max(r);
        bx.b = y + 1;
        s.label[y * w + l..y * w + r].fill(id);
    }
    boxes
}

/// Drop an outer line that is less than half covered (scaling blur), so that
/// edges land within half a pixel.
fn trim(s: &Scratch, w: usize, mut bx: Bx) -> Bx {
    let mean = |x0: usize, x1: usize, y0: usize, y1: usize| -> f32 {
        let mut sum = 0u64;
        for y in y0..y1 {
            sum += s.dist[y * w + x0..y * w + x1]
                .iter()
                .map(|&v| u64::from(v))
                .sum::<u64>();
        }
        sum as f32 / ((x1 - x0) * (y1 - y0)) as f32
    };
    let (mx, my) = (bx.w() / 4, bx.h() / 4);
    let (x0, x1, y0, y1) = (bx.l + mx, bx.r - mx, bx.t + my, bx.b - my);
    let weak = |edge: f32, inner: f32| edge < 0.5 * inner;
    let l = weak(
        mean(bx.l, bx.l + 1, y0, y1),
        mean(bx.l + 1, bx.l + 2, y0, y1),
    );
    let r = weak(
        mean(bx.r - 1, bx.r, y0, y1),
        mean(bx.r - 2, bx.r - 1, y0, y1),
    );
    let t = weak(
        mean(x0, x1, bx.t, bx.t + 1),
        mean(x0, x1, bx.t + 1, bx.t + 2),
    );
    let b = weak(
        mean(x0, x1, bx.b - 1, bx.b),
        mean(x0, x1, bx.b - 2, bx.b - 1),
    );
    bx.l += usize::from(l);
    bx.r -= usize::from(r);
    bx.t += usize::from(t);
    bx.b -= usize::from(b);
    bx
}

/// Judge one component; `None` when it is not a tile.
fn judge(s: &Scratch, w: usize, id: u32, bx: Bx) -> Option<Found> {
    let bx = trim(s, w, bx);
    let aspect = bx.w() as f32 / bx.h() as f32;
    if !ASPECT.contains(&aspect) {
        return None;
    }
    let own = |x: usize, y: usize| s.label[y * w + x] == id;
    let bg = |x: usize, y: usize| s.dist[y * w + x] <= BG_TOL;
    // Rounded corners: each corner pixel of the box is background, or far less
    // covered than the two edges meeting there (a blurred square corner keeps
    // at least half of the weaker edge).
    let (x1, y1) = (bx.r - 1, bx.b - 1);
    let edge = |x: usize, y: usize, dx: usize, dy: usize| -> u32 {
        // Mean distance over the middle half of an edge starting at `(x, y)`.
        let len = if dx == 1 { bx.w() } else { bx.h() };
        let sum: u32 = (len / 4..len - len / 4)
            .map(|i| u32::from(s.dist[(y + i * dy) * w + x + i * dx]))
            .sum();
        sum / (len - 2 * (len / 4)) as u32
    };
    let (top, bottom) = (edge(bx.l, bx.t, 1, 0), edge(bx.l, y1, 1, 0));
    let (left, right) = (edge(bx.l, bx.t, 0, 1), edge(x1, bx.t, 0, 1));
    let corners = [
        (bx.l, bx.t, top.min(left)),
        (x1, bx.t, top.min(right)),
        (bx.l, y1, bottom.min(left)),
        (x1, y1, bottom.min(right)),
    ];
    if !corners
        .iter()
        .all(|&(x, y, weaker)| bg(x, y) || u32::from(s.dist[y * w + x]) * 100 < weaker * 45)
    {
        return None;
    }
    // ...but only slightly rounded: a disc or a pill is background here too.
    let inset = (bx.h() * 12 / 100).max(3);
    let filled = [
        (bx.l + inset, bx.t + inset),
        (x1 - inset, bx.t + inset),
        (bx.l + inset, y1 - inset),
        (x1 - inset, y1 - inset),
    ]
    .iter()
    .filter(|&&(cx, cy)| (cy - 1..=cy + 1).any(|y| (cx - 1..=cx + 1).any(|x| own(x, y))))
    .count();
    if filled < 2 {
        return None;
    }
    // Sides: how much of each edge (corners excluded) the component reaches.
    let skip = |len: usize| (len * 15 / 100).min(32);
    let (sx, sy) = (skip(bx.w()), skip(bx.h()));
    let across = |rows: [usize; 2]| -> f32 {
        let hit = (bx.l + sx..bx.r - sx)
            .filter(|&x| rows.iter().any(|&y| own(x, y)))
            .count();
        hit as f32 / (bx.w() - 2 * sx) as f32
    };
    let along = |cols: [usize; 2]| -> f32 {
        let hit = (bx.t + sy..bx.b - sy)
            .filter(|&y| cols.iter().any(|&x| own(x, y)))
            .count();
        hit as f32 / (bx.h() - 2 * sy) as f32
    };
    let sides = [
        across([bx.t, bx.t + 1]),
        across([y1, y1 - 1]),
        along([bx.l, bx.l + 1]),
        along([x1, x1 - 1]),
    ];
    let worst = sides.iter().copied().fold(1.0, f32::min);
    let mean = sides.iter().sum::<f32>() / 4.0;
    if worst < 0.3 || mean < 0.6 {
        return None;
    }
    Some(Found {
        bx,
        confidence: 0.4 + 0.45 * mean,
    })
}

/// Tiles seen against one background colour.
/// `strict` tells a dark camera from a black page: any other colour counts.
fn tiles_on(f: &FrameRef<'_>, colour: [u8; 3], strict: bool, s: &mut Scratch) -> Vec<Found> {
    let gain = if strict { BG_TOL + 1 } else { 1 };
    let (w, h) = (f.width as usize, f.height as usize);
    s.dist.clear();
    for y in 0..h {
        let row = &f.bgra[y * f.stride..y * f.stride + w * 4];
        let (pixels, _) = row.as_chunks::<4>();
        s.dist.extend(
            pixels
                .iter()
                .map(|&[b, g, r, _]| diff([b, g, r], colour).saturating_mul(gain)),
        );
    }
    tiles_in(s, w, h)
}

/// Neighbouring pixels of a colour gradient differ by no more than this.
const SMOOTH: u8 = 2;

/// Tiles in front of a background whose colour changes slowly (colour themes).
fn tiles_on_gradient(f: &FrameRef<'_>, s: &mut Scratch) -> Vec<Found> {
    let (w, h) = (f.width as usize, f.height as usize);
    // Smooth runs of pixels, joined with the runs above them.
    s.runs.clear();
    s.parent.clear();
    s.label.clear();
    s.label.resize(w * h, 0);
    for y in 0..h {
        let mut start = 0;
        for x in 1..=w {
            if x < w && diff(pixel(f, x, y), pixel(f, x - 1, y)) <= SMOOTH {
                continue;
            }
            let id = s.runs.len();
            s.runs.push((y as u32, start as u32, x as u32));
            s.parent.push(id as u32);
            s.label[y * w + start..y * w + x].fill(id as u32);
            let mut last = u32::MAX;
            for i in start..x {
                if y > 0 && s.label[(y - 1) * w + i] != last {
                    let up = s.label[(y - 1) * w + i];
                    if diff(pixel(f, i, y), pixel(f, i, y - 1)) <= SMOOTH {
                        last = up;
                        let (a, b) = (root(&mut s.parent, up as usize), root(&mut s.parent, id));
                        s.parent[a.max(b)] = a.min(b) as u32;
                    }
                }
            }
            start = x;
        }
    }
    let mut size = vec![0usize; s.runs.len()];
    for i in 0..s.runs.len() {
        size[root(&mut s.parent, i)] += (s.runs[i].2 - s.runs[i].1) as usize;
    }
    let mut large: Vec<usize> = (0..size.len()).filter(|&i| size[i] * 20 >= w * h).collect();
    large.sort_by_key(|&i| std::cmp::Reverse(size[i]));
    large.truncate(BG_TRIES);
    let home: Vec<u32> = (0..s.runs.len())
        .map(|i| root(&mut s.parent, i) as u32)
        .collect();
    let back: Vec<u32> = s.label.iter().map(|&run| home[run as usize]).collect();
    let mut best = Vec::new();
    for ground in large {
        s.dist.clear();
        for y in 0..h {
            // The background next to a pixel stands for the colour behind it.
            let first = (0..w).find(|&x| back[y * w + x] == ground as u32);
            let mut behind = first.map(|x| pixel(f, x, y));
            for x in 0..w {
                let p = pixel(f, x, y);
                if back[y * w + x] == ground as u32 {
                    behind = Some(p);
                    s.dist.push(0);
                } else {
                    let d = behind.map_or(u8::MAX, |b| diff(p, b));
                    s.dist.push(d.max(BG_TOL + 1));
                }
            }
        }
        let found = tiles_in(s, w, h);
        if better(&found, &best) {
            best = found;
        }
    }
    best
}

/// Tiles in the distances of `s`, containers and contents resolved.
fn tiles_in(s: &mut Scratch, w: usize, h: usize) -> Vec<Found> {
    let (min_w, min_h) = ((w * 7 / 100).max(56), (w * 7 / 200).max(30));
    let mut found: Vec<Found> = components(s, w, h)
        .into_iter()
        // Panels and bars reach the window border; tiles do not.
        .filter(|(_, b)| b.l > 0 && b.t > 0 && b.r < w && b.b < h)
        .filter(|(_, b)| b.w() >= min_w && b.h() >= min_h)
        .filter_map(|(id, b)| judge(s, w, id, b))
        .collect();
    // Something inside a tile (an outline gap, a shared screen) is not a tile.
    found.sort_by_key(|t| std::cmp::Reverse(t.bx.area()));
    let mut out: Vec<Found> = Vec::new();
    for t in found {
        if out.iter().all(|o| t.bx.inside(&o.bx) < 0.9) {
            out.push(t);
        }
    }
    out
}

/// Is `inner` a set of tiles lying inside the boxes of `outer`, covering a
/// good part of them? Then `outer` is a container panel, not the tiles.
fn nested(inner: &[Found], outer: &[Found]) -> bool {
    let area = |v: &[Found]| v.iter().map(|t| t.bx.area()).sum::<usize>();
    !inner.is_empty()
        && inner
            .iter()
            .all(|i| outer.iter().any(|o| i.bx.inside(&o.bx) > 0.95))
        && area(inner) * 4 >= area(outer)
        && area(inner) * 10 < area(outer) * 9
}

fn better(new: &[Found], old: &[Found]) -> bool {
    let area = |v: &[Found]| v.iter().map(|t| t.bx.area()).sum::<usize>();
    if nested(new, old) {
        return true;
    }
    if nested(old, new) {
        return false;
    }
    (new.len(), area(new)) > (old.len(), area(old))
}

fn camera_off(f: &FrameRef<'_>, bx: Bx) -> bool {
    let inset = (bx.h() / 24).max(4);
    let inner = Bx {
        l: bx.l + inset,
        t: bx.t + inset,
        r: bx.r - inset,
        b: bx.b - inset,
    };
    // Ignore the central avatar disc and the name label at the bottom left.
    let (cx, cy) = ((bx.l + bx.r) as f32 / 2.0, (bx.t + bx.b) as f32 / 2.0);
    let radius = bx.h() as f32 * 0.34;
    let (label_x, label_y) = (bx.l + bx.w() * 2 / 5, bx.b - bx.h() / 5);
    let (mut flat, mut grain, mut total) = (0u32, 0u32, 0u32);
    for y in (inner.t..inner.b).step_by(2) {
        // Call applications shade the tile from top to bottom, so every row is
        // compared with its own right end, where there is no avatar or name.
        let mut end: Vec<[u8; 3]> = (bx.l + bx.w() * 3 / 4..inner.r)
            .map(|x| pixel(f, x, y))
            .collect();
        let mid = end.len() / 2;
        let colour = *end.select_nth_unstable(mid).1;
        for x in (inner.l..inner.r).step_by(2) {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            if dx * dx + dy * dy <= radius * radius || (x < label_x && y >= label_y) {
                continue;
            }
            total += 1;
            let d = diff(pixel(f, x, y), colour);
            flat += u32::from(d <= FLAT_TOL);
            grain += u32::from((1..=FLAT_TOL).contains(&d));
        }
    }
    // Drawn areas are clean; noise means a camera, if only in a dark room.
    total > 0 && flat as f32 >= 0.94 * total as f32 && grain * 5 < total
}

/// Is this a camera in a dark room on a black page? Its edges are invisible, but
/// a camera is never as clean as the page: noise lifts many pixels a little.
fn dark_picture(f: &FrameRef<'_>, bx: Bx) -> bool {
    let (w, h) = (f.width as usize, f.height as usize);
    if bx.l < 3 || bx.t < 3 || bx.r + 3 > w || bx.b + 3 > h {
        return false;
    }
    let ground = pixel(f, bx.l - 3, bx.t - 3);
    let (mut dark, mut grain, mut n) = (0, 0, 0);
    for y in (bx.t..bx.b).step_by(2) {
        for x in (bx.l..bx.r).step_by(2) {
            let d = diff(pixel(f, x, y), ground);
            dark += usize::from(d <= 24);
            grain += usize::from((1..=24).contains(&d));
            n += 1;
        }
    }
    *ground.iter().max().unwrap_or(&255) <= 24 && dark * 10 >= n * 5 && grain * 20 >= n
}

/// Is there still a picture at `region`, where one was found before? Tolerates
/// call controls, tooltips and menus over a part of its edge, which
/// [`find_tiles`] does not. `None` once the picture is gone.
pub fn tile_at(frame: FrameRef<'_>, region: RegionRect) -> Option<Tile> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let range = MIN_FRAME..=MAX_FRAME;
    if !range.contains(&w) || !range.contains(&h) || !frame_valid(&frame) {
        return None;
    }
    let px = |v: f32, max: usize| ((v * max as f32).round() as usize).min(max);
    let bx = Bx {
        l: px(region.x, w),
        t: px(region.y, h),
        r: px(region.x + region.w, w),
        b: px(region.y + region.h, h),
    };
    if bx.r < bx.l + 30 || bx.b < bx.t + 30 {
        return None;
    }
    // Along each side: plain colour outside, another colour inside. A side at
    // the window border has no outside and says nothing.
    let side = |column: bool, outside: Option<usize>, inside: usize| -> Option<f32> {
        let outside = outside?;
        let at = |line: usize, i: usize| {
            if column {
                pixel(&frame, line, i)
            } else {
                pixel(&frame, i, line)
            }
        };
        let (from, to) = if column { (bx.t, bx.b) } else { (bx.l, bx.r) };
        let skip = ((to - from) * 15 / 100).min(32);
        let (mut hit, mut n) = (0, 0);
        for i in (from + skip..to - skip).step_by(2) {
            let o = at(outside, i);
            let edge = diff(o, at(inside, i)) > BG_TOL && diff(o, at(outside, i + 1)) <= SMOOTH;
            hit += usize::from(edge);
            n += 1;
        }
        Some(hit as f32 / n.max(1) as f32)
    };
    let beyond = |v: usize, max: usize| (v + 2 < max).then_some(v + 2);
    let sides = [
        side(true, bx.l.checked_sub(3), bx.l + 2),
        side(true, beyond(bx.r, w), bx.r - 3),
        side(false, bx.t.checked_sub(3), bx.t + 2),
        side(false, beyond(bx.b, h), bx.b - 3),
    ];
    let known: Vec<f32> = sides.into_iter().flatten().collect();
    // A menu may hide one side completely, but not two.
    let good = known.iter().filter(|s| **s >= 0.5).count();
    if good * 4 < known.len() * 3 && !dark_picture(&frame, bx) {
        return None;
    }
    Some(Tile {
        region,
        confidence: 0.5,
        camera_off: camera_off(&frame, bx),
    })
}

/// Find the camera tiles of one frame, sorted top to bottom, then left to
/// right. Works at the frame's own resolution. Malformed or tiny frames give
/// an empty list; an empty list means "mark the tiles by hand".
pub fn find_tiles(frame: FrameRef<'_>) -> Vec<Tile> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let range = MIN_FRAME..=MAX_FRAME;
    if !range.contains(&w) || !range.contains(&h) || !frame_valid(&frame) {
        return Vec::new();
    }
    let all = Bx {
        l: 0,
        t: 0,
        r: w,
        b: h,
    };
    let mut s = Scratch {
        dist: Vec::with_capacity(w * h),
        label: Vec::new(),
        runs: Vec::new(),
        parent: Vec::new(),
    };
    let mut best: Vec<Found> = Vec::new();
    let mut tried: Vec<[u8; 3]> = Vec::new();
    for (colour, share) in frequent_colours(&frame, all, 3, BG_TRIES * 2) {
        if share < BG_SHARE || tried.len() == BG_TRIES {
            break;
        }
        if tried.iter().any(|&t| diff(t, colour) <= BG_TOL) {
            continue;
        }
        tried.push(colour);
        let found = tiles_on(&frame, colour, false, &mut s);
        if better(&found, &best) {
            best = found;
        }
    }

    if best.is_empty() {
        if let Some(&ground) = tried.first() {
            best = tiles_on(&frame, ground, true, &mut s);
        }
    }
    if best.is_empty() {
        best = tiles_on_gradient(&frame, &mut s);
    }

    // Grid consistency: tiles usually have a same-size peer. A small odd one
    // out that is not 16:9 is more likely a widget than a camera.
    let same = |a: &Bx, b: &Bx| {
        a.w().abs_diff(b.w()) <= 2 + a.w() / 25 && a.h().abs_diff(b.h()) <= 2 + a.h() / 25
    };
    let largest = best.iter().map(|t| t.bx.area()).max().unwrap_or(0);
    let boxes: Vec<Bx> = best.iter().map(|t| t.bx).collect();
    best.retain_mut(|t| {
        let peer = boxes.iter().filter(|b| same(&t.bx, b)).count() > 1;
        let wide = (1.6..=1.95).contains(&(t.bx.w() as f32 / t.bx.h() as f32));
        t.confidence += if peer { 0.1 } else { 0.0 } + if wide { 0.05 } else { 0.0 };
        peer || wide || t.bx.area() * 4 >= largest
    });
    // Reading order: rows by vertical centre, then left to right.
    best.sort_by_key(|t| t.bx.t);
    let mut row = 0;
    let mut row_bottom = 0;
    let mut keyed: Vec<(usize, Found)> = best
        .into_iter()
        .map(|t| {
            if (t.bx.t + t.bx.b) / 2 >= row_bottom {
                row += 1;
                row_bottom = t.bx.b;
            }
            (row, t)
        })
        .collect();
    keyed.sort_by_key(|(row, t)| (*row, t.bx.l));
    keyed
        .into_iter()
        .filter_map(|(_, t)| {
            let region = RegionRect::new(
                t.bx.l as f32 / w as f32,
                t.bx.t as f32 / h as f32,
                t.bx.w() as f32 / w as f32,
                t.bx.h() as f32 / h as f32,
            )
            .ok()?;
            Some(Tile {
                region,
                confidence: t.confidence.min(1.0),
                camera_off: camera_off(&frame, t.bx),
            })
        })
        .collect()
}
