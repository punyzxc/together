//! Following a head: a painted face that moves, turns, trembles, darkens and leaves.

use together_detect::{FaceFinder, FrameRef, Head, HeadTracker, MeshNet};

const PAINTING: &[u8] = include_bytes!("fixtures/painting_160x180.bgr");
const W: usize = 480;
const H: usize = 360;

#[derive(Clone, Copy)]
struct Pose {
    x: f32,
    y: f32,
    scale: f32,
    roll: f32,
    light: f32,
    /// Strength of the noise, and its seed.
    noise: (f32, u32),
}

const STILL: Pose = Pose {
    x: 240.0,
    y: 180.0,
    scale: 1.4,
    roll: 0.0,
    light: 1.0,
    noise: (0.0, 1),
};

/// The painting with its middle at `x`, `y`.
fn draw(p: Pose) -> Vec<u8> {
    let (s, c) = p.roll.to_radians().sin_cos();
    let mut seed = p.noise.1.wrapping_mul(2_654_435_761) | 1;
    let mut out = Vec::with_capacity(W * H * 4);
    for i in 0..W * H {
        let (dx, dy) = ((i % W) as f32 - p.x, (i / W) as f32 - p.y);
        let u = (dx * c + dy * s) / p.scale + 80.0;
        let v = (dy * c - dx * s) / p.scale + 90.0;
        let inside = (0.0..158.0).contains(&u) && (0.0..178.0).contains(&v);
        for k in 0..3 {
            let at = |x: usize, y: usize| f32::from(PAINTING[(y * 160 + x) * 3 + k]);
            let light = if inside {
                let (x, y, fu, fv) = (u as usize, v as usize, u.fract(), v.fract());
                (at(x, y) * (1.0 - fu) + at(x + 1, y) * fu) * (1.0 - fv)
                    + (at(x, y + 1) * (1.0 - fu) + at(x + 1, y + 1) * fu) * fv
            } else {
                40.0
            };
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let noise = (seed >> 24) as f32 / 255.0 - 0.5;
            out.push((light * p.light + noise * p.noise.0).clamp(0.0, 255.0) as u8);
        }
        out.push(255);
    }
    out
}

struct Scene {
    net: MeshNet,
    faces: FaceFinder,
    head: HeadTracker,
    now: u64,
}

impl Scene {
    fn new() -> Scene {
        Scene {
            net: MeshNet::new(),
            faces: FaceFinder::new(),
            head: HeadTracker::new(),
            now: 0,
        }
    }

    /// One look, 66 ms after the last one.
    fn look(&mut self, bgra: &[u8]) -> Option<Head> {
        let view = FrameRef {
            width: W as u32,
            height: H as u32,
            stride: W * 4,
            bgra,
        };
        self.now += 66;
        let faces = if self.head.lost() {
            self.faces.find(bgra, W as u32, H as u32, W * 4)
        } else {
            Vec::new()
        };
        let head = self.head.update(&mut self.net, &view, &faces, self.now);
        head.cloned()
    }

    fn settle(&mut self, p: Pose) -> Head {
        let bgra = draw(p);
        (0..25).for_each(|_| drop(self.look(&bgra)));
        self.look(&bgra).expect("a head")
    }
}

#[test]
fn place_size_and_roll_follow_the_picture() {
    let mut s = Scene::new();
    let a = s.settle(STILL);
    let b = s.settle(Pose {
        x: 270.0,
        y: 165.0,
        scale: 1.75,
        roll: 20.0,
        ..STILL
    });
    let grown = b.fit.scale / a.fit.scale;
    assert!((grown - 1.25).abs() < 0.04, "size {grown}");
    let roll = b.fit.turn.angles()[2] - a.fit.turn.angles()[2];
    assert!((roll - 20.0).abs() < 3.0, "roll {roll}");
    // The nose tip is at the same place of the painting in both.
    let paint = |h: &Head, p: Pose| {
        let (s, c) = p.roll.to_radians().sin_cos();
        let (dx, dy) = (h.points[1][0] - p.x, h.points[1][1] - p.y);
        [(dx * c + dy * s) / p.scale, (dy * c - dx * s) / p.scale]
    };
    let at = [
        paint(&a, STILL),
        paint(
            &b,
            Pose {
                x: 270.0,
                y: 165.0,
                scale: 1.75,
                roll: 20.0,
                ..STILL
            },
        ),
    ];
    let off = (at[0][0] - at[1][0]).hypot(at[0][1] - at[1][1]);
    assert!(off < 3.0, "nose {at:?}");
}

