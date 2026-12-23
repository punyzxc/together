//! 478 points on a face and 52 numbers for its expression (MediaPipe Face
//! Landmarker, Apache 2.0, see `models/README.md`), without a foreign runtime.

mod flat;
mod head;
mod kernels;
mod net;
mod rigid;

pub use head::{Head, HeadTracker};
pub use rigid::{Fit, Turn};

use net::Net;

/// Side of the square picture the network looks at.
pub const SIDE: usize = 256;
/// Number of points on a face.
pub const POINTS: usize = 478;
/// Number of expression values, in the order of [`Expression`].
pub const EXPRESSIONS: usize = 52;

static LANDMARKS: &[u8] = include_bytes!("../../models/face_landmarks_detector.tflite");
static BLENDSHAPES: &[u8] = include_bytes!("../../models/face_blendshapes.tflite");

/// The points the expression network looks at.
#[rustfmt::skip]
const LOOKED_AT: [u16; 146] = [
    0, 1, 4, 5, 6, 7, 8, 10, 13, 14, 17, 21, 33, 37, 39, 40, 46, 52, 53, 54, 55, 58, 61, 63, 65,
    66, 67, 70, 78, 80, 81, 82, 84, 87, 88, 91, 93, 95, 103, 105, 107, 109, 127, 132, 133, 136,
    144, 145, 146, 148, 149, 150, 152, 153, 154, 155, 157, 158, 159, 160, 161, 162, 163, 168,
    172, 173, 176, 178, 181, 185, 191, 195, 197, 234, 246, 249, 251, 263, 267, 269, 270, 276,
    282, 283, 284, 285, 288, 291, 293, 295, 296, 297, 300, 308, 310, 311, 312, 314, 317, 318,
    321, 323, 324, 332, 334, 336, 338, 356, 361, 362, 365, 373, 374, 375, 377, 378, 379, 380,
    381, 382, 384, 385, 386, 387, 388, 389, 390, 397, 398, 400, 402, 405, 409, 415, 454, 466,
    468, 469, 470, 471, 472, 473, 474, 475, 476, 477,
];

/// The two networks and their buffers.
pub struct MeshNet {
    landmarks: Net,
    expressions: Net,
    looked_at: Vec<f32>,
}

impl MeshNet {
    /// Unpacks the networks (some milliseconds, about 20 MB).
    pub fn new() -> Self {
        MeshNet {
            landmarks: Net::load(LANDMARKS),
            expressions: Net::load(BLENDSHAPES),
            looked_at: Vec::with_capacity(2 * LOOKED_AT.len()),
        }
    }

    /// Finds the points in a `SIDE` x `SIDE` picture, R G B in `0..=1`. Returns
    /// them as x, y (pixels) and depth, and how sure it is that this is a face
    /// (`0..=1`).
    pub fn points(&mut self, rgb: &[f32]) -> (&[[f32; 3]], f32) {
        assert_eq!(rgb.len(), SIDE * SIDE * 3);
        self.landmarks.run(rgb);
        let sure = 1.0 / (1.0 + (-self.landmarks.output(1)[0]).exp());
        (self.landmarks.output(0).as_chunks::<3>().0, sure)
    }

    /// The expression that belongs to `POINTS` points; their scale and place do
    /// not matter, but x and y must have the same scale.
    pub fn expression(&mut self, points: &[[f32; 2]]) -> [f32; EXPRESSIONS] {
        assert_eq!(points.len(), POINTS);
        self.looked_at.clear();
        for i in LOOKED_AT {
            self.looked_at.extend(points[usize::from(i)]);
        }
        self.expressions.run(&self.looked_at);
        let mut out = [0.0; EXPRESSIONS];
        out.copy_from_slice(self.expressions.output(0));
        out
    }
}

