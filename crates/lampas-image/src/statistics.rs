use crate::block::BlockCodec;
use crate::error::Result;
use crate::format::{NumericKind, PixelFormat, Role, srgb_to_linear};
use crate::pixel::ImageAspect;
use crate::view::ImageView;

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
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageStatistics {
    pub format: PixelFormat,
    pub aspect: ImageAspect,
    pub extent: [u32; 3],
    pub pixels: u64,
    pub nonzero_pixels: u64,
    pub bounds: Option<([u32; 3], [u32; 3])>,
    pub channels: Vec<ChannelStatistics>,
}

struct Accumulator {
    finite: u64,
    nonzero: u64,
    nan: u64,
    positive_infinity: u64,
    negative_infinity: u64,
    min: f64,
    max: f64,
    sum: f64,
}

impl Accumulator {
    fn new() -> Self {
        Self {
            finite: 0,
            nonzero: 0,
            nan: 0,
            positive_infinity: 0,
            negative_infinity: 0,
            min: f64::INFINITY,
            max: f64::NEG_INFINITY,
            sum: 0.0,
        }
    }

    fn observe(&mut self, value: f64) -> bool {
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
        let nonzero = value != 0.0;
        if nonzero {
            self.nonzero += 1;
        }
        if value < self.min {
            self.min = value;
        }
        if value > self.max {
            self.max = value;
        }
        self.sum += value;
        nonzero
    }

    fn finish(self, name: &'static str) -> ChannelStatistics {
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
        }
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
        channels: Vec<(&'static str, Accumulator)>,
    ) -> ImageStatistics {
        ImageStatistics {
            format,
            aspect,
            extent,
            pixels: self.pixels,
            nonzero_pixels: self.nonzero_pixels,
            bounds: self.bounded.then_some((self.minimum, self.maximum)),
            channels: channels
                .into_iter()
                .map(|(name, accumulator)| accumulator.finish(name))
                .collect(),
        }
    }
}

pub(crate) fn image(statistics: &ImageView<'_>) -> Result<ImageStatistics> {
    let format = statistics.format();
    let aspect = statistics.aspect();
    let extent = statistics.extent();
    if format.is_compressed() {
        return compressed(statistics, format, aspect, extent);
    }
    if format.plane_layout(aspect).is_some() {
        return planar(statistics, format, aspect, extent);
    }
    if let Some(source) = format.aspect_channels(aspect) {
        return channels(statistics, format, aspect, extent, source);
    }
    decoded(statistics, format, aspect, extent, &["r", "g", "b", "a"])
}

fn compressed(
    statistics: &ImageView<'_>,
    format: PixelFormat,
    aspect: ImageAspect,
    extent: [u32; 3],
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
    decoded(statistics, format, aspect, extent, names)
}

fn decoded(
    statistics: &ImageView<'_>,
    format: PixelFormat,
    aspect: ImageAspect,
    extent: [u32; 3],
    names: &[&'static str],
) -> Result<ImageStatistics> {
    let image = statistics.to_rgba32f()?;
    let width = extent[0].max(1);
    let height = extent[1].max(1);
    let pixels = u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(u64::from(extent[2].max(1)));
    let mut channels: Vec<(&'static str, Accumulator)> = names
        .iter()
        .map(|name| (*name, Accumulator::new()))
        .collect();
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
        let mut nonzero = false;
        for (channel, (_, accumulator)) in channels.iter_mut().enumerate() {
            let value = f64::from(image.pixels[base + channel]);
            if accumulator.observe(value) {
                nonzero = true;
            }
        }
        tracker.observe([x, y, z], nonzero);
    }
    Ok(tracker.finish(format, aspect, [width, height, extent[2].max(1)], channels))
}

fn planar(
    statistics: &ImageView<'_>,
    format: PixelFormat,
    aspect: ImageAspect,
    extent: [u32; 3],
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
    let mut channels: Vec<(&'static str, Accumulator)> = names
        .iter()
        .map(|name| (*name, Accumulator::new()))
        .collect();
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
                let mut nonzero = false;
                for (index, (_, accumulator)) in channels.iter_mut().enumerate() {
                    let value =
                        f64::from(plane.channel(pixel, index * plane.channel_bytes as usize));
                    if accumulator.observe(value) {
                        nonzero = true;
                    }
                }
                tracker.observe([x as u32, y as u32, z as u32], nonzero);
            }
        }
    }
    Ok(tracker.finish(format, aspect, element, channels))
}

fn channels(
    statistics: &ImageView<'_>,
    format: PixelFormat,
    aspect: ImageAspect,
    extent: [u32; 3],
    source: &'static [crate::format::Channel],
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
        let mut accumulator = Accumulator::new();
        let mut tracker = Tracker::new();
        each_element(statistics, layout, extent, |coordinate, pixel| {
            let nonzero = accumulator.observe(channel.value(pixel));
            tracker.observe(coordinate, nonzero);
        });
        return Ok(tracker.finish(
            format,
            aspect,
            layout.extent(extent),
            vec![(name, accumulator)],
        ));
    }
    let names = ["r", "g", "b", "a"];
    let mut accumulators: [Accumulator; 4] = std::array::from_fn(|_| Accumulator::new());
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
        channel_slots.push((channel, slot));
    }
    let linearize = format.is_srgb();
    let mut tracker = Tracker::new();
    each_element(statistics, layout, extent, |coordinate, pixel| {
        let mut nonzero = false;
        for (channel, slot) in &channel_slots {
            let mut value = channel.value(pixel);
            if linearize
                && channel.role.is_color()
                && channel.kind == NumericKind::Unorm
                && channel.bits == 8
            {
                value = f64::from(srgb_to_linear(value as f32));
            }
            if accumulators[*slot].observe(value) {
                nonzero = true;
            }
        }
        tracker.observe(coordinate, nonzero);
    });
    let channels = names
        .into_iter()
        .zip(accumulators)
        .zip(present)
        .filter_map(|((name, accumulator), present)| present.then_some((name, accumulator)))
        .collect();
    Ok(tracker.finish(format, aspect, layout.extent(extent), channels))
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
