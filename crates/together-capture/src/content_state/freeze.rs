//! Soft hint that the source stopped updating (R-07: a covered or hidden call window may
//! stop producing video). Pure decision logic: no GPU, no clock; the caller supplies
//! monotonic timestamps.
//!
//! This is NOT an error. The source is still Live and the last frame is still valid; the
//! hint only lets the UI avoid presenting a stale picture as live video. A static camera-off
//! tile or an idle window can legitimately look frozen, so the thresholds are generous.

use super::detector::LumaGrid;
use std::time::Duration;

/// Why the source looks frozen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FreezeReason {
    /// No new frame arrived for the configured time.
    NoFrames,
    /// Frames keep arriving but the sampled luma grid has not changed for the configured time.
    StaticContent,
}

/// Soft freeze state of a Live source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FreezeState {
    Ok,
    Frozen(FreezeReason),
}

/// Thresholds of the freeze detector.
#[derive(Debug, Clone, Copy)]
pub struct FreezeConfig {
    /// No new frame for this long means `NoFrames` (default 10 s).
    pub no_frames_after: Duration,
    /// Unchanged grid for this long means `StaticContent` (default 15 s).
    pub static_after: Duration,
    /// A grid counts as unchanged if every cell is within this distance of the first grid
    /// of the current run (absorbs compression noise; default 2).
    pub tolerance: u8,
}

impl Default for FreezeConfig {
    fn default() -> Self {
        Self {
            no_frames_after: Duration::from_secs(10),
            static_after: Duration::from_secs(15),
            tolerance: 2,
        }
    }
}

/// Turns frame generations and luma grids into a debounced [`FreezeState`].
#[derive(Debug)]
pub struct FreezeDetector {
    cfg: FreezeConfig,
    state: FreezeState,
    /// Last seen frame generation and when it first appeared.
    generation: Option<(u64, Duration)>,
    /// First grid of the current static run, when it was taken, and when the latest grid
    /// that matched it was taken. The run only grows through compared grids, so a sampler
    /// that stops producing grids can never turn into `StaticContent`.
    static_run: Option<(LumaGrid, Duration, Duration)>,
}

impl Default for FreezeDetector {
    fn default() -> Self {
        Self::new(FreezeConfig::default())
    }
}

impl FreezeDetector {
    pub fn new(cfg: FreezeConfig) -> Self {
        Self {
            cfg,
            state: FreezeState::Ok,
            generation: None,
            static_run: None,
        }
    }

    pub fn state(&self) -> FreezeState {
        self.state
    }

    /// Forget all history (the source left Live) and return to `Ok`.
    pub fn reset(&mut self) {
        self.state = FreezeState::Ok;
        self.generation = None;
        self.static_run = None;
    }

    /// Reports the current `FrameSnapshot::generation` at `now`. Call it often (every
    /// worker tick): this is what lets `NoFrames` fire while no frames arrive.
    pub fn frame_generation(&mut self, generation: u64, now: Duration) {
        match self.generation {
            Some((g, _)) if g == generation => {}
            prev => {
                // Frames resumed after a long gap: the old static run says nothing about
                // the new picture, so it must not turn into StaticContent immediately.
                if let Some((_, since)) = prev {
                    if now.saturating_sub(since) >= self.cfg.no_frames_after {
                        self.static_run = None;
                    }
                }
                self.generation = Some((generation, now));
            }
        }
        self.evaluate(now);
    }

    /// Feeds a new sampler result taken at `now`.
    pub fn grid(&mut self, grid: &LumaGrid, now: Duration) {
        let same = self
            .static_run
            .as_ref()
            .is_some_and(|(r, _, _)| self.similar(r, grid));
        match (&mut self.static_run, same) {
            (Some((_, _, last)), true) => *last = now,
            _ => self.static_run = Some((grid.clone(), now, now)),
        }
        self.evaluate(now);
    }

    fn similar(&self, a: &LumaGrid, b: &LumaGrid) -> bool {
        a.width() == b.width()
            && a.height() == b.height()
            && a.cells()
                .iter()
                .zip(b.cells())
                .all(|(&x, &y)| x.abs_diff(y) <= self.cfg.tolerance)
    }

