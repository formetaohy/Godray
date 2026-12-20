use std::path::Path;

use lampas_core::{GraphicsApi, ObjectId};
use lampas_format::Verification;
use lampas_frame::diff::{
    Catalog, ContentDigest, ContentDivergence, ContentSegment, ContentSlot, Difference,
    EventDigest, EventDivergence, FieldDifference, FrameDigest, ImageShape, Limits, ResourceDigest,
    ResourceDivergence, ResourceKey, hash,
};
use lampas_image::{ImageAspect, ImageCompareOptions, ImageDifference, PixelFormat};
use lampas_model::ContentStage;
use lampas_model::direct3d as d3d12;
use serde::Serialize;

use crate::Error;

#[derive(Serialize)]
struct FieldDifferenceView {
    field: String,
    left: String,
    right: String,
}

impl From<&FieldDifference> for FieldDifferenceView {
    fn from(value: &FieldDifference) -> Self {
        Self {
            field: value.field.clone(),
            left: value.left.clone(),
            right: value.right.clone(),
        }
    }
}

#[derive(Serialize)]
struct EventDivergenceView {
    index: usize,
    left: String,
    right: String,
    fields: Vec<FieldDifferenceView>,
}

impl From<&EventDivergence> for EventDivergenceView {
    fn from(value: &EventDivergence) -> Self {
        Self {
            index: value.index,
            left: value.left.clone(),
            right: value.right.clone(),
            fields: value.fields.iter().map(Into::into).collect(),
        }
    }
}

#[derive(Serialize)]
struct ResourceDivergenceView {
    key: String,
    fields: Vec<FieldDifferenceView>,
}

impl From<&ResourceDivergence> for ResourceDivergenceView {
    fn from(value: &ResourceDivergence) -> Self {
        Self {
            key: value.key.clone(),
            fields: value.fields.iter().map(Into::into).collect(),
        }
    }
}

#[derive(Serialize)]
struct FirstDifferenceView {
    offset: u64,
    left: u8,
    right: u8,
}

#[derive(Serialize)]
struct ChannelDifferenceView {
    name: &'static str,
    differing: u64,
    nonfinite_mismatches: u64,
    max_absolute_error: f64,
    max_relative_error: Option<f64>,
    mean_absolute_error: f64,
    rmse: f64,
    psnr: Option<f64>,
}

#[derive(Serialize)]
struct ImageDifferenceView {
    left_format: String,
    right_format: String,
    aspect: &'static str,
    extent: [u32; 3],
    pixels: u64,
    channels: u8,
    differing_pixels: u64,
    nonfinite_mismatches: u64,
    differing_ratio: f64,
    max_absolute_error: f64,
    max_relative_error: Option<f64>,
    mean_absolute_error: f64,
    rmse: f64,
    psnr: Option<f64>,
    first_mismatch: Option<[u32; 3]>,
    bounds: Option<([u32; 3], [u32; 3])>,
    channel_differences: Vec<ChannelDifferenceView>,
    within_tolerance: bool,
}

impl From<&ImageDifference> for ImageDifferenceView {
    fn from(value: &ImageDifference) -> Self {
        Self {
            left_format: value.left_format.name().to_owned(),
            right_format: value.right_format.name().to_owned(),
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
            channel_differences: value
                .channel_differences
                .iter()
                .map(|channel| ChannelDifferenceView {
                    name: channel.name,
                    differing: channel.differing,
                    nonfinite_mismatches: channel.nonfinite_mismatches,
                    max_absolute_error: channel.max_absolute_error,
                    max_relative_error: channel.max_relative_error,
                    mean_absolute_error: channel.mean_absolute_error,
                    rmse: channel.rmse,
                    psnr: channel.psnr,
                })
                .collect(),
            within_tolerance: value.within_tolerance,
        }
    }
}

#[derive(Serialize)]
struct ContentDivergenceView {
    key: String,
    stage: &'static str,
    slot: Option<String>,
    left: String,
    right: String,
    first_difference: Option<FirstDifferenceView>,
    differing_bytes: Option<u64>,
    image: Option<ImageDifferenceView>,
    image_error: Option<String>,
}

impl From<&ContentDivergence> for ContentDivergenceView {
    fn from(value: &ContentDivergence) -> Self {
        Self {
            key: value.key.clone(),
            stage: value.stage,
            slot: value.slot.clone(),
            left: value.left.clone(),
            right: value.right.clone(),
            first_difference: value.first_difference.map(|(offset, left, right)| {
                FirstDifferenceView {
                    offset,
                    left,
                    right,
                }
            }),
            differing_bytes: value.differing_bytes,
            image: value.image.as_ref().map(Into::into),
            image_error: value.image_error.clone(),
        }
    }
}

