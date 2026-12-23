//! Face detector acceptance. The only face is a painting (see fixtures/README.md).

use together_detect::{Face, FaceFinder, Point};

const PAINTING: &[u8] = include_bytes!("fixtures/painting_160x180.bgr");
const PW: usize = 160;
const PH: usize = 180;
/// Eyes (left, right on screen), nose and mouth: reference points taken from the
/// detector's full size result after checking it visually on an overlay. The
/// tests therefore check consistency across scale, position and mirroring, not
/// independent landmark accuracy.
const TRUTH: [(f32, f32); 4] = [(44.0, 84.5), (76.0, 84.5), (55.0, 105.0), (59.0, 121.0)];

fn bilinear(x: f32, y: f32, c: usize) -> u8 {
    let x = x.clamp(0.0, (PW - 1) as f32);
    let y = y.clamp(0.0, (PH - 1) as f32);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(PW - 1), (y0 + 1).min(PH - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let at = |x: usize, y: usize| f32::from(PAINTING[(y * PW + x) * 3 + c]);
    let top = at(x0, y0) * (1.0 - fx) + at(x1, y0) * fx;
    let bottom = at(x0, y1) * (1.0 - fx) + at(x1, y1) * fx;
    (top * (1.0 - fy) + bottom * fy + 0.5) as u8
}

struct Image {
    w: usize,
    h: usize,
    stride: usize,
    bgra: Vec<u8>,
}

impl Image {
    fn grey(w: usize, h: usize) -> Self {
        Image {
            w,
            h,
            stride: w * 4,
            bgra: vec![70; w * h * 4],
        }
    }

    /// Paint the painting, resampled by `scale`, with its top left at `(x0, y0)`.
    fn paint(mut self, x0: usize, y0: usize, scale: f32, mirror: bool) -> Self {
        let (w, h) = ((PW as f32 * scale) as usize, (PH as f32 * scale) as usize);
        for y in 0..h.min(self.h - y0) {
            for x in 0..w.min(self.w - x0) {
                let mut sx = (x as f32 + 0.5) / scale - 0.5;
                if mirror {
                    sx = (PW - 1) as f32 - sx;
                }
                let sy = (y as f32 + 0.5) / scale - 0.5;
                let dst = (y0 + y) * self.stride + (x0 + x) * 4;
                for c in 0..3 {
                    self.bgra[dst + c] = bilinear(sx, sy, c);
                }
            }
        }
        self
    }

    fn find(&self, finder: &mut FaceFinder) -> Vec<Face> {
        finder.find(&self.bgra, self.w as u32, self.h as u32, self.stride)
    }
}

fn check(face: &Face, x0: f32, y0: f32, scale: f32) {
    assert!(face.score >= 0.6 && face.score <= 1.0, "{face:?}");
    let got = [face.left_eye, face.right_eye, face.nose, face.mouth];
    for (p, (tx, ty)) in got.iter().zip(TRUTH) {
        let want = Point {
            x: x0 + tx * scale,
            y: y0 + ty * scale,
        };
        let off = (p.x - want.x).hypot(p.y - want.y);
        // A fifth of the eye distance (32 px at scale 1). At 0.8 the left eye
        // lands on the white of the eye, about 4 px beside the pupil.
        assert!(off <= 0.2 * 32.0 * scale, "{p:?} want {want:?}: {face:?}");
        let b = face.bbox;
        assert!(p.x > b.x && p.x < b.x + b.width && p.y > b.y && p.y < b.y + b.height);
    }
}

#[test]
fn one_face_with_box_landmarks_and_score() {
    let mut finder = FaceFinder::new();
    for (w, h, x0) in [(320, 180, 80), (160, 180, 0), (320, 192, 3)] {
        let faces = Image::grey(w, h).paint(x0, 0, 1.0, false).find(&mut finder);
        assert_eq!(faces.len(), 1, "{w}x{h}: {faces:?}");
        check(&faces[0], x0 as f32, 0.0, 1.0);
    }
}

#[test]
fn face_about_60_px_wide_keeps_its_landmarks() {
    let mut finder = FaceFinder::new();
    let faces = Image::grey(320, 180)
        .paint(40, 10, 0.8, false)
        .find(&mut finder);
    assert_eq!(faces.len(), 1, "{faces:?}");
    let width = faces[0].bbox.width;
    assert!((50.0..70.0).contains(&width), "face width {width}");
    check(&faces[0], 40.0, 10.0, 0.8);
}

#[test]
fn two_faces_are_both_found() {
    let mut finder = FaceFinder::new();
    let mut faces = Image::grey(320, 180)
        .paint(0, 0, 1.0, false)
        .paint(160, 0, 1.0, false)
        .find(&mut finder);
    faces.sort_by(|a, b| a.bbox.x.total_cmp(&b.bbox.x));
    assert_eq!(faces.len(), 2, "{faces:?}");
    check(&faces[0], 0.0, 0.0, 1.0);
    check(&faces[1], 160.0, 0.0, 1.0);
}

#[test]
fn eyes_are_ordered_on_screen_also_when_mirrored() {
    let mut finder = FaceFinder::new();
    let faces = Image::grey(320, 180)
        .paint(80, 0, 1.0, true)
        .find(&mut finder);
    assert_eq!(faces.len(), 1);
    let f = faces[0];
    assert!(f.left_eye.x <= f.right_eye.x);
    let want = 80.0 + PW as f32 - TRUTH[1].0;
    assert!((f.left_eye.x - want).abs() <= 6.4, "{f:?}");
}

#[test]
fn row_padding_and_short_last_row_are_accepted() {
    let tight = Image::grey(320, 180).paint(80, 0, 1.0, false);
    let stride = 320 * 4 + 64;
    let mut padded = vec![255u8; stride * 179 + 320 * 4];
    for y in 0..180 {
        padded[y * stride..][..1280].copy_from_slice(&tight.bgra[y * 1280..][..1280]);
    }
    let mut finder = FaceFinder::new();
    let a = tight.find(&mut finder);
    let b = finder.find(&padded, 320, 180, stride);
    assert_eq!(a, b);
    assert_eq!(a.len(), 1);
}

#[test]
fn frames_without_faces_give_none() {
    let mut finder = FaceFinder::new();
    for (w, h) in [(320, 180), (160, 160), (320, 240)] {
        for kind in 0..5u32 {
            let mut img = Image::grey(w, h);
            let mut seed = 12345u32;
            for (i, v) in img.bgra.iter_mut().enumerate() {
                let (x, y) = ((i / 4) % w, (i / 4) / w);
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                *v = match kind {
                    0 => 0,
                    1 => 255,
                    2 => (seed >> 24) as u8,
                    3 => ((x / 16 + y / 16) % 2 * 200) as u8,
                    // A flat avatar disc on a flat tile.
                    _ => {
                        let (dx, dy) = (x as i32 - w as i32 / 2, y as i32 - h as i32 / 2);
                        if dx * dx + dy * dy < 40 * 40 {
                            180
                        } else {
                            60
                        }
                    }
                };
            }
            let faces = img.find(&mut finder);
            assert!(faces.is_empty(), "{w}x{h} kind {kind}: {faces:?}");
        }
    }
}

#[test]
fn malformed_and_tiny_frames_do_not_panic() {
    let mut finder = FaceFinder::new();
    let buf = vec![90u8; 70 * 70 * 4];
    for w in 0..=70u32 {
        for h in [0, 1, 2, 15, 16, 17, 31, 32, 33, 63, 64, 65, w] {
            let _ = finder.find(&buf, w, h.min(70), w as usize * 4);
            let _ = finder.find(&buf, h.min(70), w, h.min(70) as usize * 4);
        }
    }
    assert!(finder.find(&[], 320, 180, 1280).is_empty());
    assert!(finder.find(&buf, 64, 64, 10).is_empty());
    assert!(finder.find(&buf[..100], 64, 64, 256).is_empty());
    assert!(finder.find(&buf, u32::MAX, u32::MAX, usize::MAX).is_empty());
    assert!(finder.find(&buf, 4096, 4096, usize::MAX).is_empty());
}
