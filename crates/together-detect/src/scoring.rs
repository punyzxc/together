//! Motion map, features E/A/M/G/S, score and the propose/manual decision (R-05 step 3).

use crate::candidates::Candidate;
use crate::geom::IRect;
use crate::{Features, NormRect, Region, RegionState};

const MOTION_VARIANCE: i64 = 64;
const MOTION_FULL: f32 = 0.01;
const MIN_MOTION_PIXELS: u32 = 16;
const DROP_BELOW: f32 = 0.50;
const PROPOSE_SCORE: f32 = 0.75;
const PROPOSE_E: f32 = 0.65;
const PROPOSE_M: f32 = 0.10;
const PROPOSE_S: f32 = 0.80;
const OVERLAP_IOU: f32 = 0.20;
const ASPECT_REFS: [f32; 6] = [9.0 / 16.0, 0.75, 1.0, 4.0 / 3.0, 16.0 / 9.0, 2.0];

/// Per-pixel temporal motion over the stored samples plus a summed-area table.
pub(crate) struct Motion {
    w: usize,
    h: usize,
    mask: Vec<u8>,
    sat: Vec<u32>,
}

/// True when the temporal variance `E[Y^2]-E[Y]^2` of `n` values reaches 64.
/// Exact integer form: `n*sum(Y^2) - sum(Y)^2 >= 64*n^2`.
pub(crate) fn is_moving(sum: i64, sumsq: i64, n: i64) -> bool {
    n * sumsq - sum * sum >= MOTION_VARIANCE * n * n
}

impl Motion {
    /// Build the map; needs at least two samples of equal size.
    pub(crate) fn build(samples: &[&[u8]], w: usize, h: usize) -> Option<Motion> {
        let n = samples.len() as i64;
        if n < 2 {
            return None;
        }
        let mut mask = vec![0u8; w * h];
        for (i, m) in mask.iter_mut().enumerate() {
            let (mut s, mut s2) = (0i64, 0i64);
            for smp in samples {
                let v = i64::from(smp[i]);
                s += v;
                s2 += v * v;
            }
            *m = u8::from(is_moving(s, s2, n));
        }
        let sw = w + 1;
        let mut sat = vec![0u32; sw * (h + 1)];
        for y in 0..h {
            let mut row = 0u32;
            for x in 0..w {
                row += u32::from(mask[y * w + x]);
                sat[(y + 1) * sw + x + 1] = sat[y * sw + x + 1] + row;
            }
        }
        Some(Motion { w, h, mask, sat })
    }

    fn count(&self, r: IRect) -> u32 {
        let (l, t) = (
            r.l.clamp(0, self.w as i32) as usize,
            r.t.clamp(0, self.h as i32) as usize,
        );
        let (rr, b) = (
            r.r.clamp(0, self.w as i32) as usize,
            r.b.clamp(0, self.h as i32) as usize,
        );
        if rr <= l || b <= t {
            return 0;
        }
        let sw = self.w + 1;
        self.sat[b * sw + rr] + self.sat[t * sw + l] - self.sat[t * sw + rr] - self.sat[b * sw + l]
    }