#[derive(Serialize)]
struct DiffView {
    identical: bool,
    left_frame: u32,
    right_frame: u32,
    events: [usize; 2],
    resources: [usize; 2],
    operations: [usize; 2],
    structure: Vec<String>,
    first_event: Option<EventDivergenceView>,
    event_count: usize,
    resource_divergences: Vec<ResourceDivergenceView>,
    resource_count: usize,
    content_divergences: Vec<ContentDivergenceView>,
    content_count: usize,
    only_left: Vec<String>,
    only_right: Vec<String>,
}

impl From<&Difference> for DiffView {
    fn from(value: &Difference) -> Self {
        Self {
            identical: value.identical,
            left_frame: value.left_frame,
            right_frame: value.right_frame,
            events: [value.events.0, value.events.1],
            resources: [value.resources.0, value.resources.1],
            operations: [value.operations.0, value.operations.1],
            structure: value.structure.clone(),
            first_event: value.first_event.as_ref().map(Into::into),
            event_count: value.event_count,
            resource_divergences: value.resource_divergences.iter().map(Into::into).collect(),
            resource_count: value.resource_count,
            content_divergences: value.content_divergences.iter().map(Into::into).collect(),
            content_count: value.content_count,
            only_left: value.only_left.clone(),
            only_right: value.only_right.clone(),
        }
    }
}

enum Loaded {
    D3D12(Box<lampas_direct3d::file::Capture>),
    D3D11(Box<lampas_direct3d::d3d11::Capture>),
    Metal(Box<lampas_metal::file::Capture>),
    Vulkan(Box<lampas_frame::Capture>),
}

struct Side {
    api: GraphicsApi,
    capture: Loaded,
    digest: FrameDigest,
}

enum Source<'a> {
    D3D12(&'a lampas_direct3d::file::Capture),
    D3D11(&'a lampas_direct3d::d3d11::Capture),
    Metal(&'a lampas_metal::file::Capture),
    Vulkan(&'a lampas_frame::Capture),
}

struct ContentSlice<'a> {
    slot: ContentSlot,
    shape: Option<ImageShape>,
    data: &'a [u8],
}

fn simple_aspect(format: PixelFormat) -> Option<ImageAspect> {
    if format.combines_depth_stencil() || format.is_multiplanar() {
        return None;
    }
    if format.aspect_layout(ImageAspect::Color).is_some() {
        Some(ImageAspect::Color)
    } else if format.aspect_layout(ImageAspect::Depth).is_some() {
        Some(ImageAspect::Depth)
    } else if format.aspect_layout(ImageAspect::Stencil).is_some() {
        Some(ImageAspect::Stencil)
    } else {
        None
    }
}

fn resource_slice<'a>(data: &'a [u8]) -> ContentSlice<'a> {
    ContentSlice {
        slot: ContentSlot::Resource,
        shape: None,
        data,
    }
}

fn d3d12_slices<'a>(
    capture: &'a lampas_direct3d::file::Capture,
    resource: ObjectId,
    frame: u32,
    stage: ContentStage,
) -> Vec<ContentSlice<'a>> {
    let Some(data) = capture.content(frame, resource, stage) else {
        return Vec::new();
    };
    let Some(entry) = capture.resources.get(&resource) else {
        return Vec::new();
    };
    if entry.resource.is_buffer() {
        return vec![ContentSlice {
            slot: ContentSlot::Buffer,
            shape: None,
            data,
        }];
    }
    match lampas_query::adapter::direct3d::sampling::texture_slices(&entry.resource, data) {
        Ok(slices) => slices
            .into_iter()
            .map(|slice| ContentSlice {
                slot: ContentSlot::Image {
                    aspect: slice.aspect,
                    mip_level: slice.mip,
                    array_layer: slice.layer,
                    sample: slice.sample,
                },
                shape: Some(ImageShape {
                    format: slice.format,
                    aspect: slice.aspect,
                    extent: slice.extent,
                    row_pitch: slice.row_pitch,
                }),
                data: slice.data,
            })
            .collect(),
        Err(_) => vec![resource_slice(data)],
    }
}

