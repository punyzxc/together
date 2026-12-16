//! Pure layout math for overlay cards: presets, snapping and restore after monitor changes.
//!
//! No Win32 here: monitor information is passed in as [`Monitor`] values. All coordinates are
//! integer physical pixels of the virtual desktop and may be negative (a monitor left of or
//! above the primary one).
//!
//! # Preset specification (at 100 % DPI; every length is multiplied by `dpi_scale`)
//!
//! Cards are laid out on the work area of the primary monitor. Hidden cards
//! (`visible == false`) are skipped and keep their rectangle. Aspect ratio is taken from each
//! card's current rectangle (16:9 if it is degenerate) and is always preserved.
//!
//! | Preset      | Margin | Gap | Card width | Arrangement |
//! |-------------|--------|-----|------------|-------------|
//! | `Vertical`  | 16     | 8   | 320        | one column at the right edge, top to bottom |
//! | `Horizontal`| 16     | 8   | 320        | one row at the top edge, left to right |
//! | `Compact`   | 8      | 4   | 192        | column at the top-right corner, wrapping into further columns to the left |
//! | `OnlyOther` | 16     | -   | 320        | first non-own card centred, all other cards hidden |
//! | `Free`/`Custom` | -  | -   | unchanged  | rectangles kept, only clamped into the work area |
//!
//! Overflow rule (applies to `Vertical`, `Horizontal` and `Compact`):
//! 1. If one column/row fits, the card width shrinks (cards **and** gaps counted) from the
//!    nominal width down to `MIN_CARD_WIDTH` (96 px at 100 %).
//! 2. Otherwise the cards wrap at the minimum width into further columns (leftwards) or rows
//!    (downwards), keeping margin and gap.
//! 3. If even that grid does not fit the work area, margin and gap drop to 0 and the card
//!    size becomes the largest uniform width (binary search over the width, down to 1 px)
//!    whose wrapped grid fits. Cards then never overlap and never leave the work area.
//!    Only a work area too small for N cards of 1 px (degenerate) can still force overlap;
//!    cards are then clamped inside the area.
//!
//! `Compact` never shrinks in step 1 (its minimum is its nominal width).
//! Aspect is preserved. `Free`/`Custom` keep each card on its own
//! monitor (a missing monitor sends it to the primary) and only clamp.
//!
//! Example, 1920x1080, two 16:9 cards: `Vertical` gives `(1584,16,320,180)` and
//! `(1584,204,320,180)`; `Horizontal` gives `(16,16,320,180)` and `(344,16,320,180)`;
//! `Compact` gives `(1720,8,192,108)` and `(1720,120,192,108)`.

/// Margin from the work-area edge for normal presets, in px at 100 % DPI.
pub const MARGIN: i32 = 16;
/// Gap between cards for normal presets, in px at 100 % DPI.
pub const GAP: i32 = 8;
/// Card width for normal presets, in px at 100 % DPI.
pub const CARD_WIDTH: i32 = 320;
/// Margin for the compact preset, in px at 100 % DPI.
pub const COMPACT_MARGIN: i32 = 8;
/// Gap for the compact preset, in px at 100 % DPI.
pub const COMPACT_GAP: i32 = 4;
/// Card width for the compact preset, in px at 100 % DPI.
pub const COMPACT_WIDTH: i32 = 192;
/// Smallest card width a flow preset shrinks to before it wraps, in px at 100 % DPI.
pub const MIN_CARD_WIDTH: i32 = 96;
/// Snap distance in px at 100 % DPI.
pub const SNAP_THRESHOLD: i32 = 12;

use crate::CardId;

/// Integer rectangle in virtual-desktop physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    pub const fn right(&self) -> i32 {
        self.x.saturating_add(self.w)
    }
    pub const fn bottom(&self) -> i32 {
        self.y.saturating_add(self.h)
    }
    /// True if the rectangle has a positive area.
    pub const fn is_valid(&self) -> bool {
        self.w > 0 && self.h > 0
    }
    /// True if `other` lies completely inside `self`.
    pub const fn contains(&self, other: &Rect) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }
}

/// A monitor as reported by the platform layer. `rect` is its **work area**.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Monitor {
    pub id: u32,
    pub rect: Rect,
    /// 1.0 = 100 %, 1.5 = 150 %, ...
    pub dpi_scale: f32,
    pub primary: bool,
}

