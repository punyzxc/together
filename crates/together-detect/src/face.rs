//! Face boxes and five landmarks (YuNet, vendored in `yunet`) and their
//! temporal smoothing. Pure computation: nothing is stored or sent.

use crate::yunet;

/// Faces scoring below this are dropped (upstream keeps everything above 0.2).
const MIN_SCORE: f32 = 0.6;
/// Frames with a side outside this range are not analysed.
const MIN_SIDE: usize = 16;
const MAX_SIDE: usize = 4096;

/// A point in frame pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    /// Horizontal position.
    pub x: f32,
    /// Vertical position.
    pub y: f32,
}

/// A face box in frame pixels; may reach slightly outside the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FaceBox {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

/// One detected face. "Left" and "right" are screen sides:
/// `left_eye.x <= right_eye.x` always holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    /// Detector score in `0..=1`.
    pub score: f32,
    /// Face box.
    pub bbox: FaceBox,
    /// The eye on the right side of the screen.
    pub right_eye: Point,
    /// The eye on the left side of the screen.
    pub left_eye: Point,
    /// Nose tip.
    pub nose: Point,
    /// Middle between the two mouth corners.
    pub mouth: Point,
}

/// Runs the face network. The network is built on the first use and its
/// buffers are reused; everything runs on the calling thread.
#[derive(Default)]
pub struct FaceFinder {
    net: Option<Box<yunet::Detector>>,
    bgr: Vec<u8>,
}

impl FaceFinder {
    /// New finder; allocates nothing until the first [`FaceFinder::find`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Find faces in BGRA rows of `stride` bytes (the last row may be short).
    /// Malformed, tiny or huge input gives an empty list.
    pub fn find(&mut self, bgra: &[u8], width: u32, height: u32, stride: usize) -> Vec<Face> {
        let (w, h) = (width as usize, height as usize);
        let range = MIN_SIDE..=MAX_SIDE;
        if !range.contains(&w) || !range.contains(&h) || stride < w * 4 {
            return Vec::new();
        }
        let need = (h - 1).checked_mul(stride).map(|v| v.saturating_add(w * 4));
        if need.is_none_or(|need| bgra.len() < need) {
            return Vec::new();
        }
        self.bgr.resize(w * h * 3, 0);
        for (y, out) in self.bgr.chunks_exact_mut(w * 3).enumerate() {
            let row = &bgra[y * stride..y * stride + w * 4];
            let (pixels, _) = row.as_chunks::<4>();
            for (dst, &[b, g, r, _]) in out.as_chunks_mut::<3>().0.iter_mut().zip(pixels) {
                *dst = [b, g, r];
            }
        }
        let net = self
            .net
            .get_or_insert_with(|| Box::new(yunet::Detector::new()));
        net.detect_bgr(&self.bgr, w, h, w * 3)
            .iter()
            .filter(|f| f.score >= MIN_SCORE)
            .filter_map(convert)
            .collect()
    }
}

fn convert(f: &yunet::Face) -> Option<Face> {
    let finite = [f.x, f.y, f.width, f.height, f.score]
        .iter()
        .chain(f.landmarks.iter())
        .all(|v| v.is_finite());
    if !finite || f.width <= 0.0 || f.height <= 0.0 {
        return None;
    }
    let p = |i: usize| Point {
        x: f.landmarks[2 * i],
        y: f.landmarks[2 * i + 1],
    };
    // Order the eyes by screen position rather than trusting the model's names.
    let (mut left_eye, mut right_eye) = (p(0), p(1));
    if left_eye.x > right_eye.x {
        std::mem::swap(&mut left_eye, &mut right_eye);
    }
    let (a, b) = (p(3), p(4));
    Some(Face {
        score: f.score,
        bbox: FaceBox {
            x: f.x,
            y: f.y,
            width: f.width,
            height: f.height,
        },
        right_eye,
        left_eye,
        nose: p(2),
        mouth: Point {
            x: (a.x + b.x) / 2.0,
            y: (a.y + b.y) / 2.0,
        },
    })
}

/// Cutoff (Hz) of a face at rest.
const MIN_CUTOFF_HZ: f32 = 0.7;
/// Cutoff added per eye distance per second of movement.
const BETA: f32 = 2.0;
/// Cutoff of the speed estimate.
const D_CUTOFF_HZ: f32 = 0.3;
/// How long a lost face keeps its last position.
const HOLD_MS: u64 = 400;
/// A jump of more than this many face widths is a different face: no smoothing.
const JUMP_WIDTHS: f32 = 1.5;
/// Box corners (2) and the four landmarks.
const CHANNELS: usize = 6;

/// One Euro filter of a 2D point (Casiez, Roussel, Vogel, CHI 2012):
/// a first order low pass whose cutoff is `min_cutoff + beta * |speed|`.
/// Speed is measured in `scale` units per second.
#[derive(Clone, Copy, Debug, Default)]
struct OneEuro {
    value: Point,
    speed: Point,
}

