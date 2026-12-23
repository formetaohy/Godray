use godray_core::ObjectId;
use godray_image::{ImageAspect, ImageStatistics};
use godray_model::ContentStage;
use serde::Serialize;

use crate::Selection;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BufferStatistics {
    pub bytes: u64,
    pub nonzero: u64,
    pub min: Option<u8>,
    pub max: Option<u8>,
    pub mean: Option<f64>,
    pub distinct: u16,
}

pub fn buffer_statistics(data: &[u8]) -> BufferStatistics {
    if data.is_empty() {
        return BufferStatistics {
            bytes: 0,
            nonzero: 0,
            min: None,
            max: None,
            mean: None,
            distinct: 0,
        };
    }
    let mut counts = [0u64; 256];
    let mut sum = 0u64;
    let mut nonzero = 0u64;
    for byte in data {
        counts[usize::from(*byte)] += 1;
        sum += u64::from(*byte);
        if *byte != 0 {
            nonzero += 1;
        }
    }
    let min = counts.iter().position(|count| *count > 0);
    let max = counts.iter().rposition(|count| *count > 0);
    let distinct = counts.iter().filter(|count| **count > 0).count() as u16;
    BufferStatistics {
        bytes: data.len() as u64,
        nonzero,
        min: min.map(|value| value as u8),
        max: max.map(|value| value as u8),
        mean: Some(sum as f64 / data.len() as f64),
        distinct,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum StatisticsData {
    Buffer(BufferStatistics),
    Image(Box<ImageStatistics>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Statistics {
    pub resource: ObjectId,
    pub kind: String,
    pub name: String,
    pub stage: ContentStage,
    pub event: Option<u32>,
    pub selection: Selection,
    pub data: StatisticsData,
    pub overlay: Option<godray_image::RgbaImage>,
}

impl Statistics {
    pub fn image_aspect(&self) -> Option<ImageAspect> {
        match &self.data {
            StatisticsData::Buffer(_) => None,
            StatisticsData::Image(image) => Some(image.aspect),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct SelectionView {
    pub mip_level: u32,
    pub array_layer: u32,
    pub sample: u32,
    pub aspect: Option<String>,
    pub depth_slice: Option<u32>,
}

impl SelectionView {
    pub fn new(selection: Selection) -> Self {
        let aspect = selection.aspect.map(|aspect| match aspect {
            crate::adapter::AspectChoice::Aspect(aspect) => aspect.name().to_owned(),
            crate::adapter::AspectChoice::Recombined => "recombined".to_owned(),
        });
        Self {
            mip_level: selection.mip_level,
            array_layer: selection.array_layer,
            sample: selection.sample,
            aspect,
            depth_slice: selection.depth_slice,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct BufferStatisticsView {
    pub bytes: u64,
    pub nonzero: u64,
    pub min: Option<u8>,
    pub max: Option<u8>,
    pub mean: Option<f64>,
    pub distinct: u16,
}

impl From<BufferStatistics> for BufferStatisticsView {
    fn from(value: BufferStatistics) -> Self {
        Self {
            bytes: value.bytes,
            nonzero: value.nonzero,
            min: value.min,
            max: value.max,
            mean: value.mean,
            distinct: value.distinct,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct AnomalyRegionView {
    pub pixels: u64,
    pub bounds: Option<([u32; 3], [u32; 3])>,
    pub first: Option<[u32; 3]>,
}

impl From<godray_image::AnomalyRegion> for AnomalyRegionView {
    fn from(value: godray_image::AnomalyRegion) -> Self {
        Self {
            pixels: value.pixels,
            bounds: value.bounds,
            first: value.first,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ImageAnomaliesView {
    pub nan: AnomalyRegionView,
    pub positive_infinity: AnomalyRegionView,
    pub negative_infinity: AnomalyRegionView,
    pub negative: AnomalyRegionView,
    pub above_one: AnomalyRegionView,
}

impl From<godray_image::ImageAnomalies> for ImageAnomaliesView {
    fn from(value: godray_image::ImageAnomalies) -> Self {
        Self {
            nan: value.nan.into(),
            positive_infinity: value.positive_infinity.into(),
            negative_infinity: value.negative_infinity.into(),
            negative: value.negative.into(),
            above_one: value.above_one.into(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ChannelStatisticsView {
    pub name: String,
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
    pub histogram: Vec<u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ImageStatisticsView {
    pub format: String,
    pub aspect: String,
    pub extent: [u32; 3],
    pub pixels: u64,
    pub nonzero_pixels: u64,
    pub bounds: Option<([u32; 3], [u32; 3])>,
    pub anomalies: ImageAnomaliesView,
    pub channels: Vec<ChannelStatisticsView>,
}

impl From<godray_image::ImageStatistics> for ImageStatisticsView {
    fn from(value: godray_image::ImageStatistics) -> Self {
        Self {
            format: value.format.bare_name().to_owned(),
            aspect: value.aspect.name().to_owned(),
            extent: value.extent,
            pixels: value.pixels,
            nonzero_pixels: value.nonzero_pixels,
            bounds: value.bounds,
            anomalies: value.anomalies.into(),
            channels: value
                .channels
                .into_iter()
                .map(|channel| ChannelStatisticsView {
                    name: channel.name.to_owned(),
                    finite: channel.finite,
                    nonzero: channel.nonzero,
                    nan: channel.nan,
                    positive_infinity: channel.positive_infinity,
                    negative_infinity: channel.negative_infinity,
                    min: channel.min,
                    max: channel.max,
                    mean: channel.mean,
                    min_position: channel.min_position,
                    max_position: channel.max_position,
                    below_zero: channel.below_zero,
                    above_one: channel.above_one,
                    histogram: channel.histogram.to_vec(),
                })
                .collect(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct StatisticsView {
    pub frame: u32,
    pub resource: u32,
    pub kind: String,
    pub name: String,
    pub stage: &'static str,
    pub event: Option<u32>,
    pub selection: SelectionView,
    pub buffer: Option<BufferStatisticsView>,
    pub image: Option<ImageStatisticsView>,
}

impl StatisticsView {
    pub fn new(frame: u32, statistics: &Statistics) -> Self {
        let (buffer, image) = match &statistics.data {
            StatisticsData::Buffer(buffer) => (Some((*buffer).into()), None),
            StatisticsData::Image(image) => (None, Some((**image).clone().into())),
        };
        Self {
            frame,
            resource: statistics.resource.raw(),
            kind: statistics.kind.clone(),
            name: statistics.name.clone(),
            stage: statistics.stage.name(),
            event: statistics.event,
            selection: SelectionView::new(statistics.selection),
            buffer,
            image,
        }
    }
}
