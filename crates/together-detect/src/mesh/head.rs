//! Follows one head from picture to picture: where it is, how it is turned and
//! what the face does. Steady while the head is still, quick when it moves, and
//! calm when the face is lost for a moment.

use super::rigid::{fit, Fit, Turn};
use super::{MeshNet, EXPRESSIONS, POINTS, SIDE};
use crate::{Face, FrameRef};

/// The picture given to the network is this much larger than the face.
const MARGIN: f32 = 1.5;
/// Below this the network does not see a face.
const SURE: f32 = 0.5;
/// A lost head stays as it was this long, then it eases to rest this long.
const HOLD_MS: u64 = 400;
const EASE_MS: u64 = 600;
/// Mean brightness (0..=1) dark faces are lifted to, and the strongest lift.
const BRIGHT: f32 = 0.42;
const STRONGEST: f32 = 0.4;
/// Expression values of the eyes in the order of the model.
const BLINK: [usize; 2] = [9, 10];
/// Turned further than this, only the nearer eye is believed.
const ONE_EYE: f32 = 28.0;

/// One look at a head.
#[derive(Clone, Debug, PartialEq)]
pub struct Head {
    /// Place, size and turn.
    pub fit: Fit,
    /// `POINTS` points in the picture: x, y in pixels.
    pub points: Vec<[f32; 2]>,
    /// The same in centimetres of the head: x right, y up, z to the viewer.
    pub shape: Vec<[f32; 3]>,
    /// `EXPRESSIONS` values in `0..=1`, relative to how this face looks at rest.
    pub expression: [f32; EXPRESSIONS],
    /// `1` while the face is seen; falls to `0` while it eases away.
    pub presence: f32,
}

/// A square of the picture, turned by `angle`.
#[derive(Clone, Copy)]
struct Crop {
    centre: [f32; 2],
    side: f32,
    angle: f32,
}

/// Low pass whose cutoff grows with the speed (One Euro, Casiez et al. 2012).
#[derive(Clone, Copy)]
struct Steady {
    value: f32,
    speed: f32,
}

fn share(cutoff_hz: f32, dt: f32) -> f32 {
    1.0 / (1.0 + 1.0 / (std::f32::consts::TAU * cutoff_hz * dt))
}

impl Steady {
    fn new(value: f32) -> Self {
        Steady { value, speed: 0.0 }
    }

    /// `calm`: cutoff at rest in Hz; `quick`: how much it grows per unit of speed
    /// above `noise`, the speed that picture noise alone seems to have.
    fn step(&mut self, new: f32, dt: f32, calm: f32, quick: f32, noise: f32) -> f32 {
        self.speed += share(1.0, dt) * ((new - self.value) / dt - self.speed);
        self.value +=
            share(calm + quick * (self.speed.abs() - noise).max(0.0), dt) * (new - self.value);
        self.value
    }
}

struct Track {
    head: Head,
    /// Where to look next.
    crop: Crop,
    centre: [Steady; 2],
    size: Steady,
    turn_speed: f32,
    face: Vec<Steady>,
    seen_ms: u64,
    now_ms: u64,
}

/// Follows one person.
#[derive(Default)]
pub struct HeadTracker {
    track: Option<Track>,
    /// Expression values of this face at rest; learned while it is watched.
    rest: Option<[f32; EXPRESSIONS]>,
    rgb: Vec<f32>,
    /// Masks need no expression: without it a look is a sixth cheaper.
    plain: bool,
}

impl HeadTracker {
    /// New tracker that knows nobody.
    pub fn new() -> Self {
        Self::default()
    }

    /// New tracker that finds the head but not what the face does: `expression` stays 0.
    pub fn without_expression() -> Self {
        HeadTracker {
            plain: true,
            ..Self::default()
        }
    }

    /// Does the tracker need a face from [`crate::FaceFinder`] to start?
    pub fn lost(&self) -> bool {
        self.track.as_ref().is_none_or(|t| t.seen_ms != t.now_ms)
    }