    /// Repeated list-row strips: at least three motion strips up to 12 rows
    /// tall, evenly spaced (starts within 2 px) and all motion confined to a
    /// column of at most 15% of `full_w`.
    fn repeated_strips(&self, inner: IRect, full_w: i32) -> bool {
        let (l, r) = (
            inner.l.max(0) as usize,
            inner.r.min(self.w as i32).max(0) as usize,
        );
        let (t, b) = (
            inner.t.max(0) as usize,
            inner.b.min(self.h as i32).max(0) as usize,
        );
        if r <= l || b <= t {
            return false;
        }
        let (mut minx, mut maxx) = (usize::MAX, 0usize);
        let mut starts: Vec<usize> = Vec::new();
        let mut run: Option<usize> = None;
        let mut strips_ok = true;
        for y in t..=b {
            let mut occupied = false;
            if y < b {
                for x in l..r {
                    if self.mask[y * self.w + x] != 0 {
                        occupied = true;
                        minx = minx.min(x);
                        maxx = maxx.max(x);
                    }
                }
            }
            match (occupied, run) {
                (true, None) => run = Some(y),
                (false, Some(s)) => {
                    if y - s <= 12 {
                        starts.push(s);
                    } else {
                        strips_ok = false;
                    }
                    run = None;
                }
                _ => {}
            }
        }
        if !strips_ok || starts.len() < 3 {
            return false;
        }
        let gaps: Vec<usize> = starts.windows(2).map(|p| p[1] - p[0]).collect();
        let (gmin, gmax) = (
            gaps.iter().min().copied().unwrap_or(0),
            gaps.iter().max().copied().unwrap_or(0),
        );
        let width = (maxx - minx + 1) as f32;
        gmax - gmin <= 2 && width <= 0.15 * full_w as f32
    }
}

/// Aspect-ratio feature `A`.
pub(crate) fn aspect_feature(w: i32, h: i32) -> f32 {
    let q = w as f32 / h as f32;
    let d = ASPECT_REFS
        .iter()
        .map(|r| (q / r - 1.0).abs())
        .fold(f32::MAX, f32::min);
    (1.0 - d / 0.35).max(0.0)
}

fn same_size(a: &IRect, b: &IRect) -> bool {
    let close = |x: i32, y: i32| (x - y).abs() as f32 <= 0.10 * x.max(y) as f32;
    close(a.w(), b.w()) && close(a.h(), b.h())
}

fn gap_ok(g: i32) -> bool {
    (1..=16).contains(&g)
}

/// Same row: centres within 3 px vertically and a 1..16 px horizontal gap.
fn row_neighbors(a: &IRect, b: &IRect) -> bool {
    (a.t + a.b - b.t - b.b).abs() <= 6 && gap_ok((b.l - a.r).max(a.l - b.r))
}

/// Same column: centres within 3 px horizontally and a 1..16 px vertical gap.
fn col_neighbors(a: &IRect, b: &IRect) -> bool {
    (a.l + a.r - b.l - b.r).abs() <= 6 && gap_ok((b.t - a.b).max(a.t - b.b))
}

/// Neighbour feature `G` (0/1) for every candidate, including the centred
/// last tile and the Spotlight layout.
pub(crate) fn neighbor_feature(rects: &[IRect]) -> Vec<f32> {
    let n = rects.len();
    let mut g = vec![0.0f32; n];
    for i in 0..n {
        for j in 0..n {
            if i != j
                && same_size(&rects[i], &rects[j])
                && (row_neighbors(&rects[i], &rects[j]) || col_neighbors(&rects[i], &rects[j]))
            {
                g[i] = 1.0;
            }
        }
    }
    // Centred tile under or above a pair that shares a row.
    for i in 0..n {
        for j in 0..n {
            for k in j + 1..n {
                if i == j || i == k {
                    continue;
                }
                let (a, b, c) = (&rects[i], &rects[j], &rects[k]);
                if !(same_size(a, b) && same_size(a, c) && row_neighbors(b, c)) {
                    continue;
                }
                let vgap = |o: &IRect| gap_ok((o.t - a.b).max(a.t - o.b));
                let mid2 = (b.l + b.r + c.l + c.r) / 2;
                if vgap(b) && vgap(c) && (a.l + a.r - mid2).abs() <= 6 {
                    g[i] = 1.0;
                }
            }
        }
    }
    // Spotlight: a large tile next to a column of at least two equal tiles
    // whose outer top and bottom edges line up with the large tile.
    for big in 0..n {
        for right in [true, false] {
            let side_gap = |o: &IRect| {
                if right {
                    o.l - rects[big].r
                } else {
                    rects[big].l - o.r
                }
            };
            for first in 0..n {
                if first == big || !gap_ok(side_gap(&rects[first])) {
                    continue;
                }
                let col: Vec<usize> = (0..n)
                    .filter(|&d| {
                        d != big
                            && gap_ok(side_gap(&rects[d]))
                            && same_size(&rects[d], &rects[first])
                            && (rects[d].l - rects[first].l).abs() <= 3
                    })
                    .collect();
                if col.len() < 2 {
                    continue;
                }
                let top = col.iter().map(|&d| rects[d].t).min().unwrap_or(0);
                let bot = col.iter().map(|&d| rects[d].b).max().unwrap_or(0);
                if (top - rects[big].t).abs() <= 3 && (bot - rects[big].b).abs() <= 3 {
                    g[big] = 1.0;
                    for d in col {
                        g[d] = 1.0;
                    }
                }
            }
        }
    }
    g
}