fn d3d11_slices<'a>(
    capture: &'a lampas_direct3d::d3d11::Capture,
    resource: ObjectId,
    frame: u32,
    stage: ContentStage,
) -> Vec<ContentSlice<'a>> {
    use lampas_model::direct3d11 as md;
    let Some(data) = capture.content(frame, resource, stage) else {
        return Vec::new();
    };
    let Some(entry) = capture.resources.get(&resource) else {
        return Vec::new();
    };
    if matches!(entry.resource.kind, md::ResourceKind::Buffer(_)) {
        return vec![ContentSlice {
            slot: ContentSlot::Buffer,
            shape: None,
            data,
        }];
    }
    let sample_count = match &entry.resource.kind {
        md::ResourceKind::Texture2D(texture) => texture.sample_count.max(1),
        _ => 1,
    };
    let format = entry.resource.kind.pixel_format();
    let aspect = format.and_then(simple_aspect);
    let (Some(format), Some(aspect)) = (format, aspect) else {
        return vec![resource_slice(data)];
    };
    if sample_count > 1 {
        return vec![resource_slice(data)];
    }
    match lampas_direct3d::d3d11::resource_slices(&entry.resource.kind, data) {
        Ok(slices) => slices
            .into_iter()
            .map(|(layout, bytes)| ContentSlice {
                slot: ContentSlot::Image {
                    aspect,
                    mip_level: layout.mip,
                    array_layer: layout.layer,
                    sample: 0,
                },
                shape: Some(ImageShape {
                    format,
                    aspect,
                    extent: [layout.width, layout.height, layout.depth],
                    row_pitch: layout.row_bytes,
                }),
                data: bytes,
            })
            .collect(),
        Err(_) => vec![resource_slice(data)],
    }
}

fn metal_slices<'a>(
    capture: &'a lampas_metal::file::Capture,
    resource: ObjectId,
    frame: u32,
    stage: ContentStage,
) -> Vec<ContentSlice<'a>> {
    use lampas_model::metal as md;
    let Some(data) = capture.content(frame, resource, stage) else {
        return Vec::new();
    };
    let Some(entry) = capture.resources.get(&resource) else {
        return Vec::new();
    };
    match &entry.resource.kind {
        md::ResourceKind::Buffer(_) => vec![ContentSlice {
            slot: ContentSlot::Buffer,
            shape: None,
            data,
        }],
        md::ResourceKind::Texture(texture) => {
            let Some(format) = lampas_metal::layout::pixel_format(texture.pixel_format) else {
                return vec![resource_slice(data)];
            };
            let Some(aspect) = lampas_metal::layout::primary_aspect(format) else {
                return vec![resource_slice(data)];
            };
            let Ok(slices) = lampas_metal::layout::texture_layout(texture) else {
                return vec![resource_slice(data)];
            };
            let mut output = Vec::with_capacity(slices.len());
            for layout in slices {
                let Ok(start) = usize::try_from(layout.offset) else {
                    return vec![resource_slice(data)];
                };
                let Ok(len) = usize::try_from(layout.len) else {
                    return vec![resource_slice(data)];
                };
                let Some(end) = start.checked_add(len) else {
                    return vec![resource_slice(data)];
                };
                let Some(bytes) = data.get(start..end) else {
                    return vec![resource_slice(data)];
                };
                output.push(ContentSlice {
                    slot: ContentSlot::Image {
                        aspect,
                        mip_level: layout.mip,
                        array_layer: layout.layer,
                        sample: layout.sample,
                    },
                    shape: Some(ImageShape {
                        format,
                        aspect,
                        extent: [layout.width, layout.height, layout.depth],
                        row_pitch: layout.row_bytes,
                    }),
                    data: bytes,
                });
            }
            output
        }
        _ => vec![resource_slice(data)],
    }
}

fn vulkan_slices<'a>(
    capture: &'a lampas_frame::Capture,
    resource: ObjectId,
    frame: u32,
    stage: ContentStage,
) -> Vec<ContentSlice<'a>> {
    use lampas_model::vulkan::Content;
    let Some(snapshot) = capture
        .resource_content(frame, resource)
        .and_then(|content| content.at(stage))
    else {
        return Vec::new();
    };
    match &snapshot.content {
        Content::Buffer { data, .. } => vec![ContentSlice {
            slot: ContentSlot::Buffer,
            shape: None,
            data,
        }],
        Content::Image {
            format,
            extent,
            layers,
            ..
        } => layers
            .iter()
            .map(|layer| ContentSlice {
                slot: ContentSlot::Image {
                    aspect: layer.aspect,
                    mip_level: layer.mip_level,
                    array_layer: layer.array_layer,
                    sample: layer.sample,
                },
                shape: Some(ImageShape {
                    format: *format,
                    aspect: layer.aspect,
                    extent: format.level_extent(*extent, layer.mip_level),
                    row_pitch: layer.row_pitch,
                }),
                data: &layer.data,
            })
            .collect(),
        Content::Memory { ranges, .. } => ranges
            .iter()
            .map(|range| ContentSlice {
                slot: ContentSlot::Memory {
                    offset: range.offset,
                },
                shape: None,
                data: &range.data,
            })
            .collect(),
        Content::Alias { .. } | Content::Sparse { .. } => Vec::new(),
    }
}

