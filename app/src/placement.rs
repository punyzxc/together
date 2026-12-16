//! Initial card layout: cards go to the monitor of the main window and never cover it.

/// Axis-aligned rectangle in physical screen pixels (right/bottom exclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn intersects(&self, o: &Rect) -> bool {
        self.left < o.right && o.left < self.right && self.top < o.bottom && o.top < self.bottom
    }
}

const GAP: i32 = 12;

/// Positions (top-left) for cards of `sizes`, flowing in columns from the right edge of `work`
/// downwards. Avoids `avoid` (the main window), `occupied` (cards already on screen) and
/// earlier cards. Cards that do not fit are
/// clamped inside `work`, overlapping rather than leaving the monitor.
pub fn place_cards(
    work: Rect,
    avoid: Rect,
    occupied: &[Rect],
    sizes: &[(u32, u32)],
) -> Vec<(i32, i32)> {
    let mut placed: Vec<Rect> = occupied.to_vec();
    let mut out = Vec::new();
    let mut col_right = work.right - GAP;
    let mut y = work.top + GAP;
    let mut col_w = 0i32;
    for &(w, h) in sizes {
        let (w, h) = (w as i32, h as i32);
        let mut tries = 0;
        let rect = loop {
            let r = Rect {
                left: col_right - w,
                top: y,
                right: col_right,
                bottom: y + h,
            };
            tries += 1;
            if tries > 64 {
                break r;
            }
            if r.bottom > work.bottom - GAP && y > work.top + GAP {
                // Column is full: next column to the left.
                col_right -= col_w.max(w) + GAP;
                col_w = 0;
                y = work.top + GAP;
                continue;
            }
            if let Some(hit) = std::iter::once(&avoid)
                .chain(placed.iter())
                .find(|b| r.intersects(b))
            {
                y = hit.bottom + GAP;
                continue;
            }
            break r;
        };
        let left = rect.left.clamp(work.left, (work.right - w).max(work.left));
        let top = rect.top.clamp(work.top, (work.bottom - h).max(work.top));
        let r = Rect {
            left,
            top,
            right: left + w,
            bottom: top + h,
        };
        placed.push(r);
        out.push((left, top));
        col_w = col_w.max(w);
        y = r.bottom + GAP;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Rect = Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };

    #[test]
    fn cards_stay_inside_work_area_and_clear_of_main_window_and_each_other() {
        let main = Rect {
            left: 1000,
            top: 100,
            right: 1900,
            bottom: 800,
        };
        let sizes = vec![(320, 180); 8];
        let pos = place_cards(WORK, main, &[], &sizes);
        assert_eq!(pos.len(), 8);
        let rects: Vec<Rect> = pos
            .iter()
            .map(|&(x, y)| Rect {
                left: x,
                top: y,
                right: x + 320,
                bottom: y + 180,
            })
            .collect();
        for (i, r) in rects.iter().enumerate() {
            assert!(r.left >= WORK.left && r.right <= WORK.right, "{r:?}");
            assert!(r.top >= WORK.top && r.bottom <= WORK.bottom, "{r:?}");
            assert!(
                !r.intersects(&main),
                "card {i} covers the main window: {r:?}"
            );
            for o in &rects[..i] {
                assert!(!r.intersects(o), "cards overlap");
            }
        }
    }
}
