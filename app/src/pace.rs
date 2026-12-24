//! When to look for the head again. The face network is the most expensive thing the program
//! does, so it rests while nobody moves; yet a mask must not notice a movement too late. So
//! every frame gets a glance at a tiny picture, and only what changed gets a look.

use std::time::{Duration, Instant};
use together_detect::Turn;
use together_overlay::HeadPose;

/// Size of the picture for a glance.
pub const GLANCE: (u32, u32) = (32, 24);
/// Between looks at somebody who sits still, and at somebody who talks or moves a little.
const STILL: Duration = Duration::from_millis(250);
const CALM: Duration = Duration::from_millis(62);
/// After a quick movement every frame is looked at for this long, up to forty a second.
const QUICK: Duration = Duration::from_millis(350);
const EVERY: Duration = Duration::from_millis(25);
/// What counts as quick: centimetres of the head and degrees in a second.
const QUICK_CM: f32 = 5.0;
const QUICK_DEGREES: f32 = 20.0;

/// What a frame deserves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// Look for the head.
    Look,
    /// Nothing moved: the head is where it was, at this moment too.
    Same,
    /// Something moves a little; the last look is recent enough.
    Wait,
}

/// Decides for one person.
#[derive(Default)]
pub struct Pace {
    /// Brightness of the last picture that was looked at.
    seen: Vec<f32>,
    last: Option<(HeadPose, Instant)>,
    looked: Option<Instant>,
    quick_until: Option<Instant>,
}

impl Pace {
    /// The head moves quickly: look at the frame taken at `at` without a glance first.
    pub fn quick(&self, at: Instant) -> bool {
        self.quick_until.is_some_and(|t| at < t)
            && self
                .looked
                .is_none_or(|t| at.saturating_duration_since(t) >= EVERY)
    }

    /// `bgra` is the frame taken at `at` in the size [`GLANCE`].
    pub fn glance(&mut self, bgra: &[u8], at: Instant) -> Next {
        let Some(looked) = self.looked else {
            return Next::Look;
        };
        let since = at.saturating_duration_since(looked);
        if since >= STILL || self.quick(at) {
            return Next::Look;
        }
        match differs(&self.seen, &brightness(bgra)) {
            true if since >= CALM => Next::Look,
            true => Next::Wait,
            false => {
                if let Some((_, then)) = &mut self.last {
                    *then = at;
                }
                Next::Same
            }
        }
    }

    /// That frame, given in the size [`GLANCE`], was looked at and the head was there.
    /// `aspect` is the width of the picture for a height of one.
    pub fn looked(&mut self, bgra: &[u8], at: Instant, pose: Option<&HeadPose>, aspect: f32) {
        self.seen = brightness(bgra);
        if let (Some(p), Some((q, then))) = (pose, &self.last) {
            let dt = at.saturating_duration_since(*then).as_secs_f32().max(0.01);
            let (dx, dy) = (p.centre.0 - q.centre.0, p.centre.1 - q.centre.1);
            let cm = (dx * aspect).hypot(dy) / p.scale;
            let turn = Turn(p.turn).angle_to(&Turn(q.turn));
            if cm > QUICK_CM * dt || turn > QUICK_DEGREES * dt {
                self.quick_until = Some(at + QUICK);
            }
        }
        self.last = pose.map(|p| (*p, at));
        self.looked = Some(at);
    }
}

/// The picture in the size [`GLANCE`], as the graphics card makes it.
pub fn shrink(bgra: &[u8], width: u32, height: u32) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let (cols, rows) = (GLANCE.0 as usize, GLANCE.1 as usize);
    if w < cols || h < rows || bgra.len() < w * h * 4 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(cols * rows * 4);
    for i in 0..cols * rows {
        let (row, col) = (i / cols, i % cols);
        let (mut sum, mut n) = ([0u32; 4], 0);
        for y in row * h / rows..(row + 1) * h / rows {
            for p in bgra[(y * w + col * w / cols) * 4..(y * w + (col + 1) * w / cols) * 4]
                .as_chunks::<4>()
                .0
            {
                (0..4).for_each(|k| sum[k] += u32::from(p[k]));
                n += 1;
            }
        }
        out.extend(sum.map(|s| (s / n) as u8));
    }
    out
}

fn brightness(bgra: &[u8]) -> Vec<f32> {
    let of = |p: &[u8; 4]| f32::from(p[0]) + 2.0 * f32::from(p[1]) + f32::from(p[2]);
    let v: Vec<f32> = bgra.as_chunks::<4>().0.iter().map(of).collect();
    // A camera that adapts to the light changes everything alike: that is no movement.
    let mean = v.iter().sum::<f32>() / v.len().max(1) as f32 + 8.0;
    v.into_iter().map(|b| b / mean).collect()
}

/// Did something move? Noise changes every point a little, a movement some of them a lot.
fn differs(a: &[f32], b: &[f32]) -> bool {
    if a.len() != b.len() {
        return true;
    }
    let much = a.iter().zip(b).filter(|(a, b)| (*a - *b).abs() > 0.1);
    much.count() * 50 > a.len()
}

