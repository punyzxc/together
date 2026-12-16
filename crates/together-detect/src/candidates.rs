//! Edge map, line bands, rectangle candidates and perimeter coverage (R-05 step 2).

use crate::geom::IRect;

/// Pixel has `|Gx|+|Gy|>=64`.
pub(crate) const EDGE: u8 = 1;
/// Edge pixel with `|Gy|>=|Gx|` (fits a horizontal side).
pub(crate) const HORZ: u8 = 2;
/// Edge pixel with `|Gx|>=|Gy|` (fits a vertical side).
pub(crate) const VERT: u8 = 4;

const EDGE_THRESHOLD: i32 = 64;
const MIN_SEG: usize = 16;
const MAX_BANDS: usize = 32;
const CLOSE_GAP: usize = 2;
const END_TOL: i32 = 8;
const SNAP_TOL: i32 = 10;
const MAX_ROUGH: usize = 2048;
const MAX_VERIFY: usize = 384;
const MIN_W: i32 = 24;
const MIN_H: i32 = 18;
const MAX_KEEP: usize = 32;
const NMS_IOU: f32 = 0.85;
const SIDE_MIN: f32 = 0.5;
/// Shortest uncovered run inside a side that counts as a gutter between tiles.
const GUTTER_MIN: i32 = 2;
/// Coverage slack within which the smallest corner radius is used for the gutter test.
const RADIUS_SLACK: f32 = 0.03;

/// A rectangle that passed the geometric filters, with its perimeter coverage.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Candidate {
    pub rect: IRect,
    /// Share of the perimeter covered by edges (feature `E`).
    pub e: f32,
}

/// Sobel 3x3 flags for every pixel; the one-pixel image border stays 0.
pub(crate) fn sobel_flags(y: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut f = vec![0u8; w * h];
    if w < 3 || h < 3 {
        return f;
    }
    for yy in 1..h - 1 {
        let (r0, r1, r2) = ((yy - 1) * w, yy * w, (yy + 1) * w);
        for xx in 1..w - 1 {
            let p = |i: usize| i32::from(y[i]);
            let (tl, tc, tr) = (p(r0 + xx - 1), p(r0 + xx), p(r0 + xx + 1));
            let (ml, mr) = (p(r1 + xx - 1), p(r1 + xx + 1));
            let (bl, bc, br) = (p(r2 + xx - 1), p(r2 + xx), p(r2 + xx + 1));
            let gx = (tr + 2 * mr + br) - (tl + 2 * ml + bl);
            let gy = (bl + 2 * bc + br) - (tl + 2 * tc + tr);
            let (ax, ay) = (gx.abs(), gy.abs());
            if ax + ay >= EDGE_THRESHOLD {
                let mut v = EDGE;
                if ay >= ax {
                    v |= HORZ;
                }
                if ax >= ay {
                    v |= VERT;
                }
                f[r1 + xx] = v;
            }
        }
    }
    f
}

/// A straight edge band: `a..=b` across, `s..e` along.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Band {
    pub a: i32,
    pub b: i32,
    pub s: i32,
    pub e: i32,
}

impl Band {
    fn len(&self) -> i32 {
        self.e - self.s
    }

    /// Position when the band is the top/left side of a rectangle.
    fn lo_pos(&self) -> i32 {
        (self.a + 1).min(self.b)
    }

    /// Exclusive position when the band is the bottom/right side.
    fn hi_pos(&self) -> i32 {
        self.b.max(self.a + 1)
    }
}