impl Source<'_> {
    fn slices<'a>(
        &'a self,
        resource: ObjectId,
        frame: u32,
        stage: ContentStage,
    ) -> Vec<ContentSlice<'a>> {
        match self {
            Self::D3D12(capture) => d3d12_slices(capture, resource, frame, stage),
            Self::D3D11(capture) => d3d11_slices(capture, resource, frame, stage),
            Self::Metal(capture) => metal_slices(capture, resource, frame, stage),
            Self::Vulkan(capture) => vulkan_slices(capture, resource, frame, stage),
        }
    }
}

impl lampas_frame::diff::ContentSource for Source<'_> {
    fn segment_bytes(
        &self,
        resource: ObjectId,
        frame: u32,
        stage: ContentStage,
        slot: ContentSlot,
    ) -> Option<&[u8]> {
        self.slices(resource, frame, stage)
            .into_iter()
            .find(|slice| slice.slot == slot)
            .map(|slice| slice.data)
    }

    fn segment_image(
        &self,
        resource: ObjectId,
        frame: u32,
        stage: ContentStage,
        slot: ContentSlot,
    ) -> Option<ImageShape> {
        self.slices(resource, frame, stage)
            .into_iter()
            .find(|slice| slice.slot == slot)
            .and_then(|slice| slice.shape)
    }
}

fn content_digests(source: &Source<'_>, frame: u32, resource: ObjectId) -> Vec<ContentDigest> {
    let mut digests = Vec::new();
    for stage in [ContentStage::Start, ContentStage::End] {
        let slices = source.slices(resource, frame, stage);
        if slices.is_empty() {
            continue;
        }
        digests.push(ContentDigest {
            stage,
            segments: slices
                .iter()
                .map(|slice| ContentSegment {
                    slot: slice.slot,
                    bytes: slice.data.len() as u64,
                    hash: hash(slice.data),
                })
                .collect(),
        });
    }
    digests
}

impl Side {
    fn load(path: &Path, frame: Option<u32>, content: bool) -> Result<Self, Error> {
        let api = lampas_format::RawFile::open(path)?.api;
        match api {
            GraphicsApi::Direct3D12 => {
                let capture = lampas_direct3d::file::Capture::load(path, Verification::Complete)?;
                let index = capture.select_frame(frame)?;
                let digest = d3d12_digest(&capture, index, content);
                Ok(Self {
                    api,
                    capture: Loaded::D3D12(Box::new(capture)),
                    digest,
                })
            }
            GraphicsApi::Direct3D11 => {
                let capture = lampas_direct3d::d3d11::Capture::load(path, Verification::Complete)?;
                let index = capture.select_frame(frame)?;
                let digest = d3d11_digest(&capture, index, content);
                Ok(Self {
                    api,
                    capture: Loaded::D3D11(Box::new(capture)),
                    digest,
                })
            }
            GraphicsApi::Metal => {
                let capture = lampas_metal::file::Capture::load(path, Verification::Complete)?;
                let index = capture.select_frame(frame)?;
                let digest = metal_digest(&capture, index, content);
                Ok(Self {
                    api,
                    capture: Loaded::Metal(Box::new(capture)),
                    digest,
                })
            }
            GraphicsApi::Vulkan => {
                let mut capture = lampas_frame::Capture::load_metadata(path)?;
                let index = crate::select_frame(&capture, path, frame)?;
                if content {
                    capture.attach_content(path, |candidate, _, _| candidate == index)?;
                }
                let model = lampas_frame::Frame::build(&capture, index)?;
                crate::report::issues(&model);
                let digest = lampas_frame::digest::build(&capture, &model);
                Ok(Self {
                    api,
                    capture: Loaded::Vulkan(Box::new(capture)),
                    digest,
                })
            }
        }
    }