/// `alpha = 1 / (1 + tau / Te)`, `tau = 1 / (2 pi fc)`.
fn alpha(cutoff_hz: f32, dt_s: f32) -> f32 {
    let tau = 1.0 / (std::f32::consts::TAU * cutoff_hz);
    1.0 / (1.0 + tau / dt_s)
}

impl OneEuro {
    fn at(value: Point) -> Self {
        Self {
            value,
            speed: Point::default(),
        }
    }

    fn step(&mut self, raw: Point, dt_s: f32, scale: f32) -> Point {
        let a = alpha(D_CUTOFF_HZ, dt_s);
        let mix = |prev: f32, new: f32, a: f32| prev + a * (new - prev);
        self.speed.x = mix(self.speed.x, (raw.x - self.value.x) / dt_s, a);
        self.speed.y = mix(self.speed.y, (raw.y - self.value.y) / dt_s, a);
        let speed = self.speed.x.hypot(self.speed.y) / scale;
        let a = alpha(MIN_CUTOFF_HZ + BETA * speed, dt_s);
        self.value.x = mix(self.value.x, raw.x, a);
        self.value.y = mix(self.value.y, raw.y, a);
        self.value
    }
}

fn channels(f: &Face) -> [Point; CHANNELS] {
    let b = f.bbox;
    [
        Point { x: b.x, y: b.y },
        Point {
            x: b.x + b.width,
            y: b.y + b.height,
        },
        f.right_eye,
        f.left_eye,
        f.nose,
        f.mouth,
    ]
}

struct Track {
    filters: [OneEuro; CHANNELS],
    out: Face,
    seen_ms: u64,
}

/// Follows the face of one tile: picks it, smooths it, holds it briefly.
#[derive(Default)]
pub struct FaceTracker {
    track: Option<Track>,
}

impl FaceTracker {
    /// New tracker without a face.
    pub fn new() -> Self {
        Self::default()
    }

    /// Forget the face.
    pub fn reset(&mut self) {
        self.track = None;
    }

    /// Feed the faces of one analysed frame taken at `timestamp_ms`. Returns
    /// the smoothed face: the nearest to the followed one, else the largest.
    /// Without a face the last one is returned for 400 ms, then `None`. A
    /// timestamp that does not advance leaves the state unchanged.
    pub fn update(&mut self, faces: &[Face], timestamp_ms: u64) -> Option<Face> {
        if let Some(t) = &self.track {
            if timestamp_ms <= t.seen_ms {
                return Some(t.out);
            }
            if timestamp_ms - t.seen_ms > HOLD_MS {
                self.track = None;
            }
        }
        let centre = |f: &Face| {
            (
                f.bbox.x + f.bbox.width / 2.0,
                f.bbox.y + f.bbox.height / 2.0,
            )
        };
        let area = |f: &Face| f.bbox.width * f.bbox.height;
        let dist = |a: &Face, b: &Face| {
            let ((ax, ay), (bx, by)) = (centre(a), centre(b));
            (ax - bx).hypot(ay - by)
        };
        let picked = match &self.track {
            Some(t) => faces
                .iter()
                .min_by(|a, b| dist(a, &t.out).total_cmp(&dist(b, &t.out))),
            None => faces.iter().max_by(|a, b| area(a).total_cmp(&area(b))),
        };
        let Some(&raw) = picked else {
            return self.track.as_ref().map(|t| t.out);
        };
        match &mut self.track {
            Some(t) if dist(&raw, &t.out) <= JUMP_WIDTHS * t.out.bbox.width => {
                let dt = (timestamp_ms - t.seen_ms) as f32 / 1000.0;
                let eyes = (raw.right_eye.x - raw.left_eye.x)
                    .hypot(raw.right_eye.y - raw.left_eye.y)
                    .max(1.0);
                let mut p = channels(&raw);
                for (point, filter) in p.iter_mut().zip(&mut t.filters) {
                    *point = filter.step(*point, dt, eyes);
                }
                let [tl, br, mut right_eye, mut left_eye, nose, mouth] = p;
                if left_eye.x > right_eye.x {
                    std::mem::swap(&mut left_eye, &mut right_eye);
                }
                t.out = Face {
                    score: raw.score,
                    bbox: FaceBox {
                        x: tl.x,
                        y: tl.y,
                        width: br.x - tl.x,
                        height: br.y - tl.y,
                    },
                    right_eye,
                    left_eye,
                    nose,
                    mouth,
                };
                t.seen_ms = timestamp_ms;
            }
            _ => {
                self.track = Some(Track {
                    filters: channels(&raw).map(OneEuro::at),
                    out: raw,
                    seen_ms: timestamp_ms,
                });
            }
        }
        self.track.as_ref().map(|t| t.out)
    }
}
