use crate::block::BlockCodec;
use crate::error::{Error, Result};
use crate::format::{NumericKind, PixelFormat, Role, srgb_to_linear};
use crate::pixel::ImageAspect;
use crate::view::{ImageView, RgbaImage};

pub const HISTOGRAM_BINS: usize = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AnomalyRegion {
    pub pixels: u64,
    pub bounds: Option<([u32; 3], [u32; 3])>,
    pub first: Option<[u32; 3]>,
}

impl AnomalyRegion {
    fn observe(&mut self, coordinate: [u32; 3]) {
        self.pixels += 1;
        if self.first.is_none() {
            self.first = Some(coordinate);
        }
        match self.bounds.as_mut() {
            Some((minimum, maximum)) => {
                for axis in 0..3 {
                    minimum[axis] = minimum[axis].min(coordinate[axis]);
                    maximum[axis] = maximum[axis].max(coordinate[axis]);
                }
            }
            None => self.bounds = Some((coordinate, coordinate)),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageAnomalies {
    pub nan: AnomalyRegion,
    pub positive_infinity: AnomalyRegion,
    pub negative_infinity: AnomalyRegion,
    pub negative: AnomalyRegion,
    pub above_one: AnomalyRegion,
}

#[derive(Default)]
struct AnomalyAccumulator {
    regions: ImageAnomalies,
}

impl AnomalyAccumulator {
    fn observe(&mut self, coordinate: [u32; 3], values: impl IntoIterator<Item = (f64, bool)>) {
        let mut nan = false;
        let mut positive_infinity = false;
        let mut negative_infinity = false;
        let mut negative = false;
        let mut above_one = false;
        for (value, range_checked) in values {
            if value.is_nan() {
                nan = true;
                continue;
            }
            if value.is_infinite() {
                if value > 0.0 {
                    positive_infinity = true;
                } else {
                    negative_infinity = true;
                }
                continue;
            }
            if range_checked {
                negative |= value < 0.0;
                above_one |= value > 1.0;
            }
        }
        if nan {
            self.regions.nan.observe(coordinate);
        }
        if positive_infinity {
            self.regions.positive_infinity.observe(coordinate);
        }
        if negative_infinity {
            self.regions.negative_infinity.observe(coordinate);
        }
        if negative {
            self.regions.negative.observe(coordinate);
        }
        if above_one {
            self.regions.above_one.observe(coordinate);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChannelStatistics {
    pub name: &'static str,
    pub finite: u64,
    pub nonzero: u64,
    pub nan: u64,
    pub positive_infinity: u64,
    pub negative_infinity: u64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub mean: Option<f64>,
    pub min_position: Option<[u32; 3]>,
    pub max_position: Option<[u32; 3]>,
    pub below_zero: u64,
    pub above_one: u64,
    pub histogram: [u64; HISTOGRAM_BINS],
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageStatistics {
    pub format: PixelFormat,
    pub aspect: ImageAspect,
    pub extent: [u32; 3],
    pub pixels: u64,
    pub nonzero_pixels: u64,
    pub bounds: Option<([u32; 3], [u32; 3])>,
    pub anomalies: ImageAnomalies,
    pub channels: Vec<ChannelStatistics>,
}

struct Accumulator {
    range_checked: bool,
    finite: u64,
    nonzero: u64,
    nan: u64,
    positive_infinity: u64,
    negative_infinity: u64,
    min: f64,
    max: f64,
    sum: f64,
    min_position: Option<[u32; 3]>,
    max_position: Option<[u32; 3]>,
    below_zero: u64,
    above_one: u64,
}

impl Accumulator {
    fn new(range_checked: bool) -> Self {
        Self {
            range_checked,
            finite: 0,
            nonzero: 0,
            nan: 0,
            positive_infinity: 0,
            negative_infinity: 0,
            min: f64::INFINITY,
            max: f64::NEG_INFINITY,
            sum: 0.0,
            min_position: None,
            max_position: None,
            below_zero: 0,
            above_one: 0,
        }
    }

    fn observe(&mut self, value: f64, coordinate: [u32; 3]) -> bool {
        if value.is_nan() {
            self.nan += 1;
            return false;
        }
        if value.is_infinite() {
            if value > 0.0 {
                self.positive_infinity += 1;
            } else {
                self.negative_infinity += 1;
            }
            return true;
        }
        self.finite += 1;
        if self.range_checked {
            if value < 0.0 {
                self.below_zero += 1;
            }
            if value > 1.0 {
                self.above_one += 1;
            }
        }
        let nonzero = value != 0.0;
        if nonzero {
            self.nonzero += 1;
        }
        if value < self.min {
            self.min = value;
            self.min_position = Some(coordinate);
        }
        if value > self.max {
            self.max = value;
            self.max_position = Some(coordinate);
        }
        self.sum += value;
        nonzero
    }

    fn bin(&self, value: f64) -> Option<usize> {
        if !value.is_finite() || self.finite == 0 {
            return None;
        }
        if self.max <= self.min {
            return Some(0);
        }
        let ratio = (value - self.min) / (self.max - self.min);
        let bin = (ratio * HISTOGRAM_BINS as f64).floor() as usize;
        Some(bin.min(HISTOGRAM_BINS - 1))
    }

    fn finish(self, name: &'static str, histogram: [u64; HISTOGRAM_BINS]) -> ChannelStatistics {
        let has_finite = self.finite > 0;
        ChannelStatistics {
            name,
            finite: self.finite,
            nonzero: self.nonzero,
            nan: self.nan,
            positive_infinity: self.positive_infinity,
            negative_infinity: self.negative_infinity,
            min: has_finite.then_some(self.min),
            max: has_finite.then_some(self.max),
            mean: has_finite.then_some(self.sum / self.finite as f64),
            min_position: has_finite.then_some(self.min_position).flatten(),
            max_position: has_finite.then_some(self.max_position).flatten(),
            below_zero: self.below_zero,
            above_one: self.above_one,
            histogram,
        }
    }
}

fn kind_range_checked(kind: NumericKind) -> bool {
    matches!(
        kind,
        NumericKind::Unorm | NumericKind::Float | NumericKind::Ufloat
    )
}

fn aspect_range_checked(format: PixelFormat, aspect: ImageAspect) -> bool {
    match aspect {
        ImageAspect::Color | ImageAspect::Depth => match format.aspect_channels(aspect) {
            Some(channels) => channels
                .iter()
                .all(|channel| kind_range_checked(channel.kind)),
            None => true,
        },
        ImageAspect::Stencil => false,
        ImageAspect::Plane0 | ImageAspect::Plane1 | ImageAspect::Plane2 => true,
    }
}

struct Tracker {
    pixels: u64,
    nonzero_pixels: u64,
    minimum: [u32; 3],
    maximum: [u32; 3],
    bounded: bool,
}

impl Tracker {
    fn new() -> Self {
        Self {
            pixels: 0,
            nonzero_pixels: 0,
            minimum: [u32::MAX; 3],
            maximum: [0; 3],
            bounded: false,
        }
    }

    fn observe(&mut self, coordinate: [u32; 3], nonzero: bool) {
        self.pixels += 1;
        if !nonzero {
            return;
        }
        self.nonzero_pixels += 1;
        self.bounded = true;
        for axis in 0..3 {
            self.minimum[axis] = self.minimum[axis].min(coordinate[axis]);
            self.maximum[axis] = self.maximum[axis].max(coordinate[axis]);
        }
    }

    fn finish(
        self,
        format: PixelFormat,
        aspect: ImageAspect,
        extent: [u32; 3],
        anomalies: ImageAnomalies,
        channels: Vec<(&'static str, Accumulator, [u64; HISTOGRAM_BINS])>,
    ) -> ImageStatistics {
        ImageStatistics {
            format,
            aspect,
            extent,
            pixels: self.pixels,
            nonzero_pixels: self.nonzero_pixels,
            bounds: self.bounded.then_some((self.minimum, self.maximum)),
            anomalies,
            channels: channels
                .into_iter()
                .map(|(name, accumulator, histogram)| accumulator.finish(name, histogram))
                .collect(),
        }
    }
}

struct Overlay {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Overlay {
    fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; width as usize * height as usize * 4],
        }
    }

    fn observe(&mut self, coordinate: [u32; 3], values: impl IntoIterator<Item = (f64, bool)>) {
        let mut nan = false;
        let mut positive_infinity = false;
        let mut negative_infinity = false;
        let mut negative = false;
        let mut above_one = false;
        let mut luminance = 0.0;
        let mut channels = 0u32;
        for (value, range_checked) in values {
            if value.is_nan() {
                nan = true;
                continue;
            }
            if value.is_infinite() {
                if value > 0.0 {
                    positive_infinity = true;
                } else {
                    negative_infinity = true;
                }
                continue;
            }
            luminance += value.clamp(0.0, 1.0);
            channels += 1;
            if range_checked {
                negative |= value < 0.0;
                above_one |= value > 1.0;
            }
        }
        let color = if nan {
            [255, 0, 255, 255]
        } else if positive_infinity {
            [255, 32, 32, 255]
        } else if negative_infinity {
            [32, 96, 255, 255]
        } else if negative {
            [0, 208, 208, 255]
        } else if above_one {
            [255, 224, 0, 255]
        } else {
            let level = if channels > 0 {
                (luminance / f64::from(channels) * 0.4 * 255.0).round() as u8
            } else {
                0
            };
            [level, level, level, 255]
        };
        let index = (coordinate[1] as usize * self.width as usize + coordinate[0] as usize) * 4;
        if let Some(pixel) = self.pixels.get_mut(index..index + 4) {
            pixel.copy_from_slice(&color);
        }
    }

    fn finish(self) -> RgbaImage {
        RgbaImage {
            width: self.width,
            height: self.height,
            pixels: self.pixels,
        }
    }
}

pub(crate) fn image(statistics: &ImageView<'_>) -> Result<ImageStatistics> {
    Ok(image_parts(statistics, false)?.0)
}

pub(crate) fn image_with_overlay(
    statistics: &ImageView<'_>,
) -> Result<(ImageStatistics, RgbaImage)> {
    let (statistics, overlay) = image_parts(statistics, true)?;
    Ok((statistics, overlay.expect("overlay was requested")))
}

fn image_parts(
    statistics: &ImageView<'_>,
    with_overlay: bool,
) -> Result<(ImageStatistics, Option<RgbaImage>)> {
    let format = statistics.format();
    let aspect = statistics.aspect();
    let extent = statistics.extent();
    if with_overlay && extent[2] != 1 {
        return Err(Error::OverlayDepth { depth: extent[2] });
    }
    let mut overlay = with_overlay.then(|| Overlay::new(extent[0].max(1), extent[1].max(1)));
    let result = if format.is_compressed() {
        compressed(statistics, format, aspect, extent, overlay.as_mut())
    } else if format.plane_layout(aspect).is_some() {
        planar(statistics, format, aspect, extent, overlay.as_mut())
    } else if let Some(source) = format.aspect_channels(aspect) {
        channels(statistics, format, aspect, extent, source, overlay.as_mut())
    } else {
        decoded(
            statistics,
            format,
            aspect,
            extent,
            &["r", "g", "b", "a"],
            overlay.as_mut(),
        )
    }?;
    Ok((result, overlay.map(Overlay::finish)))
}

fn compressed(
    statistics: &ImageView<'_>,
    format: PixelFormat,
    aspect: ImageAspect,
    extent: [u32; 3],
    overlay: Option<&mut Overlay>,
) -> Result<ImageStatistics> {
    let names: &'static [&'static str] = match format.codec() {
        Some(BlockCodec::Grid(
            crate::block::GridCodec::Bc4
            | crate::block::GridCodec::Bc4Snorm
            | crate::block::GridCodec::EacR11
            | crate::block::GridCodec::EacR11Snorm,
        )) => &["r"],
        Some(BlockCodec::Grid(
            crate::block::GridCodec::Bc5
            | crate::block::GridCodec::Bc5Snorm
            | crate::block::GridCodec::EacRg11
            | crate::block::GridCodec::EacRg11Snorm,
        )) => &["r", "g"],
        Some(BlockCodec::Grid(
            crate::block::GridCodec::Bc6hUfloat | crate::block::GridCodec::Bc6hSfloat,
        )) => &["r", "g", "b"],
        _ => &["r", "g", "b", "a"],
    };
    decoded(statistics, format, aspect, extent, names, overlay)
}

fn decoded(
    statistics: &ImageView<'_>,
    format: PixelFormat,
    aspect: ImageAspect,
    extent: [u32; 3],
    names: &[&'static str],
    mut overlay: Option<&mut Overlay>,
) -> Result<ImageStatistics> {
    let image = statistics.to_rgba32f()?;
    let width = extent[0].max(1);
    let height = extent[1].max(1);
    let pixels = u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(u64::from(extent[2].max(1)));
    let range_checked = aspect_range_checked(format, aspect);
    let mut accumulators: Vec<(&'static str, Accumulator)> = names
        .iter()
        .map(|name| (*name, Accumulator::new(range_checked)))
        .collect();
    let mut anomaly_accumulator = AnomalyAccumulator::default();
    let mut tracker = Tracker::new();
    let row = width as usize;
    let plane = row.saturating_mul(height as usize);
    for index in 0..pixels as usize {
        let base = index * 4;
        if base + 4 > image.pixels.len() {
            break;
        }
        let x = (index % row) as u32;
        let y = ((index / row) % height as usize) as u32;
        let z = (index / plane) as u32;
        let coordinate = [x, y, z];
        let mut values = [0.0f64; 4];
        let mut nonzero = false;
        for (channel, (_, accumulator)) in accumulators.iter_mut().enumerate() {
            let value = f64::from(image.pixels[base + channel]);
            values[channel] = value;
            if accumulator.observe(value, coordinate) {
                nonzero = true;
            }
        }
        anomaly_accumulator.observe(
            coordinate,
            values[..accumulators.len()]
                .iter()
                .map(|value| (*value, range_checked)),
        );
        if let Some(overlay) = overlay.as_deref_mut() {
            overlay.observe(
                coordinate,
                values[..accumulators.len()]
                    .iter()
                    .map(|value| (*value, range_checked)),
            );
        }
        tracker.observe(coordinate, nonzero);
    }
    let mut histograms = vec![[0u64; HISTOGRAM_BINS]; accumulators.len()];
    for index in 0..pixels as usize {
        let base = index * 4;
        if base + 4 > image.pixels.len() {
            break;
        }
        for (channel, (_, accumulator)) in accumulators.iter().enumerate() {
            let value = f64::from(image.pixels[base + channel]);
            if let Some(bin) = accumulator.bin(value) {
                histograms[channel][bin] += 1;
            }
        }
    }
    let channels = accumulators
        .into_iter()
        .zip(histograms)
        .map(|((name, accumulator), histogram)| (name, accumulator, histogram))
        .collect();
    Ok(tracker.finish(
        format,
        aspect,
        [width, height, extent[2].max(1)],
        anomaly_accumulator.regions,
        channels,
    ))
}

fn planar(
    statistics: &ImageView<'_>,
    format: PixelFormat,
    aspect: ImageAspect,
    extent: [u32; 3],
    mut overlay: Option<&mut Overlay>,
) -> Result<ImageStatistics> {
    let layout = format
        .aspect_layout(aspect)
        .expect("planar statistics requires a planar aspect layout");
    let plane = layout
        .plane()
        .expect("planar statistics requires a plane layout");
    let element = layout.extent(extent);
    let names: &'static [&'static str] = match (aspect, plane.channels) {
        (ImageAspect::Plane1, 2) => &["u", "v"],
        (ImageAspect::Plane1, _) => &["u"],
        (ImageAspect::Plane2, _) => &["v"],
        _ => &["y"],
    };
    let names = &names[..plane.channels as usize];
    let mut accumulators: Vec<(&'static str, Accumulator)> = names
        .iter()
        .map(|name| (*name, Accumulator::new(true)))
        .collect();
    let mut anomaly_accumulator = AnomalyAccumulator::default();
    let stride = statistics.row_pitch() as usize;
    let element_bytes = layout.element_bytes as usize;
    let rows_per_slice = element[1] as usize;
    let columns = element[0] as usize;
    let slices = element[2] as usize;
    let mut tracker = Tracker::new();
    for z in 0..slices {
        for y in 0..rows_per_slice {
            let start = (z * rows_per_slice + y) * stride;
            for x in 0..columns {
                let offset = start + x * element_bytes;
                let pixel = &statistics.data()[offset..offset + element_bytes];
                let coordinate = [x as u32, y as u32, z as u32];
                let mut values = [0.0f64; 2];
                let mut nonzero = false;
                for (index, (_, accumulator)) in accumulators.iter_mut().enumerate() {
                    let value =
                        f64::from(plane.channel(pixel, index * plane.channel_bytes as usize));
                    values[index] = value;
                    if accumulator.observe(value, coordinate) {
                        nonzero = true;
                    }
                }
                anomaly_accumulator.observe(
                    coordinate,
                    values[..accumulators.len()]
                        .iter()
                        .map(|value| (*value, true)),
                );
                if let Some(overlay) = overlay.as_deref_mut() {
                    overlay.observe(
                        coordinate,
                        values[..accumulators.len()]
                            .iter()
                            .map(|value| (*value, true)),
                    );
                }
                tracker.observe(coordinate, nonzero);
            }
        }
    }
    let mut histograms = vec![[0u64; HISTOGRAM_BINS]; accumulators.len()];
    for z in 0..slices {
        for y in 0..rows_per_slice {
            let start = (z * rows_per_slice + y) * stride;
            for x in 0..columns {
                let offset = start + x * element_bytes;
                let pixel = &statistics.data()[offset..offset + element_bytes];
                for (index, (_, accumulator)) in accumulators.iter().enumerate() {
                    let value =
                        f64::from(plane.channel(pixel, index * plane.channel_bytes as usize));
                    if let Some(bin) = accumulator.bin(value) {
                        histograms[index][bin] += 1;
                    }
                }
            }
        }
    }
    let channels = accumulators
        .into_iter()
        .zip(histograms)
        .map(|((name, accumulator), histogram)| (name, accumulator, histogram))
        .collect();
    Ok(tracker.finish(
        format,
        aspect,
        element,
        anomaly_accumulator.regions,
        channels,
    ))
}

fn channels(
    statistics: &ImageView<'_>,
    format: PixelFormat,
    aspect: ImageAspect,
    extent: [u32; 3],
    source: &'static [crate::format::Channel],
    mut overlay: Option<&mut Overlay>,
) -> Result<ImageStatistics> {
    let layout = format
        .aspect_layout(aspect)
        .expect("channel statistics requires an aspect layout");
    if aspect == ImageAspect::Depth || aspect == ImageAspect::Stencil {
        let expected = if aspect == ImageAspect::Depth {
            Role::Depth
        } else {
            Role::Stencil
        };
        let channel = source
            .iter()
            .find(|channel| channel.role == expected)
            .expect("depth or stencil aspect has its role channel");
        let name = if aspect == ImageAspect::Depth {
            "depth"
        } else {
            "stencil"
        };
        let range_checked = aspect != ImageAspect::Stencil && kind_range_checked(channel.kind);
        let mut accumulator = Accumulator::new(range_checked);
        let mut anomaly_accumulator = AnomalyAccumulator::default();
        let mut tracker = Tracker::new();
        each_element(statistics, layout, extent, |coordinate, pixel| {
            let value = channel.value(pixel);
            let nonzero = accumulator.observe(value, coordinate);
            anomaly_accumulator.observe(coordinate, [(value, range_checked)]);
            if let Some(overlay) = overlay.as_deref_mut() {
                overlay.observe(coordinate, [(value, range_checked)]);
            }
            tracker.observe(coordinate, nonzero);
        });
        let mut histogram = [0u64; HISTOGRAM_BINS];
        each_element(statistics, layout, extent, |_, pixel| {
            let value = channel.value(pixel);
            if let Some(bin) = accumulator.bin(value) {
                histogram[bin] += 1;
            }
        });
        return Ok(tracker.finish(
            format,
            aspect,
            layout.extent(extent),
            anomaly_accumulator.regions,
            vec![(name, accumulator, histogram)],
        ));
    }
    let names = ["r", "g", "b", "a"];
    let mut accumulators: [Accumulator; 4] = std::array::from_fn(|_| Accumulator::new(false));
    let mut present = [false; 4];
    let mut channel_slots = Vec::new();
    for channel in source {
        let slot = match channel.role {
            Role::Red => 0,
            Role::Green => 1,
            Role::Blue => 2,
            Role::Alpha => 3,
            Role::X | Role::Depth | Role::Stencil => continue,
        };
        present[slot] = true;
        accumulators[slot] = Accumulator::new(kind_range_checked(channel.kind));
        channel_slots.push((channel, slot));
    }
    let linearize = format.is_srgb();
    let mut anomaly_accumulator = AnomalyAccumulator::default();
    let mut tracker = Tracker::new();
    each_element(statistics, layout, extent, |coordinate, pixel| {
        let mut nonzero = false;
        let mut anomaly_values = [(0.0f64, false); 4];
        let mut anomaly_count = 0usize;
        for (channel, slot) in &channel_slots {
            let mut value = channel.value(pixel);
            if linearize
                && channel.role.is_color()
                && channel.kind == NumericKind::Unorm
                && channel.bits == 8
            {
                value = f64::from(srgb_to_linear(value as f32));
            }
            if accumulators[*slot].observe(value, coordinate) {
                nonzero = true;
            }
            anomaly_values[anomaly_count] = (value, accumulators[*slot].range_checked);
            anomaly_count += 1;
        }
        anomaly_accumulator.observe(coordinate, anomaly_values[..anomaly_count].iter().copied());
        if let Some(overlay) = overlay.as_deref_mut() {
            overlay.observe(coordinate, anomaly_values[..anomaly_count].iter().copied());
        }
        tracker.observe(coordinate, nonzero);
    });
    let mut histograms = [[0u64; HISTOGRAM_BINS]; 4];
    each_element(statistics, layout, extent, |_, pixel| {
        for (channel, slot) in &channel_slots {
            let mut value = channel.value(pixel);
            if linearize
                && channel.role.is_color()
                && channel.kind == NumericKind::Unorm
                && channel.bits == 8
            {
                value = f64::from(srgb_to_linear(value as f32));
            }
            if let Some(bin) = accumulators[*slot].bin(value) {
                histograms[*slot][bin] += 1;
            }
        }
    });
    let channels = names
        .into_iter()
        .zip(present)
        .zip(accumulators)
        .zip(histograms)
        .filter_map(|(((name, present), accumulator), histogram)| {
            present.then_some((name, accumulator, histogram))
        })
        .collect();
    Ok(tracker.finish(
        format,
        aspect,
        layout.extent(extent),
        anomaly_accumulator.regions,
        channels,
    ))
}

fn each_element(
    statistics: &ImageView<'_>,
    layout: crate::pixel::AspectLayout,
    extent: [u32; 3],
    mut visit: impl FnMut([u32; 3], &[u8]),
) {
    let element = layout.extent(extent);
    let stride = statistics.row_pitch() as usize;
    let element_bytes = layout.element_bytes as usize;
    let rows = element[1] as usize;
    let columns = element[0] as usize;
    let slices = element[2] as usize;
    for z in 0..slices {
        for y in 0..rows {
            let start = (z * rows + y) * stride;
            for x in 0..columns {
                let offset = start + x * element_bytes;
                visit(
                    [x as u32, y as u32, z as u32],
                    &statistics.data()[offset..offset + element_bytes],
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statistics_localizes_anomalies_extrema_and_histograms() {
        let pixels: [[f32; 4]; 6] = [
            [0.25, 0.0, 0.5, 1.0],
            [f32::NAN, 0.0, 0.5, 1.0],
            [-1.0, 0.0, 2.0, 1.0],
            [0.25, f32::INFINITY, 0.5, 1.0],
            [0.75, f32::NEG_INFINITY, 0.5, 1.0],
            [0.75, 1.0, 0.5, 1.0],
        ];
        let data: Vec<u8> = pixels
            .iter()
            .flatten()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let view = ImageView::new(
            PixelFormat::R32G32B32A32Sfloat,
            ImageAspect::Color,
            [3, 2, 1],
            3 * 16,
            &data,
        )
        .unwrap();
        let (statistics, overlay) = view.statistics_with_overlay().unwrap();
        assert_eq!((overlay.width, overlay.height), (3, 2));
        assert_eq!(&overlay.pixels[0..4], &[45, 45, 45, 255]);
        assert_eq!(&overlay.pixels[4..8], &[255, 0, 255, 255]);
        assert_eq!(&overlay.pixels[8..12], &[0, 208, 208, 255]);
        assert_eq!(&overlay.pixels[12..16], &[255, 32, 32, 255]);
        assert_eq!(&overlay.pixels[16..20], &[32, 96, 255, 255]);
        assert_eq!(&overlay.pixels[20..24], &[83, 83, 83, 255]);
        assert_eq!(statistics.pixels, 6);
        assert_eq!(statistics.nonzero_pixels, 6);
        assert_eq!(statistics.anomalies.nan.first, Some([1, 0, 0]));
        assert_eq!(statistics.anomalies.nan.pixels, 1);
        assert_eq!(
            statistics.anomalies.positive_infinity.first,
            Some([0, 1, 0])
        );
        assert_eq!(
            statistics.anomalies.negative_infinity.first,
            Some([1, 1, 0])
        );
        assert_eq!(statistics.anomalies.negative.first, Some([2, 0, 0]));
        assert_eq!(
            statistics.anomalies.above_one.bounds,
            Some(([2, 0, 0], [2, 0, 0]))
        );
        let red = statistics.channels[0];
        assert_eq!(red.name, "r");
        assert_eq!(red.finite, 5);
        assert_eq!(red.nan, 1);
        assert_eq!(red.min, Some(-1.0));
        assert_eq!(red.min_position, Some([2, 0, 0]));
        assert_eq!(red.max, Some(0.75));
        assert_eq!(red.max_position, Some([1, 1, 0]));
        assert_eq!(red.below_zero, 1);
        assert_eq!(red.histogram.iter().sum::<u64>(), 5);
        let green = statistics.channels[1];
        assert_eq!(green.positive_infinity, 1);
        assert_eq!(green.negative_infinity, 1);
        assert_eq!(green.max_position, Some([2, 1, 0]));
        let blue = statistics.channels[2];
        assert_eq!(blue.above_one, 1);
        assert_eq!(blue.histogram[0], 5);
        assert_eq!(blue.histogram[HISTOGRAM_BINS - 1], 1);
    }
}
