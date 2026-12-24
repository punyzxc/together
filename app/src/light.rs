//! The light on a face, read from the face itself, so that what it wears is lit alike.

use together_capture::SampleImage;
use together_detect::Head;
use together_overlay::Light;

/// Points on skin that is seldom covered: forehead, cheeks, nose, chin.
const SKIN: [usize; 34] = [
    151, 108, 337, 69, 299, 104, 333, 9, 6, 5, 4, 195, 50, 280, 101, 330, 36, 266, 205, 425, 187,
    411, 147, 376, 117, 346, 207, 427, 199, 200, 169, 394, 210, 430,
];
/// Mean linear brightness of a face in an ordinary room.
const USUAL: f32 = 0.24;
/// A mask is never darker or brighter than this share of the usual light.
const DARKEST: f32 = 0.26;
const BRIGHTEST: f32 = 1.2;
/// Time the light takes to follow, seconds.
const FOLLOW: f32 = 0.35;

fn linear(v: f32) -> f32 {
    let v = v / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Mean colour of 5 x 5 pixels, linear R G B.
fn colour(img: &SampleImage, p: [f32; 2]) -> Option<[f32; 3]> {
    let (x, y) = (p[0] as i32, p[1] as i32);
    if x < 2 || y < 2 || x + 2 >= img.width as i32 || y + 2 >= img.height as i32 {
        return None;
    }
    let mut sum = [0.0; 3];
    for v in y - 2..=y + 2 {
        for u in x - 2..=x + 2 {
            let i = (v as usize * img.width as usize + u as usize) * 4;
            for c in 0..3 {
                sum[c] += linear(f32::from(img.bgra[i + 2 - c]));
            }
        }
    }
    Some(sum.map(|s| s / 25.0))
}

/// Solves four equations; `None` if they do not determine the result.
fn solve(mut m: [[f32; 5]; 4]) -> Option<[f32; 4]> {
    for i in 0..4 {
        let best = (i..4).max_by(|a, b| m[*a][i].abs().total_cmp(&m[*b][i].abs()))?;
        m.swap(i, best);
        if m[i][i].abs() < 1e-6 {
            return None;
        }
        for r in 0..4 {
            if r != i {
                let k = m[r][i] / m[i][i];
                let from = m[i];
                m[r].iter_mut().zip(from).for_each(|(a, b)| *a -= k * b);
            }
        }
    }
    Some(std::array::from_fn(|i| m[i][4] / m[i][i]))
}

/// Follows the light on one face.
#[derive(Default)]
pub struct LightMeter {
    now: Option<Light>,
}

impl LightMeter {
    /// The light of the last measurement.
    pub fn last(&self) -> Light {
        self.now.unwrap_or_default()
    }

    /// The light after another `dt` seconds.
    pub fn update(&mut self, img: &SampleImage, head: &Head, dt: f32) -> Light {
        let Some(new) = measure(img, head) else {
            return self.now.unwrap_or_default();
        };
        let k = 1.0 - (-dt / FOLLOW).exp();
        let old = self.now.unwrap_or(new);
        let mix = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k);
        let light = Light {
            ambient: mix(old.ambient, new.ambient),
            key: mix(old.key, new.key),
            from: unit(mix(old.from, new.from)),
        };
        self.now = Some(light);
        light
    }
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let n = v.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
    v.map(|v| v / n)
}

