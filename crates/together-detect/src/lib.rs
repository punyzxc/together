//! Deterministic proposal of camera-tile regions in a call window (R-05 prototype).
//!
//! Input is an in-memory BGRA8 frame of the user-selected window. The crate
//! finds rectangle borders, checks them against motion and neighbours and
//! returns normalized regions marked `Propose` or `Manual`. There is no
//! identity recognition, no OCR and no file or network I/O of any kind.
//!
//! [`find_tiles`] finds camera tiles in a single frame; [`Detector`] is the
//! older motion based proposal. [`FaceFinder`] and [`FaceTracker`] locate and
//! smooth faces inside a tile. [`CameraFinder`] puts it together:
//! it looks for people first and for rectangles second. [`PictureFinder`] finds one person filling the
//! call area, [`tile_at`] tells whether a known tile is still there.

// `unsafe` is denied everywhere except the SIMD kernels in `yunet` and `mesh`.
#![deny(unsafe_code)]

mod camera;
mod candidates;
mod face;
mod geom;
#[allow(unsafe_code)] // the SIMD loops in `mesh::kernels`
mod mesh;
mod picture;
mod prep;
mod scoring;
mod tiles;
// Vendored code: kept close to upstream, so its style is not linted or formatted.
#[rustfmt::skip]
#[allow(unsafe_code, dead_code, clippy::all)]
mod yunet;

pub use camera::{Camera, CameraFinder, Cameras};
pub use face::{Face, FaceBox, FaceFinder, FaceTracker, Point};
pub use mesh::{Fit, Head, HeadTracker, MeshNet, Turn, EXPRESSIONS, POINTS, SIDE};
pub use picture::PictureFinder;
pub use tiles::{find_tiles, tile_at, Tile};
pub use together_core::RegionRect;

use std::collections::VecDeque;

use candidates::Candidate;

/// Samples older than this gap (milliseconds) are discarded, never interpolated.
const MAX_GAP_MS: u64 = 250;
/// Number of samples kept for motion and stability.
const HISTORY: usize = 4;
const EPS_PX: f64 = 1e-3;

/// A borrowed BGRA8 frame (Windows Graphics Capture pixel layout).
#[derive(Clone, Copy, Debug)]
pub struct FrameRef<'a> {
    /// Content width in pixels.
    pub width: u32,
    /// Content height in pixels.
    pub height: u32,
    /// Bytes per row, at least `width * 4`.
    pub stride: usize,
    /// Pixel data, `height` rows of `stride` bytes (last row may be short).
    pub bgra: &'a [u8],
}

/// Rectangle in `0..=1` coordinates of the frame content.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NormRect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

/// Rectangle in source pixels: left/top inclusive, right/bottom exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRect {
    /// Left edge.
    pub left: u32,
    /// Top edge.
    pub top: u32,
    /// Right edge (exclusive).
    pub right: u32,
    /// Bottom edge (exclusive).
    pub bottom: u32,
}

impl PixelRect {
    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.right - self.left
    }

    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.bottom - self.top
    }
}

impl NormRect {
    /// Map back to a source of `width` x `height` pixels: left/top round down,
    /// right/bottom round up (with a 0.001 px tolerance for float noise), the
    /// result is clamped to the source and degenerate rectangles give `None`.
    pub fn to_pixels(&self, width: u32, height: u32) -> Option<PixelRect> {
        if width == 0 || height == 0 {
            return None;
        }
        let vals = [self.x, self.y, self.width, self.height];
        if vals.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let (w, h) = (f64::from(width), f64::from(height));
        let lo = |v: f32, size: f64| (f64::from(v) * size + EPS_PX).floor().clamp(0.0, size) as u32;
        let hi = |v: f32, size: f64| (f64::from(v) * size - EPS_PX).ceil().clamp(0.0, size) as u32;
        let rect = PixelRect {
            left: lo(self.x, w),
            top: lo(self.y, h),
            right: hi(self.x + self.width, w),
            bottom: hi(self.y + self.height, h),
        };
        (rect.right > rect.left && rect.bottom > rect.top).then_some(rect)
    }
}

/// Whether the user is offered the region or must confirm it by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionState {
    /// Passed every check: can be shown as a suggestion.
    Propose,
    /// Plausible but unconfirmed: only a hint for manual marking.
    Manual,
}

/// Feature values behind a score, each in `0..=1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Features {
    /// Perimeter coverage by edges.
    pub e: f32,
    /// Aspect ratio closeness to common camera ratios.
    pub a: f32,
    /// Motion inside the rectangle.
    pub m: f32,
    /// Neighbour layout bonus.
    pub g: f32,
    /// Stability over the previous samples.
    pub s: f32,
}

/// One candidate region of a sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    /// Normalized rectangle.
    pub rect: NormRect,
    /// `0.35E + 0.15A + 0.20M + 0.15G + 0.15S`; ranks hypotheses, not a probability.
    pub score: f32,
    /// Propose or manual hint.
    pub state: RegionState,
    /// Feature values.
    pub features: Features,
}

/// Result of analysing one sample.
#[derive(Clone, Debug, PartialEq)]
pub struct Detection {
    /// Source generation the result belongs to; stale results must be ignored.
    pub generation: u64,
    /// Regions sorted top to bottom, then left to right.
    pub regions: Vec<Region>,
    /// True when no region is in the `Propose` state.
    pub manual_required: bool,
}

struct Sample {
    luma: Vec<u8>,
    cands: Vec<Candidate>,
}

/// Stateful detector for one capture source.
pub struct Detector {
    history: VecDeque<Sample>,
    last_ts: Option<u64>,
    last_detection: Option<Detection>,
    size: Option<(u32, u32)>,
    generation: u64,
}

