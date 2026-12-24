//! Where cards go when the user has not placed them yet, and the ready arrangements.

use together_overlay::CardBounds;

/// A rectangle of the desktop in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Is some of the card on a monitor (or in `area`)? Monitors come and go.
pub fn reachable(b: &CardBounds, area: Area) -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{MonitorFromRect, MONITOR_DEFAULTTONULL};
    let r = RECT {
        left: b.x,
        top: b.y,
        right: b.x + b.width as i32,
        bottom: b.y + b.height as i32,
    };
    let inside = r.left < area.x + area.w
        && r.right > area.x
        && r.top < area.y + area.h
        && r.bottom > area.y;
    // SAFETY: valid rectangle.
    inside || !unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONULL) }.is_invalid()
}

/// `size` around the middle of `b`, kept inside `area` unless the card is on another monitor.
pub fn around(b: &CardBounds, size: (u32, u32), area: Area) -> CardBounds {
    let (w, h) = (size.0 as i32, size.1 as i32);
    let inside = |v: i32, lo: i32, len: i32, side: i32| {
        if v >= lo - side && v <= lo + len {
            v.clamp(lo, (lo + len - side).max(lo))
        } else {
            v
        }
    };
    CardBounds {
        x: inside(b.x + (b.width as i32 - w) / 2, area.x, area.w, w),
        y: inside(b.y + (b.height as i32 - h) / 2, area.y, area.h, h),
        width: size.0,
        height: size.1,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Arrange {
    /// Left and right bottom corners.
    #[default]
    Corners,
    /// One under another at the right edge.
    Right,
    /// One under another at the left edge.
    Left,
    /// Side by side at the top.
    Top,
}

impl Arrange {
    pub const ALL: [Arrange; 4] = [Self::Corners, Self::Right, Self::Left, Self::Top];
}

/// Smallest and largest card height, as a fraction of the screen.
pub const SIZE: std::ops::RangeInclusive<f32> = 0.08..=0.6;
/// Bottom part of the screen left to subtitles.
pub const SUBTITLES: f32 = 0.16;
const GAP: f32 = 0.025;

/// Card size for a height fraction. A square card gets the same visual weight as a wide one.
pub fn size(area: Area, fraction: f32, aspect: f32) -> (u32, u32) {
    let h = area.h as f32 * fraction.clamp(*SIZE.start(), *SIZE.end());
    let h = if aspect < 1.2 { h * 1.2 } else { h };
    let w = (h * aspect).min(area.w as f32 * 0.9);
    (
        (w.round() as u32).max(64),
        ((w / aspect).round() as u32).max(64),
    )
}

/// Places `sizes` in `area`; `subtitles` keeps the bottom free.
pub fn arrange(how: Arrange, area: Area, sizes: &[(u32, u32)], subtitles: bool) -> Vec<CardBounds> {
    let gap = (area.h as f32 * GAP) as i32;
    let floor = if subtitles {
        area.h - (area.h as f32 * SUBTITLES) as i32
    } else {
        area.h - gap
    };
    // Too many cards for one row or column: all of them get smaller.
    let side = |s: &(u32, u32)| if how == Arrange::Top { s.0 } else { s.1 };
    let room = if how == Arrange::Top {
        area.w - 2 * gap
    } else {
        floor - gap
    };
    let rows = if how == Arrange::Corners { 2 } else { 1 };
    let taken = |first: usize| -> i32 {
        let v = sizes.iter().skip(first).step_by(rows);
        v.map(|s| side(s) as i32 + gap).sum::<i32>() - gap
    };
    let count = sizes.len().div_ceil(rows) as i32;
    let gaps = gap * (count - 1).max(0);
    let need = (taken(0) - gaps).max(1);
    let k = ((room - gaps).max(1) as f32 / need as f32).min(1.0);
    let sizes: Vec<(u32, u32)> = sizes
        .iter()
        .map(|&(w, h)| ((w as f32 * k) as u32, (h as f32 * k) as u32))
        .collect();
    let total = sizes.iter().map(|s| side(s) as i32 + gap).sum::<i32>() - gap;
    let mut out = Vec::with_capacity(sizes.len());
    let (mut x, mut y) = match how {
        Arrange::Top => ((area.w - total) / 2, gap),
        _ => (0, ((floor - total) / 2).max(gap)),
    };
    let mut corner = [floor, floor];
    for (i, &(w, h)) in sizes.iter().enumerate() {
        let (iw, ih) = (w as i32, h as i32);
        let (cx, cy) = match how {
            Arrange::Corners => {
                let side = i % 2;
                corner[side] -= ih;
                let at = corner[side];
                corner[side] -= gap;
                (if side == 0 { gap } else { area.w - gap - iw }, at)
            }
            Arrange::Right | Arrange::Left => {
                let at = y;
                y += ih + gap;
                (
                    if how == Arrange::Left {
                        gap
                    } else {
                        area.w - gap - iw
                    },
                    at,
                )
            }
            Arrange::Top => {
                let at = x;
                x += iw + gap;
                (at, y)
            }
        };
        out.push(CardBounds {
            x: area.x + cx.clamp(0, (area.w - iw).max(0)),
            y: area.y + cy.clamp(0, (area.h - ih).max(0)),
            width: w,
            height: h,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL_HD: Area = Area {
        x: 1920,
        y: 0,
        w: 1920,
        h: 1080,
    };

    #[test]
    fn cards_stay_on_the_screen_apart_and_above_the_subtitles() {
        for how in Arrange::ALL {
            for aspect in [16.0 / 9.0, 1.0] {
                for n in 1..=4usize {
                    let s = size(FULL_HD, 0.18, aspect);
                    let v = arrange(how, FULL_HD, &vec![s; n], true);
                    for (i, a) in v.iter().enumerate() {
                        let (r, b) = (a.x + a.width as i32, a.y + a.height as i32);
                        assert!(a.x >= 1920 && r <= 3840 && a.y >= 0, "{how:?} {a:?}");
                        assert!(b <= 908, "{how:?} {n} covers subtitles: {a:?}");
                        for o in &v[..i] {
                            let apart = r <= o.x
                                || o.x + o.width as i32 <= a.x
                                || b <= o.y
                                || o.y + o.height as i32 <= a.y;
                            assert!(apart, "{how:?} {n}: {a:?} {o:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn too_many_cards_get_smaller() {
        let v = arrange(Arrange::Right, FULL_HD, &[(600, 500); 5], false);
        assert!(v.iter().all(|b| b.y >= 0 && b.y + b.height as i32 <= 1080));
    }
}