/// Brightness as a sum of light from everywhere and light from one side: skin that faces the
/// lamp is brighter.
fn measure(img: &SampleImage, head: &Head) -> Option<Light> {
    let mut spots = Vec::with_capacity(SKIN.len());
    for i in SKIN {
        let Some(c) = colour(img, head.points[i]) else {
            continue;
        };
        // The face is round enough for this.
        let p = head.shape[i];
        let n = head.fit.turn.apply(unit([p[0], p[1] * 0.8, p[2] + 3.0]));
        spots.push((n, c));
    }
    if spots.len() < 12 {
        return None;
    }
    // Hair and shadows of hair are no light: the darkest quarter does not count.
    spots.sort_by(|a, b| luma(b.1).total_cmp(&luma(a.1)));
    spots.truncate(spots.len() * 3 / 4);
    let count = spots.len() as f32;
    let mean: [f32; 3] = std::array::from_fn(|c| spots.iter().map(|s| s.1[c]).sum::<f32>() / count);
    let level = luma(mean).max(1e-4);
    let mut m = [[0.0; 5]; 4];
    for (n, c) in &spots {
        let row = [1.0, n[0], n[1], n[2], luma(*c) / level];
        for r in 0..4 {
            for k in 0..5 {
                m[r][k] += row[r] * row[k];
            }
        }
    }
    // Without a clear side the light comes from above and in front.
    for (i, r) in m.iter_mut().enumerate().skip(1) {
        r[i] += 0.04 * count;
        r[4] += 0.04 * count * [0.0, -0.1, 0.35, 0.45][i];
    }
    let [_, x, y, z] = solve(m)?;
    let side = (x * x + y * y + z * z).sqrt();
    let from = unit([x, y + 0.15, z.max(0.1) + 0.25]);
    // Of the colour of the light only a hint is known, as skin has a colour itself.
    let skin = [1.45, 0.92, 0.72];
    let tint: [f32; 3] =
        std::array::from_fn(|c| 1.0 + 0.4 * ((mean[c] / level / skin[c]).clamp(0.4, 2.0) - 1.0));
    let level = (level / USUAL).clamp(DARKEST, BRIGHTEST);
    let side = side.min(1.2);
    Some(Light {
        ambient: tint.map(|t| t * level * (0.62 - 0.22 * side)),
        key: tint.map(|t| t * level * (0.65 + 0.55 * side)),
        from,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use together_detect::{FaceFinder, FrameRef, HeadTracker, MeshNet};

    const PAINTING: &[u8] =
        include_bytes!("../../crates/together-detect/tests/fixtures/painting_160x180.bgr");

    /// The light on the painting; `shade` darkens a pixel by its place, 0 left to 1 right.
    fn light(shade: impl Fn(f32) -> f32) -> Light {
        let (w, h) = (320u32, 360u32);
        let mut bgra = Vec::new();
        for i in 0..w * h {
            let (x, y) = (i % w, i / w);
            let p = &PAINTING[((y / 2 * 160 + x / 2) * 3) as usize..][..3];
            let k = shade(x as f32 / w as f32);
            bgra.extend(p.iter().map(|v| (f32::from(*v) * k) as u8));
            bgra.push(255);
        }
        let faces = FaceFinder::new().find(&bgra, w, h, w as usize * 4);
        let view = FrameRef {
            width: w,
            height: h,
            stride: w as usize * 4,
            bgra: &bgra,
        };
        let mut tracker = HeadTracker::without_expression();
        let head = tracker
            .update(&mut MeshNet::new(), &view, &faces, 1)
            .expect("a head")
            .clone();
        let image = SampleImage {
            width: w,
            height: h,
            bgra,
            generation: 1,
        };
        LightMeter::default().update(&image, &head, 1.0)
    }

    #[test]
    fn the_mask_gets_the_light_of_the_face() {
        let day = light(|_| 1.0);
        let dusk = light(|_| 0.45);
        let night = light(|_| 0.12);
        let all = |l: Light| luma(l.ambient) + luma(l.key);
        assert!(all(day) > 1.8 * all(dusk) && all(dusk) >= all(night));
        assert!(all(night) > 0.2, "it never vanishes: {}", all(night));
        // A lamp on one side.
        let left = light(|x| 1.0 - 0.8 * x);
        let right = light(|x| 0.2 + 0.8 * x);
        assert!(left.from[0] < right.from[0] - 0.4, "{left:?} {right:?}");
        for l in [day, dusk, night, left, right] {
            let len: f32 = l.from.iter().map(|v| v * v).sum();
            assert!((len - 1.0).abs() < 1e-3 && l.from[2] > 0.0);
        }
    }
}
