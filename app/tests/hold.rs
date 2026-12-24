//! How well a mask holds on to a moving head. A painted face moves on a known path in front of a
//! noisy camera; looks and drawing are timed as in the program. Distances are centimetres of
//! the head, so they mean the same near and far.

use std::time::{Duration, Instant};
use together::pace::{shrink, Next, Pace};
use together::pilot::head_pose;
use together_detect::{FaceFinder, FrameRef, HeadTracker, MeshNet, Turn};
use together_overlay::{HeadPose, Light};

const PAINTING: &[u8] =
    include_bytes!("../../crates/together-detect/tests/fixtures/painting_160x180.bgr");
const W: usize = 480;
const H: usize = 360;
/// Frames of the video per second.
const FPS: f32 = 30.0;

/// Where the painting is: middle, size, roll in degrees.
#[derive(Clone, Copy)]
struct At {
    x: f32,
    y: f32,
    scale: f32,
    roll: f32,
    /// A hand covers the painting up to this row from below.
    hand: f32,
}

const REST: At = At {
    x: 240.0,
    y: 180.0,
    scale: 1.4,
    roll: 0.0,
    hand: 180.0,
};

fn draw(p: At, noise: f32, mut seed: u32) -> Vec<u8> {
    let (s, c) = p.roll.to_radians().sin_cos();
    seed = seed.wrapping_mul(2_654_435_761) | 1;
    let mut out = vec![255u8; W * H * 4];
    for (i, px) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (dx, dy) = ((i % W) as f32 - p.x, (i / W) as f32 - p.y);
        let u = (dx * c + dy * s) / p.scale + 80.0;
        let v = (dy * c - dx * s) / p.scale + 90.0;
        let inside = u >= 0.0 && v >= 0.0 && u < 158.0 && v < 178.0;
        let (x, y) = (u as usize, v as usize);
        let (fu, fv) = (u - x as f32, v - y as f32);
        for (k, b) in px.iter_mut().take(3).enumerate() {
            let light = if inside && v > p.hand {
                [95.0, 120.0, 165.0][k]
            } else if inside {
                let n = (y * 160 + x) * 3 + k;
                let at = |n: usize| f32::from(PAINTING[n]);
                (at(n) * (1.0 - fu) + at(n + 3) * fu) * (1.0 - fv)
                    + (at(n + 480) * (1.0 - fu) + at(n + 483) * fu) * fv
            } else {
                40.0
            };
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            *b = (light + ((seed >> 24) as f32 / 255.0 - 0.5) * noise) as u8;
        }
    }
    out
}

/// The program around the tracker: when it looks and what the card shows.
struct Rig {
    net: MeshNet,
    faces: FaceFinder,
    head: HeadTracker,
    seen: Option<(HeadPose, f32)>,
    before: Option<(HeadPose, f32)>,
    pace: Pace,
    start: Instant,
    looks: u32,
    seed: u32,
}

impl Rig {
    fn new() -> Rig {
        Rig {
            net: MeshNet::new(),
            faces: FaceFinder::new(),
            head: HeadTracker::without_expression(),
            seen: None,
            before: None,
            pace: Pace::default(),
            start: Instant::now(),
            looks: 0,
            seed: 7,
        }
    }

    /// A frame of the video taken at `t` is shown; returns where the mask is drawn on it.
    fn frame(&mut self, t: f32, at: At, noise: f32) -> Option<HeadPose> {
        let shown = self.seen.map(|(p, then)| match self.before {
            Some((b, first)) => p.ahead(&b, then - first, t - then),
            None => p,
        });
        self.seed += 1;
        let picture = draw(at, noise, self.seed);
        let small = shrink(&picture, W as u32, H as u32);
        let taken = self.start + Duration::from_secs_f32(t);
        match self.pace.glance(&small, taken) {
            Next::Look => {
                self.look(&picture, t);
                let pose = self.seen.map(|s| s.0);
                let aspect = W as f32 / H as f32;
                self.pace.looked(&small, taken, pose.as_ref(), aspect);
                self.looks += 1;
            }
            Next::Same => {
                self.before = self.seen;
                self.seen = self.seen.map(|(p, _)| (p, t));
            }
            Next::Wait => {}
        }
        shown
    }

    fn look(&mut self, bgra: &[u8], t: f32) {
        let view = FrameRef {
            width: W as u32,
            height: H as u32,
            stride: W * 4,
            bgra,
        };
        let faces = if self.head.lost() {
            self.faces.find(bgra, W as u32, H as u32, W * 4)
        } else {
            Vec::new()
        };
        let now = (t * 1000.0) as u64 + 1;
        let head = self.head.update(&mut self.net, &view, &faces, now);
        let head = head.filter(|h| h.presence > 0.5);
        self.before = self.seen;
        self.seen = head.map(|h| (head_pose(h, (W as f32, H as f32), Light::default()), t));
    }
}

#[derive(Default, Debug, Clone, Copy)]
struct Off {
    /// Distance and turn between mask and head: usual, and nearly the worst.
    cm: (f32, f32),
    degrees: (f32, f32),
    /// Largest jump of the mask from one frame to the next that the head did not make.
    tremble: f32,
    /// Looks a second.
    looks: f32,
}

fn share(v: &mut [f32], p: f32) -> f32 {
    v.sort_by(f32::total_cmp);
    v[((v.len() - 1) as f32 * p).round() as usize]
}

