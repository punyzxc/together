//! Place and turn of the head: the known shape of a face is laid over the points
//! that were found (weighted, least squares; Horn 1987).

/// Points that hardly move with the expression, their weights and their places
/// on the model face in centimetres: x to the right of the picture, y up, z to
/// the viewer. From the MediaPipe face geometry (Apache 2.0).
#[rustfmt::skip]
const BASIS: [(usize, f32, [f32; 3]); 33] = [
    (4, 0.070910, [0.0000, -0.4632, 7.5866]),
    (6, 0.032100, [0.0000, 2.4733, 5.7886]),
    (10, 0.008447, [0.0000, 8.2618, 4.4815]),
    (33, 0.058724, [-4.4459, 2.6640, 3.1734]),
    (54, 0.007667, [-6.2793, 6.6154, 1.4259]),
    (67, 0.009078, [-3.5240, 8.0060, 3.7292]),
    (117, 0.009792, [-5.2587, 0.9458, 2.9743]),
    (119, 0.014565, [-3.3007, 0.8616, 3.8728]),
    (121, 0.018591, [-1.8207, 1.4680, 4.2241]),
    (127, 0.005198, [-7.7431, 2.3650, -2.0052]),
    (129, 0.120625, [-1.7858, -0.9783, 4.8505]),
    (132, 0.005560, [-7.2709, -2.8909, -2.2525]),
    (133, 0.053286, [-1.8564, 2.5852, 3.7579]),
    (136, 0.066890, [-5.0853, -7.1786, 0.7147]),
    (143, 0.014817, [-6.4076, 2.2360, 1.5608]),
    (147, 0.014263, [-6.2349, -1.9444, 1.6635]),
    (198, 0.025462, [-1.2468, 0.2303, 5.6810]),
    (205, 0.047252, [-3.8329, -1.5373, 4.1377]),
    (263, 0.058724, [4.4459, 2.6640, 3.1734]),
    (284, 0.007667, [6.2793, 6.6154, 1.4259]),
    (297, 0.009078, [3.5240, 8.0060, 3.7292]),
    (346, 0.009792, [5.2587, 0.9458, 2.9743]),
    (348, 0.014565, [3.3007, 0.8616, 3.8728]),
    (350, 0.018591, [1.8207, 1.4680, 4.2241]),
    (356, 0.005198, [7.7431, 2.3650, -2.0052]),
    (358, 0.120625, [1.7858, -0.9783, 4.8505]),
    (361, 0.005560, [7.2709, -2.8909, -2.2525]),
    (362, 0.053286, [1.8564, 2.5852, 3.7579]),
    (365, 0.066890, [5.0853, -7.1786, 0.7147]),
    (372, 0.014817, [6.4076, 2.2360, 1.5608]),
    (376, 0.014263, [6.2349, -1.9444, 1.6635]),
    (420, 0.025462, [1.2468, 0.2303, 5.6810]),
    (425, 0.047252, [3.8329, -1.5373, 4.1377]),
];

/// A turn as a unit quaternion `[w, x, y, z]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn(pub [f32; 4]);

impl Turn {
    /// Looking straight into the camera.
    pub const FRONT: Turn = Turn([1.0, 0.0, 0.0, 0.0]);

    fn unit(q: [f32; 4]) -> Turn {
        let n = q.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
        Turn(q.map(|v| v / n))
    }

    /// Turn of `degrees` around an axis of length one.
    pub fn around(axis: [f32; 3], degrees: f32) -> Turn {
        let (s, c) = (degrees.to_radians() / 2.0).sin_cos();
        Turn::unit([c, axis[0] * s, axis[1] * s, axis[2] * s])
    }

    /// Rotates a point.
    pub fn apply(&self, p: [f32; 3]) -> [f32; 3] {
        let [w, x, y, z] = self.0;
        let t = [
            2.0 * (y * p[2] - z * p[1]),
            2.0 * (z * p[0] - x * p[2]),
            2.0 * (x * p[1] - y * p[0]),
        ];
        [
            p[0] + w * t[0] + y * t[2] - z * t[1],
            p[1] + w * t[1] + z * t[0] - x * t[2],
            p[2] + w * t[2] + x * t[1] - y * t[0],
        ]
    }