impl Default for Detector {
    fn default() -> Self {
        Self::new()
    }
}

impl Detector {
    /// New detector at generation 0 with no history.
    pub fn new() -> Self {
        Self {
            history: VecDeque::with_capacity(HISTORY),
            last_ts: None,
            last_detection: None,
            size: None,
            generation: 0,
        }
    }

    /// Current source generation.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Forget all samples and start a new generation.
    pub fn reset(&mut self) {
        self.history.clear();
        self.last_ts = None;
        self.last_detection = None;
        self.size = None;
        self.generation += 1;
    }

    /// Analyse a new sample taken at `timestamp_ms` (milliseconds, monotonic).
    ///
    /// A content size change starts a new generation. A gap above 250 ms, a
    /// backwards timestamp or a frame smaller than 2 px (or with an invalid
    /// buffer) clears the history. A push whose timestamp equals the previous
    /// sample's is ignored: the history is untouched and the previous
    /// detection is returned again.
    pub fn push(&mut self, frame: FrameRef<'_>, timestamp_ms: u64) -> Detection {
        let size = (frame.width, frame.height);
        if self.size != Some(size) {
            if self.size.is_some() {
                self.history.clear();
                self.last_ts = None;
                self.last_detection = None;
                self.generation += 1;
            }
            self.size = Some(size);
        }
        if frame.width < 2 || frame.height < 2 || !prep::frame_valid(&frame) {
            self.history.clear();
            self.last_ts = None;
            self.last_detection = None;
            return self.detection(Vec::new());
        }
        if self.last_ts == Some(timestamp_ms) && !self.history.is_empty() {
            if let Some(prev) = &self.last_detection {
                return prev.clone();
            }
        }
        if let Some(last) = self.last_ts {
            if timestamp_ms < last || timestamp_ms - last > MAX_GAP_MS {
                self.history.clear();
            }
        }
        self.last_ts = Some(timestamp_ms);

        let (fw, fh) = prep::fit_size(frame.width, frame.height);
        let luma = prep::downscale(&frame, fw, fh);
        let cands = candidates::find_candidates(&luma, fw, fh);
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(Sample { luma, cands });

        let n = self.history.len();
        let lumas: Vec<&[u8]> = self.history.iter().map(|s| s.luma.as_slice()).collect();
        let motion = scoring::Motion::build(&lumas, fw, fh);
        let prev: Vec<&[Candidate]> = self
            .history
            .iter()
            .take(n - 1)
            .map(|s| s.cands.as_slice())
            .collect();
        let current = &self.history[n - 1].cands;
        let regions = scoring::evaluate(fw, fh, current, &prev, motion.as_ref(), n);
        let out = self.detection(regions);
        self.last_detection = Some(out.clone());
        out
    }

    fn detection(&self, regions: Vec<Region>) -> Detection {
        let manual_required = !regions.iter().any(|r| r.state == RegionState::Propose);
        Detection {
            generation: self.generation,
            regions,
            manual_required,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_pixels_rounds_outwards_and_clamps() {
        let r = NormRect {
            x: 0.25,
            y: 0.2,
            width: 0.5,
            height: 0.5,
        };
        // x: 0.25*10=2.5 -> 2, right 7.5 -> 8; y: 2.0 -> 2, bottom 7.0 -> 7.
        assert_eq!(
            r.to_pixels(10, 10),
            Some(PixelRect {
                left: 2,
                top: 2,
                right: 8,
                bottom: 7
            })
        );
        let over = NormRect {
            x: 0.9,
            y: 0.9,
            width: 0.5,
            height: 0.5,
        };
        assert_eq!(
            over.to_pixels(100, 100),
            Some(PixelRect {
                left: 90,
                top: 90,
                right: 100,
                bottom: 100
            })
        );
    }

    #[test]
    fn to_pixels_drops_degenerate_and_invalid() {
        let line = NormRect {
            x: 0.5,
            y: 0.0,
            width: 0.0,
            height: 1.0,
        };
        assert_eq!(line.to_pixels(100, 100), None);
        let outside = NormRect {
            x: 1.2,
            y: 0.0,
            width: 0.1,
            height: 0.1,
        };
        assert_eq!(outside.to_pixels(100, 100), None);
        let nan = NormRect {
            x: f32::NAN,
            y: 0.0,
            width: 0.1,
            height: 0.1,
        };
        assert_eq!(nan.to_pixels(100, 100), None);
        let ok = NormRect {
            x: 0.0,
            y: 0.0,
            width: 0.5,
            height: 0.5,
        };
        assert_eq!(ok.to_pixels(0, 10), None);
    }

    #[test]
    fn to_pixels_survives_f32_representation_noise() {
        // 39/180 and 129/180 are not exact in f32; doubling must stay exact.
        let n = NormRect {
            x: 80.0 / 320.0,
            y: 39.0 / 180.0,
            width: 160.0 / 320.0,
            height: 90.0 / 180.0,
        };
        let p = n.to_pixels(640, 360).unwrap();
        assert_eq!((p.left, p.top, p.right, p.bottom), (160, 78, 480, 258));
        assert_eq!((p.width(), p.height()), (320, 180));
    }

    #[test]
    fn reset_bumps_generation_and_empty_frames_do_not_panic() {
        let mut d = Detector::new();
        assert_eq!(d.generation(), 0);
        let out = d.push(
            FrameRef {
                width: 0,
                height: 0,
                stride: 0,
                bgra: &[],
            },
            0,
        );
        assert!(out.regions.is_empty() && out.manual_required);
        d.reset();
        assert_eq!(d.generation(), 1);
    }
}
