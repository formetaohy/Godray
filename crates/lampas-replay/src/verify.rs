use std::collections::VecDeque;

use ash::vk;
use lampas_core::ObjectId;
use lampas_frame::{Capture, ResourceSpan, UnorderedSpan};
use lampas_image::{
    ImageAspect, ImageCompareOptions, ImageDifferenceRecord, ImageView, PixelFormat,
};
use lampas_model::vulkan::{Content, ContentLayer, ContentSnapshot, SubresourceRange};

use crate::context::{Context, image_layout};
use crate::error::{Error, check};
use crate::object::Scene;
use crate::patch::Span;
use crate::replay::{barrier, subresource_range};
use crate::transfer::{Garbage, Lease, Transfer};

#[derive(Clone, Copy, Debug)]
pub struct Difference {
    pub resource: ObjectId,
    pub differing: u64,
    pub compared: u64,
    pub max_difference: u8,
    pub first_difference: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    Relocated,
    Nondeterministic,
    Unordered,
    Unproven,
}

impl Skip {
    const fn rank(self) -> u8 {
        match self {
            Self::Relocated => 0,
            Self::Nondeterministic => 1,
            Self::Unordered => 2,
            Self::Unproven => 3,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Totals {
    pub compared: u64,
    pub differing: u64,
    pub tolerated: u64,
    pub images: Vec<ImageDifferenceRecord>,
    pub unreadable: u64,
    pub unverified: u64,
    pub unproven: u64,
    pub discarded: u64,
    pub relocated: u64,
    pub nondeterministic: u64,
    pub unordered_bytes: u64,
    pub uncovered: usize,
    pub uncovered_bytes: u64,
    pub uncaptured: usize,
    pub uncaptured_bytes: u64,
    pub end_only: usize,
    pub end_only_bytes: u64,
    pub max_difference: u8,
    pub first_difference: Option<u64>,
    pub resources: usize,
    pub unordered: Vec<UnorderedSpan>,
    pub differences: Vec<Difference>,
}

impl Totals {
    pub fn add(&mut self, other: &Totals) {
        self.resources += other.resources;
        self.compared = self.compared.saturating_add(other.compared);
        self.differing = self.differing.saturating_add(other.differing);
        self.tolerated = self.tolerated.saturating_add(other.tolerated);
        self.images.extend(other.images.iter().cloned());
        self.unreadable = self.unreadable.saturating_add(other.unreadable);
        self.unverified = self.unverified.saturating_add(other.unverified);
        self.discarded = self.discarded.saturating_add(other.discarded);
        self.relocated = self.relocated.saturating_add(other.relocated);
        self.nondeterministic = self.nondeterministic.saturating_add(other.nondeterministic);
        self.unordered_bytes = self.unordered_bytes.saturating_add(other.unordered_bytes);
        self.uncovered += other.uncovered;
        self.uncovered_bytes = self.uncovered_bytes.saturating_add(other.uncovered_bytes);
        self.uncaptured += other.uncaptured;
        self.uncaptured_bytes = self.uncaptured_bytes.saturating_add(other.uncaptured_bytes);
        self.end_only += other.end_only;
        self.end_only_bytes = self.end_only_bytes.saturating_add(other.end_only_bytes);
        self.max_difference = self.max_difference.max(other.max_difference);
        if self.first_difference.is_none() {
            self.first_difference = other.first_difference;
        }
        for span in &other.unordered {
            if !self.unordered.contains(span) {
                self.unordered.push(*span);
            }
        }
        self.differences.extend(other.differences.iter().copied());
    }

    fn bytes(&mut self, base: u64, expected: &[u8], actual: &[u8]) {
        let expected_len = expected.len();
        let actual_len = actual.len();
        let shared = expected_len.min(actual_len);
        let mut differing = 0u64;
        let mut widest = 0u8;
        for (left, right) in expected[..shared].iter().zip(actual[..shared].iter()) {
            differing += u64::from(left != right);
            widest = widest.max(left.abs_diff(*right));
        }
        self.compared = self.compared.saturating_add(shared as u64);
        self.differing = self.differing.saturating_add(differing);
        self.max_difference = self.max_difference.max(widest);
        if differing > 0 && self.first_difference.is_none() {
            let first = expected[..shared]
                .iter()
                .zip(actual[..shared].iter())
                .position(|(left, right)| left != right)
                .unwrap_or(0);
            self.first_difference = Some(base.saturating_add(first as u64));
        }
        if actual_len < expected_len {
            let missing = (expected_len - actual_len) as u64;
            self.compared = self.compared.saturating_add(missing);
            self.differing = self.differing.saturating_add(missing);
            if self.first_difference.is_none() {
                self.first_difference = Some(base.saturating_add(actual_len as u64));
            }
        }
    }

    fn excluded_bytes(&mut self, base: u64, expected: &[u8], actual: &[u8], skips: &[SkipSpan]) {
        if skips.is_empty() {
            self.bytes(base, expected, actual);
            return;
        }
        let limit = expected.len().min(actual.len()) as u64;
        let mut index = 0u64;
        for span in skips {
            let start = span.offset.max(index);
            let end = span.offset.saturating_add(span.width).min(limit);
            if start >= end {
                continue;
            }
            self.bytes(
                base.saturating_add(index),
                &expected[index as usize..start as usize],
                &actual[index as usize..start as usize],
            );
            let width = end - start;
            match span.kind {
                Skip::Relocated => self.relocated = self.relocated.saturating_add(width),
                Skip::Nondeterministic => {
                    self.nondeterministic = self.nondeterministic.saturating_add(width);
                }
                Skip::Unordered => {
                    self.unordered_bytes = self.unordered_bytes.saturating_add(width);
                }
                Skip::Unproven => {
                    self.conditional_bytes(
                        &expected[start as usize..end as usize],
                        &actual[start as usize..end as usize],
                    );
                }
            }
            index = end;
        }
        if index < limit {
            self.bytes(
                base.saturating_add(index),
                &expected[index as usize..limit as usize],
                &actual[index as usize..limit as usize],
            );
        }
        if (actual.len() as u64) < expected.len() as u64 {
            self.bytes(
                base.saturating_add(actual.len() as u64),
                &expected[actual.len()..],
                &[],
            );
        }
    }

    fn conditional_bytes(&mut self, expected: &[u8], actual: &[u8]) {
        let shared = expected.len().min(actual.len());
        for (left, right) in expected[..shared].iter().zip(actual[..shared].iter()) {
            if left == right {
                self.compared = self.compared.saturating_add(1);
            } else {
                self.unproven = self.unproven.saturating_add(1);
            }
        }
        if actual.len() < expected.len() {
            self.unproven = self
                .unproven
                .saturating_add((expected.len() - actual.len()) as u64);
        }
    }

    fn unreadable(&mut self, bytes: u64) {
        self.unreadable = self.unreadable.saturating_add(bytes);
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SkipSpan {
    pub offset: u64,
    pub width: u64,
    pub kind: Skip,
}

const VERIFY_TILE: u32 = 16;

fn image_mip_extent(capture: &Capture, image: ObjectId, mip: u32) -> [u32; 3] {
    let extent = match capture.objects.get(image).map(|entry| &entry.object) {
        Some(lampas_model::vulkan::Object::Image(image)) => image.extent,
        _ => return [1, 1, 1],
    };
    let shift = mip.min(31);
    [
        (extent[0] >> shift).max(1),
        (extent[1] >> shift).max(1),
        (extent[2] >> shift).max(1),
    ]
}

fn mip_extents(extent: [u32; 3], mip: u32) -> [u32; 3] {
    let shift = mip.min(31);
    [
        (extent[0] >> shift).max(1),
        (extent[1] >> shift).max(1),
        (extent[2] >> shift).max(1),
    ]
}

fn verify_tile_extent(extent: [u32; 3]) -> [u32; 3] {
    [
        extent[0].div_ceil(VERIFY_TILE),
        extent[1].div_ceil(VERIFY_TILE),
        extent[2].div_ceil(VERIFY_TILE),
    ]
}

type ImageTileCoverage =
    std::collections::BTreeMap<(u32, u32, u32), std::collections::BTreeSet<(u32, u32, u32)>>;

#[derive(Clone, Debug, Default)]
pub struct Coverage {
    pub bytes: Vec<(u64, u64)>,
    pub subresources: Vec<(u32, u32, u32)>,
    image_tiles: ImageTileCoverage,
}

impl Coverage {
    fn cover_bytes(&mut self, offset: u64, size: u64) {
        self.bytes.push((offset, offset.saturating_add(size)));
    }

    fn cover_span(&mut self, capture: &Capture, resource: ObjectId, span: &ResourceSpan) {
        match span {
            ResourceSpan::Bytes { offset, size } => self.cover_bytes(*offset, *size),
            ResourceSpan::Subresource(range) => {
                for mip in range.base_mip_level
                    ..range
                        .base_mip_level
                        .saturating_add(range.level_count.max(1))
                {
                    for layer in range.base_array_layer
                        ..range
                            .base_array_layer
                            .saturating_add(range.layer_count.max(1))
                    {
                        let mut aspect = range.aspect;
                        while aspect != 0 {
                            let flag = aspect.isolate_lowest_one();
                            aspect &= aspect - 1;
                            self.subresources.push((flag, mip, layer));
                        }
                    }
                }
            }
            ResourceSpan::ImageRegion {
                range,
                offset,
                extent,
            } => {
                for mip in range.base_mip_level
                    ..range
                        .base_mip_level
                        .saturating_add(range.level_count.max(1))
                {
                    let dims = image_mip_extent(capture, resource, mip);
                    let tiles = verify_tile_extent(dims);
                    let start_x = (offset[0] / VERIFY_TILE).min(tiles[0]);
                    let end_x =
                        (offset[0].saturating_add(extent[0]).div_ceil(VERIFY_TILE)).min(tiles[0]);
                    let start_y = (offset[1] / VERIFY_TILE).min(tiles[1]);
                    let end_y =
                        (offset[1].saturating_add(extent[1]).div_ceil(VERIFY_TILE)).min(tiles[1]);
                    let start_z = (offset[2] / VERIFY_TILE).min(tiles[2]);
                    let end_z =
                        (offset[2].saturating_add(extent[2]).div_ceil(VERIFY_TILE)).min(tiles[2]);
                    if start_x >= end_x || start_y >= end_y || start_z >= end_z {
                        continue;
                    }
                    for layer in range.base_array_layer
                        ..range
                            .base_array_layer
                            .saturating_add(range.layer_count.max(1))
                    {
                        let mut aspect = range.aspect;
                        while aspect != 0 {
                            let flag = aspect.isolate_lowest_one();
                            aspect &= aspect - 1;
                            let tiles_set = self.image_tiles.entry((flag, mip, layer)).or_default();
                            for z in start_z..end_z {
                                for y in start_y..end_y {
                                    for x in start_x..end_x {
                                        tiles_set.insert((x, y, z));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            ResourceSpan::Whole => {}
        }
    }

    fn bytes_covered(&self, offset: u64, size: u64) -> Vec<(u64, u64)> {
        let end = offset.saturating_add(size);
        let mut spans: Vec<(u64, u64)> = self
            .bytes
            .iter()
            .filter(|(start, last)| *start < end && *last > offset)
            .map(|(start, last)| ((*start).max(offset), (*last).min(end)))
            .collect();
        spans.sort_unstable();
        spans.dedup();
        spans
    }

    fn covers_subresource(
        &self,
        aspect: u32,
        mip_level: u32,
        array_layer: u32,
        extent: [u32; 3],
    ) -> bool {
        if self
            .subresources
            .iter()
            .any(|(flag, mip, layer)| *flag == aspect && *mip == mip_level && *layer == array_layer)
        {
            return true;
        }
        let Some(tiles) = self.image_tiles.get(&(aspect, mip_level, array_layer)) else {
            return false;
        };
        let dims = mip_extents(extent, mip_level);
        let tile_dims = verify_tile_extent(dims);
        let expected = u64::from(tile_dims[0])
            .saturating_mul(u64::from(tile_dims[1]))
            .saturating_mul(u64::from(tile_dims[2]));
        tiles.len() as u64 >= expected
    }
}

fn resolve_covers(
    capture: &Capture,
    image: ObjectId,
    subresource: SubresourceRange,
    render_area: [u32; 4],
) -> bool {
    if image.is_none() || render_area[0] != 0 || render_area[1] != 0 {
        return false;
    }
    let Some(entry) = capture.objects.get(image) else {
        return false;
    };
    let lampas_model::vulkan::Object::Image(target) = &entry.object else {
        return false;
    };
    let extent = PixelFormat::from_vulkan_raw(target.effective_format()).map_or_else(
        || lampas_image::mip_extent(target.extent, subresource.base_mip_level),
        |format| format.level_extent(target.extent, subresource.base_mip_level),
    );
    render_area[2] >= extent[0].max(1) && render_area[3] >= extent[1].max(1)
}

fn cover_resolve(
    capture: &Capture,
    attachment: &lampas_frame::EventAttachment,
    render_area: [u32; 4],
    coverage: &mut Coverage,
) {
    let (Some(image), Some(subresource), Some(mode)) = (
        attachment.resolve,
        attachment.resolve_subresource,
        attachment.resolve_mode,
    ) else {
        return;
    };
    if mode == 0 || !resolve_covers(capture, image, subresource, render_area) {
        return;
    }
    let mut aspects = subresource.aspect;
    while aspects != 0 {
        let flag = aspects.isolate_lowest_one();
        aspects &= aspects - 1;
        for mip in subresource.base_mip_level
            ..subresource
                .base_mip_level
                .saturating_add(subresource.level_count.max(1))
        {
            for layer in subresource.base_array_layer
                ..subresource
                    .base_array_layer
                    .saturating_add(subresource.layer_count.max(1))
            {
                coverage.subresources.push((flag, mip, layer));
            }
        }
    }
}

pub fn write_coverage(
    frame: &lampas_frame::Frame,
    capture: &Capture,
) -> std::collections::BTreeMap<ObjectId, Coverage> {
    let mut coverage: std::collections::BTreeMap<ObjectId, Coverage> =
        std::collections::BTreeMap::new();
    for event in &frame.events {
        match event.kind {
            lampas_frame::EventKind::Copy
            | lampas_frame::EventKind::Clear
            | lampas_frame::EventKind::Video
            | lampas_frame::EventKind::HostWrite
            | lampas_frame::EventKind::HostImage => {
                for edge in &event.edges {
                    if !edge.access.writes() {
                        continue;
                    }
                    coverage.entry(edge.resource).or_default().cover_span(
                        capture,
                        edge.resource,
                        &edge.span,
                    );
                }
            }
            lampas_frame::EventKind::Dispatch
                if event
                    .optical_flow_regions
                    .as_ref()
                    .is_some_and(Vec::is_empty) =>
            {
                for edge in &event.edges {
                    if !edge.access.writes() {
                        continue;
                    }
                    coverage.entry(edge.resource).or_default().cover_span(
                        capture,
                        edge.resource,
                        &edge.span,
                    );
                }
            }
            lampas_frame::EventKind::Pass => {
                for attachment in &event.attachments {
                    if attachment.image.is_none() {
                        continue;
                    }
                    if let Some(resolve) = attachment.resolve.filter(|id| !id.is_none()) {
                        let entry = coverage.entry(resolve).or_default();
                        cover_resolve(capture, attachment, event.render_area, entry);
                    }
                    let Some(subresource) = attachment.subresource else {
                        continue;
                    };
                    let mut aspects = subresource.aspect;
                    while aspects != 0 {
                        let flag = aspects.isolate_lowest_one();
                        aspects &= aspects - 1;
                        let clear = if flag == lampas_model::vulkan::layout::ASPECT_STENCIL {
                            attachment.stencil_load_op == 1
                        } else {
                            attachment.load_op == 1
                        };
                        if !clear {
                            continue;
                        }
                        for mip in subresource.base_mip_level
                            ..subresource
                                .base_mip_level
                                .saturating_add(subresource.level_count.max(1))
                        {
                            for layer in subresource.base_array_layer
                                ..subresource
                                    .base_array_layer
                                    .saturating_add(subresource.layer_count.max(1))
                            {
                                coverage
                                    .entry(attachment.image)
                                    .or_default()
                                    .subresources
                                    .push((flag, mip, layer));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    coverage
}

fn skip_spans(
    relocated: &[Span],
    nondeterministic: &[Span],
    unordered: &[(u64, u64)],
) -> Vec<SkipSpan> {
    let mut spans: Vec<SkipSpan> = Vec::with_capacity(relocated.len() + nondeterministic.len());
    spans.extend(relocated.iter().map(|span| SkipSpan {
        offset: span.offset,
        width: span.width,
        kind: Skip::Relocated,
    }));
    spans.extend(nondeterministic.iter().map(|span| SkipSpan {
        offset: span.offset,
        width: span.width,
        kind: Skip::Nondeterministic,
    }));
    spans.extend(unordered.iter().map(|(start, end)| SkipSpan {
        offset: *start,
        width: end.saturating_sub(*start),
        kind: Skip::Unordered,
    }));
    spans.sort_unstable_by_key(|span| (span.offset, span.width));
    let mut merged: Vec<SkipSpan> = Vec::with_capacity(spans.len());
    for span in spans {
        match merged.last_mut() {
            Some(last) if span.offset < last.offset.saturating_add(last.width) => {
                let end = last
                    .offset
                    .saturating_add(last.width)
                    .max(span.offset + span.width);
                last.width = end - last.offset;
                if span.kind.rank() > last.kind.rank() {
                    last.kind = span.kind;
                }
            }
            _ => merged.push(span),
        }
    }
    merged
}

fn merge_ranges(ranges: &mut Vec<(u64, u64)>) {
    ranges.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::with_capacity(ranges.len());
    for &(start, end) in ranges.iter() {
        match merged.last_mut() {
            Some(last) if start <= last.1 => {
                last.1 = last.1.max(end);
            }
            _ => merged.push((start, end)),
        }
    }
    *ranges = merged;
}

fn buffer_exclusions(spans: &[ResourceSpan]) -> Vec<(u64, u64)> {
    let mut intervals = Vec::new();
    for span in spans {
        match span {
            ResourceSpan::Bytes { offset, size } => {
                if *size > 0 {
                    intervals.push((*offset, offset.saturating_add(*size)));
                }
            }
            ResourceSpan::Whole => intervals.push((0, u64::MAX)),
            ResourceSpan::Subresource(_) | ResourceSpan::ImageRegion { .. } => {}
        }
    }
    intervals
}

fn unordered_layer(spans: &[ResourceSpan], layer: &ContentLayer) -> bool {
    spans.iter().any(|span| match span {
        ResourceSpan::Whole => true,
        ResourceSpan::Subresource(range) | ResourceSpan::ImageRegion { range, .. } => range.covers(
            lampas_model::vulkan::layout::aspect_flag(layer.aspect),
            layer.mip_level,
            layer.array_layer,
        ),
        ResourceSpan::Bytes { .. } => false,
    })
}

struct LayerUnordered {
    whole: bool,
    skips: Vec<SkipSpan>,
}

fn image_layer_unordered(
    format: PixelFormat,
    extent: [u32; 3],
    layer: &ContentLayer,
    spans: &[ResourceSpan],
) -> LayerUnordered {
    let mut result = LayerUnordered {
        whole: false,
        skips: Vec::new(),
    };
    let Some(layout) = format.aspect_layout(layer.aspect) else {
        result.whole = unordered_layer(spans, layer);
        return result;
    };
    let flag = lampas_model::vulkan::layout::aspect_flag(layer.aspect);
    let geometry = layout.geometry(extent, layer.mip_level);
    let element_bytes = u64::from(layout.element_bytes.max(1));
    let element_width =
        (u64::from(geometry.row_bytes) / element_bytes).min(u64::from(u32::MAX)) as u32;
    let element_extent = [element_width, geometry.rows, geometry.slices];
    let subsample_x = layout.subsample_width.max(1);
    let subsample_y = layout.subsample_height.max(1);
    let element_depth = layout.element_depth.max(1);
    let row_pitch = u64::from(layer.row_pitch);
    let slice_stride = row_pitch.saturating_mul(u64::from(element_extent[1]));
    for span in spans {
        match span {
            ResourceSpan::Whole => {
                result.whole = true;
            }
            ResourceSpan::Subresource(range) => {
                if range.covers(flag, layer.mip_level, layer.array_layer) {
                    result.whole = true;
                }
            }
            ResourceSpan::ImageRegion {
                range,
                offset,
                extent: region_extent,
            } => {
                if !range.covers(flag, layer.mip_level, layer.array_layer) {
                    continue;
                }
                if layout.plane.is_some() || layer.aspect == ImageAspect::Stencil {
                    result.whole = true;
                    continue;
                }
                let x0 = (offset[0] / subsample_x).min(element_extent[0]);
                let x1 = offset[0]
                    .saturating_add(region_extent[0])
                    .div_ceil(subsample_x)
                    .min(element_extent[0]);
                let y0 = (offset[1] / subsample_y).min(element_extent[1]);
                let y1 = offset[1]
                    .saturating_add(region_extent[1])
                    .div_ceil(subsample_y)
                    .min(element_extent[1]);
                let z0 = (offset[2] / element_depth).min(element_extent[2]);
                let z1 = offset[2]
                    .saturating_add(region_extent[2])
                    .div_ceil(element_depth)
                    .min(element_extent[2]);
                if x0 >= x1 || y0 >= y1 || z0 >= z1 {
                    continue;
                }
                let row_width = u64::from(x1 - x0).saturating_mul(element_bytes);
                if x0 == 0 && x1 == element_extent[0] {
                    for z in z0..z1 {
                        let start = u64::from(z)
                            .saturating_mul(slice_stride)
                            .saturating_add(u64::from(y0).saturating_mul(row_pitch));
                        let width = u64::from(y1 - y0).saturating_mul(row_pitch);
                        if width > 0 {
                            result.skips.push(SkipSpan {
                                offset: start,
                                width,
                                kind: Skip::Unordered,
                            });
                        }
                    }
                } else {
                    for z in z0..z1 {
                        for y in y0..y1 {
                            let start = u64::from(z)
                                .saturating_mul(slice_stride)
                                .saturating_add(u64::from(y).saturating_mul(row_pitch))
                                .saturating_add(u64::from(x0).saturating_mul(element_bytes));
                            result.skips.push(SkipSpan {
                                offset: start,
                                width: row_width,
                                kind: Skip::Unordered,
                            });
                        }
                    }
                }
            }
            ResourceSpan::Bytes { .. } => {}
        }
    }
    result
}

const SAMPLE_ALIGNMENT: u64 = 16;
const RING_CHUNK_BYTES: u64 = 64 << 20;

fn align(value: u64) -> u64 {
    value.div_ceil(SAMPLE_ALIGNMENT) * SAMPLE_ALIGNMENT
}

fn read_layout(aspect: ImageAspect) -> vk::ImageLayout {
    if aspect == ImageAspect::Color {
        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL
    } else {
        vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL
    }
}

struct Extraction {
    extractor: lampas_multisample::Extractor,
}

impl Extraction {
    fn create(device: &ash::Device) -> Result<Self, Error> {
        let extractor = lampas_multisample::Extractor::create(device)
            .map_err(|error| Error::MultisampleRestore(error.to_string()))?;
        Ok(Self { extractor })
    }

    fn create_pool(device: &ash::Device, sets: u32) -> Result<vk::DescriptorPool, Error> {
        let count = sets.max(1);
        let sizes = [
            vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::SAMPLED_IMAGE)
                .descriptor_count(count),
            vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::STORAGE_BUFFER)
                .descriptor_count(count),
        ];
        let info = vk::DescriptorPoolCreateInfo::default()
            .max_sets(count)
            .pool_sizes(&sizes);
        check("vkCreateDescriptorPool", unsafe {
            device.create_descriptor_pool(&info, None)
        })
    }
}

enum CopyKind {
    Buffer {
        source: vk::Buffer,
    },
    Memory {
        memory: ObjectId,
        handle: vk::DeviceMemory,
        allocation: u64,
        offset: u64,
        external_handle_types: u32,
    },
    Image {
        image: vk::Image,
        aspect: ImageAspect,
        mip_level: u32,
        array_layer: u32,
        extent: [u32; 3],
        row_length: u32,
        transitions: Vec<(SubresourceRange, vk::ImageLayout)>,
    },
    Extraction {
        image: vk::Image,
        aspect: ImageAspect,
        mip_level: u32,
        array_layer: u32,
        sample: u32,
        view_format: u32,
        packing: lampas_multisample::SamplePacking,
        extent: [u32; 2],
        transitions: Vec<(SubresourceRange, vk::ImageLayout, vk::ImageLayout)>,
    },
}

enum Expected<'a> {
    Borrowed(&'a [u8]),
    Owned(Vec<u8>),
}

impl Expected<'_> {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Borrowed(bytes) => bytes,
            Self::Owned(bytes) => bytes,
        }
    }
}

struct ImageCompareMeta {
    format: PixelFormat,
    aspect: ImageAspect,
    extent: [u32; 3],
    mip_level: u32,
    array_layer: u32,
    sample: u32,
    row_pitch: u32,
}

struct Compare<'a> {
    base: u64,
    expected: Expected<'a>,
    skips: Vec<SkipSpan>,
    image: Option<ImageCompareMeta>,
}

struct Item<'a> {
    read: usize,
    copy: Option<(CopyKind, u64)>,
    splittable: bool,
    compare: Compare<'a>,
}

struct Read {
    resource: ObjectId,
    size: u64,
    result: Vec<u8>,
}

struct Piece {
    read: usize,
    result_offset: u64,
    size: u64,
    source: PieceSource,
}

enum PieceSource {
    Buffer {
        source: vk::Buffer,
        offset: u64,
    },
    Memory {
        memory: ObjectId,
        handle: vk::DeviceMemory,
        allocation: u64,
        offset: u64,
        external_handle_types: u32,
    },
}

struct Pending {
    value: u64,
    pieces: Vec<(Piece, u64)>,
    items: Vec<(u64, usize)>,
}

struct ResourceWork {
    id: ObjectId,
    totals: Totals,
    reads: Vec<usize>,
}

struct Planner<'s, 'a> {
    scene: &'s Scene,
    items: Vec<Item<'a>>,
    reads: Vec<Read>,
}

impl<'s, 'a> Planner<'s, 'a> {
    fn push(&mut self, resource: ObjectId, copy: Option<(CopyKind, u64)>, compare: Compare<'a>) {
        let index = self.reads.len();
        let size = copy.as_ref().map_or(0, |(_, size)| *size);
        self.reads.push(Read {
            resource,
            size,
            result: Vec::new(),
        });
        let splittable = matches!(
            copy.as_ref().map(|(kind, _)| kind),
            Some(CopyKind::Buffer { .. } | CopyKind::Memory { .. })
        );
        self.items.push(Item {
            read: index,
            copy,
            splittable,
            compare,
        });
    }

    fn buffer(
        &mut self,
        id: ObjectId,
        expected: &'a [u8],
        skips: Vec<SkipSpan>,
    ) -> Result<(), Error> {
        let copy = match expected.is_empty() {
            true => None,
            false => {
                let source = self.scene.buffer(id)?;
                Some((CopyKind::Buffer { source }, expected.len() as u64))
            }
        };
        self.push(
            id,
            copy,
            Compare {
                base: 0,
                expected: Expected::Borrowed(expected),
                skips,
                image: None,
            },
        );
        Ok(())
    }

    fn memory(
        &mut self,
        id: ObjectId,
        offset: u64,
        expected: Vec<u8>,
        skips: Vec<SkipSpan>,
    ) -> Result<(), Error> {
        let size = expected.len() as u64;
        let copy = match expected.is_empty() {
            true => None,
            false => {
                let handle = self.scene.memory(id)?;
                let allocation = self.scene.memory_size(id)?;
                let external_handle_types = self.scene.memory_external_handle_types(id)?;
                Some((
                    CopyKind::Memory {
                        memory: id,
                        handle,
                        allocation,
                        offset,
                        external_handle_types,
                    },
                    size,
                ))
            }
        };
        self.push(
            id,
            copy,
            Compare {
                base: offset,
                expected: Expected::Owned(expected),
                skips,
                image: None,
            },
        );
        Ok(())
    }

    fn image(
        &mut self,
        id: ObjectId,
        layer: &'a ContentLayer,
        format: PixelFormat,
        extent: [u32; 3],
        skips: Vec<SkipSpan>,
    ) -> Result<(), Error> {
        let size = layer.data.len() as u64;
        if size == 0 {
            self.push(
                id,
                None,
                Compare {
                    base: 0,
                    expected: Expected::Borrowed(&layer.data),
                    skips,
                    image: None,
                },
            );
            return Ok(());
        }
        let no_skips = skips.is_empty();
        let layer_geometry = crate::content::layer_geometry(id, format, extent, layer)?;
        let geometry = layer_geometry.geometry;
        let padding = layer_padding_skips(layer_geometry);
        let skips = match padding.is_empty() {
            true => skips,
            false => combine_skips(&skips, padding),
        };
        let image = self.scene.image(id)?;
        let range = SubresourceRange {
            aspect: lampas_model::vulkan::layout::aspect_flag(layer.aspect),
            base_mip_level: layer.mip_level,
            level_count: 1,
            base_array_layer: layer.array_layer,
            layer_count: 1,
        };
        let transitions = self.scene.transitions(
            id,
            &range,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL.as_raw() as u32,
        )?;
        let mut merged: Vec<(SubresourceRange, vk::ImageLayout)> = Vec::new();
        for transition in lampas_model::vulkan::merge_depth_stencil(transitions) {
            let entry = (transition.range, image_layout(transition.from));
            if !merged.contains(&entry) {
                merged.push(entry);
            }
        }
        self.push(
            id,
            Some((
                CopyKind::Image {
                    image,
                    aspect: layer.aspect,
                    mip_level: layer.mip_level,
                    array_layer: layer.array_layer,
                    extent: geometry.copy_extent,
                    row_length: layer_geometry.row_length,
                    transitions: merged,
                },
                size,
            )),
            Compare {
                base: 0,
                expected: Expected::Borrowed(&layer.data),
                skips,
                image: no_skips.then_some(ImageCompareMeta {
                    format,
                    aspect: layer.aspect,
                    extent: format.level_extent(extent, layer.mip_level),
                    mip_level: layer.mip_level,
                    array_layer: layer.array_layer,
                    sample: layer.sample,
                    row_pitch: layer.row_pitch,
                }),
            },
        );
        Ok(())
    }

    fn extraction(
        &mut self,
        id: ObjectId,
        layer: &'a ContentLayer,
        format: PixelFormat,
        extent: [u32; 3],
        skips: Vec<SkipSpan>,
    ) -> Result<(), Error> {
        let no_skips = skips.is_empty();
        let packing = lampas_multisample::SamplePacking::of(format, layer.aspect).ok_or(
            Error::UnreadableSample {
                id,
                format: format.name(),
                aspect: layer.aspect.name(),
            },
        )?;
        let mip = format.level_extent(extent, layer.mip_level);
        let size = packing.padded_plane_bytes(mip[0], mip[1]);
        if size == 0 {
            self.push(
                id,
                None,
                Compare {
                    base: 0,
                    expected: Expected::Borrowed(&layer.data),
                    skips,
                    image: None,
                },
            );
            return Ok(());
        }
        let view_format =
            lampas_multisample::sample_view_format(format, layer.aspect, format.vulkan_code())
                .ok_or(Error::UnreadableSample {
                    id,
                    format: format.name(),
                    aspect: layer.aspect.name(),
                })?;
        let image = self.scene.image(id)?;
        let range = SubresourceRange {
            aspect: lampas_model::vulkan::layout::aspect_flag(layer.aspect),
            base_mip_level: layer.mip_level,
            level_count: 1,
            base_array_layer: layer.array_layer,
            layer_count: 1,
        };
        let target = read_layout(layer.aspect);
        let mut transitions: Vec<(SubresourceRange, vk::ImageLayout, vk::ImageLayout)> = Vec::new();
        for transition in lampas_model::vulkan::merge_depth_stencil(self.scene.transitions(
            id,
            &range,
            target.as_raw() as u32,
        )?) {
            let entry = (transition.range, image_layout(transition.from), target);
            if !transitions.contains(&entry) {
                transitions.push(entry);
            }
        }
        self.push(
            id,
            Some((
                CopyKind::Extraction {
                    image,
                    aspect: layer.aspect,
                    mip_level: layer.mip_level,
                    array_layer: layer.array_layer,
                    sample: layer.sample,
                    view_format,
                    packing,
                    extent: [mip[0], mip[1]],
                    transitions,
                },
                size,
            )),
            Compare {
                base: 0,
                expected: Expected::Borrowed(&layer.data),
                skips,
                image: no_skips.then_some(ImageCompareMeta {
                    format,
                    aspect: layer.aspect,
                    extent: format.level_extent(extent, layer.mip_level),
                    mip_level: layer.mip_level,
                    array_layer: layer.array_layer,
                    sample: layer.sample,
                    row_pitch: layer.row_pitch,
                }),
            },
        );
        Ok(())
    }
}

fn record_piece(
    device: &ash::Device,
    lease: &mut Lease<'_>,
    piece: &Piece,
    destination: u64,
) -> Result<(), Error> {
    match &piece.source {
        PieceSource::Buffer { source, offset } => {
            let region = vk::BufferCopy::default()
                .src_offset(*offset)
                .dst_offset(destination)
                .size(piece.size);
            unsafe {
                device.cmd_copy_buffer(lease.command(), *source, lease.buffer(), &[region]);
            }
        }
        PieceSource::Memory {
            memory,
            handle,
            allocation,
            offset,
            external_handle_types,
        } => {
            let (alias, pad) = crate::content::bind_alias(
                device,
                *memory,
                *handle,
                *offset,
                piece.size,
                *allocation,
                vk::BufferUsageFlags::TRANSFER_SRC,
                *external_handle_types,
            )?;
            lease.defer(Garbage::Buffer(alias));
            let region = vk::BufferCopy::default()
                .src_offset(pad)
                .dst_offset(destination)
                .size(piece.size);
            unsafe {
                device.cmd_copy_buffer(lease.command(), alias, lease.buffer(), &[region]);
            }
        }
    }
    Ok(())
}

fn record_extraction(
    device: &ash::Device,
    lease: &mut Lease<'_>,
    extraction: &Extraction,
    pool: vk::DescriptorPool,
    image: vk::Image,
    aspect: ImageAspect,
    mip_level: u32,
    array_layer: u32,
    sample: u32,
    view_format: u32,
    packing: lampas_multisample::SamplePacking,
    extent: [u32; 2],
    transitions: &[(SubresourceRange, vk::ImageLayout, vk::ImageLayout)],
    destination: u64,
) -> Result<(), Error> {
    let command = lease.command();
    for (range, current, target) in transitions {
        barrier(
            device,
            command,
            image,
            *current,
            *target,
            subresource_range(range),
            vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
            vk::AccessFlags::SHADER_READ,
        );
    }
    let view = check("vkCreateImageView", unsafe {
        device.create_image_view(
            &vk::ImageViewCreateInfo::default()
                .image(image)
                .view_type(vk::ImageViewType::TYPE_2D_ARRAY)
                .format(vk::Format::from_raw(view_format as i32))
                .subresource_range(
                    vk::ImageSubresourceRange::default()
                        .aspect_mask(vk::ImageAspectFlags::from_raw(
                            lampas_model::vulkan::layout::aspect_flag(aspect),
                        ))
                        .base_mip_level(mip_level)
                        .level_count(1)
                        .base_array_layer(array_layer)
                        .layer_count(1),
                ),
            None,
        )
    })?;
    lease.defer(Garbage::ImageView(view));
    let set_layouts = [extraction.extractor.set_layout()];
    let set = check("vkAllocateDescriptorSets", unsafe {
        device.allocate_descriptor_sets(
            &vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(pool)
                .set_layouts(&set_layouts),
        )
    })?[0];
    let mut image_info = vk::DescriptorImageInfo::default();
    let mut buffer_info = vk::DescriptorBufferInfo::default();
    let writes = lampas_multisample::extract_descriptor_writes(
        set,
        view,
        read_layout(aspect),
        lease.buffer(),
        &mut image_info,
        &mut buffer_info,
    );
    unsafe { device.update_descriptor_sets(&writes, &[]) };
    extraction
        .extractor
        .record(
            device,
            command,
            set,
            packing,
            [0, 0],
            extent[0],
            extent[1],
            sample,
            destination,
        )
        .map_err(|error| Error::MultisampleRestore(error.to_string()))?;
    let visible = vk::MemoryBarrier::default()
        .src_access_mask(vk::AccessFlags::SHADER_WRITE)
        .dst_access_mask(vk::AccessFlags::HOST_READ);
    unsafe {
        device.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::PipelineStageFlags::HOST,
            vk::DependencyFlags::empty(),
            &[visible],
            &[],
            &[],
        )
    };
    for (range, current, target) in transitions.iter().rev() {
        if *current == vk::ImageLayout::UNDEFINED {
            continue;
        }
        barrier(
            device,
            command,
            image,
            *target,
            *current,
            subresource_range(range),
            vk::AccessFlags::SHADER_READ,
            vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
        );
    }
    Ok(())
}

fn record_item(
    device: &ash::Device,
    lease: &mut Lease<'_>,
    extraction: Option<&Extraction>,
    pool: Option<vk::DescriptorPool>,
    item: &Item<'_>,
    destination: u64,
) -> Result<(), Error> {
    let Some((kind, _)) = &item.copy else {
        return Ok(());
    };
    match kind {
        CopyKind::Buffer { .. } | CopyKind::Memory { .. } => Ok(()),
        CopyKind::Image {
            image,
            aspect,
            mip_level,
            array_layer,
            extent,
            row_length,
            transitions,
        } => {
            let command = lease.command();
            for (range, current) in transitions {
                barrier(
                    device,
                    command,
                    *image,
                    *current,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    subresource_range(range),
                    vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                    vk::AccessFlags::TRANSFER_READ,
                );
            }
            let copy = vk::BufferImageCopy::default()
                .buffer_offset(destination)
                .buffer_row_length(*row_length)
                .buffer_image_height(0)
                .image_subresource(
                    vk::ImageSubresourceLayers::default()
                        .aspect_mask(vk::ImageAspectFlags::from_raw(
                            lampas_model::vulkan::layout::aspect_flag(*aspect),
                        ))
                        .mip_level(*mip_level)
                        .base_array_layer(*array_layer)
                        .layer_count(1),
                )
                .image_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
                .image_extent(vk::Extent3D {
                    width: extent[0],
                    height: extent[1],
                    depth: extent[2],
                });
            unsafe {
                device.cmd_copy_image_to_buffer(
                    command,
                    *image,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    lease.buffer(),
                    &[copy],
                );
            }
            for (range, current) in transitions.iter().rev() {
                if *current == vk::ImageLayout::UNDEFINED {
                    continue;
                }
                barrier(
                    device,
                    command,
                    *image,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    *current,
                    subresource_range(range),
                    vk::AccessFlags::TRANSFER_READ,
                    vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                );
            }
            Ok(())
        }
        CopyKind::Extraction {
            image,
            aspect,
            mip_level,
            array_layer,
            sample,
            view_format,
            packing,
            extent,
            transitions,
        } => {
            let extraction = extraction.expect("lampas extraction exists for an extraction item");
            let pool = pool.expect("lampas extraction pool exists for an extraction item");
            record_extraction(
                device,
                lease,
                extraction,
                pool,
                *image,
                *aspect,
                *mip_level,
                *array_layer,
                *sample,
                *view_format,
                *packing,
                *extent,
                transitions,
                destination,
            )
        }
    }
}

fn drain(transfer: &Transfer, pending: Pending, reads: &mut [Read]) -> Result<(), Error> {
    transfer.wait_value(pending.value)?;
    let base = transfer.mapped(pending.value);
    for (piece, destination) in pending.pieces {
        let read = &mut reads[piece.read];
        if read.result.len() != read.size as usize {
            read.result.resize(read.size as usize, 0);
        }
        unsafe {
            std::ptr::copy_nonoverlapping(
                base.add(destination as usize),
                read.result.as_mut_ptr().add(piece.result_offset as usize),
                piece.size as usize,
            );
        }
    }
    for (destination, index) in pending.items {
        let read = &mut reads[index];
        if read.result.len() != read.size as usize {
            read.result.resize(read.size as usize, 0);
        }
        unsafe {
            std::ptr::copy_nonoverlapping(
                base.add(destination as usize),
                read.result.as_mut_ptr(),
                read.size as usize,
            );
        }
    }
    Ok(())
}

struct BatchDriver<'a> {
    transfer: Transfer,
    pending: VecDeque<Pending>,
    extraction: Option<Extraction>,
    items: &'a [Item<'a>],
    cursor: u64,
    pieces: Vec<(Piece, u64)>,
    batch_items: Vec<(u64, usize, usize)>,
}

impl<'a> BatchDriver<'a> {
    fn create(
        context: &Context,
        capture: &Capture,
        frame: u32,
        items: &'a [Item<'a>],
        capacity: u64,
    ) -> Result<Self, Error> {
        let (queue, family) = context.upload_queue(capture, frame)?;
        let transfer = Transfer::create(
            context,
            queue,
            family,
            capacity,
            vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::STORAGE_BUFFER,
            false,
        )?;
        Ok(Self {
            transfer,
            pending: VecDeque::new(),
            extraction: None,
            items,
            cursor: 0,
            pieces: Vec::new(),
            batch_items: Vec::new(),
        })
    }

    fn submit_batch(&mut self, device: &ash::Device, reads: &mut [Read]) -> Result<(), Error> {
        if self.pieces.is_empty() && self.batch_items.is_empty() {
            return Ok(());
        }
        while let Some(entry) = self.pending.pop_front_if(|front| {
            self.transfer.slot_index_of(front.value) == self.transfer.next_slot_index()
        }) {
            drain(&self.transfer, entry, reads)?;
        }
        let mut lease = self.transfer.acquire()?;
        let extraction_items = self
            .batch_items
            .iter()
            .filter(|(_, _, index)| {
                matches!(
                    self.items[*index].copy.as_ref().map(|(kind, _)| kind),
                    Some(CopyKind::Extraction { .. })
                )
            })
            .count() as u32;
        let mut pool: Option<vk::DescriptorPool> = None;
        if extraction_items != 0 {
            if self.extraction.is_none() {
                self.extraction = Some(Extraction::create(device)?);
            }
            let created = Extraction::create_pool(device, extraction_items)?;
            lease.defer(Garbage::DescriptorPool(created));
            pool = Some(created);
        }
        for (piece, destination) in self.pieces.iter() {
            record_piece(device, &mut lease, piece, *destination)?;
        }
        for (destination, _, item_index) in self.batch_items.iter() {
            let item = &self.items[*item_index];
            record_item(
                device,
                &mut lease,
                self.extraction.as_ref(),
                pool,
                item,
                *destination,
            )?;
        }
        let value = lease.submit()?;
        self.pending.push_back(Pending {
            value,
            pieces: std::mem::take(&mut self.pieces),
            items: std::mem::take(&mut self.batch_items)
                .into_iter()
                .map(|(destination, read, _)| (destination, read))
                .collect(),
        });
        self.cursor = 0;
        Ok(())
    }

    fn finish(mut self, device: &ash::Device, reads: &mut [Read]) -> Result<(), Error> {
        self.transfer.wait_all()?;
        while let Some(entry) = self.pending.pop_front() {
            drain(&self.transfer, entry, reads)?;
        }
        if let Some(extraction) = self.extraction.take() {
            extraction.extractor.destroy(device);
        }
        Ok(())
    }
}

fn execute_readbacks(
    scene: &Scene,
    federation: &crate::federation::Federation,
    capture: &Capture,
    frame: u32,
    items: &[Item<'_>],
    reads: &mut [Read],
) -> Result<(), Error> {
    let mut realms: std::collections::BTreeMap<usize, Vec<usize>> =
        std::collections::BTreeMap::new();
    for (index, item) in items.iter().enumerate() {
        if item.copy.is_none() {
            continue;
        }
        realms
            .entry(scene.owner(reads[item.read].resource)?)
            .or_default()
            .push(index);
    }
    for (realm, indices) in realms {
        let context = federation.realm(realm);
        let device = &context.device;
        let mut total = 0u64;
        let mut largest = 0u64;
        for index in &indices {
            let item = &items[*index];
            let Some((_, size)) = &item.copy else {
                continue;
            };
            total = total.saturating_add(align(*size));
            if !item.splittable {
                largest = largest.max(align(*size));
            }
        }
        if total == 0 {
            continue;
        }
        let capacity = align(largest.max(total.min(RING_CHUNK_BYTES)).max(16));
        let mut driver = BatchDriver::create(context, capture, frame, items, capacity)?;
        let mut position = 0usize;
        let mut consumed = 0u64;
        while position < indices.len() {
            let index = indices[position];
            let item = &items[index];
            let (kind, size) = item
                .copy
                .as_ref()
                .expect("lampas batched readbacks always copy");
            let size = *size;
            let room = capacity - driver.cursor;
            if item.splittable {
                if room == 0 {
                    driver.submit_batch(device, reads)?;
                    continue;
                }
                let take = (size - consumed).min(room);
                let piece_source = match kind {
                    CopyKind::Buffer { source } => PieceSource::Buffer {
                        source: *source,
                        offset: consumed,
                    },
                    CopyKind::Memory {
                        memory,
                        handle,
                        allocation,
                        offset,
                        external_handle_types,
                    } => PieceSource::Memory {
                        memory: *memory,
                        handle: *handle,
                        allocation: *allocation,
                        offset: offset + consumed,
                        external_handle_types: *external_handle_types,
                    },
                    CopyKind::Image { .. } | CopyKind::Extraction { .. } => {
                        return Err(Error::UnsupportedCommand(
                            "an image or extraction readback is never splittable",
                        ));
                    }
                };
                driver.pieces.push((
                    Piece {
                        read: item.read,
                        result_offset: consumed,
                        size: take,
                        source: piece_source,
                    },
                    driver.cursor,
                ));
                consumed += take;
                driver.cursor = align(driver.cursor + take).min(capacity);
                if consumed == size {
                    position += 1;
                    consumed = 0;
                }
            } else {
                if align(size) > room {
                    driver.submit_batch(device, reads)?;
                    continue;
                }
                driver.batch_items.push((driver.cursor, item.read, index));
                driver.cursor = align(driver.cursor + size).min(capacity);
                position += 1;
            }
        }
        driver.submit_batch(device, reads)?;
        driver.finish(device, reads)?;
    }
    Ok(())
}

struct MemorySegment {
    offset: u64,
    data: Vec<u8>,
    source: usize,
    source_end: u64,
}

fn memory_final_segments(
    ranges: &[lampas_model::vulkan::MemoryContentRange],
) -> Vec<MemorySegment> {
    let mut boundaries: std::collections::BTreeSet<u64> = std::collections::BTreeSet::new();
    for range in ranges {
        if range.data.is_empty() {
            continue;
        }
        boundaries.insert(range.offset);
        boundaries.insert(range.offset.saturating_add(range.data.len() as u64));
    }
    let points: Vec<u64> = boundaries.iter().copied().collect();
    let mut segments: Vec<MemorySegment> = Vec::new();
    for pair in points.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if start >= end {
            continue;
        }
        let mut selected: Option<usize> = None;
        for (index, range) in ranges.iter().enumerate() {
            let range_end = range.offset.saturating_add(range.data.len() as u64);
            if range.offset <= start && end <= range_end {
                selected = Some(index);
            }
        }
        let Some(index) = selected else {
            continue;
        };
        let range = &ranges[index];
        let lower = usize::try_from(start - range.offset).unwrap_or(0);
        let upper = usize::try_from(end - range.offset).unwrap_or(0);
        if upper <= lower || upper > range.data.len() {
            continue;
        }
        let bytes = &range.data[lower..upper];
        let adjacent = segments.last().is_some_and(|last| {
            last.source == index
                && last.source_end == start
                && last.offset.saturating_add(last.data.len() as u64) == start
        });
        if adjacent && let Some(last) = segments.last_mut() {
            last.data.extend_from_slice(bytes);
            last.source_end = end;
            continue;
        }
        segments.push(MemorySegment {
            offset: start,
            data: bytes.to_vec(),
            source: index,
            source_end: end,
        });
    }
    segments
}

fn combine_skips(base: &[SkipSpan], extra: Vec<SkipSpan>) -> Vec<SkipSpan> {
    let mut spans: Vec<SkipSpan> = base.to_vec();
    spans.extend(extra);
    spans.sort_unstable_by_key(|span| (span.offset, span.width));
    let mut merged: Vec<SkipSpan> = Vec::with_capacity(spans.len());
    for span in spans {
        match merged.last_mut() {
            Some(last) if span.offset < last.offset.saturating_add(last.width) => {
                let end = last
                    .offset
                    .saturating_add(last.width)
                    .max(span.offset + span.width);
                last.width = end - last.offset;
                if span.kind.rank() > last.kind.rank() {
                    last.kind = span.kind;
                }
            }
            _ => merged.push(span),
        }
    }
    merged
}

fn layer_padding_skips(geometry: crate::content::LayerGeometry) -> Vec<SkipSpan> {
    let width = geometry
        .row_pitch
        .saturating_sub(geometry.geometry.row_bytes);
    if width == 0 {
        return Vec::new();
    }
    let rows = u64::from(geometry.geometry.rows);
    let slices = u64::from(geometry.geometry.slices);
    let pitch = u64::from(geometry.row_pitch);
    let row_bytes = u64::from(geometry.geometry.row_bytes);
    let width = u64::from(width);
    let mut spans = Vec::with_capacity((rows * slices) as usize);
    for slice in 0..slices {
        for row in 0..rows {
            spans.push(SkipSpan {
                offset: (slice * rows + row) * pitch + row_bytes,
                width,
                kind: Skip::Nondeterministic,
            });
        }
    }
    spans
}

fn unproven_gaps(coverage: &Coverage, size: u64) -> Vec<SkipSpan> {
    let mut gaps = Vec::new();
    let mut cursor = 0u64;
    for (start, end) in coverage.bytes_covered(0, size) {
        if start > cursor {
            gaps.push(SkipSpan {
                offset: cursor,
                width: start - cursor,
                kind: Skip::Unproven,
            });
        }
        cursor = cursor.max(end);
    }
    if cursor < size {
        gaps.push(SkipSpan {
            offset: cursor,
            width: size - cursor,
            kind: Skip::Unproven,
        });
    }
    gaps
}

fn plan_resource<'a>(
    planner: &mut Planner<'_, 'a>,
    id: ObjectId,
    expected: &'a Content,
    restored: Option<&'a Content>,
    discarded: &std::collections::BTreeSet<(ObjectId, lampas_image::ImageAspect, u32, u32)>,
    skips: &[SkipSpan],
    spans: &[ResourceSpan],
    coverage: Option<&Coverage>,
    no_start: bool,
    totals: &mut Totals,
    reads: &mut Vec<usize>,
) -> Result<(), Error> {
    match (expected, restored) {
        (Content::Buffer { data: after, .. }, restored) => {
            if let Some(Content::Buffer { data: before, .. }) = restored
                && before.len() != after.len()
            {
                totals.unreadable(after.len() as u64);
                return Ok(());
            }
            let combined = match (coverage, no_start) {
                (Some(coverage), _) => {
                    combine_skips(skips, unproven_gaps(coverage, after.len() as u64))
                }
                (None, true) => combine_skips(
                    skips,
                    vec![SkipSpan {
                        offset: 0,
                        width: after.len() as u64,
                        kind: Skip::Unproven,
                    }],
                ),
                (None, false) => skips.to_vec(),
            };
            let base = planner.items.len();
            planner.buffer(id, after, combined)?;
            reads.extend(base..planner.items.len());
        }
        (Content::Memory { ranges: after, .. }, _) => {
            for segment in memory_final_segments(after) {
                let base = planner.items.len();
                planner.memory(id, segment.offset, segment.data, skips.to_vec())?;
                reads.extend(base..planner.items.len());
            }
        }
        (
            Content::Image {
                format,
                extent,
                layers: after,
                samples,
                source_samples,
                ..
            },
            restored,
        ) => {
            let before = match restored {
                Some(Content::Image { layers, .. }) => Some(layers.as_slice()),
                _ => None,
            };
            if samples.stored_samples() > 1 || *source_samples > 1 {
                return plan_samples(
                    planner,
                    SamplePlan {
                        id,
                        format: *format,
                        extent: *extent,
                        before,
                        after,
                        samples: *samples,
                        source_samples: *source_samples,
                    },
                    discarded,
                    skips,
                    spans,
                    coverage,
                    no_start,
                    totals,
                    reads,
                );
            }
            for layer in after {
                let unordered = image_layer_unordered(*format, *extent, layer, spans);
                if unordered.whole {
                    totals.unordered_bytes = totals
                        .unordered_bytes
                        .saturating_add(layer.data.len() as u64);
                    continue;
                }
                if discarded.contains(&(id, layer.aspect, layer.mip_level, layer.array_layer)) {
                    totals.discarded = totals.discarded.saturating_add(layer.data.len() as u64);
                    continue;
                }
                let layer_skips = if no_start
                    && coverage.is_none_or(|coverage| {
                        !coverage.covers_subresource(
                            lampas_model::vulkan::layout::aspect_flag(layer.aspect),
                            layer.mip_level,
                            layer.array_layer,
                            *extent,
                        )
                    }) {
                    combine_skips(
                        skips,
                        vec![SkipSpan {
                            offset: 0,
                            width: layer.data.len() as u64,
                            kind: Skip::Unproven,
                        }],
                    )
                } else {
                    skips.to_vec()
                };
                let layer_skips = match unordered.skips.is_empty() {
                    true => layer_skips,
                    false => combine_skips(&layer_skips, unordered.skips),
                };
                let matching = before.is_none_or(|before| {
                    before.iter().any(|candidate| {
                        candidate.mip_level == layer.mip_level
                            && candidate.array_layer == layer.array_layer
                            && candidate.sample == layer.sample
                            && candidate.aspect == layer.aspect
                            && candidate.data.len() == layer.data.len()
                    })
                });
                if !matching {
                    totals.unreadable(layer.data.len() as u64);
                    continue;
                }
                let base = planner.items.len();
                planner.image(id, layer, *format, *extent, layer_skips)?;
                reads.extend(base..planner.items.len());
            }
        }
        (Content::Alias { .. }, _) => {
            unreachable!("content aliases resolve to their source before verification")
        }
        (Content::Sparse { .. }, _) => {
            unreachable!("sparse content materializes before verification")
        }
    }
    Ok(())
}

struct SamplePlan<'a> {
    id: ObjectId,
    format: PixelFormat,
    extent: [u32; 3],
    before: Option<&'a [ContentLayer]>,
    after: &'a [ContentLayer],
    samples: lampas_model::vulkan::ContentSamples,
    source_samples: u32,
}

fn plan_samples<'a>(
    planner: &mut Planner<'_, 'a>,
    request: SamplePlan<'a>,
    discarded: &std::collections::BTreeSet<(ObjectId, lampas_image::ImageAspect, u32, u32)>,
    skips: &[SkipSpan],
    spans: &[ResourceSpan],
    coverage: Option<&Coverage>,
    no_start: bool,
    totals: &mut Totals,
    reads: &mut Vec<usize>,
) -> Result<(), Error> {
    let SamplePlan {
        id,
        format,
        extent,
        before,
        after,
        samples,
        source_samples,
    } = request;
    let mut groups: std::collections::BTreeMap<(u32, u32, lampas_image::ImageAspect), u64> =
        std::collections::BTreeMap::new();
    for layer in after {
        groups
            .entry((layer.mip_level, layer.array_layer, layer.aspect))
            .or_insert(layer.data.len() as u64);
    }
    for layer in after {
        if unordered_layer(spans, layer) {
            totals.unordered_bytes = totals
                .unordered_bytes
                .saturating_add(layer.data.len() as u64);
            continue;
        }
        if discarded.contains(&(id, layer.aspect, layer.mip_level, layer.array_layer)) {
            totals.discarded = totals.discarded.saturating_add(layer.data.len() as u64);
            continue;
        }
        let layer_skips = if no_start
            && coverage.is_none_or(|coverage| {
                !coverage.covers_subresource(
                    lampas_model::vulkan::layout::aspect_flag(layer.aspect),
                    layer.mip_level,
                    layer.array_layer,
                    extent,
                )
            }) {
            combine_skips(
                skips,
                vec![SkipSpan {
                    offset: 0,
                    width: layer.data.len() as u64,
                    kind: Skip::Unproven,
                }],
            )
        } else {
            skips.to_vec()
        };
        let matching = before.is_none_or(|before| {
            before.iter().any(|candidate| {
                candidate.mip_level == layer.mip_level
                    && candidate.array_layer == layer.array_layer
                    && candidate.sample == layer.sample
                    && candidate.aspect == layer.aspect
                    && candidate.data.len() == layer.data.len()
            })
        });
        if !matching {
            totals.unreadable(layer.data.len() as u64);
            continue;
        }
        let base = planner.items.len();
        planner.extraction(id, layer, format, extent, layer_skips)?;
        reads.extend(base..planner.items.len());
    }
    let missing = source_samples.saturating_sub(samples.stored_samples());
    if missing != 0 {
        for len in groups.values() {
            totals.unverified = totals
                .unverified
                .saturating_add(len.saturating_mul(u64::from(missing)));
        }
    }
    Ok(())
}

fn compare_image_layer(
    resource: ObjectId,
    meta: &ImageCompareMeta,
    expected: &[u8],
    actual: &[u8],
    options: ImageCompareOptions,
) -> Option<ImageDifferenceRecord> {
    if expected.len() != actual.len() {
        return None;
    }
    let left = ImageView::new(
        meta.format,
        meta.aspect,
        meta.extent,
        meta.row_pitch,
        expected,
    )
    .ok()?;
    let right = ImageView::new(
        meta.format,
        meta.aspect,
        meta.extent,
        meta.row_pitch,
        actual,
    )
    .ok()?;
    let difference = lampas_image::compare_images(&left, &right, options).ok()?;
    Some(ImageDifferenceRecord {
        resource: resource.raw(),
        aspect: meta.aspect,
        mip_level: meta.mip_level,
        array_layer: meta.array_layer,
        sample: meta.sample,
        difference,
    })
}

pub fn run(
    scene: &Scene,
    federation: &crate::federation::Federation,
    capture: &Capture,
    frame: u32,
    model: &lampas_frame::Frame,
    unproven: &[UnorderedSpan],
    discarded: &std::collections::BTreeSet<(ObjectId, lampas_image::ImageAspect, u32, u32)>,
    relocated: &std::collections::BTreeMap<ObjectId, Vec<Span>>,
    nondeterministic: &std::collections::BTreeMap<ObjectId, Vec<Span>>,
    frame_resources: &std::collections::BTreeSet<ObjectId>,
    image_compare: Option<ImageCompareOptions>,
) -> Result<Totals, Error> {
    let context = federation.realm(0);
    let mut totals = Totals {
        unordered: unproven.to_vec(),
        ..Totals::default()
    };
    let mut spans: std::collections::BTreeMap<ObjectId, Vec<ResourceSpan>> =
        std::collections::BTreeMap::new();
    for span in unproven {
        spans.entry(span.resource).or_default().push(span.span);
    }
    let mut memory_unordered: std::collections::BTreeMap<ObjectId, Vec<(u64, u64)>> =
        std::collections::BTreeMap::new();
    for (resource, resource_spans) in &spans {
        if capture.sparse_images.contains_key(resource)
            && resource_spans
                .iter()
                .any(|span| matches!(span, ResourceSpan::Bytes { .. }))
        {
            crate::replay::trace(&format!(
                "resource #{resource} is a sparse image touched without any ordering the frame proves through host byte coordinates, so replay cannot map those bytes onto backing memory and leaves them out of the unordered accounting"
            ));
        }
        let segments = lampas_frame::unordered_memory_spans(
            capture,
            frame,
            *resource,
            resource_spans.as_slice(),
        );
        let mut by_memory: std::collections::BTreeMap<ObjectId, u64> =
            std::collections::BTreeMap::new();
        for &(memory, offset, size) in &segments {
            memory_unordered
                .entry(memory)
                .or_default()
                .push((offset, offset.saturating_add(size)));
            *by_memory.entry(memory).or_insert(0) += size;
        }
        for (memory, bytes) in by_memory {
            crate::replay::trace(&format!(
                "resource #{resource} is a sparse resource touched without any ordering the frame proves, so the unordered spans are mapped onto memory object #{memory} and {bytes} byte(s) are left out of the comparison"
            ));
        }
    }
    for segments in memory_unordered.values_mut() {
        merge_ranges(segments);
    }
    let mut opaque: std::collections::BTreeMap<ObjectId, Vec<Span>> = nondeterministic.clone();
    for entry in capture.objects.iter() {
        let (backing, offset, size) = match &entry.object {
            lampas_model::vulkan::Object::AccelerationStructure(object) => (
                object.backing.filter(|id| !id.is_none()),
                object.backing_offset,
                object.size,
            ),
            lampas_model::vulkan::Object::Micromap(object) => (
                object.backing.filter(|id| !id.is_none()),
                object.backing_offset,
                object.size,
            ),
            _ => continue,
        };
        if let Some(backing) = backing {
            opaque.entry(backing).or_default().push(Span {
                offset,
                width: size.max(1),
            });
        }
    }
    for builds in capture.micromap_builds.values() {
        for build in builds {
            if build.scratch.buffer.is_none() {
                continue;
            }
            opaque.entry(build.scratch.buffer).or_default().push(Span {
                offset: build.scratch.offset,
                width: u64::MAX,
            });
        }
    }
    for builds in capture.acceleration_builds.values() {
        for build in builds {
            if build.scratch.buffer.is_none() {
                continue;
            }
            let width = crate::replay::build_scratch_size(scene, context, capture, build)
                .unwrap_or(0)
                .max(1);
            opaque.entry(build.scratch.buffer).or_default().push(Span {
                offset: build.scratch.offset,
                width,
            });
        }
    }
    for layout in capture.indirect_acceleration_layouts.values() {
        for range in &layout.ranges {
            if !range.write || range.resource.is_none() {
                continue;
            }
            opaque.entry(range.resource).or_default().push(Span {
                offset: range.offset,
                width: if range.size == 0 {
                    u64::MAX
                } else {
                    range.size
                },
            });
        }
    }
    let nondeterministic = &opaque;
    let coverages = write_coverage(model, capture);
    let residency = lampas_frame::residency(capture, frame);
    let mut ids: std::collections::BTreeSet<ObjectId> = capture
        .contents
        .keys()
        .filter_map(|(content_frame, id)| (*content_frame == frame).then_some(*id))
        .collect();
    ids.extend(frame_resources.iter().copied());
    let empty: Vec<Span> = Vec::new();
    let none: Vec<ResourceSpan> = Vec::new();
    let mut gap_ranges: std::collections::BTreeSet<(ObjectId, u64, u64)> =
        std::collections::BTreeSet::new();
    let mut converted_contents: std::collections::BTreeMap<
        ObjectId,
        (Option<ContentSnapshot>, Option<ContentSnapshot>),
    > = std::collections::BTreeMap::new();
    for &id in &ids {
        if scene.emulated_image(id).is_none() {
            continue;
        }
        let Some(content) = capture.resource_content(frame, id) else {
            continue;
        };
        let start = content
            .start
            .as_ref()
            .filter(|snapshot| snapshot.is_complete())
            .map(|snapshot| scene.convert_content(id, snapshot))
            .transpose()?;
        let end = content
            .end
            .as_ref()
            .filter(|snapshot| snapshot.is_complete())
            .map(|snapshot| scene.convert_content(id, snapshot))
            .transpose()?;
        converted_contents.insert(id, (start, end));
    }
    let mut planner = Planner {
        scene,
        items: Vec::new(),
        reads: Vec::new(),
    };
    let mut works: Vec<ResourceWork> = Vec::new();
    for id in ids {
        if matches!(
            capture.objects.get(id).map(|entry| &entry.object),
            Some(lampas_model::vulkan::Object::AccelerationStructure(_))
        ) {
            continue;
        }
        let content = capture.resource_content(frame, id);
        let Some(content) = content else {
            if let Some(sparse) = residency.get(&id) {
                let mut gap_bytes: u64 = 0;
                for &(memory, offset, size) in &sparse.memory_ranges {
                    let backing = capture.resource_content(frame, memory);
                    let covered = backing.is_some_and(|backing| {
                        backing
                            .end
                            .as_ref()
                            .is_some_and(ContentSnapshot::is_complete)
                    });
                    if covered {
                        continue;
                    }
                    if !gap_ranges.insert((memory, offset, size)) {
                        continue;
                    }
                    gap_bytes = gap_bytes.saturating_add(size);
                }
                let compared_bytes = sparse.resident_bytes.saturating_sub(gap_bytes);
                if gap_bytes != 0 {
                    totals.uncaptured += 1;
                    totals.uncaptured_bytes = totals.uncaptured_bytes.saturating_add(gap_bytes);
                    crate::replay::trace(&format!(
                        "resource #{id} is a sparse resource whose bindings reach memory the capture holds no complete content for, so {gap_bytes} byte(s) cannot be compared"
                    ));
                } else if compared_bytes != 0 {
                    crate::replay::trace(&format!(
                        "resource #{id} is a sparse resource; its {compared_bytes} resident byte(s) are compared through the memory objects backing its bindings"
                    ));
                }
                continue;
            }
            if comparable_resource(capture, id) {
                totals.uncaptured += 1;
                totals.uncaptured_bytes = totals
                    .uncaptured_bytes
                    .saturating_add(resource_bytes(scene, capture, id));
                crate::replay::trace(&format!(
                    "resource #{id} is used by frame {frame} but the capture holds no content for it"
                ));
            }
            continue;
        };
        let converted = converted_contents.get(&id);
        let Some(expected) = converted
            .and_then(|(_, end)| end.as_ref())
            .or_else(|| content.at(lampas_model::vulkan::ContentStage::End))
        else {
            if capture.objects.get(id).is_some_and(|entry| entry.destroyed) {
                crate::replay::trace(&format!(
                    "resource #{id} was destroyed before the frame ended, so it holds no frame end state to compare"
                ));
                continue;
            }
            totals.uncovered += 1;
            totals.uncovered_bytes = totals
                .uncovered_bytes
                .saturating_add(content.start.as_ref().map_or(0, ContentSnapshot::byte_len));
            crate::replay::trace(&format!(
                "resource #{id} holds no frame end content, so replay cannot compare it"
            ));
            continue;
        };
        if !expected.is_complete() {
            totals.uncovered += 1;
            totals.uncovered_bytes = totals.uncovered_bytes.saturating_add(expected.byte_len());
            let reasons = expected
                .completeness
                .gaps
                .iter()
                .map(|gap| gap.describe())
                .collect::<Vec<_>>()
                .join("; ");
            crate::replay::trace(&format!(
                "resource #{id} holds incomplete frame end content because {reasons}, so replay cannot compare it"
            ));
            continue;
        }
        let restored = match converted.and_then(|(start, _)| start.as_ref()) {
            Some(start) => Some(&start.content),
            None => content
                .start
                .as_ref()
                .filter(|snapshot| snapshot.is_complete())
                .map(|snapshot| &snapshot.content),
        };
        let memory_backed = matches!(
            expected.content,
            lampas_model::vulkan::Content::Memory { .. }
        );
        if restored.is_none() && !memory_backed && !frame_resources.contains(&id) {
            totals.end_only += 1;
            totals.end_only_bytes = totals.end_only_bytes.saturating_add(expected.byte_len());
            crate::replay::trace(&format!(
                "resource #{id} holds no frame start content and the frame never uses it, so replay did not restore it and left it out of the comparison"
            ));
            continue;
        }
        let resource_spans = spans.get(&id).map_or(none.as_slice(), Vec::as_slice);
        if resource_spans
            .iter()
            .any(|span| matches!(span, ResourceSpan::Whole))
        {
            totals.unordered_bytes = totals.unordered_bytes.saturating_add(expected.byte_len());
            crate::replay::trace(&format!(
                "resource #{id} is touched without any ordering the frame proves, so replay left it out of the comparison"
            ));
            continue;
        }
        let restored_absent = restored.is_none() && !memory_backed;
        let proven_coverage = if restored_absent {
            coverages.get(&id)
        } else {
            None
        };
        let mut resource = Totals::default();
        let mut exclusions = buffer_exclusions(resource_spans);
        if let Some(segments) = memory_unordered.get(&id) {
            exclusions.extend(segments.iter().copied());
        }
        let skips = skip_spans(
            relocated.get(&id).map_or(&empty, Vec::as_slice),
            nondeterministic.get(&id).map_or(&empty, Vec::as_slice),
            &exclusions,
        );
        let mut read_indices = Vec::new();
        plan_resource(
            &mut planner,
            id,
            &expected.content,
            restored,
            discarded,
            &skips,
            resource_spans,
            proven_coverage,
            restored_absent,
            &mut resource,
            &mut read_indices,
        )?;
        works.push(ResourceWork {
            id,
            totals: resource,
            reads: read_indices,
        });
    }
    execute_readbacks(
        scene,
        federation,
        capture,
        frame,
        &planner.items,
        &mut planner.reads,
    )?;
    for work in works {
        let mut resource = work.totals;
        let mut image_tolerance = lampas_image::ImageTolerance::new();
        let mut unresolved_max = 0u8;
        let mut unresolved_first: Option<u64> = None;
        for index in &work.reads {
            let item = &planner.items[*index];
            let read = &planner.reads[item.read];
            let mut item_totals = Totals::default();
            item_totals.excluded_bytes(
                item.compare.base,
                item.compare.expected.bytes(),
                &read.result,
                &item.compare.skips,
            );
            let item_differing = item_totals.differing;
            let mut item_tolerated = 0u64;
            if let Some(options) = image_compare
                && let Some(meta) = &item.compare.image
                && let Some(record) = compare_image_layer(
                    work.id,
                    meta,
                    item.compare.expected.bytes(),
                    &read.result,
                    options,
                )
            {
                let before = image_tolerance.tolerated;
                image_tolerance.record(record, item_differing, options);
                item_tolerated = image_tolerance.tolerated.saturating_sub(before);
            }
            item_totals.tolerated = item_tolerated;
            if item_differing > item_tolerated {
                unresolved_max = unresolved_max.max(item_totals.max_difference);
                if let Some(first) = item_totals.first_difference {
                    unresolved_first =
                        Some(unresolved_first.map_or(first, |current| current.min(first)));
                }
            }
            resource.add(&item_totals);
        }
        resource.images = image_tolerance.images;
        resource.tolerated = image_tolerance.tolerated;
        let id = work.id;
        let unresolved = resource.differing.saturating_sub(resource.tolerated);
        if unresolved != 0 {
            resource.differences.push(Difference {
                resource: id,
                differing: unresolved,
                compared: resource.compared,
                max_difference: unresolved_max,
                first_difference: unresolved_first.unwrap_or(0),
            });
            crate::replay::trace(&format!(
                "resource #{id} differs in {unresolved} of {} compared bytes, max {unresolved_max}",
                resource.compared
            ));
        }
        if resource.tolerated != 0 {
            crate::replay::trace(&format!(
                "resource #{id} tolerated {} differing byte(s) within image tolerance",
                resource.tolerated
            ));
        }
        crate::replay::trace(&format!(
            "resource #{id} compared {} bytes, unreadable {}, unverified {}, discarded {}, relocated {}, nondeterministic {}",
            resource.compared,
            resource.unreadable,
            resource.unverified,
            resource.discarded,
            resource.relocated,
            resource.nondeterministic
        ));
        resource.resources = 1;
        totals.add(&resource);
    }
    Ok(totals)
}

fn comparable_resource(capture: &Capture, id: ObjectId) -> bool {
    matches!(
        capture.objects.get(id).map(|entry| &entry.object),
        Some(lampas_model::vulkan::Object::Buffer(_) | lampas_model::vulkan::Object::Image(_))
    )
}

fn resource_bytes(scene: &Scene, capture: &Capture, id: ObjectId) -> u64 {
    match capture.objects.get(id).map(|entry| &entry.object) {
        Some(lampas_model::vulkan::Object::Buffer(buffer)) => buffer.size,
        Some(lampas_model::vulkan::Object::Image(image)) => {
            let format = scene
                .emulated_image(id)
                .map(|emulated| emulated.storage())
                .or_else(|| PixelFormat::from_vulkan_raw(image.effective_format()));
            format.map_or(0, |format| {
                let mut total: u64 = 0;
                for aspect in ImageAspect::ALL {
                    if let Some(layout) = format.aspect_layout(aspect) {
                        total = total.saturating_add(layout.size_of_extent(
                            image.extent,
                            image.mip_levels,
                            image.array_layers,
                        ));
                    }
                }
                total
            })
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_core::GraphicsApi;
    use lampas_frame::EventAttachment;
    use lampas_model::vulkan::{Image, MemoryBinding, Object};

    fn capture_with_image(id: ObjectId, extent: [u32; 3]) -> Capture {
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        capture.objects.insert(
            id,
            Some(0),
            "target".to_owned(),
            Object::Image(Image {
                extent,
                format: 37,
                external_format: None,
                external_properties: None,
                migration_format: None,
                migration_sampled: false,
                mip_levels: 2,
                array_layers: 1,
                samples: 1,
                usage: 0,
                flags: 0,
                tiling: 0,
                image_type: 0,
                sharing_mode: 0,
                queue_families: Vec::new(),
                view_formats: Vec::new(),
                stencil_usage: None,
                external_handle_types: 0,
                downsample_factors: None,
                optical_flow_usage: None,
                tiling_control: None,
                compression: None,

                initial_layout: 0,
                memory: MemoryBinding::default(),
                memory_group: None,
                video_profiles: Vec::new(),
            }),
        );
        capture
    }

    fn resolve_attachment(image: ObjectId, subresource: SubresourceRange) -> EventAttachment {
        EventAttachment {
            index: 0,
            color_index: None,
            view: ObjectId::NONE,
            image: ObjectId::NONE,
            subresource: None,
            resolve: Some(image),
            resolve_subresource: Some(subresource),
            resolve_mode: Some(1),
            format: None,
            usage: Default::default(),
            layout: 0,
            initial_layout: 0,
            final_layout: 0,
            load_op: 2,
            store_op: 1,
            stencil_load_op: 2,
            stencil_store_op: 1,
            clear: Default::default(),
            first_use: 0,
            last_use: 0,
            resolve_use: None,
        }
    }

    #[test]
    fn video_events_cover_buffer_bytes_and_planar_image_planes() {
        use lampas_frame::Frame;
        use lampas_frame::capture::FrameOp;
        use lampas_model::vulkan::video::{
            StdBlob, VideoDecodeH264Picture, VideoEncodeH264Picture, VideoPictureResource,
        };
        use lampas_model::vulkan::{
            Buffer, Command, ImageView, QueueInfo, Recording, Submission, SubmissionKind,
            VideoDecode, VideoDecodePicture, VideoEncode, VideoEncodePicture,
        };

        let buffer = ObjectId::from_raw(21);
        let image = ObjectId::from_raw(23);
        let view = ObjectId::from_raw(24);
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        capture.queues.insert(
            0,
            QueueInfo {
                id: 0,
                device: 0,
                family: 0,
                index: 0,
            },
        );
        capture.objects.insert(
            buffer,
            Some(0),
            "bitstream".to_owned(),
            Object::Buffer(Buffer {
                size: 128,
                usage: 0,
                usage_flags2: false,
                flags: 0,
                sharing_mode: 0,
                queue_families: Vec::new(),
                external_handle_types: 0,
                device_address_alignment: None,

                memory: MemoryBinding::default(),

                memory_group: None,
                video_profiles: Vec::new(),
            }),
        );
        capture.objects.insert(
            image,
            Some(0),
            "picture".to_owned(),
            Object::Image(Image {
                extent: [16, 16, 1],
                format: 1_000_156_003,
                external_format: None,
                external_properties: None,
                migration_format: None,
                migration_sampled: false,
                mip_levels: 1,
                array_layers: 1,
                samples: 1,
                usage: 0,
                flags: 0,
                tiling: 0,
                image_type: 0,
                sharing_mode: 0,
                queue_families: Vec::new(),
                view_formats: Vec::new(),
                stencil_usage: None,
                external_handle_types: 0,
                downsample_factors: None,
                optical_flow_usage: None,
                tiling_control: None,
                compression: None,

                initial_layout: 0,
                memory: MemoryBinding::default(),
                memory_group: None,
                video_profiles: Vec::new(),
            }),
        );
        capture.objects.insert(
            view,
            Some(0),
            "picture view".to_owned(),
            Object::ImageView(ImageView {
                image,
                format: 1_000_156_003,
                view_type: 0,
                aspects: 1,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
                components: [0; 4],
                flags: 0,
                usage: None,
                min_lod: None,
                slice: None,
                ycbcr_conversion: None,
                astc_decode: None,
            }),
        );
        let blob = || StdBlob {
            stride: 8,
            count: 1,
            data: vec![0; 8],
            pointers: Vec::new(),
        };
        let picture = |view: ObjectId| VideoPictureResource {
            coded_offset: [0, 0],
            coded_extent: [16, 16],
            base_array_layer: 0,
            image_view: view,
        };
        capture.seed_commands(
            1,
            ObjectId::from_raw(101),
            vec![
                Command::DecodeVideo {
                    info: VideoDecode {
                        flags: 0,
                        src_buffer: ObjectId::NONE,
                        src_buffer_offset: 0,
                        src_buffer_range: 0,
                        dst_picture: picture(view),
                        setup_reference_slot: None,
                        reference_slots: Vec::new(),
                        picture: VideoDecodePicture::H264(VideoDecodeH264Picture {
                            std_picture: blob(),
                            slice_offsets: Vec::new(),
                        }),
                        inline_query: None,
                        inline_parameters: None,
                    },
                },
                Command::EncodeVideo {
                    info: VideoEncode {
                        flags: 0,
                        dst_buffer: buffer,
                        dst_buffer_offset: 16,
                        dst_buffer_range: 64,
                        src_picture: picture(ObjectId::NONE),
                        setup_reference_slot: None,
                        reference_slots: Vec::new(),
                        picture: VideoEncodePicture::H264(VideoEncodeH264Picture {
                            std_picture: blob(),
                            generate_prefix_nalu: false,
                            slices: Vec::new(),
                        }),
                        inline_query: None,
                        intra_refresh: None,
                        quantization_map: None,
                        rate_limited_quantization_map: None,
                        downsampled: None,
                        preceding_externally_encoded_bytes: 0,
                    },
                },
            ],
        );
        capture.frame_ops.push(FrameOp::Submit(Submission {
            sequence: 1,
            queue: 0,
            frame_index: 0,
            descriptor_sequence: 0,
            kind: SubmissionKind::Submit,
            command_buffer_device_masks: Vec::new(),
            command_buffers: vec![Recording {
                buffer: ObjectId::from_raw(101),
                recording: 1,
            }],
            waits: Vec::new(),
            signals: Vec::new(),
            fence: ObjectId::NONE,
            counter_pass_index: None,
        }));
        let frame = Frame::build(&capture, 0).unwrap();
        let coverage = write_coverage(&frame, &capture);
        let buffer_coverage = coverage.get(&buffer).expect("buffer coverage");
        assert_eq!(buffer_coverage.bytes, vec![(16, 80)]);
        let image_coverage = coverage.get(&image).expect("image coverage");
        assert_eq!(image_coverage.subresources, vec![(16, 0, 0), (32, 0, 0)]);
    }

    #[test]
    fn resolve_coverage_requires_full_render_area_and_uses_the_selected_mip() {
        let image = ObjectId::from_raw(61);
        let capture = capture_with_image(image, [64, 32, 1]);
        let attachment = resolve_attachment(
            image,
            SubresourceRange {
                aspect: 1,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            },
        );
        let mut coverage = Coverage::default();
        cover_resolve(&capture, &attachment, [0, 0, 64, 32], &mut coverage);
        assert_eq!(coverage.subresources, vec![(1, 0, 0)]);
        let mut coverage = Coverage::default();
        cover_resolve(&capture, &attachment, [0, 0, 63, 32], &mut coverage);
        assert!(coverage.subresources.is_empty());
        cover_resolve(&capture, &attachment, [1, 0, 64, 32], &mut coverage);
        assert!(coverage.subresources.is_empty());

        let mip = resolve_attachment(
            image,
            SubresourceRange {
                aspect: 1,
                base_mip_level: 1,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            },
        );
        let mut coverage = Coverage::default();
        cover_resolve(&capture, &mip, [0, 0, 32, 16], &mut coverage);
        assert_eq!(coverage.subresources, vec![(1, 1, 0)]);
    }

    #[test]
    fn unproven_skips_compare_matching_bytes_and_count_mismatches() {
        let mut totals = Totals::default();
        let skips = [SkipSpan {
            offset: 0,
            width: 4,
            kind: Skip::Unproven,
        }];
        totals.excluded_bytes(0, &[1, 2, 3, 4], &[1, 9, 3, 4], &skips);
        assert_eq!(totals.compared, 3);
        assert_eq!(totals.unproven, 1);
        assert_eq!(totals.differing, 0);
    }

    #[test]
    fn image_region_coverage_accumulates_disjoint_rectangles() {
        let image = ObjectId::from_raw(62);
        let capture = capture_with_image(image, [64, 32, 1]);
        let range = SubresourceRange {
            aspect: 1,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        };
        let mut coverage = Coverage::default();
        coverage.cover_span(
            &capture,
            image,
            &ResourceSpan::image_region(range, [0, 0, 0], [32, 32, 1]),
        );
        assert!(!coverage.covers_subresource(1, 0, 0, [64, 32, 1]));
        coverage.cover_span(
            &capture,
            image,
            &ResourceSpan::image_region(range, [32, 0, 0], [32, 32, 1]),
        );
        assert!(coverage.covers_subresource(1, 0, 0, [64, 32, 1]));
    }

    #[test]
    fn unordered_image_regions_only_skip_their_own_bytes() {
        let format = PixelFormat::from_vulkan_raw(37).expect("format");
        let extent = [32, 32, 1];
        let layer = ContentLayer {
            mip_level: 0,
            array_layer: 0,
            sample: 0,
            aspect: ImageAspect::Color,
            row_pitch: 128,
            data: vec![0; 32 * 32 * 4],
        };
        let range = SubresourceRange {
            aspect: 1,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        };
        let spans = [ResourceSpan::image_region(range, [8, 8, 0], [8, 8, 1])];
        let unordered = image_layer_unordered(format, extent, &layer, &spans);
        assert!(!unordered.whole);
        assert_eq!(unordered.skips.len(), 8);
        assert_eq!(unordered.skips[0].offset, 8 * 128 + 8 * 4);
        assert_eq!(unordered.skips[0].width, 8 * 4);
        assert_eq!(unordered.skips[7].offset, 15 * 128 + 8 * 4);
        assert!(
            unordered
                .skips
                .iter()
                .all(|span| span.kind == Skip::Unordered)
        );
        let whole =
            image_layer_unordered(format, extent, &layer, &[ResourceSpan::subresource(range)]);
        assert!(whole.whole);
    }
    #[test]
    fn image_layer_comparison_reports_records_only_for_matching_layouts() {
        let resource = ObjectId::from_raw(71);
        let meta = ImageCompareMeta {
            format: PixelFormat::R8G8B8A8Unorm,
            aspect: ImageAspect::Color,
            extent: [2, 1, 1],
            mip_level: 0,
            array_layer: 0,
            sample: 0,
            row_pitch: 8,
        };
        let expected = [0u8, 0, 0, 255, 10, 0, 0, 255];
        let actual = [1u8, 0, 0, 255, 10, 0, 0, 255];
        let strict = compare_image_layer(
            resource,
            &meta,
            &expected,
            &actual,
            ImageCompareOptions::default(),
        )
        .unwrap();
        assert_eq!(strict.resource, 71);
        assert_eq!(strict.mip_level, 0);
        assert_eq!(strict.difference.differing_pixels, 1);
        assert!(!strict.difference.within_tolerance);
        let tolerant = compare_image_layer(
            resource,
            &meta,
            &expected,
            &actual,
            ImageCompareOptions {
                absolute_tolerance: 0.005,
                ..ImageCompareOptions::default()
            },
        )
        .unwrap();
        assert!(tolerant.difference.within_tolerance);
        assert!(
            compare_image_layer(
                resource,
                &meta,
                &expected,
                &actual[..4],
                ImageCompareOptions::default()
            )
            .is_none()
        );
    }
}
