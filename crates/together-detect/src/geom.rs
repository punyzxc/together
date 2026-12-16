//! Integer rectangle helper used inside the analysis (sample coordinates).

/// Rectangle in sample pixels: left/top inclusive, right/bottom exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IRect {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
}

impl IRect {
    pub(crate) fn new(l: i32, t: i32, r: i32, b: i32) -> Self {
        Self { l, t, r, b }
    }

    pub(crate) fn w(&self) -> i32 {
        self.r - self.l
    }

    pub(crate) fn h(&self) -> i32 {
        self.b - self.t
    }

    pub(crate) fn area(&self) -> i64 {
        i64::from(self.w().max(0)) * i64::from(self.h().max(0))
    }

    /// Intersection over union; 0 when the union is empty.
    pub(crate) fn iou(&self, o: &IRect) -> f32 {
        let iw = i64::from((self.r.min(o.r) - self.l.max(o.l)).max(0));
        let ih = i64::from((self.b.min(o.b) - self.t.max(o.t)).max(0));
        let inter = iw * ih;
        let union = self.area() + o.area() - inter;
        if union <= 0 {
            0.0
        } else {
            (inter as f64 / union as f64) as f32
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iou_identical_disjoint_and_partial() {
        let a = IRect::new(0, 0, 10, 10);
        assert_eq!(a.iou(&a), 1.0);
        assert_eq!(a.iou(&IRect::new(10, 0, 20, 10)), 0.0);
        // 5x10 overlap, union 150.
        let v = a.iou(&IRect::new(5, 0, 15, 10));
        assert!((v - 50.0 / 150.0).abs() < 1e-6);
    }

    #[test]
    fn iou_of_shifted_tile_matches_spec_value() {
        // R-05: width 160 shifted by 18 px, same height: 142/178.
        let a = IRect::new(80, 39, 240, 129);
        let b = IRect::new(98, 39, 258, 129);
        assert!((a.iou(&b) - 142.0 / 178.0).abs() < 1e-6);
    }

    #[test]
    fn iou_empty_is_zero() {
        let e = IRect::new(3, 3, 3, 3);
        assert_eq!(e.iou(&e), 0.0);
    }
}