/// Stability feature `S`: for each previous sample the best IoU, then the minimum.
pub(crate) fn stability_feature(rect: &IRect, prev: &[&[Candidate]]) -> f32 {
    if prev.is_empty() {
        return 0.0;
    }
    prev.iter()
        .map(|list| list.iter().map(|c| c.rect.iou(rect)).fold(0.0f32, f32::max))
        .fold(f32::MAX, f32::min)
}

/// Score the current sample's candidates.
///
/// `prev` holds the candidate lists of the preceding samples (oldest first,
/// at most three) and `samples` the number of stored samples including the
/// current one.
pub(crate) fn evaluate(
    w: usize,
    h: usize,
    cands: &[Candidate],
    prev: &[&[Candidate]],
    motion: Option<&Motion>,
    samples: usize,
) -> Vec<Region> {
    let rects: Vec<IRect> = cands.iter().map(|c| c.rect).collect();
    let g = neighbor_feature(&rects);
    struct Item {
        rect: IRect,
        region: Region,
        claim: bool,
    }
    let mut items: Vec<Item> = Vec::new();
    for (i, c) in cands.iter().enumerate() {
        let rc = c.rect;
        let inner = IRect::new(rc.l + 2, rc.t + 2, rc.r - 2, rc.b - 2);
        let (m, motion_px) = match motion {
            Some(mo) if inner.area() > 0 => {
                let px = mo.count(inner);
                ((px as f32 / inner.area() as f32 / MOTION_FULL).min(1.0), px)
            }
            _ => (0.0, 0),
        };
        let a = aspect_feature(rc.w(), rc.h());
        let s = stability_feature(&rc, prev);
        let score = 0.35 * c.e + 0.15 * a + 0.20 * m + 0.15 * g[i] + 0.15 * s;
        if score < DROP_BELOW {
            continue;
        }
        let strips = motion.is_some_and(|mo| mo.repeated_strips(inner, rc.w()));
        let manual_reason = motion_px < MIN_MOTION_PIXELS || strips;
        let claim = samples >= 4
            && score >= PROPOSE_SCORE
            && c.e >= PROPOSE_E
            && m >= PROPOSE_M
            && s >= PROPOSE_S
            && !manual_reason;
        let norm = NormRect {
            x: rc.l as f32 / w as f32,
            y: rc.t as f32 / h as f32,
            width: rc.w() as f32 / w as f32,
            height: rc.h() as f32 / h as f32,
        };
        items.push(Item {
            rect: rc,
            region: Region {
                rect: norm,
                score,
                state: RegionState::Manual,
                features: Features {
                    e: c.e,
                    a,
                    m,
                    g: g[i],
                    s,
                },
            },
            claim,
        });
    }
    // Two claimants that overlap are both left to the user.
    let mut demote = vec![false; items.len()];
    for i in 0..items.len() {
        for j in i + 1..items.len() {
            if items[i].claim && items[j].claim && items[i].rect.iou(&items[j].rect) > OVERLAP_IOU {
                demote[i] = true;
                demote[j] = true;
            }
        }
    }
    for (it, d) in items.iter_mut().zip(demote) {
        if it.claim && !d {
            it.region.state = RegionState::Propose;
        }
    }
    items.sort_by_key(|it| (it.rect.t, it.rect.l));
    items.into_iter().map(|it| it.region).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variance_threshold_is_exact() {
        // Two samples 0 and 16: variance 64 -> moving. 0 and 15 -> 56.25, not.
        assert!(is_moving(16, 256, 2));
        assert!(!is_moving(15, 225, 2));
        // Four equal samples never move.
        assert!(!is_moving(400, 40_000, 4));
        // One of four samples differs by 52 (51 vs 103): variance 507.
        assert!(is_moving(51 * 3 + 103, 51 * 51 * 3 + 103 * 103, 4));
    }

    #[test]
    fn motion_map_counts_changed_pixels() {
        let (w, h) = (8, 8);
        let mut samples: Vec<Vec<u8>> = (0..4).map(|_| vec![50u8; w * h]).collect();
        samples[3][3 * w + 3] = 150;
        samples[3][3 * w + 4] = 150;
        let refs: Vec<&[u8]> = samples.iter().map(|v| v.as_slice()).collect();
        let m = Motion::build(&refs, w, h).unwrap();
        assert_eq!(m.count(IRect::new(0, 0, 8, 8)), 2);
        assert_eq!(m.count(IRect::new(4, 0, 8, 8)), 1);
        assert!(Motion::build(&refs[..1], w, h).is_none());
    }

    #[test]
    fn aspect_feature_follows_reference_ratios() {
        assert!((aspect_feature(160, 90) - 1.0).abs() < 1e-4);
        assert!((aspect_feature(100, 100) - 1.0).abs() < 1e-6);
        assert_eq!(aspect_feature(400, 100), 0.0);
        // 250x100: q=2.5 is 25% above the 2:1 reference -> 1 - 0.25/0.35.
        assert!((aspect_feature(250, 100) - (1.0 - 0.25 / 0.35)).abs() < 1e-5);
        let near = aspect_feature(165, 90);
        assert!(near > 0.5 && near < 1.0);
    }

    #[test]
    fn grid_neighbors_and_centered_tile_get_bonus() {
        let r = [
            IRect::new(4, 14, 156, 88),
            IRect::new(164, 14, 316, 88),
            IRect::new(84, 92, 236, 166),
        ];
        assert_eq!(neighbor_feature(&r), vec![1.0, 1.0, 1.0]);
        // A lone tile or a differently sized neighbour gets nothing.
        assert_eq!(neighbor_feature(&r[..1]), vec![0.0]);
        let odd = [IRect::new(4, 14, 156, 88), IRect::new(164, 14, 316, 166)];
        assert_eq!(neighbor_feature(&odd), vec![0.0, 0.0]);
    }

    #[test]
    fn spotlight_layout_gets_bonus_everywhere() {
        let r = [
            IRect::new(4, 14, 220, 166),
            IRect::new(228, 14, 316, 62),
            IRect::new(228, 66, 316, 114),
            IRect::new(228, 118, 316, 166),
        ];
        assert_eq!(neighbor_feature(&r), vec![1.0; 4]);
    }

    #[test]
    fn stability_is_min_over_best_matches() {
        let r = IRect::new(80, 39, 240, 129);
        let shifted = Candidate {
            rect: IRect::new(98, 39, 258, 129),
            e: 1.0,
        };
        let same = Candidate { rect: r, e: 1.0 };
        let a = [same];
        let b = [shifted];
        assert!((stability_feature(&r, &[&a, &a, &a]) - 1.0).abs() < 1e-6);
        assert!((stability_feature(&r, &[&b, &a, &a]) - 142.0 / 178.0).abs() < 1e-6);
        assert_eq!(stability_feature(&r, &[]), 0.0);
        let none: [Candidate; 0] = [];
        assert_eq!(stability_feature(&r, &[&none, &a, &a]), 0.0);
    }
}
