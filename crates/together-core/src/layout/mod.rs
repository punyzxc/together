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
//! If `Vertical`/`Horizontal` overflow the work area, all cards shrink by the same factor.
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
        self.x + self.w
    }
    pub const fn bottom(&self) -> i32 {
        self.y + self.h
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
    if r.is_valid() {
        r.w as f32 / r.h as f32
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
            for c in out.iter_mut().filter(|c| c.visible) {
                c.rect = fit_into(c.rect, &area);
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
        Preset::Vertical | Preset::Horizontal => {
            let (m, g, w0) = (scaled(MARGIN, s), scaled(GAP, s), scaled(CARD_WIDTH, s));
            let vertical = preset == Preset::Vertical;
            let idx: Vec<usize> = (0..out.len()).filter(|&i| out[i].visible).collect();
            let n = idx.len() as i32;
            if n == 0 {
                return out;
            }
            // Natural extent along the main axis.
            let heights: Vec<i32> = idx
                .iter()
                .map(|&i| height_for(w0, aspect(&out[i].rect)))
                .collect();
            let main_total = if vertical {
                heights.iter().sum::<i32>()
            } else {
                w0 * n
            } + g * (n - 1);
            let avail_main = if vertical { area.h } else { area.w } - 2 * m;
            let max_cross = *heights.iter().max().unwrap_or(&1);
            let avail_cross = if vertical { area.w } else { area.h } - 2 * m;
            let cross_need = if vertical { w0 } else { max_cross };
            let f = (avail_main as f32 / main_total as f32)
                .min(avail_cross as f32 / cross_need as f32)
                .clamp(0.0, 1.0);
            let mut cursor = if vertical { area.y + m } else { area.x + m };
            for &i in &idx {
                let w = ((w0 as f32 * f).floor() as i32).max(1);
                let h = height_for(w, aspect(&out[i].rect));
                out[i].rect = if vertical {
                    Rect::new(area.right() - m - w, cursor, w, h)
                } else {
                    Rect::new(cursor, area.y + m, w, h)
                };
                cursor += (if vertical { h } else { w }) + g;
            }
            for &i in &idx {
                out[i].rect = fit_into(out[i].rect, &area);
            }
        }
        Preset::Compact => {
            let (m, g, w0) = (
                scaled(COMPACT_MARGIN, s),
                scaled(COMPACT_GAP, s),
                scaled(COMPACT_WIDTH, s),
            );
            let w = w0.min((area.w - 2 * m).max(1));
            let mut col_x = area.right() - m - w;
            let mut y = area.y + m;
            for c in out.iter_mut().filter(|c| c.visible) {
                let h = height_for(w, aspect(&c.rect));
                if y + h > area.bottom() - m && y > area.y + m {
                    y = area.y + m;
                    col_x -= w + g;
                }
                c.rect = fit_into(Rect::new(col_x, y, w, h), &area);
                y += h + g;
            }
        }
    }
    out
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