    /// The opposite turn.
    pub fn back(&self) -> Turn {
        let [w, x, y, z] = self.0;
        Turn([w, -x, -y, -z])
    }

    /// `self` moved towards `to` by the share `t`.
    pub fn towards(&self, to: &Turn, t: f32) -> Turn {
        let dot: f32 = self.0.iter().zip(to.0).map(|(a, b)| a * b).sum();
        // The same turn has two signs: take the near one.
        let sign = if dot < 0.0 { -1.0 } else { 1.0 };
        Turn::unit(std::array::from_fn(|i| {
            self.0[i] + (sign * to.0[i] - self.0[i]) * t
        }))
    }

    /// Angle to another turn in degrees.
    pub fn angle_to(&self, other: &Turn) -> f32 {
        let dot: f32 = self.0.iter().zip(other.0).map(|(a, b)| a * b).sum();
        2.0 * dot.abs().min(1.0).acos().to_degrees()
    }

    /// Yaw (positive: the nose points to the right of the picture), pitch
    /// (positive: up) and roll (positive: clockwise in the picture), degrees.
    pub fn angles(&self) -> [f32; 3] {
        let nose = self.apply([0.0, 0.0, 1.0]);
        let right = self.apply([1.0, 0.0, 0.0]);
        let yaw = nose[0].atan2(nose[2]);
        let pitch = nose[1].clamp(-1.0, 1.0).asin();
        // What is left of "right" once yaw and pitch are taken back.
        let level = [yaw.cos(), 0.0, -yaw.sin()];
        let up = [
            -pitch.sin() * yaw.sin(),
            pitch.cos(),
            -pitch.sin() * yaw.cos(),
        ];
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let roll = -dot(right, up).atan2(dot(right, level));
        [yaw, pitch, roll].map(f32::to_degrees)
    }
}

/// The model face laid over the points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub turn: Turn,
    /// Pixels per centimetre of the model face.
    pub scale: f32,
    /// Picture place of the middle of the head (origin of the model).
    pub centre: [f32; 2],
    /// The same with depth, y up.
    pub(super) origin: [f32; 3],
}

impl Fit {
    /// From the coordinates of the head to the picture: x, y in pixels.
    pub fn place(&self, p: [f32; 3]) -> [f32; 2] {
        let q = self.turn.apply(p);
        [
            self.centre[0] + q[0] * self.scale,
            self.centre[1] - q[1] * self.scale,
        ]
    }

    /// From a found point to the coordinates of the head.
    pub fn inside(&self, p: [f32; 3]) -> [f32; 3] {
        let up = [p[0], -p[1], -p[2]];
        let d = std::array::from_fn(|i| (up[i] - self.origin[i]) / self.scale);
        self.turn.back().apply(d)
    }
}