    fn evaluate(&mut self, now: Duration) {
        let no_frames = self
            .generation
            .is_some_and(|(_, since)| now.saturating_sub(since) >= self.cfg.no_frames_after);
        let is_static = self
            .static_run
            .as_ref()
            .is_some_and(|&(_, since, last)| last.saturating_sub(since) >= self.cfg.static_after);
        // NoFrames wins: with no frames the grid is trivially static.
        self.state = if no_frames {
            FreezeState::Frozen(FreezeReason::NoFrames)
        } else if is_static {
            FreezeState::Frozen(FreezeReason::StaticContent)
        } else {
            FreezeState::Ok
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    fn grid(v: u8) -> LumaGrid {
        LumaGrid::new(4, 4, vec![v; 16]).unwrap()
    }

    /// Frames at 30 fps-ish generations and a grid every 500 ms, from `from` to `to` (ms).
    fn run_live(d: &mut FreezeDetector, from: u64, to: u64, g: &LumaGrid, gen0: u64) -> u64 {
        let mut generation = gen0;
        let mut t = from;
        while t <= to {
            generation += 1;
            d.frame_generation(generation, ms(t));
            if t.is_multiple_of(500) {
                d.grid(g, ms(t));
            }
            t += 100;
        }
        generation
    }

    #[test]
    fn frames_stop_reports_no_frames_at_10s_and_recovers() {
        let mut d = FreezeDetector::default();
        d.frame_generation(7, ms(0));
        d.frame_generation(7, ms(9_500));
        assert_eq!(d.state(), FreezeState::Ok);
        d.frame_generation(7, ms(10_000));
        assert_eq!(d.state(), FreezeState::Frozen(FreezeReason::NoFrames));
        d.frame_generation(8, ms(10_150));
        assert_eq!(d.state(), FreezeState::Ok);
    }

    #[test]
    fn static_grid_with_live_frames_reports_static_at_15s() {
        let mut d = FreezeDetector::default();
        let g = grid(90);
        let generation = run_live(&mut d, 0, 14_500, &g, 0);
        assert_eq!(d.state(), FreezeState::Ok);
        run_live(&mut d, 14_600, 15_000, &g, generation);
        assert_eq!(d.state(), FreezeState::Frozen(FreezeReason::StaticContent));
        // First differing grid clears it.
        d.grid(&grid(140), ms(15_500));
        assert_eq!(d.state(), FreezeState::Ok);
    }

    #[test]
    fn camera_off_avatar_tile_is_not_flagged_before_15s() {
        let mut d = FreezeDetector::default();
        // A dark tile with a lighter avatar circle: static content, frames keep arriving.
        let mut cells = vec![20u8; 16];
        cells[5] = 200;
        cells[6] = 200;
        let avatar = LumaGrid::new(4, 4, cells).unwrap();
        run_live(&mut d, 0, 14_900, &avatar, 0);
        assert_eq!(d.state(), FreezeState::Ok);
    }

    #[test]
    fn compression_noise_is_static_but_a_real_change_resets_the_run() {
        let mut d = FreezeDetector::default();
        d.frame_generation(1, ms(0));
        d.grid(&grid(100), ms(0));
        d.frame_generation(2, ms(7_000));
        d.grid(&grid(102), ms(7_000));
        d.frame_generation(3, ms(15_000));
        d.grid(&grid(98), ms(15_000));
        assert_eq!(d.state(), FreezeState::Frozen(FreezeReason::StaticContent));
        // Beyond tolerance: a new run starts at this grid.
        d.frame_generation(4, ms(15_500));
        d.grid(&grid(110), ms(15_500));
        assert_eq!(d.state(), FreezeState::Ok);
        d.frame_generation(5, ms(22_000));
        d.grid(&grid(111), ms(22_000));
        d.frame_generation(6, ms(30_500));
        d.grid(&grid(110), ms(30_500));
        assert_eq!(d.state(), FreezeState::Frozen(FreezeReason::StaticContent));
    }

    #[test]
    fn no_frames_takes_precedence_over_static_content() {
        let mut d = FreezeDetector::default();
        d.frame_generation(1, ms(0));
        d.grid(&grid(50), ms(0));
        d.frame_generation(2, ms(5_000));
        d.frame_generation(2, ms(15_000));
        // Generation unchanged for 10 s and grid static for 15 s: NoFrames wins.
        assert_eq!(d.state(), FreezeState::Frozen(FreezeReason::NoFrames));
    }

    #[test]
    fn resumed_frames_do_not_inherit_the_old_static_run() {
        let mut d = FreezeDetector::default();
        d.frame_generation(1, ms(0));
        d.grid(&grid(50), ms(0));
        d.frame_generation(1, ms(20_000));
        assert_eq!(d.state(), FreezeState::Frozen(FreezeReason::NoFrames));
        d.frame_generation(2, ms(20_100));
        assert_eq!(d.state(), FreezeState::Ok);
    }

    #[test]
    fn frames_without_fresh_grids_never_become_static() {
        // The sampler produced one grid and then stopped (e.g. a failed readback): frames keep
        // arriving, but nothing was compared, so the content cannot be called static.
        let mut d = FreezeDetector::default();
        d.grid(&grid(80), ms(0));
        for (i, t) in (0..=20_000u64).step_by(100).enumerate() {
            d.frame_generation(i as u64, ms(t));
        }
        assert_eq!(d.state(), FreezeState::Ok);
        // A matching grid at 20 s does extend the run past 15 s.
        d.grid(&grid(80), ms(20_000));
        assert_eq!(d.state(), FreezeState::Frozen(FreezeReason::StaticContent));
    }

    #[test]
    fn reset_clears_everything() {
        let mut d = FreezeDetector::default();
        d.frame_generation(1, ms(0));
        d.grid(&grid(50), ms(0));
        d.frame_generation(1, ms(12_000));
        assert_eq!(d.state(), FreezeState::Frozen(FreezeReason::NoFrames));
        d.reset();
        assert_eq!(d.state(), FreezeState::Ok);
        // History is gone: the same generation at a late time starts a fresh timer.
        d.frame_generation(1, ms(100_000));
        assert_eq!(d.state(), FreezeState::Ok);
        d.frame_generation(1, ms(109_999));
        assert_eq!(d.state(), FreezeState::Ok);
    }
}