    fn source(&self) -> Source<'_> {
        match &self.capture {
            Loaded::D3D12(capture) => Source::D3D12(capture),
            Loaded::D3D11(capture) => Source::D3D11(capture),
            Loaded::Metal(capture) => Source::Metal(capture),
            Loaded::Vulkan(capture) => Source::Vulkan(capture),
        }
    }
}

pub(crate) fn run(
    left: &Path,
    right: &Path,
    left_frame: Option<u32>,
    right_frame: Option<u32>,
    content: bool,
    limit: usize,
    fail_on_difference: bool,
    image_options: ImageCompareOptions,
    diff_out: Option<&Path>,
    force: bool,
    json: bool,
) -> Result<String, Error> {
    let left_side = Side::load(left, left_frame, content)?;
    let right_side = Side::load(right, right_frame, content)?;
    if left_side.api != right_side.api {
        return Err(Error::DiffApi {
            left: left_side.api.name(),
            right: right_side.api.name(),
        });
    }
    let left_source = left_side.source();
    let right_source = right_side.source();
    let difference = lampas_frame::diff::compare(
        &left_side.digest,
        &right_side.digest,
        &left_source,
        &right_source,
        Limits {
            divergences: limit.max(1),
            image: image_options,
        },
    );
    if let Some(directory) = diff_out {
        export_heatmaps(directory, &difference, force)?;
    }
    let text = if json {
        crate::views::json(&DiffView::from(&difference))?
    } else {
        crate::report::diff(
            left,
            right,
            left_side.digest.frame,
            right_side.digest.frame,
            &difference,
        )
    };
    if fail_on_difference && !difference.identical {
        return Err(Error::CapturesDiffer.with_output(text));
    }
    Ok(text)
}

fn export_heatmaps(
    directory: &Path,
    difference: &lampas_frame::diff::Difference,
    force: bool,
) -> Result<(), Error> {
    let mut written = 0usize;
    for divergence in &difference.content_divergences {
        let Some(image) = &divergence.image else {
            continue;
        };
        if image.within_tolerance {
            continue;
        }
        if written == 0 {
            std::fs::create_dir_all(directory)?;
        }
        let mut name = format!(
            "{written:03}-{}-{}-{}",
            divergence.key,
            divergence.stage,
            divergence.slot.as_deref().unwrap_or("absent")
        );
        name = name
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_') {
                    character
                } else {
                    '_'
                }
            })
            .collect();
        let path = directory.join(format!("{name}.png"));
        if path.exists() && !force {
            return Err(Error::DestinationExists { path });
        }
        std::fs::write(&path, image.heatmap_png()?)?;
        written += 1;
    }
    Ok(())
}

fn variant_label(debug: &str) -> String {
    debug
        .split(['(', '{', ' '])
        .next()
        .unwrap_or("event")
        .to_owned()
}

fn debug_event(catalog: &Catalog, id: u32, debug: &str) -> EventDigest {
    let label = variant_label(debug);
    EventDigest {
        id,
        label: label.clone(),
        fields: vec![
            ("kind".to_owned(), label),
            ("value".to_owned(), catalog.bounded(debug)),
        ],
    }
}

fn resource(
    catalog: &Catalog,
    id: ObjectId,
    fields: Vec<(String, String)>,
    content: Vec<ContentDigest>,
) -> ResourceDigest {
    ResourceDigest {
        id,
        key: catalog
            .key(id)
            .cloned()
            .expect("lampas catalog covers every captured object"),
        fields,
        content,
    }
}