/// Lays the model face over found points: x, y (down) in pixels, depth in the
/// same scale and growing away from the viewer.
pub fn fit(points: &[[f32; 3]]) -> Option<Fit> {
    let found = |i: usize| {
        let p = points[i];
        [p[0], -p[1], -p[2]]
    };
    let total: f32 = BASIS.iter().map(|b| b.1).sum();
    let mean = |f: &dyn Fn(usize) -> [f32; 3]| -> [f32; 3] {
        let mut m = [0.0; 3];
        for (n, b) in BASIS.iter().enumerate() {
            let p = f(n);
            (0..3).for_each(|k| m[k] += b.1 * p[k] / total);
        }
        m
    };
    let model = mean(&|n| BASIS[n].2);
    let seen = mean(&|n| found(BASIS[n].0));
    // Covariance of the two shapes and their sizes.
    let mut s = [[0.0f64; 3]; 3];
    let (mut a2, mut b2) = (0.0f64, 0.0f64);
    for (i, w, m) in BASIS {
        let p = found(i);
        for r in 0..3 {
            let a = f64::from(m[r] - model[r]);
            a2 += f64::from(w) * a * a;
            let d = f64::from(p[r] - seen[r]);
            b2 += f64::from(w) * d * d;
            for (c, s) in s[r].iter_mut().enumerate() {
                *s += f64::from(w) * a * f64::from(p[c] - seen[c]);
            }
        }
    }
    if a2 <= 0.0 || b2 <= 0.0 || !b2.is_finite() {
        return None;
    }
    let n = [
        [
            s[0][0] + s[1][1] + s[2][2],
            s[1][2] - s[2][1],
            s[2][0] - s[0][2],
            s[0][1] - s[1][0],
        ],
        [
            s[1][2] - s[2][1],
            s[0][0] - s[1][1] - s[2][2],
            s[0][1] + s[1][0],
            s[2][0] + s[0][2],
        ],
        [
            s[2][0] - s[0][2],
            s[0][1] + s[1][0],
            s[1][1] - s[0][0] - s[2][2],
            s[1][2] + s[2][1],
        ],
        [
            s[0][1] - s[1][0],
            s[2][0] + s[0][2],
            s[1][2] + s[2][1],
            s[2][2] - s[0][0] - s[1][1],
        ],
    ];
    // Largest eigenvector by power iteration; the shift makes it the dominant one.
    let shift: f64 = n.iter().flatten().map(|v| v.abs()).sum();
    let mut q = [1.0f64, 0.01, 0.02, 0.03];
    for _ in 0..400 {
        let mut next: [f64; 4] =
            std::array::from_fn(|r| shift * q[r] + (0..4).map(|c| n[r][c] * q[c]).sum::<f64>());
        let len = next.iter().map(|v| v * v).sum::<f64>().sqrt();
        next.iter_mut().for_each(|v| *v /= len);
        let moved: f64 = next.iter().zip(q).map(|(a, b)| (a - b).abs()).sum();
        q = next;
        if moved < 1e-9 {
            break;
        }
    }
    let turn = Turn::unit(q.map(|v| v as f32));
    let scale = (b2 / a2).sqrt() as f32;
    let m = turn.apply(model);
    let origin: [f32; 3] = std::array::from_fn(|k| seen[k] - m[k] * scale);
    Some(Fit {
        turn,
        scale,
        centre: [origin[0], -origin[1]],
        origin,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_known_turn_is_found_again() {
        for (yaw, pitch, roll) in [
            (0.0, 0.0, 0.0),
            (35.0, 0.0, 0.0),
            (-60.0, 20.0, 10.0),
            (15.0, -25.0, -40.0),
        ] {
            // Roll first, then pitch, then yaw.
            let all = |p| {
                let p = Turn::around([0.0, 0.0, 1.0], -roll).apply(p);
                let p = Turn::around([1.0, 0.0, 0.0], -pitch).apply(p);
                Turn::around([0.0, 1.0, 0.0], yaw).apply(p)
            };
            let mut points = vec![[0.0; 3]; 478];
            for (i, _, m) in BASIS {
                let p = all(m);
                points[i] = [300.0 + p[0] * 12.0, 200.0 - p[1] * 12.0, -p[2] * 12.0];
            }
            let f = fit(&points).expect("fit");
            let got = f.turn.angles();
            for (g, w) in got.iter().zip([yaw, pitch, roll]) {
                assert!((g - w).abs() < 0.1, "{got:?} is not {yaw} {pitch} {roll}");
            }
            assert!((f.scale - 12.0).abs() < 0.01);
            assert!((f.centre[0] - 300.0).hypot(f.centre[1] - 200.0) < 0.05);
            let (i, _, m) = BASIS[3];
            let q = f.place(m);
            assert!((q[0] - points[i][0]).hypot(q[1] - points[i][1]) < 0.1);
            let back = f.inside(points[i]);
            assert!(back.iter().zip(m).all(|(a, b)| (a - b).abs() < 0.02));
        }
    }

    #[test]
    fn halfway_between_two_turns() {
        let a = Turn::around([0.0, 1.0, 0.0], 40.0);
        let half = Turn::FRONT.towards(&a, 0.5);
        assert!((half.angle_to(&Turn::FRONT) - 20.0).abs() < 0.5);
        assert!(Turn(a.0.map(|v| -v)).angle_to(&a) < 0.1);
    }
}
