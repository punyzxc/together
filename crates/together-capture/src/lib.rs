//! Windows Graphics Capture (WGC) of a single window, one session per source.
//!
//! * One shared [`GpuDevice`] (D3D11, BGRA, multithread-protected) for capture and overlay.
//! * The newest frame is copied GPU-to-GPU into a persistent texture ([`FrameSnapshot`]);
//!   many consumers can sample it. No frame ever touches the CPU or the disk.
//! * State changes ([`SourceState`]) and content-size changes arrive over an `mpsc` channel.

mod content_state;
mod device;
mod error;
mod region_sampler;
mod session;
#[cfg(test)]
mod session_tests;
#[cfg(test)]
mod test_util;
#[cfg(test)]
mod test_window;
mod webcam;

pub mod discovery;

pub use content_state::{
    ContentDetector, ContentState, DetectorConfig, FreezeConfig, FreezeDetector, FreezeReason,
    FreezeState, LumaGrid, LumaSampler, MAX_GRID_SIDE, SAMPLE_INTERVAL,
};
pub use device::GpuDevice;
pub use error::{CaptureError, Result};
pub use region_sampler::{RegionSampler, SampleImage};
pub use session::{
    BorderOutcome, CaptureConfig, CaptureEvent, CaptureSession, FrameCallback, FrameSnapshot,
};
pub use webcam::{webcams, FaultCallback, Webcam, WebcamFault, WebcamInfo};
