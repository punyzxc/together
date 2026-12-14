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
            // Not Live: a paused or lost source is not "blank".
            self.sampler.clear();
            self.detector.reset();
            self.last_start = None;
            return self.report();
        };
        let now = Instant::now();
        if let Ok(Some(grid)) = self.sampler.poll(gpu) {
            self.detector
                .update(&grid, now.saturating_duration_since(self.epoch));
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
