use std::path::Path;

use lampas_core::{GraphicsApi, ObjectId};
use lampas_format::Verification;
use lampas_frame::diff::{
    Catalog, ContentDigest, ContentDivergence, ContentSlot, Difference, EventDigest,
    EventDivergence, FieldDifference, FrameDigest, Limits, ResourceDigest, ResourceDivergence,
    ResourceKey, content_digest,
};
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
struct ContentDivergenceView {
    key: String,
    stage: &'static str,
    slot: Option<String>,
    left: String,
    right: String,
    first_difference: Option<FirstDifferenceView>,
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

impl lampas_frame::diff::ContentSource for Source<'_> {
    fn segment_bytes(
        &self,
        resource: ObjectId,
        frame: u32,
        stage: ContentStage,
        slot: ContentSlot,
    ) -> Option<&[u8]> {
        if !matches!(slot, ContentSlot::Resource) && !matches!(self, Self::Vulkan(_)) {
            return None;
        }
        match self {
            Self::D3D12(capture) => capture.content(frame, resource, stage),
            Self::D3D11(capture) => capture.content(frame, resource, stage),
            Self::Metal(capture) => capture.content(frame, resource, stage),
            Self::Vulkan(capture) => lampas_frame::diff::ContentSource::segment_bytes(
                *capture, resource, frame, stage, slot,
            ),
        }
    }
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
        },
    );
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

fn content_for<'a>(content: impl Fn(ContentStage) -> Option<&'a [u8]>) -> Vec<ContentDigest> {
    let mut digests = Vec::new();
    for stage in [ContentStage::Start, ContentStage::End] {
        if let Some(bytes) = content(stage) {
            digests.push(content_digest(stage, ContentSlot::Resource, bytes));
        }
    }
    digests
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
            content_for(|stage| capture.content(frame, id, stage))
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
            content_for(|stage| capture.content(frame, id, stage))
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
            content_for(|stage| capture.content(frame, id, stage))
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
