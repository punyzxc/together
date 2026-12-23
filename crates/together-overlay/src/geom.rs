//! Pure geometry: aspect-fill crop, easing, wheel resize, snapping and monitor keeping.

use together_core::layout::{snap, snap_threshold, Rect};

/// Gap between a snapped card and the work-area edge, px at 96 DPI.
const EDGE_MARGIN: f32 = 16.0;
/// Size change per wheel notch.
const WHEEL_STEP: f32 = 1.06;

/// Aspect-fill: the largest `[x, y, w, h]` of ratio `aspect` inside `region`, centred on
/// `focus` (normalized in the region) and clamped to the region.
pub fn fill_crop(region: [f32; 4], aspect: f32, focus: (f32, f32)) -> [f32; 4] {
    let [x, y, w, h] = region;
    if !(aspect.is_finite() && aspect > 0.0 && w > 0.0 && h > 0.0) {
        return region;
    }
    let (cw, ch) = if w / h > aspect {
        (h * aspect, h)
    } else {
        (w, w / aspect)
    };
    let unit = |v: f32| {
        if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.5
        }
    };
    [
        x + (unit(focus.0) * w - cw * 0.5).clamp(0.0, (w - cw).max(0.0)),
        y + (unit(focus.1) * h - ch * 0.5).clamp(0.0, (h - ch).max(0.0)),
        cw,
        ch,
    ]
}

/// One step of a critically damped spring (closed form, stable for any `dt`).
pub(crate) fn spring(x: &mut f32, v: &mut f32, target: f32, omega: f32, dt: f32) {
    let d = *x - target;
    let c = *v + omega * d;
    let e = (-omega * dt).exp();
    *x = target + (d + c * dt) * e;
    *v = (*v - omega * c * dt) * e;
}

/// A size of ratio `aspect` with the same area as `w` x `h`.
pub(crate) fn with_aspect(w: u32, h: u32, aspect: f32) -> (u32, u32) {
    let area = w as f32 * h as f32;
    let nw = (area * aspect).sqrt();
    (nw.round() as u32, (nw / aspect).round() as u32)
}

/// Resizes `rect` about its centre by `notches` wheel notches, keeping the ratio. The short side
/// stays at least `min`; neither side exceeds 80 % of `work` (when known).
pub(crate) fn wheel_resize(rect: Rect, notches: f32, min: i32, work: Option<Rect>) -> Rect {
    let (w, h) = (rect.w.max(1) as f32, rect.h.max(1) as f32);
    let mut k = WHEEL_STEP.powf(notches);
    if let Some(a) = work {
        k = k.min((a.w as f32 * 0.8 / w).min(a.h as f32 * 0.8 / h));
    }
    k = k.max(min as f32 / w.min(h));
    let (nw, nh) = ((w * k).round() as i32, (h * k).round() as i32);
    Rect::new(
        rect.x + (rect.w - nw) / 2,
        rect.y + (rect.h - nh) / 2,
        nw,
        nh,
    )
}

/// Keeps `rect` above the reserved bottom `fraction` of `monitor` (only moves it up).
pub(crate) fn keep_above_reserved(rect: Rect, monitor: Rect, fraction: f32) -> Rect {
    if !(fraction.is_finite() && fraction > 0.0) {
        return rect;
    }
    let limit = monitor.bottom() - (monitor.h as f32 * fraction.min(0.9)).round() as i32;
    if rect.bottom() <= limit {
        return rect;
    }
    Rect::new(rect.x, (limit - rect.h).max(monitor.y), rect.w, rect.h)
}

/// Snaps a dragged video rect to the work-area edges (16 px gap) and to other cards.
/// Without a work area only the cards attract.
pub(crate) fn snap_card(rect: Rect, others: &[Rect], work: Option<Rect>, scale: f32) -> Rect {
    let area = match work {
        Some(w) => {
            let m = (EDGE_MARGIN * scale).round() as i32;
            Rect::new(w.x + m, w.y + m, w.w - 2 * m, w.h - 2 * m)
        }
        // Far enough away that no edge of it can attract.
        None => Rect::new(-1_000_000_000, -1_000_000_000, 2_000_000_000, 2_000_000_000),
    };
    snap(rect, others, area, snap_threshold(scale))
}

