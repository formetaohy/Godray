use crate::error::{Error, Result};
use crate::format::{Channel, NumericKind, PixelFormat};
use crate::pixel::ImageAspect;
use crate::slice::ImageSlice;
use crate::view::ImageView;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImageCompareOptions {
    pub absolute_tolerance: f64,
    pub relative_tolerance: f64,
    pub ignore_alpha: bool,
    pub nan_equal: bool,
}

impl ImageCompareOptions {
    fn validate(self) -> Result<Self> {
        for value in [self.absolute_tolerance, self.relative_tolerance] {
            if !value.is_finite() || value < 0.0 {
                return Err(Error::InvalidTolerance { value });
            }
        }
        Ok(self)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChannelDifference {
    pub name: &'static str,
    pub differing: u64,
    pub nonfinite_mismatches: u64,
    pub max_absolute_error: f64,
    pub max_relative_error: Option<f64>,
    pub mean_absolute_error: f64,
    pub rmse: f64,
    pub psnr: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageDifferenceRecord {
    pub resource: u32,
    pub aspect: ImageAspect,
    pub mip_level: u32,
    pub array_layer: u32,
    pub sample: u32,
    pub difference: ImageDifference,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageDifference {
    pub left_format: PixelFormat,
    pub right_format: PixelFormat,
    pub aspect: ImageAspect,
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
    pub channel_differences: Vec<ChannelDifference>,
    pub within_tolerance: bool,
    heatmap_width: u32,
    heatmap_height: u32,
    magnitudes: Vec<f64>,
}

struct ChannelAccumulator {
    name: &'static str,
    peak: f64,
    differing: u64,
    nonfinite_mismatches: u64,
    max_absolute_error: f64,
    max_relative_error: Option<f64>,
    sum_absolute_error: f64,
    sum_squared_error: f64,
}

impl ChannelAccumulator {
    fn new(name: &'static str, peak: f64) -> Self {
        Self {
            name,
            peak,
            differing: 0,
            nonfinite_mismatches: 0,
            max_absolute_error: 0.0,
            max_relative_error: None,
            sum_absolute_error: 0.0,
            sum_squared_error: 0.0,
        }
    }

    fn observe(&mut self, left: f64, right: f64, options: ImageCompareOptions) -> bool {
        if left.is_nan() || right.is_nan() {
            let equal = options.nan_equal && left.is_nan() && right.is_nan();
            if !equal {
                self.differing += 1;
                self.nonfinite_mismatches += 1;
            }
            return !equal;
        }
        if left.is_infinite() || right.is_infinite() {
            let equal =
                left.is_infinite() && right.is_infinite() && left.signum() == right.signum();
            if !equal {
                self.differing += 1;
                self.nonfinite_mismatches += 1;
            }
            return !equal;
        }
        let error = (left - right).abs();
        let scale = left.abs().max(right.abs());
        let tolerance = options
            .absolute_tolerance
            .max(options.relative_tolerance * scale);
        let differing = error > tolerance;
        if differing {
            self.differing += 1;
        }
        self.max_absolute_error = self.max_absolute_error.max(error);
        if scale > 0.0 {
            let relative = error / scale;
            self.max_relative_error = Some(
                self.max_relative_error
                    .map_or(relative, |current| current.max(relative)),
            );
        }
        self.sum_absolute_error += error;
        self.sum_squared_error += error * error;
        differing
    }

    fn finish(self, pixels: u64) -> ChannelDifference {
        let count = pixels.max(1) as f64;
        let mse = self.sum_squared_error / count;
        let rmse = mse.sqrt();
        let psnr = if mse > 0.0 {
            Some(20.0 * (self.peak / rmse).log10())
        } else {
            None
        };
        ChannelDifference {
            name: self.name,
            differing: self.differing,
            nonfinite_mismatches: self.nonfinite_mismatches,
            max_absolute_error: self.max_absolute_error,
            max_relative_error: self.max_relative_error,
            mean_absolute_error: self.sum_absolute_error / count,
            rmse,
            psnr,
        }
    }
}

fn channel_peak(channel: Channel) -> f64 {
    match channel.kind {
        NumericKind::Uint | NumericKind::Sint | NumericKind::Uscaled | NumericKind::Sscaled => {
            ((1u128 << channel.bits.min(63)) - 1) as f64
        }
        _ => 1.0,
    }
}

fn color_slots(format: PixelFormat, aspect: ImageAspect) -> Vec<(usize, f64)> {
    let Some(channels) = format.aspect_channels(aspect) else {
        return vec![(0, 1.0), (1, 1.0), (2, 1.0), (3, 1.0)];
    };
    let mut slots = Vec::new();
    for index in 0..4usize {
        if let Some(channel) = channels
            .iter()
            .find(|channel| channel.role.write_slots().contains(&index))
        {
            slots.push((index, channel_peak(*channel)));
        }
    }
    slots
}

fn channel_plan(
    left: PixelFormat,
    right: PixelFormat,
    aspect: ImageAspect,
    ignore_alpha: bool,
) -> (Vec<&'static str>, Vec<f64>, Vec<usize>, usize) {
    match aspect {
        ImageAspect::Color => {
            let names = ["r", "g", "b", "a"];
            let left_slots = color_slots(left, aspect);
            let right_slots = color_slots(right, aspect);
            let mut selected = Vec::new();
            for (slot, name) in names.iter().enumerate() {
                if ignore_alpha && slot == 3 {
                    continue;
                }
                let left_peak = left_slots
                    .iter()
                    .find(|(candidate, _)| *candidate == slot)
                    .map(|(_, peak)| *peak);
                let right_peak = right_slots
                    .iter()
                    .find(|(candidate, _)| *candidate == slot)
                    .map(|(_, peak)| *peak);
                if left_peak.is_none() && right_peak.is_none() {
                    continue;
                }
                selected.push((*name, left_peak.or(right_peak).unwrap_or(1.0), slot));
            }
            let count = selected.len();
            let mut names = Vec::with_capacity(count);
            let mut peaks = Vec::with_capacity(count);
            let mut slots = Vec::with_capacity(count);
            for (name, peak, slot) in selected {
                names.push(name);
                peaks.push(peak);
                slots.push(slot);
            }
            (names, peaks, slots, count)
        }
        ImageAspect::Depth | ImageAspect::Stencil => {
            let name = if aspect == ImageAspect::Depth {
                "depth"
            } else {
                "stencil"
            };
            let peak = left
                .aspect_channels(aspect)
                .and_then(|channels| channels.first())
                .map_or(1.0, |channel| channel_peak(*channel));
            (vec![name], vec![peak], vec![0], 1)
        }
        ImageAspect::Plane0 | ImageAspect::Plane1 | ImageAspect::Plane2 => {
            let count = left
                .plane_layout(aspect)
                .map_or(1, |plane| plane.channels.clamp(1, 4) as usize);
            let names: Vec<&'static str> = match (aspect, count) {
                (ImageAspect::Plane1, 2) => vec!["u", "v"],
                (ImageAspect::Plane1, _) => vec!["u"],
                (ImageAspect::Plane2, _) => vec!["v"],
                _ => vec!["y"],
            };
            (names, vec![1.0; count], (0..count).collect(), count)
        }
    }
}

pub fn compare(
    left: &ImageView<'_>,
    right: &ImageView<'_>,
    options: ImageCompareOptions,
) -> Result<ImageDifference> {
    let options = options.validate()?;
    if left.extent() != right.extent() {
        return Err(Error::CompareExtent {
            left: left.extent(),
            right: right.extent(),
        });
    }
    if left.aspect() != right.aspect() {
        return Err(Error::CompareAspect {
            left: left.aspect().name(),
            right: right.aspect().name(),
        });
    }
    let extent = left.extent();
    let aspect = left.aspect();
    let left_image = left.to_rgba32f()?;
    let right_image = right.to_rgba32f()?;
    if left_image.width != right_image.width || left_image.height != right_image.height {
        return Err(Error::CompareExtent {
            left: extent,
            right: right.extent(),
        });
    }
    let (names, peaks, slots, channels) =
        channel_plan(left.format(), right.format(), aspect, options.ignore_alpha);
    if channels == 0 {
        return Err(Error::MissingAspect {
            format: left.format().name(),
            aspect: aspect.name(),
        });
    }
    let mut accumulators: Vec<ChannelAccumulator> = names
        .iter()
        .zip(peaks.iter())
        .map(|(name, peak)| ChannelAccumulator::new(name, *peak))
        .collect();
    let width = left_image.width;
    let height = left_image.height;
    let total = width as usize * height as usize;
    let mut differing_pixels = 0u64;
    let mut nonfinite_mismatches = 0u64;
    let mut first_mismatch = None;
    let mut minimum = [u32::MAX; 3];
    let mut maximum = [0u32; 3];
    let mut magnitudes = Vec::with_capacity(total);
    let row_pixels = width.max(1) as usize;
    let plane_height = extent[1].max(1).max(height.div_ceil(extent[2].max(1))) as usize;
    for index in 0..total {
        let base = index * 4;
        let mut pixel_differs = false;
        let mut pixel_nonfinite = false;
        let mut pixel_magnitude = 0.0f64;
        for (channel, slot) in slots.iter().enumerate() {
            let accumulator = &mut accumulators[channel];
            let left_value = f64::from(left_image.pixels[base + slot]);
            let right_value = f64::from(right_image.pixels[base + slot]);
            let differs = accumulator.observe(left_value, right_value, options);
            if differs {
                pixel_differs = true;
            }
            if left_value.is_finite() && right_value.is_finite() {
                pixel_magnitude = pixel_magnitude.max((left_value - right_value).abs());
            } else if differs {
                pixel_nonfinite = true;
            }
        }
        magnitudes.push(if pixel_nonfinite {
            f64::NAN
        } else {
            pixel_magnitude
        });
        if !pixel_differs {
            continue;
        }
        differing_pixels += 1;
        nonfinite_mismatches += u64::from(pixel_nonfinite);
        let x = (index % row_pixels) as u32;
        let y = ((index / row_pixels) % plane_height.max(1)) as u32;
        let z = (index / (row_pixels * plane_height.max(1))) as u32;
        let coordinate = [x, y, z.min(extent[2].saturating_sub(1))];
        if first_mismatch.is_none() {
            first_mismatch = Some(coordinate);
        }
        for axis in 0..3 {
            minimum[axis] = minimum[axis].min(coordinate[axis]);
            maximum[axis] = maximum[axis].max(coordinate[axis]);
        }
    }
    let pixels = total as u64;
    let channel_differences: Vec<ChannelDifference> = accumulators
        .iter()
        .map(|accumulator| {
            ChannelAccumulator {
                name: accumulator.name,
                peak: accumulator.peak,
                differing: accumulator.differing,
                nonfinite_mismatches: accumulator.nonfinite_mismatches,
                max_absolute_error: accumulator.max_absolute_error,
                max_relative_error: accumulator.max_relative_error,
                sum_absolute_error: accumulator.sum_absolute_error,
                sum_squared_error: accumulator.sum_squared_error,
            }
            .finish(pixels)
        })
        .collect();
    let max_absolute_error = channel_differences
        .iter()
        .map(|channel| channel.max_absolute_error)
        .fold(0.0, f64::max);
    let max_relative_error = channel_differences
        .iter()
        .filter_map(|channel| channel.max_relative_error)
        .reduce(f64::max);
    let sample_count = (pixels * channels.max(1) as u64).max(1) as f64;
    let sum_absolute_error: f64 = accumulators
        .iter()
        .map(|accumulator| accumulator.sum_absolute_error)
        .sum();
    let sum_squared_error: f64 = accumulators
        .iter()
        .map(|accumulator| accumulator.sum_squared_error)
        .sum();
    let mse = sum_squared_error / sample_count;
    let rmse = mse.sqrt();
    let peak = accumulators
        .iter()
        .map(|accumulator| accumulator.peak)
        .fold(1.0, f64::max);
    let psnr = if mse > 0.0 {
        Some(20.0 * (peak / rmse).log10())
    } else {
        None
    };
    Ok(ImageDifference {
        left_format: left.format(),
        right_format: right.format(),
        aspect,
        extent,
        pixels,
        channels: channels as u8,
        differing_pixels,
        nonfinite_mismatches,
        differing_ratio: differing_pixels as f64 / pixels.max(1) as f64,
        max_absolute_error,
        max_relative_error,
        mean_absolute_error: sum_absolute_error / sample_count,
        rmse,
        psnr,
        first_mismatch,
        bounds: (differing_pixels > 0).then_some((minimum, maximum)),
        channel_differences,
        within_tolerance: differing_pixels == 0,
        heatmap_width: width,
        heatmap_height: height,
        magnitudes,
    })
}

pub fn compare_image_slices(
    resource: u32,
    left: &[ImageSlice<'_>],
    right: &[ImageSlice<'_>],
    options: ImageCompareOptions,
) -> Option<Vec<ImageDifferenceRecord>> {
    if left.is_empty() || left.len() != right.len() {
        return None;
    }
    let mut records = Vec::with_capacity(left.len());
    for (left_slice, right_slice) in left.iter().zip(right.iter()) {
        if left_slice.aspect != right_slice.aspect
            || left_slice.mip_level != right_slice.mip_level
            || left_slice.array_layer != right_slice.array_layer
            || left_slice.sample != right_slice.sample
            || left_slice.format != right_slice.format
            || left_slice.extent != right_slice.extent
            || left_slice.row_pitch != right_slice.row_pitch
        {
            return None;
        }
        let left_view = ImageView::new(
            left_slice.format,
            left_slice.aspect,
            left_slice.extent,
            left_slice.row_pitch,
            left_slice.data.bytes(),
        )
        .ok()?;
        let right_view = ImageView::new(
            right_slice.format,
            right_slice.aspect,
            right_slice.extent,
            right_slice.row_pitch,
            right_slice.data.bytes(),
        )
        .ok()?;
        let difference = compare(&left_view, &right_view, options).ok()?;
        records.push(ImageDifferenceRecord {
            resource,
            aspect: left_slice.aspect,
            mip_level: left_slice.mip_level,
            array_layer: left_slice.array_layer,
            sample: left_slice.sample,
            difference,
        });
    }
    Some(records)
}

impl ImageDifference {
    pub fn heatmap_rgba8(&self) -> Vec<u8> {
        let scale = self
            .magnitudes
            .iter()
            .copied()
            .filter(|value| value.is_finite() && *value > 0.0)
            .fold(0.0f64, f64::max)
            .max(f64::MIN_POSITIVE);
        let mut bytes = Vec::with_capacity(self.magnitudes.len() * 4);
        for magnitude in &self.magnitudes {
            if magnitude.is_nan() {
                bytes.extend_from_slice(&[255, 0, 255, 255]);
                continue;
            }
            let normalized = (magnitude / scale).clamp(0.0, 1.0);
            let red = (normalized * 255.0).round() as u8;
            let green = (normalized * normalized * 255.0).round() as u8;
            bytes.extend_from_slice(&[red, green, 0, 255]);
        }
        bytes
    }

    pub fn heatmap_png(&self) -> Result<Vec<u8>> {
        crate::encode::encode_png(
            self.heatmap_width,
            self.heatmap_height,
            &self.heatmap_rgba8(),
        )
    }

    pub fn heatmap_size(&self) -> [u32; 2] {
        [self.heatmap_width, self.heatmap_height]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::ImageView;

    fn image<'a>(data: &'a [u8], extent: [u32; 3]) -> ImageView<'a> {
        ImageView::new(
            PixelFormat::R8G8B8A8Unorm,
            ImageAspect::Color,
            extent,
            extent[0] * 4,
            data,
        )
        .unwrap()
    }

    #[test]
    fn identical_images_report_no_difference() {
        let data = [1u8, 2, 3, 4, 5, 6, 7, 8];
        let left = image(&data, [2, 1, 1]);
        let difference = compare(&left, &left, ImageCompareOptions::default()).unwrap();
        assert!(difference.within_tolerance);
        assert_eq!(difference.differing_pixels, 0);
        assert_eq!(difference.pixels, 2);
        assert_eq!(difference.channels, 4);
        assert_eq!(difference.first_mismatch, None);
        assert_eq!(difference.bounds, None);
        assert_eq!(difference.psnr, None);
        assert_eq!(difference.heatmap_rgba8(), vec![0, 0, 0, 255, 0, 0, 0, 255]);
    }

    #[test]
    fn tolerance_alpha_and_metrics_are_computed_per_pixel_and_channel() {
        let left_data = [0u8, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255];
        let right_data = [1u8, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 254, 0, 0, 0, 255];
        let left = image(&left_data, [2, 2, 1]);
        let right = image(&right_data, [2, 2, 1]);
        let strict = compare(&left, &right, ImageCompareOptions::default()).unwrap();
        assert!(!strict.within_tolerance);
        assert_eq!(strict.differing_pixels, 2);
        assert_eq!(strict.first_mismatch, Some([0, 0, 0]));
        assert_eq!(strict.bounds, Some(([0, 0, 0], [0, 1, 0])));
        assert_eq!(strict.nonfinite_mismatches, 0);
        assert_eq!(strict.channel_differences[3].differing, 1);
        assert!((strict.max_absolute_error - 1.0 / 255.0).abs() < 1e-9);
        assert!(strict.psnr.unwrap() > 30.0);
        let alpha = compare(
            &left,
            &right,
            ImageCompareOptions {
                ignore_alpha: true,
                ..ImageCompareOptions::default()
            },
        )
        .unwrap();
        assert_eq!(alpha.channels, 3);
        assert_eq!(alpha.differing_pixels, 1);
        assert_eq!(alpha.first_mismatch, Some([0, 0, 0]));
        let tolerant = compare(
            &left,
            &right,
            ImageCompareOptions {
                absolute_tolerance: 0.004,
                ..ImageCompareOptions::default()
            },
        )
        .unwrap();
        assert!(tolerant.within_tolerance);
        assert_eq!(tolerant.channel_differences.len(), 4);
        assert_eq!(tolerant.channel_differences[3].differing, 0);
    }

    #[test]
    fn relative_tolerance_and_nonfinite_rules_work() {
        let left_data: Vec<u8> = [100.0f32, 0.0, 0.0, 1.0]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let right_data: Vec<u8> = [101.0f32, 0.0, 0.0, 1.0]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let left = ImageView::new(
            PixelFormat::R32G32B32A32Sfloat,
            ImageAspect::Color,
            [1, 1, 1],
            16,
            &left_data,
        )
        .unwrap();
        let right = ImageView::new(
            PixelFormat::R32G32B32A32Sfloat,
            ImageAspect::Color,
            [1, 1, 1],
            16,
            &right_data,
        )
        .unwrap();
        let strict = compare(&left, &right, ImageCompareOptions::default()).unwrap();
        assert!(!strict.within_tolerance);
        let relative = compare(
            &left,
            &right,
            ImageCompareOptions {
                relative_tolerance: 0.02,
                ..ImageCompareOptions::default()
            },
        )
        .unwrap();
        assert!(relative.within_tolerance);
        assert!(relative.max_relative_error.unwrap() > 0.0099);

        let mut nan_bits = left_data.clone();
        nan_bits[..4].copy_from_slice(&f32::NAN.to_le_bytes());
        let nan_image = ImageView::new(
            PixelFormat::R32G32B32A32Sfloat,
            ImageAspect::Color,
            [1, 1, 1],
            16,
            &nan_bits,
        )
        .unwrap();
        let nan_strict = compare(&left, &nan_image, ImageCompareOptions::default()).unwrap();
        assert_eq!(nan_strict.differing_pixels, 1);
        assert_eq!(nan_strict.nonfinite_mismatches, 1);
        let nan_equal = compare(
            &nan_image,
            &nan_image,
            ImageCompareOptions {
                nan_equal: true,
                ..ImageCompareOptions::default()
            },
        )
        .unwrap();
        assert!(nan_equal.within_tolerance);
        let nan_unequal = compare(&nan_image, &nan_image, ImageCompareOptions::default()).unwrap();
        assert!(!nan_unequal.within_tolerance);

        let mut inf_bits = left_data.clone();
        inf_bits[..4].copy_from_slice(&f32::INFINITY.to_le_bytes());
        let inf_image = ImageView::new(
            PixelFormat::R32G32B32A32Sfloat,
            ImageAspect::Color,
            [1, 1, 1],
            16,
            &inf_bits,
        )
        .unwrap();
        let inf_same = compare(&inf_image, &inf_image, ImageCompareOptions::default()).unwrap();
        assert!(inf_same.within_tolerance);
        let inf_different = compare(&inf_image, &left, ImageCompareOptions::default()).unwrap();
        assert_eq!(inf_different.nonfinite_mismatches, 1);
        assert_eq!(inf_different.heatmap_rgba8()[..4], [255, 0, 255, 255]);
    }

    #[test]
    fn rejects_mismatched_inputs_and_invalid_tolerances() {
        let left = image(&[0; 8], [2, 1, 1]);
        let right = image(&[0; 16], [4, 1, 1]);
        assert!(matches!(
            compare(&left, &right, ImageCompareOptions::default()),
            Err(Error::CompareExtent { .. })
        ));
        assert!(matches!(
            compare(
                &left,
                &left,
                ImageCompareOptions {
                    absolute_tolerance: -1.0,
                    ..ImageCompareOptions::default()
                }
            ),
            Err(Error::InvalidTolerance { .. })
        ));
        let depth_data = [0u8; 4];
        let depth = ImageView::new(
            PixelFormat::D16Unorm,
            ImageAspect::Depth,
            [2, 1, 1],
            4,
            &depth_data,
        )
        .unwrap();
        assert!(matches!(
            compare(&left, &depth, ImageCompareOptions::default()),
            Err(Error::CompareAspect { .. })
        ));
    }

    #[test]
    fn compare_image_slices_reports_per_slice_metrics_and_validates_metadata() {
        use crate::slice::{ImageSlice, SliceData};
        let left_data = [10u8, 20, 30, 255, 40, 50, 60, 255];
        let right_data = [11u8, 20, 30, 255, 40, 50, 60, 255];
        fn slice(data: &[u8], mip: u32) -> ImageSlice<'_> {
            ImageSlice {
                aspect: ImageAspect::Color,
                mip_level: mip,
                array_layer: 0,
                sample: 0,
                format: PixelFormat::R8G8B8A8Unorm,
                extent: [2, 1, 1],
                row_pitch: 8,
                source: None,
                data: SliceData::Borrowed(data),
            }
        }
        let strict = compare_image_slices(
            7,
            &[slice(&left_data, 0)],
            &[slice(&right_data, 0)],
            ImageCompareOptions::default(),
        )
        .expect("compatible slices compare");
        assert_eq!(strict.len(), 1);
        assert_eq!(strict[0].resource, 7);
        assert_eq!(strict[0].aspect, ImageAspect::Color);
        assert_eq!(strict[0].difference.differing_pixels, 1);
        assert!(!strict[0].difference.within_tolerance);
        let tolerant = compare_image_slices(
            7,
            &[slice(&left_data, 0)],
            &[slice(&right_data, 0)],
            ImageCompareOptions {
                absolute_tolerance: 0.005,
                ..ImageCompareOptions::default()
            },
        )
        .unwrap();
        assert!(tolerant[0].difference.within_tolerance);
        assert_eq!(tolerant[0].difference.channel_differences[0].differing, 0);
        assert!(
            compare_image_slices(
                7,
                &[slice(&left_data, 0)],
                &[slice(&right_data, 1)],
                ImageCompareOptions::default(),
            )
            .is_none()
        );
        assert!(
            compare_image_slices(
                7,
                &[slice(&left_data, 0)],
                &[],
                ImageCompareOptions::default(),
            )
            .is_none()
        );
    }

    #[test]
    fn heatmap_png_encodes_the_difference_grid() {
        let left = image(&[0; 16], [2, 2, 1]);
        let right = image(
            &[0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            [2, 2, 1],
        );
        let difference = compare(&left, &right, ImageCompareOptions::default()).unwrap();
        assert_eq!(difference.heatmap_size(), [2, 2]);
        let png = difference.heatmap_png().unwrap();
        assert_eq!(&png[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
    }
}