    /// Looks at the picture of one person at `now_ms`. `faces` are only used
    /// while the head is not followed already.
    pub fn update(
        &mut self,
        net: &mut MeshNet,
        view: &FrameRef<'_>,
        faces: &[Face],
        now_ms: u64,
    ) -> Option<&Head> {
        if self.track.as_ref().is_some_and(|t| now_ms <= t.now_ms) {
            return self.track.as_ref().map(|t| &t.head);
        }
        let followed = self.track.as_ref().filter(|t| t.seen_ms == t.now_ms);
        let mut places: Vec<Crop> = followed.map(|t| t.crop).into_iter().collect();
        let largest = faces
            .iter()
            .max_by(|a, b| a.bbox.width.total_cmp(&b.bbox.width));
        places.extend(largest.map(around_face));
        for place in places {
            if let Some(found) = self.look(net, view, place) {
                self.follow(net, found, now_ms);
                return self.track.as_ref().map(|t| &t.head);
            }
        }
        self.wait(now_ms);
        self.track.as_ref().map(|t| &t.head)
    }

    /// Runs the network on a crop; points in the picture with depth.
    fn look(&mut self, net: &mut MeshNet, view: &FrameRef<'_>, c: Crop) -> Option<Vec<[f32; 3]>> {
        cut(view, c, &mut self.rgb);
        lift(&mut self.rgb);
        let (points, sure) = net.points(&self.rgb);
        if sure < SURE {
            return None;
        }
        let k = c.side / SIDE as f32;
        let (s, cos) = c.angle.sin_cos();
        let middle = SIDE as f32 / 2.0;
        let place = |p: &[f32; 3]| {
            let (x, y) = ((p[0] - middle) * k, (p[1] - middle) * k);
            [
                c.centre[0] + x * cos - y * s,
                c.centre[1] + x * s + y * cos,
                p[2] * k,
            ]
        };
        Some(points.iter().map(place).collect())
    }

    fn follow(&mut self, net: &mut MeshNet, points: Vec<[f32; 3]>, now_ms: u64) {
        let Some(raw) = fit(&points) else {
            return self.wait(now_ms);
        };
        let crop = around_points(&points);
        let flat: Vec<[f32; 2]> = points.iter().map(|p| [p[0], p[1]]).collect();
        let dt = self
            .track
            .as_ref()
            .map_or(1.0, |t| (now_ms - t.now_ms) as f32 / 1000.0);
        let expression = if self.plain {
            [0.0; EXPRESSIONS]
        } else {
            self.beyond_rest(net.expression(&flat), raw.turn.angles()[0], dt)
        };
        let shape: Vec<[f32; 3]> = points.iter().map(|p| raw.inside(*p)).collect();
        // A jump of a whole face is another person, or the first look.
        let near = self.track.as_ref().is_some_and(|t| {
            let d = [0, 1].map(|i| raw.centre[i] - t.head.fit.centre[i]);
            d[0].hypot(d[1]) < 14.0 * t.head.fit.scale && now_ms - t.now_ms < HOLD_MS + EASE_MS
        });
        if !near {
            self.track = Some(Track {
                head: Head {
                    fit: raw,
                    points: flat,
                    shape,
                    expression,
                    presence: 1.0,
                },
                crop,
                centre: raw.centre.map(Steady::new),
                size: Steady::new(raw.scale.ln()),
                turn_speed: 0.0,
                face: expression.iter().map(|v| Steady::new(*v)).collect(),
                seen_ms: now_ms,
                now_ms,
            });
            return;
        }
        let Some(t) = &mut self.track else { return };
        // Distances are measured in centimetres of the head: the same calm near and far.
        let k = t.head.fit.scale;
        for i in 0..2 {
            let (at, to) = (t.centre[i].value / k, raw.centre[i] / k);
            let mut s = Steady {
                value: at,
                speed: t.centre[i].speed,
            };
            s.step(to, dt, 0.5, 0.45, 1.0);
            t.centre[i] = Steady {
                value: s.value * k,
                speed: s.speed,
            };
        }
        let scale = t.size.step(raw.scale.ln(), dt, 0.4, 4.0, 0.05).exp();
        let angle = t.head.fit.turn.angle_to(&raw.turn);
        t.turn_speed += share(1.0, dt) * (angle / dt - t.turn_speed);
        let turn = t.head.fit.turn;
        let turn = turn.towards(
            &raw.turn,
            share(0.5 + 0.07 * (t.turn_speed - 6.0).max(0.0), dt),
        );
        t.head.fit = Fit {
            turn,
            scale,
            centre: [t.centre[0].value, t.centre[1].value],
            ..raw
        };
        // The shape of the face is steadied apart from the movement of the head.
        let calm = share(3.0, dt);
        for (old, new) in t.head.shape.iter_mut().zip(&shape) {
            for i in 0..3 {
                old[i] += calm * (new[i] - old[i]);
            }
        }
        let fit = t.head.fit;
        t.head.points.clear();
        t.head
            .points
            .extend(t.head.shape.iter().map(|p| fit.place(*p)));
        for (i, s) in t.face.iter_mut().enumerate() {
            // Eyelids are quick; everything else may take its time.
            let calm = if BLINK.contains(&i) { 6.0 } else { 2.5 };
            t.head.expression[i] = s.step(expression[i], dt, calm, 3.0, 0.1).clamp(0.0, 1.0);
        }
        t.head.presence = 1.0;
        t.crop = crop;
        t.seen_ms = now_ms;
        t.now_ms = now_ms;
    }