/// Moves `rect` fully into `work` (size unchanged, top-left wins when it does not fit).
pub(crate) fn fit_into(rect: Rect, work: Rect) -> Rect {
    Rect::new(
        rect.x.min(work.right() - rect.w).max(work.x),
        rect.y.min(work.bottom() - rect.h).max(work.y),
        rect.w,
        rect.h,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Rect = Rect::new(0, 0, 1920, 1040);

    #[test]
    fn square_card_crops_a_wide_region_around_the_focus() {
        let r = [100.0, 50.0, 160.0, 90.0];
        assert_eq!(fill_crop(r, 1.0, (0.5, 0.5)), [135.0, 50.0, 90.0, 90.0]);
        assert_eq!(fill_crop(r, 1.0, (0.0, 0.5)), [100.0, 50.0, 90.0, 90.0]);
        assert_eq!(fill_crop(r, 1.0, (1.0, 0.5)), [170.0, 50.0, 90.0, 90.0]);
        // A tall card crops width, a very wide card crops height.
        assert_eq!(fill_crop(r, 16.0 / 9.0, (0.2, 0.9)), r);
        assert_eq!(fill_crop(r, 3.2, (0.5, 1.0)), [100.0, 90.0, 160.0, 50.0]);
    }

    #[test]
    fn spring_settles_without_overshoot() {
        let (mut x, mut v) = (0.0, 0.0);
        for _ in 0..8 {
            spring(&mut x, &mut v, 1.0, 23.0, 1.0 / 30.0);
            assert!(x <= 1.0);
        }
        assert!(x > 0.97, "{x}");
    }

    #[test]
    fn aspect_change_keeps_the_area() {
        assert_eq!(with_aspect(320, 180, 1.0), (240, 240));
        assert_eq!(with_aspect(240, 240, 16.0 / 9.0), (320, 180));
    }

    #[test]
    fn wheel_keeps_centre_and_limits() {
        let r = Rect::new(100, 100, 200, 100);
        assert_eq!(
            wheel_resize(r, 1.0, 64, Some(WORK)),
            Rect::new(94, 97, 212, 106)
        );
        let small = wheel_resize(r, -100.0, 64, Some(WORK));
        assert_eq!((small.w, small.h), (128, 64));
        let big = wheel_resize(r, 100.0, 64, Some(WORK));
        assert_eq!((big.w, big.h), (1536, 768));
    }

    #[test]
    fn reserved_bottom_only_pushes_up() {
        let mon = Rect::new(0, 0, 1000, 1000);
        let low = Rect::new(10, 900, 100, 80);
        assert_eq!(keep_above_reserved(low, mon, 0.2).y, 720);
        assert_eq!(keep_above_reserved(low, mon, 0.0), low);
        let high = Rect::new(10, 10, 100, 80);
        assert_eq!(keep_above_reserved(high, mon, 0.2), high);
    }

    #[test]
    fn snaps_to_inset_work_area_and_to_cards() {
        let r = snap_card(Rect::new(22, 500, 200, 100), &[], Some(WORK), 1.0);
        assert_eq!((r.x, r.y), (16, 500));
        let other = Rect::new(5000, 100, 200, 100);
        let r = snap_card(Rect::new(5205, 104, 200, 100), &[other], None, 1.0);
        assert_eq!((r.x, r.y), (5200, 100));
    }

    #[test]
    fn lost_card_is_moved_into_the_work_area() {
        assert_eq!(
            fit_into(Rect::new(4000, -50, 200, 100), WORK),
            Rect::new(1720, 0, 200, 100)
        );
    }
}
