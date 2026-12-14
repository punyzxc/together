//! Pure aspect-lock math for interactive resizing (no Win32 types).

/// Which part of the card is being dragged (mirrors `WMSZ_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edge {
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// A rectangle as (left, top, right, bottom).
pub(crate) type Rect4 = (i32, i32, i32, i32);

/// Adjusts the sizing rectangle `r` to keep `ratio` (width / height) and at least `min` pixels
/// on both sides. The edge opposite to the dragged one stays where it is; for pure left/right
/// edges the width drives, for top/bottom edges the height drives, for corners the width drives.
/// A non-positive or non-finite `ratio` only enforces the minimum size.
pub(crate) fn lock_aspect(r: Rect4, edge: Edge, ratio: f32, min: i32) -> Rect4 {
    let (mut l, mut t, mut rt, mut b) = r;
    let ratio_ok = ratio.is_finite() && ratio > 0.0;
    let (min_w, min_h) = if ratio_ok {
        (
            min.max((min as f32 * ratio).ceil() as i32),
            min.max((min as f32 / ratio).ceil() as i32),
        )
    } else {
        (min, min)
    };
    let mut w = (rt - l).max(min_w);
    let mut h = (b - t).max(min_h);
    if ratio_ok {
        match edge {
            Edge::Top | Edge::Bottom => w = ((h as f32 * ratio).round() as i32).max(min_w),
            _ => h = ((w as f32 / ratio).round() as i32).max(min_h),
        }
        // Rounding may have pushed the other side below its minimum; re-derive from it.
        if h == min_h && (w as f32 / ratio).round() as i32 != h {
            w = ((h as f32 * ratio).round() as i32).max(min_w);
        }
    }
    let left_moves = matches!(edge, Edge::Left | Edge::TopLeft | Edge::BottomLeft);
    let top_moves = matches!(edge, Edge::Top | Edge::TopLeft | Edge::TopRight);
    if left_moves {
        l = rt - w;
    } else {
        rt = l + w;
    }
    if top_moves {
        t = b - h;
    } else {
        b = t + h;
    }
    (l, t, rt, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wh(r: Rect4) -> (i32, i32) {
        (r.2 - r.0, r.3 - r.1)
    }

    #[test]
    fn corner_drag_follows_width() {
        let r = lock_aspect((0, 0, 400, 100), Edge::BottomRight, 2.0, 64);
        assert_eq!(wh(r), (400, 200));
        assert_eq!((r.0, r.1), (0, 0));
    }

    #[test]
    fn vertical_edge_drag_follows_height() {
        let r = lock_aspect((0, 0, 100, 300), Edge::Bottom, 2.0, 64);
        assert_eq!(wh(r), (600, 300));
    }

    #[test]
    fn horizontal_edge_drag_follows_width() {
        let r = lock_aspect((0, 0, 300, 999), Edge::Right, 3.0, 64);
        assert_eq!(wh(r), (300, 100));
    }

    #[test]
    fn opposite_corner_stays_put_for_top_left_drag() {
        // The user pulled the top-left corner to (50, 40); the bottom-right (400, 300) is fixed.
        let r = lock_aspect((50, 40, 400, 300), Edge::TopLeft, 1.0, 64);
        assert_eq!((r.2, r.3), (400, 300));
        assert_eq!(wh(r), (350, 350));
        assert_eq!((r.0, r.1), (50, -50));
    }

    #[test]
    fn top_right_keeps_bottom_left() {
        let r = lock_aspect((10, 0, 210, 40), Edge::TopRight, 2.0, 64);
        assert_eq!((r.0, r.3), (10, 40));
        assert_eq!(wh(r), (200, 100));
    }

    #[test]
    fn minimum_size_is_enforced_with_and_without_lock() {
        let r = lock_aspect((0, 0, 10, 10), Edge::BottomRight, 0.0, 64);
        assert_eq!(wh(r), (64, 64));
        let r = lock_aspect((0, 0, 10, 10), Edge::BottomRight, 2.0, 64);
        assert_eq!(wh(r), (128, 64));
        let r = lock_aspect((0, 0, 10, 10), Edge::BottomRight, 0.5, 64);
        assert_eq!(wh(r), (64, 128));
    }

    #[test]
    fn min_clamp_on_left_edge_keeps_right_edge() {
        let r = lock_aspect((390, 0, 400, 10), Edge::Left, 1.0, 64);
        assert_eq!((r.2, wh(r)), (400, (64, 64)));
    }

    #[test]
    fn invalid_ratio_is_ignored() {
        for ratio in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            let r = lock_aspect((0, 0, 300, 100), Edge::BottomRight, ratio, 64);
            assert_eq!(wh(r), (300, 100), "{ratio}");
        }
    }

    #[test]
    fn result_always_respects_ratio_within_a_pixel() {
        for ratio in [0.5f32, 1.0, 1.7778, 3.84] {
            for w in [64, 100, 333, 1000] {
                for h in [64, 90, 480] {
                    for e in [
                        Edge::Left,
                        Edge::Right,
                        Edge::Top,
                        Edge::Bottom,
                        Edge::TopLeft,
                        Edge::BottomRight,
                    ] {
                        let (rw, rh) = wh(lock_aspect((0, 0, w, h), e, ratio, 64));
                        assert!(rw >= 64 && rh >= 64, "{ratio} {w}x{h} {e:?} -> {rw}x{rh}");
                        let got = rw as f32 / rh as f32;
                        assert!(
                            (got - ratio).abs() <= ratio / rh.min(rw) as f32 + 0.02,
                            "{ratio} {w}x{h} {e:?} -> {rw}x{rh} ({got})"
                        );
                    }
                }
            }
        }
    }
}
