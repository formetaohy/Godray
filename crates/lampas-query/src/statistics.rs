use lampas_core::ObjectId;
use lampas_image::{ImageAspect, ImageStatistics};
use lampas_model::ContentStage;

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
    Image(ImageStatistics),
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
}

impl Statistics {
    pub fn image_aspect(&self) -> Option<ImageAspect> {
        match &self.data {
            StatisticsData::Buffer(_) => None,
            StatisticsData::Image(image) => Some(image.aspect),
        }
    }
}