/// How alike two pictures of the size [`GLANCE`] are, `1` for the same one, about `0` for two
/// that have nothing to do with each other. Light and contrast do not matter, and neither does
/// it if one is mirrored: calls show people their own picture that way.
pub fn alike(a: &[u8], b: &[u8]) -> f32 {
    // Every room is lighter at the lamp and darker where somebody sits. What tells rooms apart
    // are the things in them, so every point is compared with its surroundings.
    let level = |v: &[u8]| -> Vec<f32> {
        let v = brightness(v);
        let (w, h) = (GLANCE.0 as usize, GLANCE.1 as usize);
        if v.len() != w * h {
            return Vec::new();
        }
        let around = |x: usize, y: usize| {
            let (xs, ys) = (
                x.saturating_sub(3)..(x + 4).min(w),
                y.saturating_sub(3)..(y + 4).min(h),
            );
            let n = xs.len() * ys.len();
            let sum: f32 = ys
                .flat_map(|y| xs.clone().map(move |x| y * w + x))
                .map(|i| v[i])
                .sum();
            sum / n as f32
        };
        (0..w * h).map(|i| v[i] - around(i % w, i / w)).collect()
    };
    let (a, b) = (level(a), level(b));
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let w = GLANCE.0 as usize;
    let dot = |x: &[f32], y: &[f32]| x.iter().zip(y).map(|(x, y)| x * y).sum::<f32>();
    let turned: Vec<f32> = b.chunks(w).flat_map(|r| r.iter().rev().copied()).collect();
    let size = (dot(&a, &a) * dot(&b, &b)).sqrt();
    if size < 1e-3 {
        return 0.0; // nothing to see in one of them
    }
    dot(&a, &b).max(dot(&a, &turned)) / size
}

#[cfg(test)]
mod tests {
    use super::*;
    use together_overlay::HOLDS;

    fn picture(at: usize, light: u8) -> Vec<u8> {
        let (w, h) = (GLANCE.0 as usize, GLANCE.1 as usize);
        let bright = |i: usize| (at..at + 8).contains(&(i % w)) && i / w > 6;
        (0..w * h)
            .flat_map(|i| [if bright(i) { 2 * light } else { light }; 4])
            .collect()
    }

    fn pose(x: f32) -> HeadPose {
        HeadPose {
            turn: [1.0, 0.0, 0.0, 0.0],
            centre: (x, 0.5),
            scale: 0.02,
            moves: [[0.0; 3]; HOLDS],
            light: Default::default(),
        }
    }

    #[test]
    fn it_rests_while_nothing_moves_and_wakes_at_once() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut p = Pace::default();
        let still = picture(8, 60);
        assert_eq!(p.glance(&still, at(0)), Next::Look);
        p.looked(&still, at(0), Some(&pose(0.5)), 1.5);
        assert_eq!(p.glance(&still, at(33)), Next::Same);
        // The lamp is switched on: everything is brighter, nothing moved.
        assert_eq!(p.glance(&picture(8, 90), at(66)), Next::Same);
        assert_eq!(p.glance(&picture(10, 60), at(100)), Next::Look);
        p.looked(&picture(10, 60), at(100), Some(&pose(0.55)), 1.5);
        // Quick now: every frame, but not more than the video has.
        assert!(p.quick(at(133)) && !p.quick(at(110)));
        assert_eq!(p.glance(&picture(12, 60), at(110)), Next::Wait);
        assert!(!p.quick(at(500)));
        assert_eq!(p.glance(&picture(10, 60), at(500)), Next::Look);
    }

    #[test]
    fn the_same_picture_is_known_again() {
        let (a, other) = (picture(3, 60), picture(20, 60));
        assert!(alike(&a, &picture(3, 25)) > 0.98, "only darker");
        let later = alike(&a, &picture(4, 60));
        assert!(later > 0.4, "a little later: {later}");
        let mirrored: Vec<u8> = a
            .chunks(GLANCE.0 as usize * 4)
            .flat_map(|r| r.chunks(4).rev().flatten().copied())
            .collect();
        assert!(alike(&a, &mirrored) > 0.98);
        assert!(alike(&a, &picture(14, 60)) < 0.3, "somebody else");
        assert!(alike(&a, &other) < 1.0);
        assert_eq!(alike(&a, &[0; 4]), 0.0);
        let black = vec![0; a.len()];
        assert_eq!(alike(&a, &black), 0.0);
    }

    #[test]
    fn a_large_picture_shrinks_evenly() {
        let (w, h) = (100u32, 75u32);
        let big: Vec<u8> = (0..w * h).flat_map(|i| [(i % w) as u8; 4]).collect();
        let small = shrink(&big, w, h);
        assert_eq!(small.len(), (GLANCE.0 * GLANCE.1 * 4) as usize);
        assert!(small[0] <= 1 && small[31 * 4] >= 97);
        assert!(shrink(&big, 8, 8).is_empty());
    }
}