#[test]
fn a_still_head_in_noise_does_not_tremble() {
    let mut s = Scene::new();
    s.settle(STILL);
    let mut nose = Vec::new();
    let mut angle = Vec::new();
    for i in 0..40 {
        let noise = (30.0, i + 7);
        let h = s.look(&draw(Pose { noise, ..STILL })).expect("a head");
        if i >= 10 {
            nose.push(h.points[1]);
            angle.push(h.fit.turn);
        }
    }
    let step = nose.windows(2).map(|w| {
        let d = [w[1][0] - w[0][0], w[1][1] - w[0][1]];
        d[0].hypot(d[1])
    });
    let step = step.fold(0.0, f32::max);
    let turn = angle.windows(2).map(|w| w[0].angle_to(&w[1]));
    let turn = turn.fold(0.0, f32::max);
    eprintln!("largest step {step:.3} px, {turn:.3} degrees");
    assert!(step < 0.35 && turn < 0.6, "{step} px, {turn} degrees");
}

#[test]
fn a_moving_head_is_not_left_behind() {
    let mut s = Scene::new();
    let start = s.settle(STILL);
    // 150 pixels a second, about one head a second.
    let mut late = 0.0f32;
    for i in 1..=12 {
        let x = 240.0 + i as f32 * 10.0;
        let h = s.look(&draw(Pose { x, ..STILL })).expect("a head");
        let real = start.points[1][0] + i as f32 * 10.0;
        if i > 3 {
            late = late.max((real - h.points[1][0]).abs());
        }
    }
    eprintln!("behind by {late:.1} px");
    assert!(late < 16.0, "{late} px behind");
}

#[test]
fn darkness_changes_little() {
    let mut s = Scene::new();
    let day = s.settle(STILL);
    let mut s = Scene::new();
    let night = s.settle(Pose {
        light: 0.12,
        ..STILL
    });
    let off = day.points.iter().zip(&night.points);
    let off = off.map(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]));
    let mean = off.sum::<f32>() / day.points.len() as f32;
    eprintln!("mean difference in the dark {mean:.2} px");
    assert!(mean < 2.0, "{mean} px");
}

#[test]
fn a_lost_head_waits_eases_and_goes() {
    let mut s = Scene::new();
    let before = s.settle(Pose {
        roll: 25.0,
        ..STILL
    });
    let empty = vec![40u8; W * H * 4];
    // Up to 400 ms: exactly as it was.
    for _ in 0..6 {
        let h = s.look(&empty).expect("held");
        assert_eq!(h.presence, 1.0);
        assert_eq!(h.fit, before.fit);
    }
    let mut last = 1.0;
    let mut turned = before.fit.turn.angles()[2].abs();
    let mut looks = 0;
    while let Some(h) = s.look(&empty) {
        assert!(h.presence <= last);
        let roll = h.fit.turn.angles()[2].abs();
        assert!(roll <= turned + 0.1);
        (last, turned) = (h.presence, roll);
        looks += 1;
    }
    assert!(
        (6..=11).contains(&looks) && last < 0.2,
        "{looks} looks, {last}"
    );
    // Back again: at once.
    assert!(s.look(&draw(STILL)).is_some_and(|h| h.presence == 1.0));
}

#[test]
#[ignore = "timing, run in release"]
fn time_of_a_look() {
    for (name, light) in [("day", 1.0), ("night", 0.12)] {
        for plain in [false, true] {
            let mut s = Scene::new();
            if plain {
                s.head = HeadTracker::without_expression();
            }
            let bgra = draw(Pose { light, ..STILL });
            (0..5).for_each(|_| drop(s.look(&bgra)));
            let mut ms: Vec<f64> = (0..60)
                .map(|_| {
                    let t = std::time::Instant::now();
                    s.look(&bgra);
                    t.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            ms.sort_by(f64::total_cmp);
            eprintln!(
                "{name}, plain {plain}: median {:.2} ms, best {:.2}",
                ms[30], ms[0]
            );
        }
    }
}