impl Default for MeshNet {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAINTING: &[u8] = include_bytes!("../../tests/fixtures/painting_160x180.bgr");
    /// Results of the original runtime for the same picture.
    const REFERENCE: &[u8] = include_bytes!("../../tests/fixtures/face_mesh_reference.f32");

    fn picture() -> Vec<f32> {
        (0..SIDE * SIDE)
            .flat_map(|i| {
                let (x, y) = (i % SIDE * 160 / SIDE, i / SIDE * 180 / SIDE);
                let p = &PAINTING[(y * 160 + x) * 3..][..3];
                [p[2], p[1], p[0]].map(|v| f32::from(v) / 255.0)
            })
            .collect()
    }

    fn reference() -> Vec<f32> {
        let v = REFERENCE.as_chunks::<4>().0.iter();
        v.map(|b| f32::from_le_bytes(*b)).collect()
    }

    fn largest(a: impl Iterator<Item = f32>, b: &[f32]) -> f32 {
        a.zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn both_networks_agree_with_the_original() {
        let want = reference();
        let mut net = MeshNet::new();
        for _ in 0..2 {
            let (points, sure) = net.points(&picture());
            let off = largest(points.iter().flatten().copied(), &want[..1434]);
            let flat: Vec<[f32; 2]> = points.iter().map(|p| [p[0], p[1]]).collect();
            let shapes = net.expression(&flat);
            let off2 = largest(shapes.into_iter(), &want[1436..]);
            eprintln!("points {off:.5} px, expression {off2:.6}, sure {sure:.5}");
            assert!(off < 0.02 && off2 < 0.001 && sure > 0.99);
        }
        eprintln!(
            "memory {:.1} + {:.1} MB",
            net.landmarks.memory() as f32 / 1e6,
            net.expressions.memory() as f32 / 1e6
        );
    }

    #[test]
    fn running_needs_no_more_memory() {
        let mut net = MeshNet::new();
        let p = picture();
        let look = |net: &mut MeshNet| {
            let flat: Vec<[f32; 2]> = net.points(&p).0.iter().map(|p| [p[0], p[1]]).collect();
            net.expression(&flat);
            net.landmarks.memory() + net.expressions.memory()
        };
        let first = look(&mut net);
        assert!(first < 14_000_000, "{first} bytes");
        for _ in 0..30 {
            assert_eq!(look(&mut net), first);
        }
    }

    #[test]
    fn an_old_processor_gets_the_same_result() {
        let want = reference();
        let mut net = MeshNet::new();
        net.landmarks.plain();
        net.expressions.plain();
        let (points, _) = net.points(&picture());
        assert!(largest(points.iter().flatten().copied(), &want[..1434]) < 0.02);
        let flat: Vec<[f32; 2]> = points.iter().map(|p| [p[0], p[1]]).collect();
        assert!(largest(net.expression(&flat).into_iter(), &want[1436..]) < 0.001);
    }

    #[test]
    fn what_is_no_face_is_said_to_be_none() {
        let mut net = MeshNet::new();
        assert!(net.points(&vec![0.0; SIDE * SIDE * 3]).1 < 0.01);
    }

    #[test]
    #[ignore = "timing, run in release"]
    fn time() {
        let (mut net, p) = (MeshNet::new(), picture());
        let mut ms = [Vec::new(), Vec::new()];
        for _ in 0..60 {
            let t = std::time::Instant::now();
            let flat: Vec<[f32; 2]> = net.points(&p).0.iter().map(|p| [p[0], p[1]]).collect();
            ms[0].push(t.elapsed().as_secs_f64() * 1e3);
            let t = std::time::Instant::now();
            net.expression(&flat);
            ms[1].push(t.elapsed().as_secs_f64() * 1e3);
        }
        for (name, mut v) in ["points", "expression"].iter().zip(ms) {
            v.sort_by(f64::total_cmp);
            eprintln!("{name}: median {:.2} ms, best {:.2} ms", v[30], v[0]);
        }
    }
}
