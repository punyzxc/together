//! Pure shape-mask math, mirroring the signed distance functions of `shader.hlsl`.
//!
//! Used for hit-testing and for the window region.
//! The input window is clipped to it (`SetWindowRgn`), so clicks outside the visible shape reach
//! whatever lies beneath. No Win32 types here, so it is unit-testable.

use together_core::Shape;

fn len(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

fn sd_round(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let (qx, qy) = (px.abs() - bx + r, py.abs() - by + r);
    qx.max(qy).min(0.0) + len(qx.max(0.0), qy.max(0.0)) - r
}

fn sd_ellipse(px: f32, py: f32, rx: f32, ry: f32) -> f32 {
    let k0 = len(px / rx, py / ry);
    let k1 = len(px / (rx * rx), py / (ry * ry));
    if k1 > 0.0 {
        k0 * (k0 - 1.0) / k1
    } else {
        -rx.min(ry)
    }
}

fn sd_heart(px: f32, py: f32) -> f32 {
    let px = px.abs();
    let d2 = |x: f32, y: f32| x * x + y * y;
    if py + px > 1.0 {
        return d2(px - 0.25, py - 0.75).sqrt() - 2f32.sqrt() / 4.0;
    }
    let m = 0.5 * (px + py).max(0.0);
    let v = d2(px, py - 1.0).min(d2(px - m, py - m)).sqrt();
    if px - py >= 0.0 {
        v
    } else {
        -v
    }
}

/// Signed distance (pixels, negative inside) of the point (`x`, `y`) measured from the card's
/// top-left corner, for a `w` x `h` card. Same shapes as the pixel shader.
pub(crate) fn signed_distance(shape: Shape, w: f32, h: f32, x: f32, y: f32) -> f32 {
    let (px, py) = (x - w * 0.5, y - h * 0.5);
    match shape {
        Shape::Rect | Shape::Square => sd_round(px, py, w * 0.5, h * 0.5, 0.0),
        Shape::Rounded { radius } => sd_round(
            px,
            py,
            w * 0.5,
            h * 0.5,
            radius.max(0.0).min(w.min(h) * 0.5),
        ),
        Shape::Circle => len(px, py) - w.min(h) * 0.5,
        Shape::Oval => sd_ellipse(px, py, w * 0.5, h * 0.5),
        Shape::Heart => {
            let s = w.min(h) * 0.5 / 0.62;
            sd_heart(px / s, -py / s + 0.6) * s
        }
    }
}

/// Whether the pixel (`x`, `y`) of a `w` x `h` card is covered by the shape (pixel centre test).
pub(crate) fn contains(shape: Shape, w: i32, h: i32, x: i32, y: i32) -> bool {
    if x < 0 || y < 0 || x >= w || y >= h {
        return false;
    }
    signed_distance(shape, w as f32, h as f32, x as f32 + 0.5, y as f32 + 0.5) <= 0.0
}

/// The covered pixels as `(y0, y1, x0, x1)` half-open runs, used to build the window region of
/// the input window. Rows are sampled two pixels at a time (the window is invisible).
pub(crate) fn spans(shape: Shape, w: i32, h: i32) -> Vec<(i32, i32, i32, i32)> {
    if matches!(shape, Shape::Rect | Shape::Square) {
        return vec![(0, h, 0, w)];
    }
    let mut out = Vec::new();
    let mut y = 0;
    while y < h {
        let y1 = (y + 2).min(h);
        let row = (y + y1 - 1) / 2;
        let inside = |x: i32| contains(shape, w, h, x, row);
        // Coarse scan, then refine every transition to the pixel.
        let (mut start, mut prev_x, mut prev) = (None, -1, false);
        let mut x = 0;
        loop {
            let cur = x < w && inside(x);
            if cur != prev {
                let mut edge = prev_x + 1;
                while edge < x.min(w) && inside(edge) == prev {
                    edge += 1;
                }
                match start.take() {
                    Some(s) => out.push((y, y1, s, edge)),
                    None => start = Some(edge),
                }
            }
            if x >= w {
                break;
            }
            (prev_x, prev) = (x, cur);
            x = (x + 4).min(w);
        }
        y = y1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_covers_everything_inside_the_window() {
        for s in [Shape::Rect, Shape::Square] {
            assert!(contains(s, 100, 80, 0, 0));
            assert!(contains(s, 100, 80, 99, 79));
            assert!(!contains(s, 100, 80, 100, 10));
            assert!(!contains(s, 100, 80, -1, 10));
        }
    }

    #[test]
    fn rounded_cuts_the_corner_but_not_the_edge_middle() {
        let s = Shape::Rounded { radius: 20.0 };
        assert!(!contains(s, 200, 100, 0, 0));
        assert!(contains(s, 200, 100, 100, 0));
        assert!(contains(s, 200, 100, 0, 50));
        assert!(contains(s, 200, 100, 20, 20));
        // A radius larger than half the short side is clamped to a capsule.
        let cap = Shape::Rounded { radius: 500.0 };
        assert!(!contains(cap, 200, 100, 2, 2));
        assert!(contains(cap, 200, 100, 100, 1));
    }

    #[test]
    fn circle_uses_the_short_side() {
        assert!(contains(Shape::Circle, 200, 100, 100, 50));
        assert!(contains(Shape::Circle, 200, 100, 100, 1));
        assert!(!contains(Shape::Circle, 200, 100, 51, 2));
        assert!(!contains(Shape::Circle, 100, 100, 3, 3));
        assert!(contains(Shape::Circle, 100, 100, 50, 3));
    }

    #[test]
    fn oval_fills_the_window_axes_not_the_corners() {
        assert!(contains(Shape::Oval, 200, 100, 1, 50));
        assert!(contains(Shape::Oval, 200, 100, 100, 1));
        assert!(!contains(Shape::Oval, 200, 100, 5, 5));
        assert!(!contains(Shape::Oval, 200, 100, 195, 95));
    }

    #[test]
    fn heart_has_a_notch_and_a_tip() {
        let (w, h) = (200, 200);
        // Centre is inside, the top corners and the bottom corners are outside.
        assert!(contains(Shape::Heart, w, h, 100, 100));
        assert!(!contains(Shape::Heart, w, h, 2, 2));
        assert!(!contains(Shape::Heart, w, h, 197, 197));
        assert!(!contains(Shape::Heart, w, h, 2, 197));
        // The heart is mirror-symmetric around the vertical axis.
        for (x, y) in [
            (40, 60),
            (60, 40),
            (30, 90),
            (80, 150),
            (100, 175),
            (20, 40),
        ] {
            assert_eq!(
                contains(Shape::Heart, w, h, x, y),
                contains(Shape::Heart, w, h, w - 1 - x, y),
                "({x},{y})"
            );
        }
        // The cleft between the lobes is empty at the very top centre, the tip lower down is not.
        assert!(!contains(Shape::Heart, w, h, 100, 0));
    }

    #[test]
    fn coverage_fraction_matches_the_expected_areas() {
        let frac = |s| {
            let n = 200;
            let c = (0..n)
                .flat_map(|y| (0..n).map(move |x| (x, y)))
                .filter(|&(x, y)| contains(s, n, n, x, y))
                .count();
            c as f32 / (n * n) as f32
        };
        assert!((frac(Shape::Circle) - std::f32::consts::FRAC_PI_4).abs() < 0.01);
        assert!((frac(Shape::Oval) - std::f32::consts::FRAC_PI_4).abs() < 0.01);
        let heart = frac(Shape::Heart);
        assert!((0.45..0.7).contains(&heart), "heart coverage {heart}");
    }

    #[test]
    fn spans_cover_the_shape_and_nothing_else() {
        for shape in [Shape::Circle, Shape::Heart, Shape::Rounded { radius: 30.0 }] {
            let spans = spans(shape, 201, 151);
            let hit = |x: i32, y: i32| {
                spans
                    .iter()
                    .any(|&(y0, y1, x0, x1)| y >= y0 && y < y1 && x >= x0 && x < x1)
            };
            let mut wrong = 0;
            for y in 0..151 {
                for x in 0..201 {
                    wrong += usize::from(hit(x, y) != contains(shape, 201, 151, x, y));
                }
            }
            // Only the two-row sampling differs: at most about a pixel along the outline.
            assert!(wrong < 500, "{shape:?}: {wrong}");
            assert!(!hit(1, 1), "{shape:?}");
            assert!(hit(100, 75), "{shape:?}");
        }
    }
}