/// Runs of flagged pixels (gaps up to 2 closed along the run) of at least
/// 16 px, merged across neighbouring rows (columns) into bands.
fn extract_bands(
    flags: &[u8],
    w: usize,
    h: usize,
    bit: u8,
    horizontal: bool,
    gap: usize,
) -> Vec<Band> {
    let (na, nl) = if horizontal { (h, w) } else { (w, h) };
    let idx = |a: usize, l: usize| if horizontal { a * w + l } else { l * w + a };
    let mut bands: Vec<Band> = Vec::new();
    let mut prev: Vec<usize> = Vec::new();
    for a in 0..na {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut start: Option<usize> = None;
        let mut last = 0usize;
        for l in 0..nl {
            if flags[idx(a, l)] & bit == 0 {
                continue;
            }
            match start {
                Some(_) if l - last <= gap + 1 => last = l,
                Some(s) => {
                    runs.push((s, last + 1));
                    start = Some(l);
                    last = l;
                }
                None => {
                    start = Some(l);
                    last = l;
                }
            }
        }
        if let Some(s) = start {
            runs.push((s, last + 1));
        }
        let mut cur: Vec<usize> = Vec::new();
        for (s, e) in runs {
            if e - s < MIN_SEG {
                continue;
            }
            let (s, e) = (s as i32, e as i32);
            let mut best: Option<(i32, usize)> = None;
            for &bi in &prev {
                let b = &bands[bi];
                let ov = e.min(b.e) - s.max(b.s);
                if b.b == a as i32 - 1
                    && ov * 2 >= (e - s).min(b.len())
                    && best.is_none_or(|(o, _)| ov > o)
                {
                    best = Some((ov, bi));
                }
            }
            let hit = best.map(|h| h.1);
            match hit {
                Some(bi) => {
                    let b = &mut bands[bi];
                    b.b = a as i32;
                    b.s = b.s.min(s);
                    b.e = b.e.max(e);
                    cur.push(bi);
                }
                None => {
                    bands.push(Band {
                        a: a as i32,
                        b: a as i32,
                        s,
                        e,
                    });
                    cur.push(bands.len() - 1);
                }
            }
        }
        prev = cur;
    }
    bands.sort_by_key(|b| (-b.len(), b.a, b.s));
    bands.truncate(MAX_BANDS);
    bands
}

/// Bounding boxes (inclusive) of 8-connected edge components.
fn components(flags: &[u8], w: usize, h: usize) -> Vec<(i32, i32, i32, i32)> {
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    for start in 0..w * h {
        if flags[start] & EDGE == 0 || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        while let Some(i) = stack.pop() {
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(y);
            y1 = y1.max(y);
            for dy in -1..=1i32 {
                for dx in -1..=1i32 {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                        continue;
                    }
                    let ni = ny as usize * w + nx as usize;
                    if flags[ni] & EDGE != 0 && !seen[ni] {
                        seen[ni] = true;
                        stack.push(ni);
                    }
                }
            }
        }
        out.push((x0, y0, x1, y1));
    }
    out
}

/// Nearest band side position within the snap tolerance whose along-extent
/// covers at least half of `a0..a1`.
fn best_pos(bands: &[Band], target: i32, lo: bool, a0: i32, a1: i32) -> Option<i32> {
    let mut best: Option<(i32, i32, i32)> = None;
    for b in bands {
        let pos = if lo { b.lo_pos() } else { b.hi_pos() };
        let d = (pos - target).abs();
        if d > SNAP_TOL {
            continue;
        }
        let ov = b.e.min(a1) - b.s.max(a0);
        if ov * 2 < a1 - a0 {
            continue;
        }
        let key = (d, -ov, pos);
        if best.is_none_or(|k| key < k) {
            best = Some(key);
        }
    }
    best.map(|k| k.2)
}

fn snap(rect: IRect, hb: &[Band], vb: &[Band]) -> IRect {
    let mut r = rect;
    for _ in 0..2 {
        r.t = best_pos(hb, r.t, true, r.l, r.r).unwrap_or(r.t);
        r.b = best_pos(hb, r.b, false, r.l, r.r).unwrap_or(r.b);
        r.l = best_pos(vb, r.l, true, r.t, r.b).unwrap_or(r.l);
        r.r = best_pos(vb, r.r, false, r.t, r.b).unwrap_or(r.r);
    }
    r
}

fn has_flag(flags: &[u8], w: usize, h: usize, x: i32, y: i32, bit: u8) -> bool {
    x >= 0
        && y >= 0
        && (x as usize) < w
        && (y as usize) < h
        && flags[y as usize * w + x as usize] & bit != 0
}

/// Edge pixel at the point or at one of its four direct neighbours.
fn near_flag(flags: &[u8], w: usize, h: usize, x: i32, y: i32, bit: u8) -> bool {
    [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)]
        .iter()
        .any(|(dx, dy)| has_flag(flags, w, h, x + dx, y + dy, bit))
}

