//! Card look and decor as plain data (frames and face masks are both image layers) plus the
//! pure maths that places them. No Win32 types here.

use std::sync::Arc;
use together_core::{Border, Shape};

/// Shadow blur, downward offset (px at 96 DPI) and opacity.
pub(crate) const SHADOW_BLUR: f32 = 24.0;
pub(crate) const SHADOW_DY: f32 = 8.0;
pub(crate) const SHADOW_ALPHA: f32 = 0.35;
/// Margin reserved around the video (fraction of its short side) while a mask is set.
const MASK_ALLOWANCE: f32 = 0.35;
/// Upper bound of one margin, so a wrong layer cannot ask for a huge surface.
const MAX_MARGIN: f32 = 2048.0;

/// How a card looks around and on top of the video.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CardLook {
    pub shape: Shape,
    /// Drawn inside the outline; width 0 draws a faint white hairline instead.
    pub border: Border,
    /// Soft neutral drop shadow outside the shape.
    pub shadow: bool,
    /// Opacity of the whole card, clamped to `0.2..=1`.
    pub opacity: f32,
}

impl CardLook {
    pub(crate) fn sanitized(mut self) -> CardLook {
        self.opacity = if self.opacity.is_finite() {
            self.opacity.clamp(0.2, 1.0)
        } else {
            1.0
        };
        self
    }

    /// The width / height ratio the shape forces (Square and Circle cards are 1:1).
    pub(crate) fn forced_aspect(shape: Shape) -> Option<f32> {
        match shape {
            Shape::Circle => Some(1.0),
            s => s.forced_aspect(),
        }
    }
}

/// An image in CPU memory, straight (non-premultiplied) alpha.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpriteImage {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes, R G B A.
    pub rgba: Vec<u8>,
}