    /// Takes away what this face shows at rest and joins the eyes.
    fn beyond_rest(&mut self, seen: [f32; EXPRESSIONS], yaw: f32, dt: f32) -> [f32; EXPRESSIONS] {
        // Falls quickly to a lower value and rises slowly: a smile of a minute
        // is still a smile.
        let rest = self.rest.get_or_insert_with(|| seen.map(|v| v.min(0.35)));
        let mut out = [0.0; EXPRESSIONS];
        for i in 0..EXPRESSIONS {
            let time = if seen[i] < rest[i] { 1.5 } else { 45.0 };
            rest[i] += (seen[i] - rest[i]) * (dt / time).min(1.0);
            rest[i] = rest[i].min(0.6);
            out[i] = ((seen[i] - rest[i]) / (1.0 - rest[i])).clamp(0.0, 1.0);
        }
        let [l, r] = BLINK.map(|i| out[i]);
        let both = if yaw > ONE_EYE {
            // The nose points right: the eye on the left of the picture is nearer.
            Some(r)
        } else if yaw < -ONE_EYE {
            Some(l)
        } else if (l - r).abs() < 0.45 {
            // A wink is clear; a small difference is noise.
            Some((l + r) / 2.0)
        } else {
            None
        };
        if let Some(v) = both {
            BLINK.iter().for_each(|&i| out[i] = v);
        }
        out
    }

    /// No face: stay, then come to rest, then forget.
    fn wait(&mut self, now_ms: u64) {
        let Some(t) = &mut self.track else { return };
        let gone = now_ms - t.seen_ms;
        if gone > HOLD_MS + EASE_MS {
            self.track = None;
            return;
        }
        let dt = (now_ms - t.now_ms) as f32 / 1000.0;
        t.now_ms = now_ms;
        if gone > HOLD_MS {
            let s = share(1.5, dt);
            t.head.fit.turn = t.head.fit.turn.towards(&Turn::FRONT, s);
            t.head.expression.iter_mut().for_each(|v| *v -= *v * s);
            t.head.presence = 1.0 - (gone - HOLD_MS) as f32 / EASE_MS as f32;
            let fit = t.head.fit;
            t.head.points.clear();
            t.head
                .points
                .extend(t.head.shape.iter().map(|p| fit.place(*p)));
        }
    }
}

fn around_face(f: &Face) -> Crop {
    let b = f.bbox;
    let (dx, dy) = (f.right_eye.x - f.left_eye.x, f.right_eye.y - f.left_eye.y);
    Crop {
        centre: [b.x + b.width / 2.0, b.y + b.height / 2.0],
        side: b.width.max(b.height) * MARGIN,
        angle: dy.atan2(dx),
    }
}

