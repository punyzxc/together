//! Face tracker acceptance: jitter, lag, hold and choice of face.

use together_detect::{Face, FaceBox, FaceTracker, Point};

/// A face 30 px between the eyes, centred on `(x, y)`.
fn face(x: f32, y: f32, scale: f32) -> Face {
    let p = |dx: f32, dy: f32| Point {
        x: x + dx * scale,
        y: y + dy * scale,
    };
    Face {
        score: 0.9,
        bbox: FaceBox {
            x: x - 30.0 * scale,
            y: y - 40.0 * scale,
            width: 60.0 * scale,
            height: 80.0 * scale,
        },
        right_eye: p(15.0, -10.0),
        left_eye: p(-15.0, -10.0),
        nose: p(0.0, 5.0),
        mouth: p(0.0, 20.0),
    }
}

/// Timestamps of 10 Hz, 15 Hz and an irregular 10..15 Hz feed.
fn clocks() -> [(&'static str, Vec<u64>); 3] {
    let irregular = (0..300u64)
        .scan(0, |t, i| {
            *t += [66, 100, 80, 95, 70][(i % 5) as usize];
            Some(*t)
        })
        .collect();
    [
        ("10 Hz", (0..300).map(|i| 1000 + i * 100).collect()),
        ("15 Hz", (0..300).map(|i| 1000 + i * 200 / 3).collect()),
        ("irregular", irregular),
    ]
}

fn noise(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    ((*seed >> 8) as f32 / 16_777_216.0 - 0.5) * 3.0
}

fn rms(v: &[f32]) -> f32 {
    (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt()
}

#[test]
fn standing_jitter_drops_at_least_by_half() {
    for (name, clock) in clocks() {
        let mut tracker = FaceTracker::new();
        let mut seed = 7;
        let (mut raw, mut out) = (Vec::new(), Vec::new());
        for (i, &t) in clock.iter().enumerate() {
            let mut f = face(100.0, 100.0, 1.0);
            let (dx, dy) = (noise(&mut seed), noise(&mut seed));
            f.nose.x += dx;
            f.nose.y += dy;
            let got = tracker.update(&[f], t).unwrap();
            if i >= 30 {
                raw.push(dx.hypot(dy));
                out.push((got.nose.x - 100.0).hypot(got.nose.y - 105.0));
            }
        }
        let ratio = rms(&out) / rms(&raw);
        eprintln!("{name}: jitter ratio {ratio:.3}");
        assert!(ratio <= 0.5, "{name}: {ratio}");
    }
}

#[test]
fn steady_movement_lags_at_most_two_samples() {
    // Pixels per sample: a slow drift, a normal turn and a fast move.
    for step in [0.3f32, 1.0, 3.0, 8.0] {
        for (name, clock) in clocks() {
            let mut tracker = FaceTracker::new();
            let mut worst = 0.0f32;
            for (i, &t) in clock.iter().enumerate().take(100) {
                let x = 100.0 + step * i as f32;
                let got = tracker.update(&[face(x, 100.0, 1.0)], t).unwrap();
                if i >= 30 {
                    worst = worst.max((x - got.nose.x) / step);
                }
            }
            eprintln!("{name}, {step} px/sample: lag {worst:.2} samples");
            assert!(worst <= 2.0, "{name}, step {step}: {worst}");
        }
    }
}

#[test]
fn lost_face_is_held_briefly_then_cleared() {
    let mut tracker = FaceTracker::new();
    assert_eq!(tracker.update(&[], 0), None);
    let seen = tracker.update(&[face(100.0, 100.0, 1.0)], 100).unwrap();
    assert_eq!(tracker.update(&[], 200), Some(seen));
    assert_eq!(tracker.update(&[], 500), Some(seen));
    assert_eq!(tracker.update(&[], 501), None);
    // Back somewhere else: no smoothing from the forgotten position.
    let back = face(200.0, 50.0, 1.0);
    assert_eq!(tracker.update(&[back], 600), Some(back));
    // A late call without a face clears even if nothing was fed in between.
    assert_eq!(tracker.update(&[], 5000), None);
}

#[test]
fn a_timestamp_that_does_not_advance_changes_nothing() {
    let mut tracker = FaceTracker::new();
    let a = tracker.update(&[face(100.0, 100.0, 1.0)], 100).unwrap();
    assert_eq!(tracker.update(&[face(110.0, 100.0, 1.0)], 100), Some(a));
    assert_eq!(tracker.update(&[], 50), Some(a));
    let b = tracker.update(&[face(110.0, 100.0, 1.0)], 200).unwrap();
    assert!(b.nose.x > 100.0 && b.nose.x <= 110.0);
}

#[test]
fn starts_on_the_largest_face_and_stays_with_the_nearest() {
    let small = face(50.0, 50.0, 0.5);
    let large = face(200.0, 100.0, 1.0);
    let mut tracker = FaceTracker::new();
    assert_eq!(tracker.update(&[small, large], 100), Some(large));
    // The other face grows bigger; the followed one is still nearer.
    let bigger = face(50.0, 50.0, 1.5);
    let got = tracker.update(&[bigger, large], 200).unwrap();
    assert!((got.nose.x - 200.0).abs() < 1.0);
    // The followed face is gone: jump to the other one at once.
    assert_eq!(tracker.update(&[bigger], 300), Some(bigger));
    tracker.reset();
    assert_eq!(tracker.update(&[], 400), None);
}
