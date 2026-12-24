//! Things worn on the head in three dimensions: their data, and where the head is.
//!
//! Lengths are centimetres of the head, the origin is its middle: x to the right of the
//! picture, y up, z to the viewer.

pub(crate) mod stage;

use std::sync::Arc;
use std::time::Instant;

/// How a surface looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Material {
    /// Linear, not gamma encoded.
    pub colour: [f32; 3],
    pub roughness: f32,
    pub metal: f32,
    /// Clear lacquer on top.
    pub coat: f32,
    /// Soft shine at the edges, as velvet has.
    pub sheen: f32,
    pub opacity: f32,
}

/// Size of a packed vertex: place as four, normal as four small signed numbers.
pub(crate) const VERTEX: usize = 12;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Part {
    pub material: Material,
    /// Length of the largest packed coordinate.
    pub size: f32,
    pub vertices: Vec<u8>,
    pub indices: Vec<u16>,
}

/// A shape made of parts.
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub(crate) parts: Vec<Part>,
}

impl Model {
    /// Reads a `.mesh` file (see `design/v3/models/README.md`). `None` if it is damaged.
    pub fn parse(file: &[u8]) -> Option<Model> {
        let mut at = 0usize;
        let mut take = |n: usize| {
            let part = file.get(at..at.checked_add(n)?);
            at += n;
            part
        };
        let u32_of = |b: &[u8]| b.try_into().ok().map(u32::from_le_bytes);
        let many = u32_of(take(4)?)?;
        let mut parts = Vec::new();
        for _ in 0..many.min(16) {
            let head = take(44)?;
            let (words, _) = head.as_chunks::<4>();
            let f = |i: usize| f32::from_le_bytes(words[i]);
            let (vertices, indices) = (u32_of(&words[9])? as usize, u32_of(&words[10])? as usize);
            if vertices > 65_536 || indices > 1_000_000 || indices % 3 != 0 {
                return None;
            }
            let v = take(vertices * VERTEX)?.to_vec();
            let i: Vec<u16> = take(indices * 2)?
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes(*b))
                .collect();
            if i.iter().any(|i| usize::from(*i) >= vertices) || !(0..9).all(|n| f(n).is_finite()) {
                return None;
            }
            take(indices * 2 % 4)?;
            parts.push(Part {
                material: Material {
                    colour: [f(0), f(1), f(2)],
                    roughness: f(3),
                    metal: f(4),
                    coat: f(5),
                    sheen: f(6),
                    opacity: f(7),
                },
                size: f(8),
                vertices: v,
                indices: i,
            });
        }
        (!parts.is_empty()).then_some(Model { parts })
    }
}

/// What a piece keeps its distance to. Faces differ: glasses sit on the bridge of this nose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    Head = 0,
    /// Bridge of the nose.
    Bridge = 1,
    /// Tip of the nose.
    Nose = 2,
    /// Between nose and upper lip; moves when the mouth does.
    Lip = 3,
}

/// Number of [`Hold`]s.
pub const HOLDS: usize = 4;

/// A model at its place on the head.
#[derive(Debug, Clone)]
pub struct Piece {
    pub model: Arc<Model>,
    pub hold: Hold,
    /// Where its origin is.
    pub at: [f32; 3],
    /// Centimetres per unit of the model.
    pub scale: f32,
    /// Degrees it is tilted back.
    pub tilt: f32,
}

/// Everything one person wears.
#[derive(Debug, Clone, Default)]
pub struct Costume {
    pub pieces: Vec<Piece>,
}

/// The light on a face, so that what it wears is lit alike. Linear values; a face in a normally
/// lit room has about 0.5 ambient and 1.0 key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    pub ambient: [f32; 3],
    pub key: [f32; 3],
    /// From the face to the light, length one.
    pub from: [f32; 3],
}

impl Default for Light {
    fn default() -> Self {
        Light {
            ambient: [0.5; 3],
            key: [1.0; 3],
            from: [-0.37, 0.56, 0.74],
        }
    }
}

/// Where the head is in the picture of the card's region.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeadPose {
    /// Unit quaternion `[w, x, y, z]`; `[1, 0, 0, 0]` looks into the camera.
    pub turn: [f32; 4],
    /// Middle of the head, `0..=1` in the region.
    pub centre: (f32, f32),
    /// Height of one centimetre as a share of the height of the region.
    pub scale: f32,
    /// How far each [`Hold`] of this face is from its usual place.
    pub moves: [[f32; 3]; HOLDS],
    pub light: Light,
}

/// Longest time a movement is continued after the last look at the head, seconds.
const AHEAD: f32 = 0.09;

