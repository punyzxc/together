//! Pure decision logic: is the captured region blank (black) or does it show content?
//!
//! No GPU, no clock: the caller supplies samples and monotonic timestamps.

use std::time::Duration;

/// Maximum grid side produced by the GPU downscale.
pub const MAX_GRID_SIDE: usize = 16;

/// State of the captured content, as far as luma statistics can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentState {
    /// The region shows something (including a static avatar tile or a dark scene).
    Ok,
    /// The region has been black for the configured time: camera output missing or the
    /// window content is protected. Together does not try to tell these apart or to bypass it.
    Blank,
}

/// A luma (0..=255) grid of at most 16x16 cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LumaGrid {
    width: usize,
    height: usize,
    cells: Vec<u8>,
}

impl LumaGrid {
    /// Returns `None` if a side is zero or above 16, or if `cells.len() != width * height`.
    pub fn new(width: usize, height: usize, cells: Vec<u8>) -> Option<Self> {
        let ok = (1..=MAX_GRID_SIDE).contains(&width)
            && (1..=MAX_GRID_SIDE).contains(&height)
            && cells.len() == width * height;
        ok.then_some(Self {
            width,
            height,
            cells,
        })
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn cells(&self) -> &[u8] {
        &self.cells
    }

    /// `(mean, variance)` of the cells.
    pub fn stats(&self) -> (f32, f32) {
        let n = self.cells.len() as f32;
        let mean = self.cells.iter().map(|&c| f32::from(c)).sum::<f32>() / n;
        let var = self
            .cells
            .iter()
            .map(|&c| {
                let d = f32::from(c) - mean;
                d * d
            })
            .sum::<f32>()
            / n;
        (mean, var)
    }
}

/// Thresholds of the detector.
#[derive(Debug, Clone, Copy)]
///
/// Rule: a sample is black only if mean luma <= `mean_max` AND variance <= `variance_max`.
/// A dark tile with any lighter shape (avatar circle, dim scene) has variance above the
/// limit and counts as content.
pub struct DetectorConfig {
    /// A sample is "black" only if its mean luma is at most this (0..=255).
    pub mean_max: f32,
    /// ... and its luma variance is at most this.
    pub variance_max: f32,
    /// Black samples must last this long before `Blank` is reported (default 3 s).
    pub blank_after: Duration,
    /// Non-black samples must last this long before `Ok` is reported again. With the
    /// default 2 Hz sampling two consecutive samples are enough (default 0.5 s).
    pub recover_after: Duration,
}

impl Default for DetectorConfig {
    fn default() -> Self {
        Self {
            mean_max: 16.0,
            variance_max: 25.0,
            blank_after: Duration::from_secs(3),
            recover_after: Duration::from_millis(500),
        }
    }
}

/// Turns a stream of grids into a debounced [`ContentState`].
#[derive(Debug)]
pub struct ContentDetector {
    cfg: DetectorConfig,
    state: ContentState,
    /// Start of the current run of samples that disagree with `state`.
    opposite_since: Option<Duration>,
}

impl ContentDetector {
    pub fn new(cfg: DetectorConfig) -> Self {
        Self {
            cfg,
            state: ContentState::Ok,
            opposite_since: None,
        }
    }

    pub fn state(&self) -> ContentState {
        self.state
    }

    /// Back to `Ok` with no history (call when the source is not Live: a paused source is not blank).
    pub fn reset(&mut self) {
        self.state = ContentState::Ok;
        self.opposite_since = None;
    }

    fn is_black(&self, grid: &LumaGrid) -> bool {
        let (mean, var) = grid.stats();
        mean <= self.cfg.mean_max && var <= self.cfg.variance_max
    }

