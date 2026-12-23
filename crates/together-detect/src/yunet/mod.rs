//! Vendored `libfacedetection_rs` (BSD-3-Clause). See `README.md` next to it.

mod blob;
mod detector;
mod filter;
mod input;
mod kernels;
mod layers;
mod model;
mod network;
mod postprocess;
mod result;

pub(crate) use detector::Detector;
pub(crate) use result::Face;
