//! Plain data types shared by the Together crates. No Win32 or GPU dependencies.

use serde::{Deserialize, Serialize};

pub mod layout;

/// Opaque identifier of a capture source (one selected window).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SourceId(pub u64);

/// Opaque identifier of an overlay card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CardId(pub u64);

/// Size of the captured content in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentSize {
    pub width: u32,
    pub height: u32,
}

impl ContentSize {
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    pub const fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }
}

/// Integer pixel rectangle inside the content (`x`/`y` from the top-left corner).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Why a [`RegionRect`] was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionError {
    /// A coordinate is NaN or infinite.
    NotFinite,
    /// Width or height is below [`RegionRect::MIN_SIDE`] after clamping.
    Degenerate,
}

impl std::fmt::Display for RegionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RegionError::NotFinite => f.write_str("region contains a non-finite coordinate"),
            RegionError::Degenerate => f.write_str("region is degenerate (too small)"),
        }
    }
}

impl std::error::Error for RegionError {}

/// Rectangle in normalized `0..=1` coordinates relative to the *current* source content.
///
/// Normalized coordinates survive source resizes: the same region always selects the
/// same relative part of the window, whatever the size of the current frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RegionRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RegionRect {
    /// Smallest accepted side (fraction of the content). 0.5 % keeps a region selectable
    /// without allowing a zero-area sample.
    pub const MIN_SIDE: f32 = 0.005;

    /// The whole content.
    pub const FULL: RegionRect = RegionRect {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    };

    /// Builds a region, clamping it into the unit square. Rejects non-finite and degenerate input.
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Result<Self, RegionError> {
        Self { x, y, w, h }.validated()
    }

    /// Clamps into `0..=1` (the region is shrunk, never shifted) and rejects degenerate results.
    pub fn validated(self) -> Result<Self, RegionError> {
        if ![self.x, self.y, self.w, self.h]
            .iter()
            .all(|v| v.is_finite())
        {
            return Err(RegionError::NotFinite);
        }
        let x0 = self.x.clamp(0.0, 1.0);
        let y0 = self.y.clamp(0.0, 1.0);
        let x1 = (self.x + self.w).clamp(0.0, 1.0);
        let y1 = (self.y + self.h).clamp(0.0, 1.0);
        let r = RegionRect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        };
        if r.w < Self::MIN_SIDE || r.h < Self::MIN_SIDE {
            return Err(RegionError::Degenerate);
        }
        Ok(r)
    }

    /// Builds a normalized region from a pixel rectangle on a content of `size`.
    pub fn from_pixels(rect: PixelRect, size: ContentSize) -> Result<Self, RegionError> {
        if size.is_empty() {
            return Err(RegionError::Degenerate);
        }
        let (w, h) = (size.width as f32, size.height as f32);
        Self::new(
            rect.x as f32 / w,
            rect.y as f32 / h,
            rect.width as f32 / w,
            rect.height as f32 / h,
        )
    }

    /// Maps onto a content of `size`. The result is never empty and always lies inside the
    /// content (at least 1x1 px) provided `size` is not empty; `None` for an empty content.
    pub fn to_pixels(self, size: ContentSize) -> Option<PixelRect> {
        if size.is_empty() {
            return None;
        }
        let r = self.validated().ok()?;
        let (cw, ch) = (size.width as f32, size.height as f32);
        let x0 = ((r.x * cw).round() as u32).min(size.width - 1);
        let y0 = ((r.y * ch).round() as u32).min(size.height - 1);
        let x1 = (((r.x + r.w) * cw).round() as u32).clamp(x0 + 1, size.width);
        let y1 = (((r.y + r.h) * ch).round() as u32).clamp(y0 + 1, size.height);
        Some(PixelRect {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        })
    }

    /// Aspect ratio (width / height) of the region on a content of `size`; `None` if unmappable.
    pub fn aspect_on(self, size: ContentSize) -> Option<f32> {
        let p = self.to_pixels(size)?;
        Some(p.width as f32 / p.height as f32)
    }
}

/// Card mask shape.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Rect,
    /// Rounded rectangle; `radius` in card pixels.
    Rounded {
        radius: f32,
    },
    /// Rectangle locked to 1:1 (the window keeps a square aspect while resizing).
    Square,
    Circle,
    Oval,
    Heart,
}

impl Shape {
    /// The width / height ratio this shape forces on the card, if any.
    pub fn forced_aspect(self) -> Option<f32> {
        matches!(self, Shape::Square).then_some(1.0)
    }
}

/// Card border, drawn inside the shape outline.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Border {
    /// Width in physical pixels; 0 disables the border.
    pub width: f32,
    /// Straight (non-premultiplied) RGBA, 0..=255.
    pub rgba: [u8; 4],
}

impl Border {
    pub const NONE: Border = Border {
        width: 0.0,
        rgba: [0, 0, 0, 0],
    };
}

impl Default for Border {
    fn default() -> Self {
        Border::NONE
    }
}

