use std::path::Path;

use godray_core::{GraphicsApi, ObjectId};
use godray_format::Verification;
use godray_frame::diff::{
    Catalog, ContentData, ContentDigest, ContentSegment, ContentSlot, EventDigest, FrameDigest,
    ImageShape, Limits, ResourceDigest, ResourceKey, hash,
};
use godray_image::ImageCompareOptions;
use godray_model::ContentStage;
use godray_model::direct3d as d3d12;

use crate::Error;

enum Loaded {
    D3D12(Box<godray_direct3d::file::Capture>),
    D3D11(Box<godray_direct3d::d3d11::Capture>),
    Metal(Box<godray_metal::file::Capture>),
    Vulkan(Box<godray_frame::Capture>),
}

struct Side {
    api: GraphicsApi,
    capture: Loaded,
    digest: FrameDigest,
}

enum Source<'a> {
    D3D12(&'a godray_direct3d::file::Capture),
    D3D11(&'a godray_direct3d::d3d11::Capture),
    Metal(&'a godray_metal::file::Capture),
    Vulkan(&'a godray_frame::Capture),
}

impl Source<'_> {
    fn slices(
        &self,
        resource: ObjectId,
        frame: u32,
        stage: ContentStage,
    ) -> godray_query::adapter::content::ContentSlices<'_> {
        use godray_query::adapter::content::CaptureRef;
        let capture = match self {
            Self::D3D12(capture) => CaptureRef::Direct3D12(capture),
            Self::D3D11(capture) => CaptureRef::Direct3D11(capture),
            Self::Metal(capture) => CaptureRef::Metal(capture),
            Self::Vulkan(capture) => CaptureRef::Vulkan(capture),
        };
        godray_query::adapter::content::slices(capture, resource, frame, stage)
    }
}

impl godray_frame::diff::ContentSource for Source<'_> {
    fn segment_bytes(
        &self,
        resource: ObjectId,
        frame: u32,
        stage: ContentStage,
        slot: ContentSlot,
    ) -> Option<ContentData<'_>> {
        self.slices(resource, frame, stage)
            .slices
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
            .slices
            .into_iter()
            .find(|slice| slice.slot == slot)
            .and_then(|slice| slice.shape)
    }

    fn segment_diagnostic(
        &self,
        resource: ObjectId,
        frame: u32,
        stage: ContentStage,
        slot: ContentSlot,
    ) -> Option<String> {
        (slot == ContentSlot::Resource)
            .then(|| self.slices(resource, frame, stage))
            .and_then(|sliced| sliced.error)
    }
}

fn content_digests(source: &Source<'_>, frame: u32, resource: ObjectId) -> Vec<ContentDigest> {
    let mut digests = Vec::new();
    for stage in [ContentStage::Start, ContentStage::End] {
        let sliced = source.slices(resource, frame, stage);
        if sliced.slices.is_empty() {
            continue;
        }
        digests.push(ContentDigest {
            stage,
            segments: sliced
                .slices
                .iter()
                .map(|slice| ContentSegment {
                    slot: slice.slot,
                    bytes: slice.data.bytes().len() as u64,
                    hash: hash(slice.data.bytes()),
                })
                .collect(),
        });
    }
    digests
}