/// A card's placement. `own` marks the user's own card ("Вы") for [`Preset::OnlyOther`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardRect {
    pub id: CardId,
    pub rect: Rect,
    pub monitor: u32,
    pub visible: bool,
    pub own: bool,
}

/// Layout presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Vertical,
    Horizontal,
    /// Keep the rectangles (only clamped into the work area).
    Free,
    Compact,
    /// Show only the first non-own card, hide the rest.
    OnlyOther,
    /// User-defined rectangles; treated like `Free`.
    Custom,
}

/// Snap distance in px for a monitor scale (12 px at 100 %).
pub fn snap_threshold(dpi_scale: f32) -> i32 {
    (SNAP_THRESHOLD as f32 * sane_scale(dpi_scale)).round() as i32
}

fn sane_scale(s: f32) -> f32 {
    if s.is_finite() && s > 0.0 {
        s
    } else {
        1.0
    }
}

fn scaled(v: i32, s: f32) -> i32 {
    (v as f32 * sane_scale(s)).round() as i32
}

/// Primary monitor with a usable work area, else the first usable one.
fn primary(monitors: &[Monitor]) -> Option<&Monitor> {
    let ok = |m: &&Monitor| m.rect.is_valid();
    monitors
        .iter()
        .filter(ok)
        .find(|m| m.primary)
        .or_else(|| monitors.iter().find(ok))
}

fn aspect(r: &Rect) -> f32 {
    let a = if r.is_valid() {
        r.w as f32 / r.h as f32
    } else {
        f32::NAN
    };
    if a.is_finite() && a > 0.0 {
        a
    } else {
        16.0 / 9.0
    }
}

fn height_for(width: i32, aspect: f32) -> i32 {
    ((width as f32 / aspect).round() as i32).max(1)
}

/// Shrinks `r` (aspect preserved) to fit into `area`, then moves it fully inside.
fn fit_into(r: Rect, area: &Rect) -> Rect {
    let r = if r.is_valid() {
        r
    } else {
        Rect::new(r.x, r.y, 320, 180)
    };
    let s = (area.w as f32 / r.w as f32)
        .min(area.h as f32 / r.h as f32)
        .min(1.0);
    let (w, h) = if s < 1.0 {
        (
            ((r.w as f32 * s).floor() as i32).max(1),
            ((r.h as f32 * s).floor() as i32).max(1),
        )
    } else {
        (r.w, r.h)
    };
    let x = r.x.min(area.right() - w).max(area.x);
    let y = r.y.min(area.bottom() - h).max(area.y);
    Rect::new(x, y, w, h)
}

/// Arranges `cards` by `preset` on the primary monitor of `monitors`.
///
/// See the module docs for the exact numbers. Returns one entry per input card, in input order.
/// With no usable monitor the cards are returned unchanged.
pub fn apply_preset(preset: Preset, cards: &[CardRect], monitors: &[Monitor]) -> Vec<CardRect> {
    let Some(mon) = primary(monitors) else {
        return cards.to_vec();
    };
    let area = mon.rect;
    let s = mon.dpi_scale;
    let mut out: Vec<CardRect> = cards
        .iter()
        .map(|c| CardRect {
            monitor: mon.id,
            ..*c
        })
        .collect();

    match preset {
        Preset::Free | Preset::Custom => {
            for (o, orig) in out.iter_mut().zip(cards) {
                o.monitor = orig.monitor;
                if !o.visible {
                    continue;
                }
                // Keep the card on its own monitor; only a missing monitor sends it to the primary.
                let target = monitors
                    .iter()
                    .find(|m| m.id == orig.monitor && m.rect.is_valid())
                    .unwrap_or(mon);
                o.rect = fit_into(o.rect, &target.rect);
                o.monitor = target.id;
            }
        }
        Preset::OnlyOther => {
            let shown =
                out.iter()
                    .position(|c| !c.own)
                    .or(if out.is_empty() { None } else { Some(0) });
            for (i, c) in out.iter_mut().enumerate() {
                c.visible = Some(i) == shown;
                if c.visible {
                    let w = scaled(CARD_WIDTH, s);
                    let r = Rect::new(0, 0, w, height_for(w, aspect(&c.rect)));
                    let r = fit_into(r, &area);
                    c.rect = Rect::new(
                        area.x + (area.w - r.w) / 2,
                        area.y + (area.h - r.h) / 2,
                        r.w,
                        r.h,
                    );
                }
            }
        }
        Preset::Vertical => column_flow(
            &mut out,
            &area,
            (scaled(MARGIN, s), scaled(GAP, s)),
            (scaled(CARD_WIDTH, s), scaled(MIN_CARD_WIDTH, s)),
        ),
        Preset::Compact => {
            let w = scaled(COMPACT_WIDTH, s);
            column_flow(
                &mut out,
                &area,
                (scaled(COMPACT_MARGIN, s), scaled(COMPACT_GAP, s)),
                (w, w),
            )
        }
        Preset::Horizontal => row_flow(
            &mut out,
            &area,
            (scaled(MARGIN, s), scaled(GAP, s)),
            (scaled(CARD_WIDTH, s), scaled(MIN_CARD_WIDTH, s)),
        ),
    }
    out
}