/// State of a capture source as seen by consumers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SourceState {
    /// Frames flow (or the source is visible and simply static).
    Live,
    /// The source is minimized or stopped delivering frames; the last frame is stale.
    Paused,
    /// The window was closed or capture failed permanently.
    Lost,
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: ContentSize = ContentSize::new(1920, 1080);

    #[test]
    fn clamps_into_unit_square() {
        let r = RegionRect::new(-0.2, 0.5, 0.6, 2.0).unwrap();
        assert_eq!((r.x, r.y, r.h), (0.0, 0.5, 0.5));
        assert!((r.w - 0.4).abs() < 1e-6);
    }

    #[test]
    fn rejects_degenerate_and_non_finite() {
        assert_eq!(
            RegionRect::new(0.1, 0.1, 0.0, 0.5),
            Err(RegionError::Degenerate)
        );
        assert_eq!(
            RegionRect::new(0.1, 0.1, -0.3, 0.5),
            Err(RegionError::Degenerate)
        );
        assert_eq!(
            RegionRect::new(1.0, 0.0, 0.5, 0.5),
            Err(RegionError::Degenerate)
        );
        assert_eq!(
            RegionRect::new(f32::NAN, 0.0, 0.5, 0.5),
            Err(RegionError::NotFinite)
        );
        assert_eq!(
            RegionRect::new(0.0, 0.0, f32::INFINITY, 0.5),
            Err(RegionError::NotFinite)
        );
    }

    #[test]
    fn maps_to_pixels() {
        let r = RegionRect::new(0.25, 0.5, 0.5, 0.25).unwrap();
        assert_eq!(
            r.to_pixels(HD),
            Some(PixelRect {
                x: 480,
                y: 540,
                width: 960,
                height: 270
            })
        );
    }

    #[test]
    fn full_region_maps_to_whole_content() {
        for (w, h) in [(1, 1), (7, 3), (816, 489), (3840, 2160)] {
            let s = ContentSize::new(w, h);
            assert_eq!(
                RegionRect::FULL.to_pixels(s),
                Some(PixelRect {
                    x: 0,
                    y: 0,
                    width: w,
                    height: h
                })
            );
        }
    }

    #[test]
    fn never_degenerate_on_any_size() {
        // Regression for the S-01 bug: regions scaled against a stale base size became 1x1 / 311x1.
        let r = RegionRect::new(0.12, 0.2, 0.44, 0.49).unwrap();
        for (w, h) in [(160, 28), (816, 489), (1, 1), (2, 2), (5000, 3)] {
            let p = r.to_pixels(ContentSize::new(w, h)).unwrap();
            assert!(p.width >= 1 && p.height >= 1, "{w}x{h} -> {p:?}");
            assert!(
                p.x + p.width <= w && p.y + p.height <= h,
                "{w}x{h} -> {p:?}"
            );
        }
    }

    #[test]
    fn same_region_follows_resize() {
        let r = RegionRect::new(0.5, 0.5, 0.25, 0.25).unwrap();
        let a = r.to_pixels(ContentSize::new(800, 400)).unwrap();
        let b = r.to_pixels(ContentSize::new(1600, 800)).unwrap();
        assert_eq!(
            (b.x, b.y, b.width, b.height),
            (a.x * 2, a.y * 2, a.width * 2, a.height * 2)
        );
    }

    #[test]
    fn empty_content_is_unmappable() {
        assert_eq!(RegionRect::FULL.to_pixels(ContentSize::new(0, 100)), None);
        assert_eq!(
            RegionRect::from_pixels(
                PixelRect {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1
                },
                ContentSize::new(0, 0)
            ),
            Err(RegionError::Degenerate)
        );
    }

    #[test]
    fn pixel_round_trip() {
        let rect = PixelRect {
            x: 100,
            y: 120,
            width: 300,
            height: 300,
        };
        let size = ContentSize::new(816, 489);
        let r = RegionRect::from_pixels(rect, size).unwrap();
        assert_eq!(r.to_pixels(size), Some(rect));
    }

    #[test]
    fn aspect() {
        let r = RegionRect::new(0.0, 0.0, 0.5, 1.0).unwrap();
        assert!((r.aspect_on(ContentSize::new(1000, 500)).unwrap() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn square_forces_one_to_one() {
        assert_eq!(Shape::Square.forced_aspect(), Some(1.0));
        assert_eq!(Shape::Circle.forced_aspect(), None);
        assert_eq!(Shape::Rect.forced_aspect(), None);
        let s = serde_json::to_string(&Shape::Square).unwrap();
        assert_eq!(serde_json::from_str::<Shape>(&s).unwrap(), Shape::Square);
    }

    #[test]
    fn serde_round_trip() {
        let s = serde_json::to_string(&Shape::Rounded { radius: 12.0 }).unwrap();
        assert_eq!(
            serde_json::from_str::<Shape>(&s).unwrap(),
            Shape::Rounded { radius: 12.0 }
        );
        let st = serde_json::to_string(&SourceState::Paused).unwrap();
        assert_eq!(
            serde_json::from_str::<SourceState>(&st).unwrap(),
            SourceState::Paused
        );
    }
}
