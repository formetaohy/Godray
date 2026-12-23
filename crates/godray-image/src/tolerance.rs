use crate::slice::ImageSlice;
use crate::{ImageCompareOptions, ImageDifferenceRecord, ImageView, SliceRange};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ByteDifference {
    pub differing: u64,
    pub max_difference: u8,
    pub first_difference: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ToleranceApply {
    pub unresolved: ByteDifference,
    pub tolerated: u64,
}

#[derive(Clone, Debug, Default)]
pub struct ImageTolerance {
    pub images: Vec<ImageDifferenceRecord>,
    pub tolerated: u64,
    pub ranges: Vec<SliceRange>,
}

impl ImageTolerance {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(
        &mut self,
        record: ImageDifferenceRecord,
        raw_differing: u64,
        options: ImageCompareOptions,
    ) {
        self.push(record, raw_differing, None, options);
    }

    fn push(
        &mut self,
        record: ImageDifferenceRecord,
        raw_differing: u64,
        range: Option<SliceRange>,
        options: ImageCompareOptions,
    ) {
        if options != ImageCompareOptions::default() && record.difference.within_tolerance {
            self.tolerated = self.tolerated.saturating_add(raw_differing);
            if let Some(range) = range {
                self.ranges.push(range);
            }
        }
        self.images.push(record);
    }

    pub fn settle(&self, expected: &[u8], actual: &[u8], raw: ByteDifference) -> ToleranceApply {
        if self.ranges.is_empty() {
            let tolerated = self.tolerated.min(raw.differing);
            let differing = raw.differing.saturating_sub(tolerated);
            let unresolved = if differing == 0 {
                ByteDifference::default()
            } else {
                ByteDifference { differing, ..raw }
            };
            return ToleranceApply {
                unresolved,
                tolerated,
            };
        }
        let unresolved = difference_excluding(expected, actual, &self.ranges);
        ToleranceApply {
            tolerated: raw.differing.saturating_sub(unresolved.differing),
            unresolved,
        }
    }
}

fn count_differing(left: &[u8], right: &[u8]) -> u64 {
    let common = left.len().min(right.len());
    let mut differing = left[..common]
        .iter()
        .zip(right[..common].iter())
        .filter(|(left, right)| left != right)
        .count() as u64;
    differing += left.len().abs_diff(right.len()) as u64;
    differing
}

fn slice_difference(
    left: &ImageSlice<'_>,
    right: &ImageSlice<'_>,
    expected: &[u8],
    actual: &[u8],
) -> (u64, Option<SliceRange>) {
    if let (Some(left_range), Some(right_range)) = (left.source, right.source)
        && left_range == right_range
        && left_range.end() <= expected.len() as u64
        && right_range.end() <= actual.len() as u64
    {
        let start = left_range.offset as usize;
        let end = left_range.end() as usize;
        return (
            count_differing(&expected[start..end], &actual[start..end]),
            Some(left_range),
        );
    }
    (count_differing(left.data.bytes(), right.data.bytes()), None)
}

pub fn compare_resource_slices(
    resource: u32,
    expected: &[u8],
    actual: &[u8],
    left: &[ImageSlice<'_>],
    right: &[ImageSlice<'_>],
    options: ImageCompareOptions,
) -> Result<ImageTolerance, String> {
    if left.is_empty() || left.len() != right.len() {
        return Err("image slice count does not match".to_owned());
    }
    let mut result = ImageTolerance::new();
    for (left_slice, right_slice) in left.iter().zip(right.iter()) {
        if left_slice.aspect != right_slice.aspect
            || left_slice.mip_level != right_slice.mip_level
            || left_slice.array_layer != right_slice.array_layer
            || left_slice.sample != right_slice.sample
            || left_slice.format != right_slice.format
            || left_slice.extent != right_slice.extent
            || left_slice.row_pitch != right_slice.row_pitch
        {
            return Err("image slice metadata does not match".to_owned());
        }
        let left_view = ImageView::new(
            left_slice.format,
            left_slice.aspect,
            left_slice.extent,
            left_slice.row_pitch,
            left_slice.data.bytes(),
        )
        .map_err(|error| error.to_string())?;
        let right_view = ImageView::new(
            right_slice.format,
            right_slice.aspect,
            right_slice.extent,
            right_slice.row_pitch,
            right_slice.data.bytes(),
        )
        .map_err(|error| error.to_string())?;
        let difference = crate::compare_images(&left_view, &right_view, options)
            .map_err(|error| error.to_string())?;
        let record = ImageDifferenceRecord {
            resource,
            aspect: left_slice.aspect,
            mip_level: left_slice.mip_level,
            array_layer: left_slice.array_layer,
            sample: left_slice.sample,
            difference,
        };
        let (raw_differing, range) = slice_difference(left_slice, right_slice, expected, actual);
        result.push(record, raw_differing, range, options);
    }
    Ok(result)
}

fn compare_segment(
    expected: &[u8],
    actual: &[u8],
    start: usize,
    end: usize,
    result: &mut ByteDifference,
) {
    for index in start..end {
        let left = expected[index];
        let right = actual[index];
        if left != right {
            result.differing += 1;
            result.max_difference = result.max_difference.max(left.abs_diff(right));
            if result.first_difference.is_none() {
                result.first_difference = Some(index as u64);
            }
        }
    }
}

pub fn difference_excluding(
    expected: &[u8],
    actual: &[u8],
    excluded: &[SliceRange],
) -> ByteDifference {
    let common = expected.len().min(actual.len());
    let mut ranges: Vec<(usize, usize)> = excluded
        .iter()
        .filter_map(|range| {
            let start = usize::try_from(range.offset).ok()?.min(common);
            let end = usize::try_from(range.end()).ok()?.min(common);
            (start < end).then_some((start, end))
        })
        .collect();
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    let mut result = ByteDifference::default();
    let mut cursor = 0usize;
    for (start, end) in merged {
        if start > cursor {
            compare_segment(expected, actual, cursor, start, &mut result);
        }
        cursor = cursor.max(end);
    }
    if cursor < common {
        compare_segment(expected, actual, cursor, common, &mut result);
    }
    if actual.len() < expected.len() {
        result.differing += (expected.len() - actual.len()) as u64;
        if result.first_difference.is_none() {
            result.first_difference = Some(actual.len() as u64);
        }
    } else if actual.len() > expected.len() {
        result.differing += (actual.len() - expected.len()) as u64;
        if result.first_difference.is_none() {
            result.first_difference = Some(expected.len() as u64);
        }
    }
    result
}