/// Largest `w` in `lo..=hi` for which `ok(w)` holds, assuming `ok` is monotone (true up to a
/// threshold). `None` if even `lo` fails. Binary search, so a handful of evaluations.
fn largest_fitting(lo: i32, hi: i32, ok: impl Fn(i32) -> bool) -> Option<i32> {
    if hi < lo || !ok(lo) {
        return None;
    }
    let (mut lo, mut hi) = (lo, hi);
    while lo < hi {
        let mid = lo + (hi - lo + 1) / 2;
        if ok(mid) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    Some(lo)
}

/// Greedy column placement at width `w`. Returns the rectangles and whether they all lie
/// inside `area` inset by `m`.
fn place_columns(area: &Rect, (m, g): (i32, i32), w: i32, asp: &[f32]) -> (Vec<Rect>, bool) {
    let inner = Rect::new(area.x + m, area.y + m, area.w - 2 * m, area.h - 2 * m);
    let (mut x, mut y) = (inner.right() - w, inner.y);
    let mut rects = Vec::with_capacity(asp.len());
    for &a in asp {
        let h = height_for(w, a);
        if y + h > inner.bottom() && y > inner.y {
            y = inner.y;
            x -= w + g;
        }
        rects.push(Rect::new(x, y, w, h));
        y += h + g;
    }
    let fits = rects.iter().all(|r| inner.contains(r));
    (rects, fits)
}

/// Greedy row placement at width `w`, see [`place_columns`].
fn place_rows(area: &Rect, (m, g): (i32, i32), w: i32, asp: &[f32]) -> (Vec<Rect>, bool) {
    let inner = Rect::new(area.x + m, area.y + m, area.w - 2 * m, area.h - 2 * m);
    let (mut x, mut y, mut row_h) = (inner.x, inner.y, 0);
    let mut rects = Vec::with_capacity(asp.len());
    for &a in asp {
        let h = height_for(w, a);
        if x + w > inner.right() && x > inner.x {
            x = inner.x;
            y += row_h + g;
            row_h = 0;
        }
        rects.push(Rect::new(x, y, w, h));
        x += w + g;
        row_h = row_h.max(h);
    }
    let fits = rects.iter().all(|r| inner.contains(r));
    (rects, fits)
}

type Placer = fn(&Rect, (i32, i32), i32, &[f32]) -> (Vec<Rect>, bool);

/// Common sizing policy of the flow presets, see the module docs ("Overflow rule").
/// `single` is the largest width for which everything fits in one column/row (if any).
fn flow(
    out: &mut [CardRect],
    area: &Rect,
    mg: (i32, i32),
    (w0, wmin): (i32, i32),
    place: Placer,
    single: impl Fn(&[f32], i32, i32) -> Option<i32>,
) {
    let idx: Vec<usize> = (0..out.len()).filter(|&i| out[i].visible).collect();
    if idx.is_empty() {
        return;
    }
    let asp: Vec<f32> = idx.iter().map(|&i| aspect(&out[i].rect)).collect();
    let m = mg.0;
    let wmax = w0.min((area.w - 2 * m).max(1));
    let wmin = wmin.min(wmax).max(1);
    // 1. Shrink to keep one column/row.
    // 2. Else wrap at the minimum width, keeping margin and gap.
    // 3. Else drop margin and gap and take the largest width whose wrapped grid fits.
    let (rects, _) = if let Some(w) = single(&asp, wmin, wmax) {
        place(area, mg, w, &asp)
    } else if let (r, true) = place(area, mg, wmin, &asp) {
        (r, true)
    } else {
        let w = largest_fitting(1, wmin, |w| place(area, (0, 0), w, &asp).1).unwrap_or(1);
        place(area, (0, 0), w, &asp)
    };
    for (k, &i) in idx.iter().enumerate() {
        out[i].rect = fit_into(rects[k], area);
    }
}

/// Stacks visible cards top to bottom in columns anchored at the right edge (see [`flow`]).
fn column_flow(out: &mut [CardRect], area: &Rect, mg: (i32, i32), widths: (i32, i32)) {
    let (m, g) = mg;
    flow(out, area, mg, widths, place_columns, |asp, wmin, wmax| {
        let n = asp.len() as i32;
        let total = |w: i32| asp.iter().map(|&a| height_for(w, a)).sum::<i32>() + g * (n - 1);
        let avail = area.h - 2 * m;
        if total(wmax) <= avail {
            Some(wmax)
        } else {
            largest_fitting(wmin, wmax, |w| total(w) <= avail)
        }
    });
}

/// Lays visible cards left to right in rows anchored at the top edge (see [`flow`]).
fn row_flow(out: &mut [CardRect], area: &Rect, mg: (i32, i32), widths: (i32, i32)) {
    let (m, g) = mg;
    flow(out, area, mg, widths, place_rows, |asp, wmin, wmax| {
        let n = asp.len() as i32;
        let fit_w = (area.w - 2 * m - g * (n - 1)) / n;
        // Tallest card must also fit the height.
        let cap_h = asp
            .iter()
            .map(|&a| ((area.h - 2 * m).max(1) as f32 * a).floor() as i32)
            .min()
            .unwrap_or(wmax);
        let w = fit_w.min(wmax).min(cap_h);
        (w >= wmin).then_some(w)
    });
}

/// Snaps a dragged `rect` (size unchanged) to the edges of `work_area` and of `others`.
///
/// `threshold` is in physical pixels, already scaled (see [`snap_threshold`]). Each axis is
/// handled separately and moves to the closest edge within `threshold`. Neighbour edges only
/// count when the cards are within `threshold` of overlapping on the other axis, so a card far
/// away does not attract. The size is never changed.
pub fn snap(rect: Rect, others: &[Rect], work_area: Rect, threshold: i32) -> Rect {
    let near_y = |o: &Rect| o.y < rect.bottom() + threshold && o.bottom() > rect.y - threshold;
    let near_x = |o: &Rect| o.x < rect.right() + threshold && o.right() > rect.x - threshold;

    let mut xs: Vec<i32> = vec![work_area.x - rect.x, work_area.right() - rect.right()];
    let mut ys: Vec<i32> = vec![work_area.y - rect.y, work_area.bottom() - rect.bottom()];
    for o in others {
        if near_y(o) {
            xs.extend([
                o.right() - rect.x,
                o.x - rect.right(),
                o.x - rect.x,
                o.right() - rect.right(),
            ]);
        }
        if near_x(o) {
            ys.extend([
                o.bottom() - rect.y,
                o.y - rect.bottom(),
                o.y - rect.y,
                o.bottom() - rect.bottom(),
            ]);
        }
    }
    let best = |d: Vec<i32>| {
        d.into_iter()
            .filter(|v| v.abs() <= threshold)
            .min_by_key(|v| v.abs())
            .unwrap_or(0)
    };
    Rect::new(rect.x + best(xs), rect.y + best(ys), rect.w, rect.h)
}

/// Restores saved placements against the monitors that exist now.
///
/// * Saved monitor present: the card is clamped fully into that monitor's work area (shrunk
///   with its aspect kept when larger than the work area).
/// * Saved monitor missing: the card moves to the primary work area (first usable monitor if
///   none is primary), clamped so it is fully visible; its `monitor` becomes the primary id.
/// * No usable monitor: cards are returned unchanged.
///
/// Cards of a missing monitor lose their old relative position (it is unknown); they are
/// clamped to the nearest point of the primary work area.
pub fn restore(saved: &[CardRect], monitors: &[Monitor]) -> Vec<CardRect> {
    let Some(prim) = primary(monitors) else {
        return saved.to_vec();
    };
    saved
        .iter()
        .map(|c| {
            let target = monitors
                .iter()
                .find(|m| m.id == c.monitor && m.rect.is_valid())
                .unwrap_or(prim);
            CardRect {
                rect: fit_into(c.rect, &target.rect),
                monitor: target.id,
                ..*c
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