impl Side {
    fn load(path: &Path, frame: Option<u32>, content: bool) -> Result<Self, Error> {
        let api = godray_format::RawFile::open(path)?.api;
        match api {
            GraphicsApi::Direct3D12 => {
                let capture =
                    godray_direct3d::file::Capture::load_unannotated(path, Verification::Complete)?;
                let index = capture.select_frame(frame)?;
                let digest = d3d12_digest(&capture, index, content);
                Ok(Self {
                    api,
                    capture: Loaded::D3D12(Box::new(capture)),
                    digest,
                })
            }
            GraphicsApi::Direct3D11 => {
                let capture = godray_direct3d::d3d11::Capture::load_unannotated(
                    path,
                    Verification::Complete,
                )?;
                let index = capture.select_frame(frame)?;
                let digest = d3d11_digest(&capture, index, content);
                Ok(Self {
                    api,
                    capture: Loaded::D3D11(Box::new(capture)),
                    digest,
                })
            }
            GraphicsApi::Metal => {
                let capture =
                    godray_metal::file::Capture::load_unannotated(path, Verification::Complete)?;
                let index = capture.select_frame(frame)?;
                let digest = metal_digest(&capture, index, content);
                Ok(Self {
                    api,
                    capture: Loaded::Metal(Box::new(capture)),
                    digest,
                })
            }
            GraphicsApi::Vulkan => {
                let mut capture = godray_frame::Capture::load_metadata_unannotated(path)?;
                let index = crate::select_frame(&capture, path, frame)?;
                if content {
                    capture.attach_content(path, |candidate, _, _| candidate == index)?;
                }
                let model = godray_frame::Frame::build(&capture, index)?;
                crate::report::issues(&model);
                let digest = godray_frame::digest::build(&capture, &model);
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
    let difference = godray_frame::diff::compare(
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
    let text = crate::report::diff(
        left,
        right,
        left_side.digest.frame,
        right_side.digest.frame,
        &difference,
    );
    if fail_on_difference && !difference.identical {
        return Err(Error::CapturesDiffer.with_output(text));
    }
    Ok(text)
}

fn export_heatmaps(
    directory: &Path,
    difference: &godray_frame::diff::Difference,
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
            .expect("godray catalog covers every captured object"),
        fields,
        content,
    }
}

fn d3d12_pipeline_text(catalog: &Catalog, desc: &d3d12::PipelineDesc) -> String {
    fn bytes(data: &[u8]) -> String {
        if data.is_empty() {
            "-".to_owned()
        } else {
            format!("{}:{:016x}", data.len(), godray_frame::diff::hash(data))
        }
    }
    let object = |id: Option<ObjectId>| match id {
        Some(id) => catalog.label(id),
        None => "none".to_owned(),
    };
    match desc {
        d3d12::PipelineDesc::Graphics(graphics) => format!(
            "graphics root={} vs={} ps={} ds={} hs={} gs={} stream_output={:?} blend={:?} sample_mask={} raster={:?} depth={:?} input_layout={:?} strip_cut={} topology={} targets={} rtv={:?} dsv={} sample={}x{} node={} pso={} flags={}",
            object(graphics.root_signature),
            bytes(&graphics.vs),
            bytes(&graphics.ps),
            bytes(&graphics.ds),
            bytes(&graphics.hs),
            bytes(&graphics.gs),
            graphics.stream_output,
            graphics.blend_state,
            graphics.sample_mask,
            graphics.rasterizer_state,
            graphics.depth_stencil_state,
            graphics.input_layout,
            graphics.ib_strip_cut_value,
            graphics.primitive_topology_type,
            graphics.num_render_targets,
            graphics.rtv_formats,
            graphics.dsv_format,
            graphics.sample_count,
            graphics.sample_quality,
            graphics.node_mask,
            bytes(&graphics.cached_pso),
            graphics.flags,
        ),
        d3d12::PipelineDesc::Compute(compute) => format!(
            "compute root={} cs={} node={} pso={} flags={}",
            object(compute.root_signature),
            bytes(&compute.cs),
            compute.node_mask,
            bytes(&compute.cached_pso),
            compute.flags,
        ),
        d3d12::PipelineDesc::Stream(stream) => {
            let mut text = String::from("stream");
            for subobject in &stream.subobjects {
                use std::fmt::Write as _;
                let detail = match subobject {
                    d3d12::PipelineSubobject::RootSignature { root_signature } => {
                        format!("root={}", object(*root_signature))
                    }
                    d3d12::PipelineSubobject::VertexShader(data) => format!("vs={}", bytes(data)),
                    d3d12::PipelineSubobject::PixelShader(data) => format!("ps={}", bytes(data)),
                    d3d12::PipelineSubobject::DomainShader(data) => format!("ds={}", bytes(data)),
                    d3d12::PipelineSubobject::HullShader(data) => format!("hs={}", bytes(data)),
                    d3d12::PipelineSubobject::GeometryShader(data) => {
                        format!("gs={}", bytes(data))
                    }
                    d3d12::PipelineSubobject::ComputeShader(data) => format!("cs={}", bytes(data)),
                    d3d12::PipelineSubobject::AmplificationShader(data) => {
                        format!("as={}", bytes(data))
                    }
                    d3d12::PipelineSubobject::MeshShader(data) => format!("ms={}", bytes(data)),
                    d3d12::PipelineSubobject::CachedPso(data) => format!("pso={}", bytes(data)),
                    d3d12::PipelineSubobject::SerializedRootSignature(data) => {
                        format!("root_blob={}", bytes(data))
                    }
                    d3d12::PipelineSubobject::Psdb { session, flags } => {
                        format!("psdb={} flags={flags}", object(*session))
                    }
                    other => format!("{other:?}"),
                };
                let _ = write!(text, " {detail}");
            }
            text
        }
    }
}

fn d3d12_digest(
    capture: &godray_direct3d::file::Capture,
    frame: u32,
    content: bool,
) -> FrameDigest {
    let entry = capture.frames.get(&frame);
    let presented = entry
        .and_then(|value| value.present)
        .map(|present| present.image);
    let catalog = godray_query::adapter::identity::direct3d(capture, presented);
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
            vec![(
                "value".to_owned(),
                catalog.bounded(&d3d12_pipeline_text(&catalog, value)),
            )],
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
    let descriptor_label = |id: Option<ObjectId>| match id {
        Some(id) => catalog.label(id),
        None => "none".to_owned(),
    };
    let bounded_text = |text: String| {
        if text.len() <= 4096 {
            text
        } else {
            format!(
                "hash={:016x} len={}",
                godray_frame::diff::hash(text.as_bytes()),
                text.len()
            )
        }
    };
    for ((_, reference), descriptor) in descriptor_entries {
        let heap = catalog.label(reference.heap);
        let key = ResourceKey {
            kind: "descriptor".to_owned(),
            name: format!("{heap}:{}", reference.index),
            occurrence: 0,
            presented: false,
        };
        let text = match descriptor {
            d3d12::Descriptor::ConstantBufferView {
                buffer,
                offset,
                size,
            } => format!(
                "ConstantBufferView resource={} offset={offset} size={size}",
                descriptor_label(*buffer)
            ),
            d3d12::Descriptor::ShaderResourceView { resource, desc } => format!(
                "ShaderResourceView resource={} desc={desc:?}",
                descriptor_label(*resource)
            ),
            d3d12::Descriptor::UnorderedAccessView {
                resource,
                counter_resource,
                desc,
            } => format!(
                "UnorderedAccessView resource={} counter={} desc={desc:?}",
                descriptor_label(*resource),
                descriptor_label(*counter_resource)
            ),
            d3d12::Descriptor::RenderTargetView { resource, desc } => format!(
                "RenderTargetView resource={} desc={desc:?}",
                descriptor_label(*resource)
            ),
            d3d12::Descriptor::DepthStencilView { resource, desc } => format!(
                "DepthStencilView resource={} desc={desc:?}",
                descriptor_label(*resource)
            ),
            d3d12::Descriptor::Sampler(desc) => format!("Sampler {desc:?}"),
            d3d12::Descriptor::SamplerFeedbackUnorderedAccessView { resource, feedback } => {
                format!(
                    "SamplerFeedbackUnorderedAccessView resource={} feedback={}",
                    descriptor_label(*resource),
                    descriptor_label(*feedback)
                )
            }
        };
        resources.push(ResourceDigest {
            id: ObjectId::NONE,
            key,
            fields: vec![
                ("kind".to_owned(), "descriptor".to_owned()),
                ("heap".to_owned(), heap),
                ("index".to_owned(), reference.index.to_string()),
                ("descriptor".to_owned(), bounded_text(text)),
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
                                format!("{:016x}", godray_frame::diff::hash(data)),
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
                                format!("{:016x}", godray_frame::diff::hash(data)),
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
    capture: &godray_direct3d::d3d11::Capture,
    frame: u32,
    content: bool,
) -> FrameDigest {
    let entry = capture.frames.get(&frame);
    let presented = entry
        .and_then(|value| value.present)
        .map(|present| present.image);
    let catalog = godray_query::adapter::identity::direct3d11(capture, presented);
    let mut resources = Vec::new();
    for resource_entry in capture.resources.values() {
        let id = resource_entry.id;
        let kind = resource_entry.resource.kind.kind_name();
        let initial = match &resource_entry.resource.initial {
            Some(bytes) => format!("{}:{:016x}", bytes.len(), godray_frame::diff::hash(bytes)),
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

fn metal_digest(capture: &godray_metal::file::Capture, frame: u32, content: bool) -> FrameDigest {
    let entry = capture.frames.get(&frame);
    let presented = entry.and_then(|value| value.present);
    let catalog = godray_query::adapter::identity::metal(capture, presented);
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
                    format!("{:016x}", godray_frame::diff::hash(&library.data)),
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
