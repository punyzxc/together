//! Honest state for blank or protected content.
//!
//! Protected (DRM) windows and cameras that are off both arrive as black frames. This module
//! only *reports* that the region has stayed black; it never tries to bypass anything.
//!
//! * [`detector`]: pure decision logic on a <=16x16 luma grid with timestamps (no GPU).
//! * [`sampler`]: GPU downscale + non-blocking staging readback of that grid.
//! * [`ContentMonitor`]: glue driven by the session worker at <=2 Hz.

mod detector;
mod sampler;

pub use detector::{ContentDetector, ContentState, DetectorConfig, LumaGrid, MAX_GRID_SIDE};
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
}

impl ContentMonitor {
    pub(crate) fn new() -> Self {
        Self {
            detector: ContentDetector::default(),
            sampler: LumaSampler::new(),
            epoch: Instant::now(),
            last_start: None,
            reported: ContentState::Ok,
        }
    }

    /// `frame` is `Some` only while the source is Live. Returns the new state when it changed.
    pub(crate) fn tick(
        &mut self,
        gpu: &GpuDevice,
        frame: Option<&FrameSnapshot>,
    ) -> Option<ContentState> {
        let Some(frame) = frame else {
            self.leave_live();
            return None;
        };
        let now = Instant::now();
        let mut changed = None;
        if let Ok(Some(grid)) = self.sampler.poll(gpu) {
            changed = self.feed(&grid, now);
        }
        let due = self
            .last_start
            .is_none_or(|t| now.saturating_duration_since(t) >= SAMPLE_INTERVAL);
        if due && !self.sampler.pending() {
            self.last_start = Some(now);
            if self.sampler.start(gpu, frame).is_err() {
                self.sampler.clear();
            }
        }
        changed
    }

    /// The source is Paused or Lost: forget all history and emit nothing. The last reported
    /// state stays as is, so the first sample after returning to Live is reported if it differs.
    fn leave_live(&mut self) {
        self.sampler.clear();
        self.detector.reset();
        self.last_start = None;
    }

    /// Feeds one grid taken at `now`; returns the new state if it differs from the last reported.
    fn feed(&mut self, grid: &LumaGrid, now: Instant) -> Option<ContentState> {
        self.detector
            .update(grid, now.saturating_duration_since(self.epoch));
        self.report()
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
}