/// Perimeter coverage for corner radius `rad`: (E, weakest straight side,
/// longest uncovered run along a straight side).
fn coverage(flags: &[u8], w: usize, h: usize, rc: IRect, rad: i32) -> (f32, f32, i32) {
    let mut max_gap = 0i32;
    let mut hit = 0u32;
    let mut total = 0u32;
    let mut side_min = 1.0f32;
    let sides = [
        (true, rc.t, rc.l + rad, rc.r - rad),
        (true, rc.b - 1, rc.l + rad, rc.r - rad),
        (false, rc.l, rc.t + rad, rc.b - rad),
        (false, rc.r - 1, rc.t + rad, rc.b - rad),
    ];
    for (horizontal, fixed, from, to) in sides {
        let (mut sh, mut st) = (0u32, 0u32);
        let mut run = 0i32;
        for p in from..to {
            let ok = (-1..=1).any(|d| {
                if horizontal {
                    has_flag(flags, w, h, p, fixed + d, HORZ)
                } else {
                    has_flag(flags, w, h, fixed + d, p, VERT)
                }
            });
            if ok {
                run = 0;
            } else {
                run += 1;
                max_gap = max_gap.max(run);
            }
            st += 1;
            sh += u32::from(ok);
        }
        if st > 0 {
            side_min = side_min.min(sh as f32 / st as f32);
        }
        hit += sh;
        total += st;
    }
    if rad > 0 {
        let rr = rad as f32 - 0.5;
        let n = (rad as f32 * std::f32::consts::FRAC_PI_2).ceil() as i32 + 1;
        let corners = [
            ((rc.l + rad) as f32, (rc.t + rad) as f32, -1.0f32, -1.0f32),
            ((rc.r - rad) as f32, (rc.t + rad) as f32, 1.0, -1.0),
            ((rc.l + rad) as f32, (rc.b - rad) as f32, -1.0, 1.0),
            ((rc.r - rad) as f32, (rc.b - rad) as f32, 1.0, 1.0),
        ];
        for (cx, cy, sx, sy) in corners {
            let mut run = 0i32;
            for k in 0..n {
                let th = std::f32::consts::FRAC_PI_2 * k as f32 / (n - 1) as f32;
                let px = (cx + sx * rr * th.cos()).floor() as i32;
                let py = (cy + sy * rr * th.sin()).floor() as i32;
                total += 1;
                let ok = near_flag(flags, w, h, px, py, EDGE);
                hit += u32::from(ok);
                run = if ok { 0 } else { run + 1 };
                max_gap = max_gap.max(run);
            }
        }
    }
    let e = if total == 0 {
        0.0
    } else {
        hit as f32 / total as f32
    };
    (e, side_min, max_gap)
}

/// Filters of step 2.3 plus the gutter rule; returns the coverage.
///
/// Gutter rule: a rectangle whose perimeter has an uncovered run of at least
/// `GUTTER_MIN` pixels (along a straight side or a corner arc), checked at
/// every corner radius, spans or overshoots a background gap between tiles
/// and is dropped. A rectangle with a continuous perimeter is kept even when
/// lines or boxes inside it suggest a split, so it competes as a claimant and
/// the overlap rule demotes everything to manual.
fn verify(flags: &[u8], w: usize, h: usize, rc: IRect) -> Option<Candidate> {
    let (rw, rh) = (rc.w(), rc.h());
    if rc.l < 0 || rc.t < 0 || rc.r > w as i32 || rc.b > h as i32 {
        return None;
    }
    if rw < MIN_W || rh < MIN_H {
        return None;
    }
    let aspect = rw as f32 / rh as f32;
    if !(0.5..=2.5).contains(&aspect) {
        return None;
    }
    let cap = rw.min(rh) / 4;
    let mut runs: Vec<(f32, f32, i32)> = Vec::new();
    let mut last = -1;
    for rad in [0, 4, 8] {
        let rad = rad.min(cap);
        if rad == last {
            continue;
        }
        last = rad;
        runs.push(coverage(flags, w, h, rc, rad));
    }
    let (e, side_min, _) =
        runs.iter().copied().fold(
            (-1.0f32, 0.0f32, 0i32),
            |b, r| if r.0 > b.0 { r } else { b },
        );
    // The gutter test uses the smallest radius that is nearly as good as the
    // best: a larger radius could hide a gutter inside its corner arcs.
    let gap = runs
        .iter()
        .find(|r| r.0 >= e - RADIUS_SLACK)
        .map_or(0, |r| r.2);
    if side_min < SIDE_MIN || gap >= GUTTER_MIN {
        return None;
    }
    Some(Candidate { rect: rc, e })
}