fn around_points(p: &[[f32; 3]]) -> Crop {
    debug_assert_eq!(p.len(), POINTS);
    // Outer corners of the eyes.
    let (l, r) = (p[33], p[263]);
    let angle = (r[1] - l[1]).atan2(r[0] - l[0]);
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in p {
        for i in 0..2 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    Crop {
        centre: [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0],
        side: (hi[0] - lo[0]).max(hi[1] - lo[1]) * MARGIN,
        angle,
    }
}

/// Cuts a turned square out of the picture: `SIDE` x `SIDE`, R G B in `0..=1`,
/// black outside. Large faces are averaged down, small ones interpolated.
fn cut(view: &FrameRef<'_>, c: Crop, out: &mut Vec<f32>) {
    let (w, h) = (view.width as i32, view.height as i32);
    let k = c.side / SIDE as f32;
    let (s, cos) = (c.angle.sin() * k, c.angle.cos() * k);
    let many = (k.ceil() as usize).clamp(1, 4);
    let part = 1.0 / many as f32;
    let weight = part * part / 255.0;
    out.clear();
    out.reserve(SIDE * SIDE * 3);
    let pixel = |x: i32, y: i32| -> [f32; 3] {
        if x < 0 || y < 0 || x >= w || y >= h {
            return [0.0; 3];
        }
        let i = y as usize * view.stride + x as usize * 4;
        let p = &view.bgra[i..i + 3];
        [f32::from(p[2]), f32::from(p[1]), f32::from(p[0])]
    };
    let middle = SIDE as f32 / 2.0;
    for row in 0..SIDE {
        for col in 0..SIDE {
            let mut sum = [0.0f32; 3];
            for j in 0..many {
                for i in 0..many {
                    let u = col as f32 + (i as f32 + 0.5) * part - middle;
                    let v = row as f32 + (j as f32 + 0.5) * part - middle;
                    let x = c.centre[0] + u * cos - v * s - 0.5;
                    let y = c.centre[1] + u * s + v * cos - 0.5;
                    let (x0, y0) = (x.floor(), y.floor());
                    let (fx, fy) = (x - x0, y - y0);
                    let (x0, y0) = (x0 as i32, y0 as i32);
                    let q = [
                        (pixel(x0, y0), (1.0 - fx) * (1.0 - fy)),
                        (pixel(x0 + 1, y0), fx * (1.0 - fy)),
                        (pixel(x0, y0 + 1), (1.0 - fx) * fy),
                        (pixel(x0 + 1, y0 + 1), fx * fy),
                    ];
                    for (p, a) in q {
                        (0..3).for_each(|n| sum[n] += p[n] * a);
                    }
                }
            }
            out.extend(sum.map(|v| v * weight));
        }
    }
}

/// Lifts a face in the dark to an ordinary brightness. Only for the network:
/// the picture on the card is not changed.
fn lift(rgb: &mut [f32]) {
    // The middle of the crop is the face itself.
    let (a, b) = (SIDE / 4, SIDE * 3 / 4);
    let (mut sum, mut n) = (0.0, 0);
    for y in (a..b).step_by(4) {
        for x in (a..b).step_by(4) {
            let p = &rgb[(y * SIDE + x) * 3..][..3];
            sum += p[0].max(p[1]).max(p[2]);
            n += 1;
        }
    }
    let mean = (sum / n as f32).clamp(0.004, 1.0);
    let power = BRIGHT.ln() / mean.ln();
    if power < 0.95 {
        let power = power.max(STRONGEST);
        // A table is as good as the function and twenty times faster.
        const STEPS: usize = 1024;
        let table: Vec<f32> = (0..=STEPS)
            .map(|i| (i as f32 / STEPS as f32).powf(power))
            .collect();
        for v in rgb {
            let at = v.clamp(0.0, 1.0) * STEPS as f32;
            let i = (at as usize).min(STEPS - 1);
            *v = table[i] + (table[i + 1] - table[i]) * (at - i as f32);
        }
    }
}