fn d3d12_digest(
    capture: &lampas_direct3d::file::Capture,
    frame: u32,
    content: bool,
) -> FrameDigest {
    let entry = capture.frames.get(&frame);
    let presented = entry
        .and_then(|value| value.present)
        .map(|present| present.image);
    let mut entries = Vec::new();
    for resource in capture.resources.values() {
        entries.push((
            resource.id,
            resource.resource.kind.kind_name().to_owned(),
            resource.name.clone(),
        ));
    }
    entries.extend(
        capture
            .root_signatures
            .keys()
            .map(|id| (*id, "root signature".to_owned(), String::new())),
    );
    entries.extend(
        capture
            .pipelines
            .keys()
            .map(|id| (*id, "pipeline".to_owned(), String::new())),
    );
    entries.extend(
        capture
            .descriptor_heaps
            .keys()
            .map(|id| (*id, "descriptor heap".to_owned(), String::new())),
    );
    entries.extend(
        capture
            .heaps
            .keys()
            .map(|id| (*id, "heap".to_owned(), String::new())),
    );
    entries.extend(
        capture
            .query_heaps
            .keys()
            .map(|id| (*id, "query heap".to_owned(), String::new())),
    );
    entries.extend(
        capture
            .command_signatures
            .keys()
            .map(|id| (*id, "command signature".to_owned(), String::new())),
    );
    entries.extend(
        capture
            .state_objects
            .keys()
            .map(|id| (*id, "state object".to_owned(), String::new())),
    );
    entries.extend(
        capture
            .meta_commands
            .keys()
            .map(|id| (*id, "meta command".to_owned(), String::new())),
    );
    entries.extend(
        capture
            .protected_sessions
            .keys()
            .map(|id| (*id, "protected session".to_owned(), String::new())),
    );
    entries.extend(
        capture
            .shader_cache_sessions
            .keys()
            .map(|id| (*id, "shader cache session".to_owned(), String::new())),
    );
    entries.extend(
        capture
            .swapchains
            .keys()
            .map(|id| (*id, "swapchain".to_owned(), String::new())),
    );
    entries.extend(
        capture
            .queues
            .keys()
            .map(|id| (*id, "queue".to_owned(), String::new())),
    );
    entries.extend(
        capture
            .fences
            .keys()
            .map(|id| (*id, "fence".to_owned(), String::new())),
    );
    let catalog = Catalog::build(entries, presented);
    let mut resources = Vec::new();
    for resource_entry in capture.resources.values() {
        let id = resource_entry.id;
        let fields = vec![
            (
                "kind".to_owned(),
                resource_entry.resource.kind.kind_name().to_owned(),
            ),
            ("name".to_owned(), resource_entry.name.clone()),
            (
                "resource".to_owned(),
                catalog.bounded(&format!("{:?}", resource_entry.resource)),
            ),
        ];
        let content = if content {
            content_digests(&Source::D3D12(capture), frame, id)
        } else {
            Vec::new()
        };
        resources.push(resource(&catalog, id, fields, content));
    }
    for (id, value) in &capture.root_signatures {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.pipelines {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.descriptor_heaps {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.heaps {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.query_heaps {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.command_signatures {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.state_objects {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.meta_commands {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.protected_sessions {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.shader_cache_sessions {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.swapchains {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.queues {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.fences {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    let mut descriptor_entries: Vec<_> = capture
        .descriptors
        .iter()
        .filter(|((candidate, _), _)| *candidate == frame)
        .collect();
    descriptor_entries.sort_by_key(|((_, reference), _)| *reference);
    for (descriptor_occurrence, ((_, reference), descriptor)) in
        descriptor_entries.into_iter().enumerate()
    {
        let key = ResourceKey {
            kind: "descriptor".to_owned(),
            name: format!("{}:{}", catalog.label(reference.heap), reference.index),
            occurrence: descriptor_occurrence as u32,
            presented: false,
        };
        resources.push(ResourceDigest {
            id: ObjectId::NONE,
            key,
            fields: vec![
                ("kind".to_owned(), "descriptor".to_owned()),
                ("heap".to_owned(), catalog.label(reference.heap)),
                ("index".to_owned(), reference.index.to_string()),
                (
                    "descriptor".to_owned(),
                    catalog.bounded(&format!("{descriptor:?}")),
                ),
            ],
            content: Vec::new(),
        });
    }
    let mut events = Vec::new();
    let mut event_id = 0u32;
    if let Some(entry) = entry {
        for submission in &entry.submissions {
            match submission {
                d3d12::Submission::Execute { queue, commands } => {
                    for command in commands {
                        event_id += 1;
                        let mut event = debug_event(&catalog, event_id, &format!("{command:?}"));
                        event
                            .fields
                            .push(("queue".to_owned(), catalog.label(*queue)));
                        events.push(event);
                    }
                }
                d3d12::Submission::HostWrite {
                    resource,
                    offset,
                    data,
                } => {
                    event_id += 1;
                    events.push(EventDigest {
                        id: event_id,
                        label: "HostWrite".to_owned(),
                        fields: vec![
                            ("kind".to_owned(), "HostWrite".to_owned()),
                            ("resource".to_owned(), catalog.label(*resource)),
                            ("offset".to_owned(), offset.to_string()),
                            ("bytes".to_owned(), data.len().to_string()),
                            (
                                "hash".to_owned(),
                                format!("{:016x}", lampas_frame::diff::hash(data)),
                            ),
                        ],
                    });
                }
                d3d12::Submission::HostTextureWrite {
                    resource,
                    subresource,
                    data,
                    ..
                } => {
                    event_id += 1;
                    events.push(EventDigest {
                        id: event_id,
                        label: "HostTextureWrite".to_owned(),
                        fields: vec![
                            ("kind".to_owned(), "HostTextureWrite".to_owned()),
                            ("resource".to_owned(), catalog.label(*resource)),
                            ("subresource".to_owned(), subresource.to_string()),
                            ("bytes".to_owned(), data.len().to_string()),
                            (
                                "hash".to_owned(),
                                format!("{:016x}", lampas_frame::diff::hash(data)),
                            ),
                        ],
                    });
                }
                other => {
                    event_id += 1;
                    let mut event = debug_event(&catalog, event_id, &format!("{other:?}"));
                    let queue = other.queue();
                    if !queue.is_none() {
                        event
                            .fields
                            .push(("queue".to_owned(), catalog.label(queue)));
                    }
                    events.push(event);
                }
            }
        }
        if let Some(present) = entry.present {
            event_id += 1;
            let mut event = debug_event(&catalog, event_id, &format!("{present:?}"));
            event.label = "Present".to_owned();
            event.fields.push(("present".to_owned(), "true".to_owned()));
            events.push(event);
        }
    }
    let operations = entry.map_or(0, |value| {
        value.submissions.len() + usize::from(value.present.is_some())
    });
    FrameDigest {
        frame,
        events,
        resources,
        operations,
    }
}

fn d3d11_digest(
    capture: &lampas_direct3d::d3d11::Capture,
    frame: u32,
    content: bool,
) -> FrameDigest {
    let entry = capture.frames.get(&frame);
    let presented = entry
        .and_then(|value| value.present)
        .map(|present| present.image);
    let mut entries = Vec::new();
    for resource in capture.resources.values() {
        entries.push((
            resource.id,
            resource.resource.kind.kind_name().to_owned(),
            String::new(),
        ));
    }
    for (id, shader) in &capture.shaders {
        entries.push((*id, "shader".to_owned(), shader.stage.name().to_owned()));
    }
    for id in capture.input_layouts.keys() {
        entries.push((*id, "input layout".to_owned(), String::new()));
    }
    for id in capture.views.keys() {
        entries.push((*id, "view".to_owned(), String::new()));
    }
    for id in capture.states.keys() {
        entries.push((*id, "state".to_owned(), String::new()));
    }
    for id in &capture.class_linkages {
        entries.push((*id, "class linkage".to_owned(), String::new()));
    }
    for id in capture.class_instances.keys() {
        entries.push((*id, "class instance".to_owned(), String::new()));
    }
    for id in capture.queries.keys() {
        entries.push((*id, "query".to_owned(), String::new()));
    }
    for id in capture.counters.keys() {
        entries.push((*id, "counter".to_owned(), String::new()));
    }
    for id in capture.context_states.keys() {
        entries.push((*id, "context state".to_owned(), String::new()));
    }
    for id in capture.fences.keys() {
        entries.push((*id, "fence".to_owned(), String::new()));
    }
    for id in capture.command_lists.keys() {
        entries.push((*id, "command list".to_owned(), String::new()));
    }
    for id in capture.swapchains.keys() {
        entries.push((*id, "swapchain".to_owned(), String::new()));
    }
    let catalog = Catalog::build(entries, presented);
    let mut resources = Vec::new();
    for resource_entry in capture.resources.values() {
        let id = resource_entry.id;
        let kind = resource_entry.resource.kind.kind_name();
        let initial = match &resource_entry.resource.initial {
            Some(bytes) => format!("{}:{:016x}", bytes.len(), lampas_frame::diff::hash(bytes)),
            None => "none".to_owned(),
        };
        let fields = vec![
            ("kind".to_owned(), kind.to_owned()),
            (
                "desc".to_owned(),
                catalog.bounded(&format!("{:?}", resource_entry.resource.kind)),
            ),
            ("initial".to_owned(), initial),
        ];
        let content = if content {
            content_digests(&Source::D3D11(capture), frame, id)
        } else {
            Vec::new()
        };
        resources.push(resource(&catalog, id, fields, content));
    }
    for (id, shader) in &capture.shaders {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{shader:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.input_layouts {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.views {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.states {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for id in &capture.class_linkages {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), "linkage".to_owned())],
            Vec::new(),
        ));
    }
    for (id, (_, desc)) in &capture.class_instances {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{desc:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.queries {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.counters {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.context_states {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.fences {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.command_lists {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.swapchains {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    let mut events = Vec::new();
    let mut event_id = 0u32;
    if let Some(entry) = entry {
        for command in &entry.commands {
            event_id += 1;
            events.push(debug_event(&catalog, event_id, &format!("{command:?}")));
        }
        if let Some(present) = entry.present {
            event_id += 1;
            let mut event = debug_event(&catalog, event_id, &format!("{present:?}"));
            event.label = "Present".to_owned();
            event.fields.push(("present".to_owned(), "true".to_owned()));
            events.push(event);
        }
    }
    let operations = usize::from(entry.is_some());
    FrameDigest {
        frame,
        events,
        resources,
        operations,
    }
}

fn metal_digest(capture: &lampas_metal::file::Capture, frame: u32, content: bool) -> FrameDigest {
    let entry = capture.frames.get(&frame);
    let presented = entry.and_then(|value| value.present);
    let mut entries = Vec::new();
    for resource in capture.resources.values() {
        entries.push((
            resource.id,
            resource.resource.kind.kind_name().to_owned(),
            resource.resource.name.clone(),
        ));
    }
    for id in capture.libraries.keys() {
        entries.push((*id, "library".to_owned(), String::new()));
    }
    for (id, function) in &capture.functions {
        entries.push((*id, "function".to_owned(), function.name.clone()));
    }
    for id in capture.render_pipelines.keys() {
        entries.push((*id, "render pipeline".to_owned(), String::new()));
    }
    for id in capture.compute_pipelines.keys() {
        entries.push((*id, "compute pipeline".to_owned(), String::new()));
    }
    for id in capture.depth_stencil_states.keys() {
        entries.push((*id, "depth stencil state".to_owned(), String::new()));
    }
    for id in capture.samplers.keys() {
        entries.push((*id, "sampler".to_owned(), String::new()));
    }
    let catalog = Catalog::build(entries, presented);
    let mut resources = Vec::new();
    for resource_entry in capture.resources.values() {
        let id = resource_entry.id;
        let fields = vec![
            (
                "kind".to_owned(),
                resource_entry.resource.kind.kind_name().to_owned(),
            ),
            ("name".to_owned(), resource_entry.resource.name.clone()),
            (
                "resource".to_owned(),
                catalog.bounded(&format!("{:?}", resource_entry.resource)),
            ),
        ];
        let content = if content {
            content_digests(&Source::Metal(capture), frame, id)
        } else {
            Vec::new()
        };
        resources.push(resource(&catalog, id, fields, content));
    }
    for (id, library) in &capture.libraries {
        resources.push(resource(
            &catalog,
            *id,
            vec![
                ("kind".to_owned(), "library".to_owned()),
                ("source".to_owned(), library.source.to_string()),
                ("bytes".to_owned(), library.data.len().to_string()),
                (
                    "hash".to_owned(),
                    format!("{:016x}", lampas_frame::diff::hash(&library.data)),
                ),
            ],
            Vec::new(),
        ));
    }
    for (id, function) in &capture.functions {
        resources.push(resource(
            &catalog,
            *id,
            vec![
                ("kind".to_owned(), "function".to_owned()),
                ("library".to_owned(), catalog.label(function.library)),
                ("name".to_owned(), function.name.clone()),
            ],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.render_pipelines {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.compute_pipelines {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.depth_stencil_states {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    for (id, value) in &capture.samplers {
        resources.push(resource(
            &catalog,
            *id,
            vec![("value".to_owned(), catalog.bounded(&format!("{value:?}")))],
            Vec::new(),
        ));
    }
    let mut events = Vec::new();
    let mut event_id = 0u32;
    if let Some(entry) = entry {
        for command in &entry.commands {
            event_id += 1;
            events.push(debug_event(&catalog, event_id, &format!("{command:?}")));
        }
        if !entry.indirect_commands.is_empty() {
            event_id += 1;
            let debug = format!("{:?}", entry.indirect_commands);
            events.push(EventDigest {
                id: event_id,
                label: "IndirectCommands".to_owned(),
                fields: vec![
                    ("kind".to_owned(), "IndirectCommands".to_owned()),
                    ("value".to_owned(), catalog.bounded(&debug)),
                ],
            });
        }
        if let Some(present) = entry.present {
            event_id += 1;
            events.push(EventDigest {
                id: event_id,
                label: "Present".to_owned(),
                fields: vec![
                    ("kind".to_owned(), "Present".to_owned()),
                    ("image".to_owned(), catalog.label(present)),
                ],
            });
        }
    }
    let operations = usize::from(entry.is_some());
    FrameDigest {
        frame,
        events,
        resources,
        operations,
    }
}