/// Follows `path` (seconds to place) and compares.
fn follow(path: impl Fn(f32) -> At, noise: f32, seconds: f32) -> Off {
    let mut rig = Rig::new();
    // What the tracker says about a head at rest, without noise, is the truth.
    let mut home = None;
    for i in 0..60 {
        home = rig.frame(i as f32 / FPS, REST, 0.0);
    }
    let home = home.expect("a head");
    let (cx, cy) = (home.centre.0 * W as f32, home.centre.1 * H as f32);
    let before = rig.looks;
    let (mut cm, mut degrees, mut jumps) = (vec![], vec![], vec![]);
    let mut last: Option<(f32, f32)> = None;
    for i in 0..(seconds * FPS) as u32 {
        let t = i as f32 / FPS;
        let p = path(t);
        let shown = rig.frame(2.0 + t, p, noise).expect("a mask");
        let k = p.scale / REST.scale;
        let (s, c) = p.roll.to_radians().sin_cos();
        let (dx, dy) = ((cx - REST.x) * k, (cy - REST.y) * k);
        let truth = (p.x + dx * c - dy * s, p.y + dx * s + dy * c);
        let per_cm = home.scale * H as f32 * k;
        let off = (
            (shown.centre.0 * W as f32 - truth.0) / per_cm,
            (shown.centre.1 * H as f32 - truth.1) / per_cm,
        );
        let roll = Turn(shown.turn).angles()[2] - Turn(home.turn).angles()[2];
        if t > 0.4 {
            cm.push(off.0.hypot(off.1));
            degrees.push((roll - p.roll).abs().min((roll + p.roll).abs()));
            if let Some(l) = last {
                jumps.push((off.0 - l.0).hypot(off.1 - l.1));
            }
        }
        last = Some(off);
    }
    Off {
        cm: (share(&mut cm, 0.5), share(&mut cm, 0.95)),
        degrees: (share(&mut degrees, 0.5), share(&mut degrees, 0.95)),
        tremble: share(&mut jumps, 1.0),
        looks: (rig.looks - before) as f32 / seconds,
    }
}

/// Pixels per centimetre of the head at rest, about.
const CM: f32 = 11.0;

fn wave(t: f32, hz: f32) -> f32 {
    (t * hz * std::f32::consts::TAU).sin()
}

/// Every second 12 cm to the other side within 0.35 s, then still.
fn dodge(t: f32) -> f32 {
    let k = (t.fract() / 0.35).min(1.0);
    let k = k * k * (3.0 - 2.0 * k);
    if (t as u32).is_multiple_of(2) {
        k
    } else {
        1.0 - k
    }
}

#[test]
fn the_mask_stays_on_the_head() {
    /// Name, path, and what nineteen frames of twenty must stay below: centimetres, degrees.
    type Way = (&'static str, fn(f32) -> At, f32, f32);
    let ways: [Way; 6] = [
        ("still", |_| REST, 0.1, 0.3),
        (
            "sway",
            |t| At {
                x: REST.x + 5.0 * CM * wave(t, 0.5),
                ..REST
            },
            0.45,
            0.5,
        ),
        (
            "dodge",
            |t| At {
                x: REST.x + 12.0 * CM * (dodge(t) - 0.5),
                ..REST
            },
            1.0,
            1.0,
        ),
        (
            "nod",
            |t| At {
                y: REST.y + 3.0 * CM * wave(t, 1.5),
                ..REST
            },
            0.9,
            0.6,
        ),
        (
            "tilt",
            |t| At {
                roll: 20.0 * wave(t, 0.7),
                ..REST
            },
            0.4,
            2.6,
        ),
        (
            "lean",
            |t| At {
                scale: REST.scale * (1.0 + 0.2 * wave(t, 0.5)),
                ..REST
            },
            0.3,
            0.6,
        ),
    ];
    let off = std::thread::scope(|s| {
        let runs = ways.map(|(_, way, ..)| s.spawn(move || follow(way, 24.0, 4.0)));
        runs.map(|r| r.join().expect("a run"))
    });
    for ((name, _, cm, degrees), o) in ways.into_iter().zip(off) {
        eprintln!(
            "{name:<6} {:.2} cm, at most {:.2};  {:.1} degrees, at most {:.1};  tremble {:.2} cm;  {:.0} looks",
            o.cm.0, o.cm.1, o.degrees.0, o.degrees.1, o.tremble, o.looks
        );
        assert!(o.cm.1 < cm && o.degrees.1 < degrees, "{name}: {o:?}");
        // Rest costs little, and nothing is looked at more often than it is shown.
        assert!(
            o.looks <= if name == "still" { 6.0 } else { 31.0 },
            "{name}: {o:?}"
        );
        assert!(name != "still" || o.tremble < 0.08, "{o:?}");
    }
}

#[test]
fn a_hand_in_front_does_not_carry_the_mask_away() {
    // Rises to the eyes, stays for a moment and falls again.
    let hand = |t: f32| match t % 1.5 {
        s if s < 0.5 => 180.0,
        s if s < 0.7 => 180.0 - (s - 0.5) * 550.0,
        s if s < 1.0 => 70.0,
        s if s < 1.2 => 70.0 + (s - 1.0) * 550.0,
        _ => 180.0,
    };
    let off = follow(
        |t| At {
            hand: hand(t),
            ..REST
        },
        24.0,
        4.0,
    );
    eprintln!("hand   {off:?}");
    assert!(off.cm.1 < 0.8 && off.tremble < 1.6, "{off:?}");
}
