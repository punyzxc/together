//! Pure region maths: turning a mouse drag on the still into validated normalized regions.

use together_core::{ContentSize, PixelRect, RegionRect};

/// At most this many participant regions (cards) per source.
pub const MAX_REGIONS: usize = 8;
/// A region must be at least this many source pixels on both sides.
pub const MIN_REGION_PX: u32 = 16;
/// Initial card width never exceeds this (physical pixels).
pub const MAX_CARD_WIDTH: u32 = 640;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionRejected {
    TooSmall,
    TooMany,
    Invalid,
}

/// Two drag corners in any order (normalized, may lie outside 0..1) to a clamped region.
pub fn region_from_drag(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    content: ContentSize,
) -> Result<RegionRect, RegionRejected> {
    if content.is_empty() || ![x0, y0, x1, y1].iter().all(|v| v.is_finite()) {
        return Err(RegionRejected::Invalid);
    }
    let (lx, rx) = (x0.min(x1).clamp(0.0, 1.0), x0.max(x1).clamp(0.0, 1.0));
    let (ty, by) = (y0.min(y1).clamp(0.0, 1.0), y0.max(y1).clamp(0.0, 1.0));
    let (w, h) = (rx - lx, by - ty);
    let (pw, ph) = (
        (w * content.width as f32).round(),
        (h * content.height as f32).round(),
    );
    if pw < MIN_REGION_PX as f32 || ph < MIN_REGION_PX as f32 {
        return Err(RegionRejected::TooSmall);
    }
    RegionRect::new(lx, ty, w, h).map_err(|_| RegionRejected::Invalid)
}

/// The region in source pixels (never empty, always inside the content).
pub fn region_pixels(r: RegionRect, content: ContentSize) -> Option<PixelRect> {
    r.to_pixels(content)
}

/// Adds a region unless the limit is reached.
pub fn try_add(list: &mut Vec<RegionRect>, r: RegionRect) -> Result<(), RegionRejected> {
    if list.len() >= MAX_REGIONS {
        return Err(RegionRejected::TooMany);
    }
    list.push(r);
    Ok(())
}

/// Initial card size from the region's pixel size: aspect kept, width capped at
/// [`MAX_CARD_WIDTH`], both sides at least the overlay minimum (the minimum wins over aspect
/// for extreme ratios).
pub fn initial_card_size(region_px: (u32, u32)) -> (u32, u32) {
    let min = together_overlay::MIN_CARD_SIZE as u32;
    let (mut w, mut h) = (region_px.0.max(1) as f32, region_px.1.max(1) as f32);
    if w > MAX_CARD_WIDTH as f32 {
        let s = MAX_CARD_WIDTH as f32 / w;
        w *= s;
        h *= s;
    }
    let small = w.min(h);
    if small < min as f32 {
        let s = min as f32 / small;
        w *= s;
        h *= s;
    }
    (
        (w.round() as u32).clamp(min, MAX_CARD_WIDTH.max(min)),
        (h.round() as u32).max(min),
    )
}
