//! Windows Graphics Capture (WGC) of a single window, one session per source.
//!
//! * One shared [`GpuDevice`] (D3D11, BGRA, multithread-protected) for capture and overlay.
//! * The newest frame is copied GPU-to-GPU into a persistent texture ([`FrameSnapshot`]);
//!   many consumers can sample it. No frame ever touches the CPU or the disk.
//! * State changes ([`SourceState`]) and content-size changes arrive over an `mpsc` channel.

mod content_state;
mod device;
mod error;
mod session;

pub mod discovery;

pub use content_state::{
    ContentDetector, ContentState, DetectorConfig, FreezeConfig, FreezeDetector, FreezeReason,
    FreezeState, LumaGrid, LumaSampler, MAX_GRID_SIDE, SAMPLE_INTERVAL,
};
pub use device::GpuDevice;
pub use error::{CaptureError, Result};
pub use session::{
    BorderOutcome, CaptureConfig, CaptureEvent, CaptureSession, FrameCallback, FrameSnapshot,
};
