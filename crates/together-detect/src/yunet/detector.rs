//! Trimmed from upstream `detector.rs`: no `image` crate, no file access, no
//! result buffer, no per-call allocation of the output.

use crate::yunet::input::PixelFormat;
use crate::yunet::model::{load_static_model, Model};
use crate::yunet::network::{
    forward_network_from_pixels_to, BackboneOutputs, HeadOutputs, NetworkWorkspace, PixelInput,
};
use crate::yunet::postprocess::{
    decode_and_concat_to, detection_output_to, DecodedOutputs, DetectionOutputWorkspace,
    DEFAULT_DETECTION_OUTPUT_PARAMS,
};
use crate::yunet::result::Face;

#[derive(Debug)]
pub struct Detector {
    model: Model,
    network: NetworkWorkspace,
    backbone_outputs: BackboneOutputs,
    head_outputs: HeadOutputs,
    decoded_outputs: DecodedOutputs,
    detection_output: DetectionOutputWorkspace,
}

impl Detector {
    pub fn new() -> Self {
        Self {
            model: load_static_model(),
            network: NetworkWorkspace::default(),
            backbone_outputs: BackboneOutputs::default(),
            head_outputs: HeadOutputs::default(),
            decoded_outputs: DecodedOutputs::default(),
            detection_output: DetectionOutputWorkspace::default(),
        }
    }

    /// Runs the network on BGR rows of `step` bytes. The caller guarantees
    /// non-zero sizes, `step >= width * 3` and `bgr.len() >= step * height`.
    pub fn detect_bgr(&mut self, bgr: &[u8], width: usize, height: usize, step: usize) -> &[Face] {
        assert!(width > 0 && height > 0 && step >= width * 3 && bgr.len() >= step * height);
        forward_network_from_pixels_to(
            PixelInput {
                pixels: bgr,
                width,
                height,
                step,
                pixel_format: PixelFormat::Bgr,
            },
            &self.model,
            &mut self.network,
            &mut self.backbone_outputs,
            &mut self.head_outputs,
        );
        decode_and_concat_to(&self.head_outputs, &mut self.decoded_outputs);
        detection_output_to(
            &self.decoded_outputs,
            DEFAULT_DETECTION_OUTPUT_PARAMS,
            &mut self.detection_output,
        )
    }
}
