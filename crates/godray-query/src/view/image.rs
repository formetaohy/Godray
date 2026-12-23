use serde::Serialize;

use godray_image::{ChannelDifference, ImageDifference};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ImageChannelDifferenceView {
    pub name: &'static str,
    pub differing: u64,
    pub nonfinite_mismatches: u64,
    pub max_absolute_error: f64,
    pub max_relative_error: Option<f64>,
    pub mean_absolute_error: f64,
    pub rmse: f64,
    pub psnr: Option<f64>,
}

impl From<&ChannelDifference> for ImageChannelDifferenceView {
    fn from(value: &ChannelDifference) -> Self {
        Self {
            name: value.name,
            differing: value.differing,
            nonfinite_mismatches: value.nonfinite_mismatches,
            max_absolute_error: value.max_absolute_error,
            max_relative_error: value.max_relative_error,
            mean_absolute_error: value.mean_absolute_error,
            rmse: value.rmse,
            psnr: value.psnr,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ImageDifferenceView {
    pub left_format: String,
    pub right_format: String,
    pub aspect: &'static str,
    pub extent: [u32; 3],
    pub pixels: u64,
    pub channels: u8,
    pub differing_pixels: u64,
    pub nonfinite_mismatches: u64,
    pub differing_ratio: f64,
    pub max_absolute_error: f64,
    pub max_relative_error: Option<f64>,
    pub mean_absolute_error: f64,
    pub rmse: f64,
    pub psnr: Option<f64>,
    pub first_mismatch: Option<[u32; 3]>,
    pub bounds: Option<([u32; 3], [u32; 3])>,
    pub channel_differences: Vec<ImageChannelDifferenceView>,
    pub within_tolerance: bool,
}

impl From<&ImageDifference> for ImageDifferenceView {
    fn from(value: &ImageDifference) -> Self {
        Self {
            left_format: value.left_format.bare_name().to_owned(),
            right_format: value.right_format.bare_name().to_owned(),
            aspect: value.aspect.name(),
            extent: value.extent,
            pixels: value.pixels,
            channels: value.channels,
            differing_pixels: value.differing_pixels,
            nonfinite_mismatches: value.nonfinite_mismatches,
            differing_ratio: value.differing_ratio,
            max_absolute_error: value.max_absolute_error,
            max_relative_error: value.max_relative_error,
            mean_absolute_error: value.mean_absolute_error,
            rmse: value.rmse,
            psnr: value.psnr,
            first_mismatch: value.first_mismatch,
            bounds: value.bounds,
            channel_differences: value.channel_differences.iter().map(Into::into).collect(),
            within_tolerance: value.within_tolerance,
        }
    }
}