impl SpriteImage {
    pub(crate) fn is_valid(&self) -> bool {
        (1..=4096).contains(&self.width)
            && (1..=4096).contains(&self.height)
            && self.rgba.len() == self.width as usize * self.height as usize * 4
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Anchor {
    /// `u`, `v` in 0..1 of the video rect. Unit = `min(video w, h)`.
    Card { u: f32, v: f32 },
    /// Origin at a face point, x axis along the eye line. Unit = distance between the eyes.
    Face { point: FacePoint },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FacePoint {
    EyesCenter,
    Nose,
    Mouth,
}

/// One image layer. Its centre is the anchor plus `offset` (in units).
#[derive(Debug, Clone)]
pub struct DecorLayer {
    pub image: Arc<SpriteImage>,
    pub anchor: Anchor,
    pub offset: (f32, f32),
    /// Width in units; the height follows the image aspect.
    pub width: f32,
    /// Clockwise rotation in degrees.
    pub rotation_deg: f32,
    /// Drawn under the video.
    pub behind: bool,
    /// Clipped to the card shape.
    pub clip: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Decor {
    pub layers: Vec<DecorLayer>,
}

impl Decor {
    pub(crate) fn is_valid(&self) -> bool {
        self.layers.iter().all(|l| {
            l.image.is_valid()
                && l.width.is_finite()
                && l.offset.0.is_finite()
                && l.offset.1.is_finite()
                && l.rotation_deg.is_finite()
        })
    }
}

/// Face landmarks normalized to the card's region; `left_eye` is the one with the smaller x.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FacePose {
    pub left_eye: (f32, f32),
    pub right_eye: (f32, f32),
    pub nose: (f32, f32),
    pub mouth: (f32, f32),
}

impl FacePose {
    pub(crate) fn to_array(self) -> [f32; 8] {
        [
            self.left_eye.0,
            self.left_eye.1,
            self.right_eye.0,
            self.right_eye.1,
            self.nose.0,
            self.nose.1,
            self.mouth.0,
            self.mouth.1,
        ]
    }

    pub(crate) fn from_array(a: [f32; 8]) -> FacePose {
        FacePose {
            left_eye: (a[0], a[1]),
            right_eye: (a[2], a[3]),
            nose: (a[4], a[5]),
            mouth: (a[6], a[7]),
        }
    }

    pub(crate) fn is_finite(self) -> bool {
        self.to_array().iter().all(|v| v.is_finite())
    }

    /// Maps region-normalized points into video pixels through the same crop as the video.
    /// `region` and `crop` are `[x, y, w, h]` in source pixels; `video` is the card size.
    pub(crate) fn to_video(self, region: [f32; 4], crop: [f32; 4], video: (f32, f32)) -> FacePose {
        let map = |p: (f32, f32)| {
            (
                (region[0] + p.0 * region[2] - crop[0]) / crop[2] * video.0,
                (region[1] + p.1 * region[3] - crop[1]) / crop[3] * video.1,
            )
        };
        FacePose {
            left_eye: map(self.left_eye),
            right_eye: map(self.right_eye),
            nose: map(self.nose),
            mouth: map(self.mouth),
        }
    }
}

/// A placed layer in video pixels: centre and the two half axes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Quad {
    pub center: (f32, f32),
    pub ax: (f32, f32),
    pub ay: (f32, f32),
}

impl Quad {
    /// Half size of the axis-aligned bounding box.
    pub fn half_extent(&self) -> (f32, f32) {
        (
            self.ax.0.abs() + self.ay.0.abs(),
            self.ax.1.abs() + self.ay.1.abs(),
        )
    }
}

fn quad(layer: &DecorLayer, origin: (f32, f32), unit: f32, roll: f32) -> Quad {
    let (s, c) = roll.sin_cos();
    let (ox, oy) = (layer.offset.0 * unit, layer.offset.1 * unit);
    let half_w = layer.width * unit * 0.5;
    let half_h = half_w * layer.image.height as f32 / layer.image.width.max(1) as f32;
    let (rs, rc) = (roll + layer.rotation_deg.to_radians()).sin_cos();
    Quad {
        center: (origin.0 + ox * c - oy * s, origin.1 + ox * s + oy * c),
        ax: (half_w * rc, half_w * rs),
        ay: (-half_h * rs, half_h * rc),
    }
}

/// Places a layer. `face` is in video pixels; face layers without a face give `None`.
pub(crate) fn place(layer: &DecorLayer, video: (f32, f32), face: Option<FacePose>) -> Option<Quad> {
    match layer.anchor {
        Anchor::Card { u, v } => Some(quad(
            layer,
            (u * video.0, v * video.1),
            video.0.min(video.1),
            0.0,
        )),
        Anchor::Face { point } => {
            let f = face?;
            let (dx, dy) = (f.right_eye.0 - f.left_eye.0, f.right_eye.1 - f.left_eye.1);
            let unit = dx.hypot(dy);
            if !unit.is_finite() || unit < 1.0 {
                return None;
            }
            let origin = match point {
                FacePoint::EyesCenter => (
                    (f.left_eye.0 + f.right_eye.0) * 0.5,
                    (f.left_eye.1 + f.right_eye.1) * 0.5,
                ),
                FacePoint::Nose => f.nose,
                FacePoint::Mouth => f.mouth,
            };
            Some(quad(layer, origin, unit, dy.atan2(dx)))
        }
    }
}

/// Surface margins `[left, top, right, bottom]` around a `video` rect: room for the shadow,
/// for unclipped card-anchored layers and, while a mask is set, a fixed allowance.
pub(crate) fn margins(
    video: (u32, u32),
    dpi_scale: f32,
    shadow: bool,
    frame: Option<&Decor>,
    mask: Option<&Decor>,
) -> [u32; 4] {
    let mut m = [0.0f32; 4];
    let size = (video.0 as f32, video.1 as f32);
    if shadow {
        let (b, dy) = (SHADOW_BLUR * dpi_scale, SHADOW_DY * dpi_scale);
        m = [b, b - dy, b, b + dy];
    }
    for layer in frame.iter().chain(mask.iter()).flat_map(|d| &d.layers) {
        if layer.clip || matches!(layer.anchor, Anchor::Face { .. }) {
            continue;
        }
        if let Some(q) = place(layer, size, None) {
            let (hx, hy) = q.half_extent();
            m[0] = m[0].max(hx - q.center.0);
            m[1] = m[1].max(hy - q.center.1);
            m[2] = m[2].max(q.center.0 + hx - size.0);
            m[3] = m[3].max(q.center.1 + hy - size.1);
        }
    }
    if mask.is_some() {
        let a = size.0.min(size.1) * MASK_ALLOWANCE;
        m = m.map(|v| v.max(a));
    }
    // A hair of slack against float noise before rounding up.
    m.map(|v| (v - 0.001).clamp(0.0, MAX_MARGIN).ceil() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(anchor: Anchor, width: f32) -> DecorLayer {
        DecorLayer {
            image: Arc::new(SpriteImage {
                width: 4,
                height: 2,
                rgba: vec![255; 32],
            }),
            anchor,
            offset: (0.0, 0.0),
            width,
            rotation_deg: 0.0,
            behind: false,
            clip: false,
        }
    }

    fn close(a: (f32, f32), b: (f32, f32)) {
        assert!(
            (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01,
            "{a:?} != {b:?}"
        );
    }

    #[test]
    fn shadow_margins_follow_dpi() {
        assert_eq!(margins((200, 100), 1.0, false, None, None), [0; 4]);
        assert_eq!(margins((200, 100), 1.0, true, None, None), [24, 16, 24, 32]);
        assert_eq!(margins((200, 100), 1.5, true, None, None), [36, 24, 36, 48]);
    }

    #[test]
    fn card_layer_and_mask_extend_margins() {
        let d = Decor {
            layers: vec![layer(Anchor::Card { u: 0.0, v: 0.0 }, 1.0)],
        };
        // 100 x 50 px centred on the top-left corner of a 200 x 100 video.
        assert_eq!(
            margins((200, 100), 1.0, false, Some(&d), None),
            [50, 25, 0, 0]
        );
        let empty = Decor::default();
        assert_eq!(margins((200, 100), 1.0, false, None, Some(&empty)), [35; 4]);
        let mut clipped = d.clone();
        clipped.layers[0].clip = true;
        assert_eq!(
            margins((200, 100), 1.0, false, Some(&clipped), None),
            [0; 4]
        );
    }

    #[test]
    fn face_layer_follows_position_scale_and_roll() {
        let mut l = layer(
            Anchor::Face {
                point: FacePoint::EyesCenter,
            },
            2.0,
        );
        let level = FacePose {
            left_eye: (40.0, 50.0),
            right_eye: (60.0, 50.0),
            nose: (50.0, 60.0),
            mouth: (50.0, 70.0),
        };
        assert_eq!(place(&l, (100.0, 100.0), None), None);
        let q = place(&l, (100.0, 100.0), Some(level)).unwrap();
        close(q.center, (50.0, 50.0));
        close(q.ax, (20.0, 0.0));
        close(q.ay, (0.0, 10.0));
        // Twice as large and rolled 90 degrees: offsets rotate with the face.
        l.offset = (0.0, -1.0);
        let rolled = FacePose {
            left_eye: (50.0, 30.0),
            right_eye: (50.0, 70.0),
            ..level
        };
        let q = place(&l, (100.0, 100.0), Some(rolled)).unwrap();
        close(q.center, (90.0, 50.0));
        close(q.ax, (0.0, 40.0));
        close(q.ay, (-20.0, 0.0));
    }

    #[test]
    fn face_coordinates_use_the_video_crop() {
        let p = FacePose {
            left_eye: (0.5, 0.5),
            right_eye: (0.75, 0.5),
            nose: (0.5, 0.5),
            mouth: (0.5, 1.0),
        };
        // 160x90 region cropped to its central 90x90 and shown at 180x180.
        let v = p.to_video(
            [10.0, 0.0, 160.0, 90.0],
            [45.0, 0.0, 90.0, 90.0],
            (180.0, 180.0),
        );
        close(v.left_eye, (90.0, 90.0));
        close(v.right_eye, (170.0, 90.0));
        close(v.mouth, (90.0, 180.0));
    }
}