/// Strict bands followed by the closed bands that are not already present.
fn merged(strict: &[Band], closed: Vec<Band>) -> Vec<Band> {
    let mut all = strict.to_vec();
    for b in closed {
        if !all.contains(&b) {
            all.push(b);
        }
    }
    all.truncate(MAX_BANDS);
    all
}

fn rank_key(c: &Candidate) -> (i32, i32, i32, i64) {
    (
        -((c.e * 1000.0).round() as i32),
        c.rect.t,
        c.rect.l,
        c.rect.area(),
    )
}

/// All rectangle candidates of one sample, best coverage first, after NMS.
pub(crate) fn find_candidates(luma: &[u8], w: usize, h: usize) -> Vec<Candidate> {
    let flags = sobel_flags(luma, w, h);
    find_from_flags(&flags, w, h)
}

pub(crate) fn find_from_flags(flags: &[u8], w: usize, h: usize) -> Vec<Candidate> {
    // Strict bands (exact lines) drive snapping; bands with gaps of up to two
    // pixels closed repair broken borders and only generate rough candidates.
    let hs = extract_bands(flags, w, h, HORZ, true, 0);
    let vs = extract_bands(flags, w, h, VERT, false, 0);
    let hb = merged(&hs, extract_bands(flags, w, h, HORZ, true, CLOSE_GAP));
    let vb = merged(&vs, extract_bands(flags, w, h, VERT, false, CLOSE_GAP));
    let mut rough: Vec<IRect> = Vec::new();

    // Contours: bounding box of each component, inset by the edge half-width.
    for (x0, y0, x1, y1) in components(flags, w, h) {
        if x1 - x0 + 1 >= MIN_W + 2 && y1 - y0 + 1 >= MIN_H + 2 {
            rough.push(IRect::new(x0 + 1, y0 + 1, x1, y1));
        }
    }
    // Pairs of parallel bands.
    for top in &hb {
        for bot in &hb {
            let (t, b) = (top.lo_pos(), bot.hi_pos());
            if b - t >= MIN_H
                && (top.s - bot.s).abs() <= END_TOL
                && (top.e - bot.e).abs() <= END_TOL
            {
                rough.push(IRect::new(top.s.min(bot.s), t, top.e.max(bot.e), b));
            }
        }
    }
    for left in &vb {
        for right in &vb {
            let (l, r) = (left.lo_pos(), right.hi_pos());
            if r - l >= MIN_W
                && (left.s - right.s).abs() <= END_TOL
                && (left.e - right.e).abs() <= END_TOL
            {
                rough.push(IRect::new(l, left.s.min(right.s), r, left.e.max(right.e)));
            }
        }
    }
    // Horizontal and vertical segments whose ends meet at a corner.
    for hs in &hb {
        for vs in &vb {
            let (ht, hbm) = (hs.lo_pos(), hs.hi_pos());
            let (vl, vr) = (vs.lo_pos(), vs.hi_pos());
            if (hs.s - vl).abs() <= END_TOL && (vs.s - ht).abs() <= END_TOL {
                rough.push(IRect::new(vl, ht, hs.e, vs.e));
            }
            if (hs.e - vr).abs() <= END_TOL && (vs.s - ht).abs() <= END_TOL {
                rough.push(IRect::new(hs.s, ht, vr, vs.e));
            }
            if (hs.s - vl).abs() <= END_TOL && (vs.e - hbm).abs() <= END_TOL {
                rough.push(IRect::new(vl, vs.s, hs.e, hbm));
            }
            if (hs.e - vr).abs() <= END_TOL && (vs.e - hbm).abs() <= END_TOL {
                rough.push(IRect::new(hs.s, vs.s, vr, hbm));
            }
        }
    }
    rough.retain(|r| r.w() >= MIN_W - 8 && r.h() >= MIN_H - 8);
    rough.sort_by_key(|r| (r.t, r.l, r.b, r.r));
    rough.dedup();
    rough.truncate(MAX_ROUGH);

    let mut snapped: Vec<IRect> = rough.into_iter().map(|r| snap(r, &hs, &vs)).collect();
    snapped.sort_by_key(|r| (r.t, r.l, r.b, r.r));
    snapped.dedup();
    snapped.truncate(MAX_VERIFY);

    let mut cands: Vec<Candidate> = snapped
        .into_iter()
        .filter_map(|r| verify(flags, w, h, r))
        .collect();
    cands.sort_by_key(rank_key);
    cands.truncate(MAX_KEEP);
    let mut kept: Vec<Candidate> = Vec::new();
    for c in cands {
        if kept.iter().all(|k| k.rect.iou(&c.rect) < NMS_IOU) {
            kept.push(c);
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step_image(w: usize, h: usize) -> Vec<u8> {
        // Dark left half, bright right half: a vertical step at x = w/2.
        let mut v = vec![20u8; w * h];
        for y in 0..h {
            for x in w / 2..w {
                v[y * w + x] = 100;
            }
        }
        v
    }

    #[test]
    fn sobel_marks_vertical_step_only() {
        let (w, h) = (16, 8);
        let f = sobel_flags(&step_image(w, h), w, h);
        let row = 4 * w;
        // Step between x=7 and x=8: gradient 4*80 = 320 on both sides.
        assert_eq!(f[row + 7] & (EDGE | VERT), EDGE | VERT);
        assert_eq!(f[row + 8] & (EDGE | VERT), EDGE | VERT);
        assert_eq!(f[row + 7] & HORZ, 0);
        assert_eq!(f[row + 3], 0);
        assert_eq!(f[row + 12], 0);
        // The image border is never flagged.
        assert_eq!(f[row], 0);
        assert_eq!(f[row + w - 1], 0);
    }

    #[test]
    fn sobel_threshold_is_64() {
        // A step of 16 gives |Gx| = 64 exactly: edge. A step of 15 gives 60: none.
        let (w, h) = (8, 5);
        let mut img = vec![20u8; w * h];
        for y in 0..h {
            for x in 4..w {
                img[y * w + x] = 36;
            }
        }
        assert_ne!(sobel_flags(&img, w, h)[2 * w + 3] & EDGE, 0);
        for y in 0..h {
            for x in 4..w {
                img[y * w + x] = 35;
            }
        }
        assert_eq!(sobel_flags(&img, w, h)[2 * w + 3] & EDGE, 0);
    }

    #[test]
    fn bands_close_two_pixel_gaps_only() {
        let (w, h) = (64, 8);
        let mut f = vec![0u8; w * h];
        // Row 3: run 0..20, gap of 2, run 22..40 -> one run. Row 5: gap of 3 -> two runs.
        for x in (0..20).chain(22..40) {
            f[3 * w + x] = EDGE | HORZ;
        }
        for x in (0..20).chain(23..41) {
            f[5 * w + x] = EDGE | HORZ;
        }
        let bands = extract_bands(&f, w, h, HORZ, true, CLOSE_GAP);
        assert!(bands.iter().any(|b| b.a == 3 && b.s == 0 && b.e == 40));
        assert!(bands.iter().any(|b| b.a == 5 && b.s == 0 && b.e == 20));
        assert!(bands.iter().any(|b| b.a == 5 && b.s == 23 && b.e == 41));
    }

    #[test]
    fn plain_rectangle_is_recovered_exactly() {
        let (w, h) = (80, 60);
        let mut img = vec![20u8; w * h];
        for y in 10..40 {
            for x in 12..60 {
                img[y * w + x] = 50;
            }
        }
        for y in 10..40 {
            for x in 12..60 {
                if y == 10 || y == 39 || x == 12 || x == 59 {
                    img[y * w + x] = 100;
                }
            }
        }
        let c = find_candidates(&img, w, h);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].rect, IRect::new(12, 10, 60, 40));
        assert!(c[0].e > 0.95);
    }
}