impl HeadPose {
    pub(crate) fn is_finite(&self) -> bool {
        let l = &self.light;
        [self.centre.0, self.centre.1, self.scale]
            .iter()
            .chain(&self.turn)
            .chain(self.moves.iter().flatten())
            .chain(l.ambient.iter().chain(&l.key).chain(&l.from))
            .all(|v| v.is_finite())
            && self.scale > 0.0
    }

    /// The pose `after` seconds later if the head goes on as between `before` and `self`, which
    /// are `dt` seconds apart.
    pub fn ahead(&self, before: &HeadPose, dt: f32, after: f32) -> HeadPose {
        if !(0.005..0.3).contains(&dt) {
            return *self;
        }
        // Not all the way: a head slows down more often than it speeds up.
        let k = 0.9 * after.clamp(0.0, AHEAD) / dt;
        let on = |a: f32, b: f32| b + (b - a) * k;
        let dot: f32 = self.turn.iter().zip(before.turn).map(|(a, b)| a * b).sum();
        let sign = if dot < 0.0 { -1.0 } else { 1.0 };
        let mut turn: [f32; 4] = std::array::from_fn(|i| on(sign * before.turn[i], self.turn[i]));
        let len = turn.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
        turn.iter_mut().for_each(|v| *v /= len);
        HeadPose {
            turn,
            centre: (
                on(before.centre.0, self.centre.0),
                on(before.centre.1, self.centre.1),
            ),
            scale: on(before.scale, self.scale).max(self.scale * 0.5),
            ..*self
        }
    }
}

/// Seconds until a costume is there or gone.
const FADE: f32 = 0.15;

/// The head a costume is worn on, from look to look.
#[derive(Default)]
pub(crate) struct Wearer {
    head: Option<(HeadPose, Instant)>,
    before: Option<(HeadPose, Instant)>,
    seen: bool,
    alpha: f32,
}

impl Wearer {
    /// Where the head is in the picture taken at `at`, or that it is not seen any more.
    pub fn see(&mut self, pose: Option<HeadPose>, at: Instant) {
        self.seen = pose.is_some();
        if let Some(p) = pose {
            // After a gap the old movement means nothing.
            self.before = self.head.filter(|_| self.alpha > 0.0);
            self.head = Some((p, at));
        }
    }

    /// How much of the costume is there, `0..=1`.
    pub fn alpha(&self) -> f32 {
        self.alpha
    }

    pub fn fading(&self) -> bool {
        self.head.is_some() && self.alpha != f32::from(u8::from(self.seen))
    }

    /// Fades with the head and says where the head is in the picture taken at `at`.
    pub fn step(&mut self, dt: f32, at: Instant) -> Option<HeadPose> {
        let step = if self.seen { dt } else { -dt } / FADE;
        self.alpha = (self.alpha + step).clamp(0.0, 1.0);
        if self.alpha == 0.0 && !self.seen {
            (self.head, self.before) = (None, None);
        }
        let (pose, then) = self.head?;
        let Some((before, first)) = self.before.filter(|_| self.seen) else {
            return Some(pose);
        };
        let seconds = |a: Instant, b: Instant| a.saturating_duration_since(b).as_secs_f32();
        Some(pose.ahead(&before, seconds(then, first), seconds(at, then)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &[u8] = include_bytes!("head.mesh");

    #[test]
    fn a_model_is_read_and_a_damaged_one_is_not() {
        let m = Model::parse(HEAD).expect("the head");
        assert_eq!(m.parts.len(), 2);
        assert_eq!(m.parts[0].vertices.len(), 468 * VERTEX);
        for n in [0, 3, 40, 200, HEAD.len() - 1] {
            assert_eq!(Model::parse(&HEAD[..n]), None, "{n} bytes");
        }
        let mut wrong = HEAD.to_vec();
        let i = 4 + 44 + 468 * VERTEX;
        wrong[i..i + 2].copy_from_slice(&60_000u16.to_le_bytes());
        assert_eq!(Model::parse(&wrong), None, "an index outside");
    }

    #[test]
    fn a_movement_goes_on_for_a_moment() {
        let a = HeadPose {
            turn: [1.0, 0.0, 0.0, 0.0],
            centre: (0.5, 0.5),
            scale: 0.02,
            moves: [[0.0; 3]; HOLDS],
            light: Light::default(),
        };
        let b = HeadPose {
            centre: (0.52, 0.5),
            turn: [-0.9998, 0.0, -0.02, 0.0],
            ..a
        };
        let c = b.ahead(&a, 0.05, 0.05);
        assert!((c.centre.0 - 0.538).abs() < 1e-4 && c.centre.1 == 0.5);
        assert!(c.turn[2].abs() > 0.03 && c.is_finite());
        // Not for ever, and not after a pause.
        assert!(b.ahead(&a, 0.05, 9.0).centre.0 < 0.553);
        assert_eq!(b.ahead(&a, 2.0, 0.05), b);
    }
}
