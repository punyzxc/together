//! Honest state for blank or protected content.
//!
//! Protected (DRM) windows and cameras that are off both arrive as black frames. This module
//! only *reports* that the region has stayed black; it never tries to bypass anything.
//!
//! * [`detector`]: pure decision logic on a <=16x16 luma grid with timestamps (no GPU).
//! * [`freeze`]: pure soft hint that the source stopped updating (no frames / static content).
//! * [`sampler`]: GPU downscale + non-blocking staging readback of that grid.
//! * [`ContentMonitor`]: glue driven by the session worker at <=2 Hz.

mod detector;
mod freeze;
mod sampler;

pub use detector::{ContentDetector, ContentState, DetectorConfig, LumaGrid, MAX_GRID_SIDE};
pub use freeze::{FreezeConfig, FreezeDetector, FreezeReason, FreezeState};
pub use sampler::LumaSampler;

use crate::device::GpuDevice;
use crate::session::FrameSnapshot;
use std::time::{Duration, Instant};

/// Minimum time between two samples (2 Hz).
pub const SAMPLE_INTERVAL: Duration = Duration::from_millis(500);

/// Drives sampler and detector. Call [`ContentMonitor::tick`] from a low-frequency loop.
pub(crate) struct ContentMonitor {
    detector: ContentDetector,
    sampler: LumaSampler,
    epoch: Instant,
    last_start: Option<Instant>,
    reported: ContentState,
    freeze: FreezeDetector,
    reported_freeze: FreezeState,
}

/// Changes found by one [`ContentMonitor::tick`]; each is `Some` only when it differs from
/// the last reported value.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct MonitorUpdate {
    pub(crate) content: Option<ContentState>,
    pub(crate) freeze: Option<FreezeState>,
}

impl ContentMonitor {
    pub(crate) fn new() -> Self {
        Self {
            detector: ContentDetector::default(),
            sampler: LumaSampler::new(),
            epoch: Instant::now(),
            last_start: None,
            reported: ContentState::Ok,
            freeze: FreezeDetector::default(),
            reported_freeze: FreezeState::Ok,
        }
    }

    /// `frame` is `Some` only while the source is Live. Must be called on a steady cadence
    /// (not only when frames arrive) so that `NoFrames` can fire. Returns what changed.
    pub(crate) fn tick(&mut self, gpu: &GpuDevice, frame: Option<&FrameSnapshot>) -> MonitorUpdate {
        let Some(frame) = frame else {
            self.leave_live();
            return MonitorUpdate::default();
        };
        let now = Instant::now();
        let mut update = MonitorUpdate::default();
        if let Ok(Some(grid)) = self.sampler.poll(gpu) {
            update.content = self.feed(&grid, now);
        }
        self.observe_generation(frame.generation, now);
        update.freeze = self.report_freeze();
        let due = self
            .last_start
            .is_none_or(|t| now.saturating_duration_since(t) >= SAMPLE_INTERVAL);
        if due && !self.sampler.pending() {
            self.last_start = Some(now);
            if self.sampler.start(gpu, frame).is_err() {
                self.sampler.clear();
            }
        }
        update
    }

    /// The source is Paused or Lost: forget all history and emit nothing. The last reported
    /// state stays as is, so the first sample after returning to Live is reported if it differs.
    fn leave_live(&mut self) {
        self.sampler.clear();
        self.detector.reset();
        self.freeze.reset();
        self.last_start = None;
    }

    /// Feeds one grid taken at `now`; returns the new state if it differs from the last reported.
    fn feed(&mut self, grid: &LumaGrid, now: Instant) -> Option<ContentState> {
        let at = now.saturating_duration_since(self.epoch);
        self.detector.update(grid, at);
        // The same grid feeds the freeze detector: no extra readback.
        self.freeze.grid(grid, at);
        self.report()
    }

    fn observe_generation(&mut self, generation: u64, now: Instant) {
        self.freeze
            .frame_generation(generation, now.saturating_duration_since(self.epoch));
    }

    fn report_freeze(&mut self) -> Option<FreezeState> {
        let s = self.freeze.state();
        (s != self.reported_freeze).then(|| {
            self.reported_freeze = s;
            s
        })
    }

    fn report(&mut self) -> Option<ContentState> {
        let s = self.detector.state();
        (s != self.reported).then(|| {
            self.reported = s;
            s
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_event_outside_live_and_ok_reported_after_returning() {
        let mut m = ContentMonitor::new();
        let black = LumaGrid::new(4, 4, vec![0; 16]).unwrap();
        let bright = LumaGrid::new(4, 4, vec![120; 16]).unwrap();
        let t0 = Instant::now();
        assert_eq!(m.feed(&black, t0), None);
        let at = |ms| t0 + Duration::from_millis(ms);
        assert_eq!(m.feed(&black, at(3000)), Some(ContentState::Blank));
        // Leaving Live (Paused/Lost) emits nothing.
        m.leave_live();
        assert_eq!(m.reported, ContentState::Blank);
        // Back to Live: re-evaluated from scratch; Ok is reported only now.
        assert_eq!(m.feed(&bright, at(4000)), Some(ContentState::Ok));
        assert_eq!(m.feed(&bright, at(4500)), None);
    }

    #[test]
    fn freeze_not_reported_outside_live_and_reevaluated_after_returning() {
        let mut m = ContentMonitor::new();
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        m.observe_generation(1, t0);
        m.observe_generation(1, at(10_000));
        assert_eq!(
            m.report_freeze(),
            Some(FreezeState::Frozen(FreezeReason::NoFrames))
        );
        assert_eq!(m.report_freeze(), None);
        // Leaving Live (Paused/Lost) emits nothing and wipes the history.
        m.leave_live();
        assert_eq!(m.freeze.state(), FreezeState::Ok);
        assert_eq!(
            m.reported_freeze,
            FreezeState::Frozen(FreezeReason::NoFrames)
        );
        // Back to Live: the timer starts again, Ok is reported on the first evaluation.
        m.observe_generation(1, at(20_000));
        assert_eq!(m.report_freeze(), Some(FreezeState::Ok));
        m.observe_generation(2, at(21_000));
        assert_eq!(m.report_freeze(), None);
        // The same grids feed both detectors, with frames still arriving.
        let bright = LumaGrid::new(4, 4, vec![120; 16]).unwrap();
        m.feed(&bright, at(21_000));
        m.observe_generation(3, at(28_000));
        m.feed(&bright, at(28_000));
        m.observe_generation(4, at(36_000));
        m.feed(&bright, at(36_000));
        assert_eq!(
            m.report_freeze(),
            Some(FreezeState::Frozen(FreezeReason::StaticContent))
        );
    }
}
