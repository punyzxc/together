use std::fmt;

/// Errors of the capture layer.
#[derive(Debug)]
pub enum CaptureError {
    /// Windows Graphics Capture is not available on this system.
    Unsupported,
    /// The window handle is null or does not refer to a window.
    InvalidWindow,
    /// The capture worker thread terminated unexpectedly.
    WorkerGone,
    /// A Windows API call failed.
    Windows(windows::core::Error),
}

impl fmt::Display for CaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CaptureError::Unsupported => f.write_str("Windows Graphics Capture is not supported"),
            CaptureError::InvalidWindow => f.write_str("invalid window handle"),
            CaptureError::WorkerGone => f.write_str("capture worker thread terminated"),
            CaptureError::Windows(e) => write!(f, "windows error: {e}"),
        }
    }
}

impl std::error::Error for CaptureError {}

impl From<windows::core::Error> for CaptureError {
    fn from(e: windows::core::Error) -> Self {
        CaptureError::Windows(e)
    }
}

pub type Result<T> = std::result::Result<T, CaptureError>;