    /// Feeds one sample taken at monotonic time `now`; returns the (possibly new) state.
    pub fn update(&mut self, grid: &LumaGrid, now: Duration) -> ContentState {
        let black = self.is_black(grid);
        let (disagrees, needed, target) = match self.state {
            ContentState::Ok => (black, self.cfg.blank_after, ContentState::Blank),
            ContentState::Blank => (!black, self.cfg.recover_after, ContentState::Ok),
        };
        if !disagrees {
            self.opposite_since = None;
            return self.state;
        }
        let since = *self.opposite_since.get_or_insert(now);
        if now.saturating_sub(since) >= needed {
            self.state = target;
            self.opposite_since = None;
        }
        self.state
    }
}

impl Default for ContentDetector {
    fn default() -> Self {
        Self::new(DetectorConfig::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(v: u8) -> LumaGrid {
        LumaGrid::new(16, 9, vec![v; 144]).unwrap()
    }

    /// Deterministic pseudo-noise in `lo..=hi`.
    fn noise(lo: u8, hi: u8, seed: u32) -> LumaGrid {
        let mut s = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
        let cells = (0..144)
            .map(|_| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                lo + ((s >> 24) % u32::from(hi - lo + 1)) as u8
            })
            .collect();
        LumaGrid::new(16, 9, cells).unwrap()
    }

    /// Uniform grey tile with a lighter circle: a camera-off avatar.
    fn avatar() -> LumaGrid {
        let mut cells = vec![14u8; 256];
        for y in 0..16i32 {
            for x in 0..16i32 {
                if (x - 8) * (x - 8) + (y - 8) * (y - 8) <= 16 {
                    cells[(y * 16 + x) as usize] = 90;
                }
            }
        }
        LumaGrid::new(16, 16, cells).unwrap()
    }

    fn secs(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    /// Feeds `grid` every 500 ms from `from` to `to` (ms); returns the last state.
    fn run(d: &mut ContentDetector, grid: &LumaGrid, from: u64, to: u64) -> ContentState {
        let mut last = d.state();
        let mut t = from;
        while t <= to {
            last = d.update(grid, secs(t));
            t += 500;
        }
        last
    }

    #[test]
    fn grid_validates_shape() {
        assert!(LumaGrid::new(17, 1, vec![0; 17]).is_none());
        assert!(LumaGrid::new(0, 1, vec![]).is_none());
        assert!(LumaGrid::new(2, 2, vec![0; 3]).is_none());
        assert!(LumaGrid::new(16, 16, vec![0; 256]).is_some());
    }

    #[test]
    fn black_becomes_blank_only_after_threshold() {
        let mut d = ContentDetector::default();
        assert_eq!(run(&mut d, &flat(0), 0, 2500), ContentState::Ok);
        assert_eq!(d.update(&flat(0), secs(3000)), ContentState::Blank);
    }

    #[test]
    fn near_black_noise_is_blank() {
        let mut d = ContentDetector::default();
        let mut last = ContentState::Ok;
        for i in 0..8u32 {
            last = d.update(&noise(0, 8, i), secs(u64::from(i) * 500));
        }
        assert_eq!(last, ContentState::Blank);
    }

    #[test]
    fn dark_but_not_black_scene_stays_ok() {
        let mut d = ContentDetector::default();
        // Dim uniform room (mean 30) and a dark scene with real structure (mean ~12, high variance).
        assert_eq!(run(&mut d, &flat(30), 0, 10_000), ContentState::Ok);
        let mut cells = vec![2u8; 144];
        for c in cells.iter_mut().step_by(7) {
            *c = 70;
        }
        let g = LumaGrid::new(16, 9, cells).unwrap();
        assert!(g.stats().0 <= 16.0 && g.stats().1 > 25.0);
        assert_eq!(run(&mut d, &g, 10_000, 20_000), ContentState::Ok);
    }

    #[test]
    fn very_dark_avatar_tile_stays_ok() {
        // Uniform 9 with a lighter circle (25): mean ~12 (below mean_max), variance ~40.
        let mut cells = vec![9u8; 256];
        for y in 0..16i32 {
            for x in 0..16i32 {
                if (x - 8) * (x - 8) + (y - 8) * (y - 8) <= 16 {
                    cells[(y * 16 + x) as usize] = 25;
                }
            }
        }
        let g = LumaGrid::new(16, 16, cells).unwrap();
        let (mean, var) = g.stats();
        assert!((10.0..=14.0).contains(&mean) && var > 25.0, "{mean} {var}");
        let mut d = ContentDetector::default();
        assert_eq!(run(&mut d, &g, 0, 60_000), ContentState::Ok);
    }

    #[test]
    fn static_avatar_tile_stays_ok() {
        let mut d = ContentDetector::default();
        assert_eq!(run(&mut d, &avatar(), 0, 60_000), ContentState::Ok);
    }

    #[test]
    fn recovers_within_one_second_of_a_non_black_sample() {
        let mut d = ContentDetector::default();
        run(&mut d, &flat(0), 0, 4000);
        assert_eq!(d.state(), ContentState::Blank);
        // First non-black sample at 5000 ms; Ok must be reported by 6000 ms.
        let mut ok_at = None;
        for t in [5000u64, 5500, 6000] {
            if d.update(&avatar(), secs(t)) == ContentState::Ok {
                ok_at = Some(t);
                break;
            }
        }
        let t = ok_at.expect("recovered");
        assert!(t - 5000 <= 1000);
    }

    #[test]
    fn single_bright_flash_does_not_leave_blank() {
        let mut d = ContentDetector::default();
        run(&mut d, &flat(0), 0, 4000);
        assert_eq!(d.update(&flat(120), secs(4500)), ContentState::Blank);
        assert_eq!(d.update(&flat(0), secs(5000)), ContentState::Blank);
        // The run restarted: a later single flash still does nothing.
        assert_eq!(d.update(&flat(120), secs(5500)), ContentState::Blank);
        assert_eq!(d.update(&flat(0), secs(6000)), ContentState::Blank);
    }

    #[test]
    fn single_black_sample_does_not_flip_ok_and_flicker_never_blanks() {
        let mut d = ContentDetector::default();
        // Alternating black / content for 20 s must never reach Blank.
        for i in 0..40u64 {
            let g = if i % 2 == 0 { flat(0) } else { avatar() };
            assert_eq!(d.update(&g, secs(i * 500)), ContentState::Ok);
        }
    }

    #[test]
    fn reset_clears_history() {
        let mut d = ContentDetector::default();
        run(&mut d, &flat(0), 0, 4000);
        d.reset();
        assert_eq!(d.state(), ContentState::Ok);
        assert_eq!(d.update(&flat(0), secs(10_000)), ContentState::Ok);
    }
}
