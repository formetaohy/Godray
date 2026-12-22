use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use lampas_core::{CallStack, CaptureEnvironment, GraphicsApi, ObjectId};
use lampas_format::{
    CaptureReader, CaptureStats, ChunkSpool, Section, SectionKind, SpoolTarget, Verification,
};
use lampas_model::ContentCaptureStats;
use lampas_model::ContentStage;
use lampas_model::annotation::Annotations;
use lampas_model::metal as md;
use thiserror::Error;

use crate::layout;

#[derive(Debug, Error)]
pub enum Error {
    #[error("capture: {0}")]
    Capture(#[from] lampas_format::Error),
    #[error("model: {0}")]
    Model(#[from] lampas_model::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("capture names graphics API {actual}, expected Metal")]
    UnexpectedApi { actual: GraphicsApi },
    #[error("capture carries no capture environment record")]
    MissingEnvironment,
    #[error("metal capture duplicates {kind} {id}")]
    DuplicateObject { kind: &'static str, id: u32 },
    #[error("metal capture {kind} {id} is missing")]
    MissingObject { kind: &'static str, id: u32 },
    #[error("metal capture frame {frame} is missing")]
    MissingFrame { frame: u32 },
    #[error("metal capture duplicates frame {frame}")]
    DuplicateFrame { frame: u32 },
    #[error("metal capture frame {frame} duplicates its {part}")]
    DuplicateFramePart { frame: u32, part: &'static str },
    #[error("metal capture frame {frame} is missing its {part}")]
    IncompleteFrame { frame: u32, part: &'static str },
    #[error("metal capture frame {frame} content capture statistics are inconsistent")]
    InvalidContentStats { frame: u32 },
    #[error("metal capture carries blocker: {0}")]
    Blocker(String),
    #[error("invalid metal override: {0}")]
    InvalidOverride(String),
    #[error("metal: {0}")]
    Metal(String),
}

#[derive(Clone, Debug)]
pub struct Resource {
    pub id: ObjectId,
    pub created: u32,
    pub resource: md::ResourceDesc,
}

#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub commands: Vec<md::Command>,
    pub indirect_commands: BTreeMap<ObjectId, Vec<Vec<md::IndirectCommand>>>,
    pub gpu_timings: Vec<md::GpuTiming>,
    pub event_stacks: BTreeMap<u32, u32>,
    pub function_tables: BTreeMap<ObjectId, md::FunctionTableState>,
    pub present: Option<ObjectId>,
    pub begun: bool,
    pub ended: bool,
}

#[derive(Clone, Debug)]
pub struct Capture {
    pub info: Option<md::CaptureInfo>,
    pub environment: CaptureEnvironment,
    pub device: Option<md::DeviceInfo>,
    pub resources: BTreeMap<ObjectId, Resource>,
    pub names: BTreeMap<ObjectId, String>,
    pub libraries: BTreeMap<ObjectId, md::Library>,
    pub dynamic_libraries: BTreeMap<ObjectId, md::DynamicLibrary>,
    pub functions: BTreeMap<ObjectId, md::Function>,
    pub function_descriptors: BTreeMap<ObjectId, md::FunctionDescriptor>,
    pub binary_functions: BTreeMap<ObjectId, md::BinaryFunction>,
    pub function_handles: BTreeMap<ObjectId, md::FunctionHandle>,
    pub pipeline_linking: BTreeMap<ObjectId, md::PipelineLinkingDesc>,
    pub pipeline_specializations: BTreeMap<ObjectId, md::RenderPipelineSpecialization>,
    pub render_pipelines: BTreeMap<ObjectId, md::RenderPipelineDesc>,
    pub compute_pipelines: BTreeMap<ObjectId, md::ComputePipelineDesc>,
    pub depth_stencil_states: BTreeMap<ObjectId, md::DepthStencilDesc>,
    pub samplers: BTreeMap<ObjectId, md::SamplerDesc>,
    pub argument_tables: BTreeMap<ObjectId, md::ArgumentTableDesc>,
    pub machine_learning_pipelines: BTreeMap<ObjectId, md::MachineLearningPipelineDesc>,
    pub heap_placements: BTreeMap<ObjectId, md::HeapPlacement>,
    pub texture_view_pools: BTreeMap<ObjectId, md::TextureViewPoolDesc>,
    pub texture_views: BTreeMap<ObjectId, md::TextureViewDesc>,
    pub residency_sets: BTreeMap<ObjectId, md::ResidencySetDesc>,
    pub residency_set_states: BTreeMap<ObjectId, md::ResidencySetState>,
    pub residency_set_attached: BTreeSet<ObjectId>,
    pub frames: BTreeMap<u32, Frame>,
    pub contents: BTreeMap<(u32, ObjectId, ContentStage), Vec<u8>>,
    pub content_reuses_start: BTreeSet<(u32, ObjectId)>,
    pub content_reuses: lampas_model::ContentReuseMap,
    pub content_part_reuses: lampas_model::ContentPartReuseMap,
    pub content_stats: BTreeMap<u32, ContentCaptureStats>,
    pub shader_overrides: BTreeSet<ObjectId>,
    pub event_edits: BTreeMap<(u32, u32, ObjectId), Vec<u8>>,
    pub stacks: BTreeMap<u32, CallStack>,
    pub resource_stacks: BTreeMap<ObjectId, u32>,
    pub annotations: Annotations,
    pub diagnostics: Vec<lampas_model::DiagnosticMessage>,
    pub blockers: Vec<String>,
    pub warnings: Vec<String>,
    pub stats: CaptureStats,
    pub file_bytes: u64,
    pub stored_bytes: u64,
    pub chunks: u64,
    pub path: PathBuf,
}

impl Capture {
    pub fn load(path: &Path, verification: Verification) -> Result<Self, Error> {
        let mut reader = CaptureReader::open(path, verification)?;
        let api = reader.api();
        if api != GraphicsApi::Metal {
            return Err(Error::UnexpectedApi { actual: api });
        }
        let mut capture = Self {
            info: None,
            environment: CaptureEnvironment::current(),
            device: None,
            resources: BTreeMap::new(),
            names: BTreeMap::new(),
            libraries: BTreeMap::new(),
            dynamic_libraries: BTreeMap::new(),
            functions: BTreeMap::new(),
            function_descriptors: BTreeMap::new(),
            binary_functions: BTreeMap::new(),
            function_handles: BTreeMap::new(),
            pipeline_linking: BTreeMap::new(),
            pipeline_specializations: BTreeMap::new(),
            render_pipelines: BTreeMap::new(),
            compute_pipelines: BTreeMap::new(),
            depth_stencil_states: BTreeMap::new(),
            samplers: BTreeMap::new(),
            argument_tables: BTreeMap::new(),
            machine_learning_pipelines: BTreeMap::new(),
            heap_placements: BTreeMap::new(),
            texture_view_pools: BTreeMap::new(),
            texture_views: BTreeMap::new(),
            residency_sets: BTreeMap::new(),
            residency_set_states: BTreeMap::new(),
            residency_set_attached: BTreeSet::new(),
            frames: BTreeMap::new(),
            contents: BTreeMap::new(),
            content_reuses_start: BTreeSet::new(),
            content_reuses: lampas_model::ContentReuseMap::new(),
            content_part_reuses: BTreeMap::new(),
            content_stats: BTreeMap::new(),
            shader_overrides: BTreeSet::new(),
            event_edits: BTreeMap::new(),
            stacks: BTreeMap::new(),
            resource_stacks: BTreeMap::new(),
            annotations: Annotations::default(),
            diagnostics: Vec::new(),
            blockers: Vec::new(),
            warnings: Vec::new(),
            stats: CaptureStats {
                api,
                chunks: 0,
                stream: lampas_format::StreamStats::default(),
            },
            file_bytes: 0,
            stored_bytes: 0,
            chunks: 0,
            path: path.to_owned(),
        };
        struct PendingBlock {
            frame: u32,
            stage: ContentStage,
            resource: ObjectId,
            data_len: u64,
            keys: Vec<[u8; 16]>,
        }
        struct PendingPartBlock {
            frame: u32,
            stage: ContentStage,
            resource: ObjectId,
            offset: u64,
            total: u64,
            data_len: u64,
            keys: Vec<[u8; 16]>,
        }
        let mut environment = None;
        let mut pending_blocks: Vec<PendingBlock> = Vec::new();
        let mut pending_part_blocks: Vec<PendingPartBlock> = Vec::new();
        let mut pending_parts: BTreeMap<
            (u32, ObjectId, ContentStage),
            Vec<lampas_model::ContentFragment>,
        > = BTreeMap::new();
        while let Some(chunk) = reader.next_metadata_chunk()? {
            capture.chunks += 1;
            if chunk.id == lampas_format::ids::ANNOTATION {
                capture
                    .annotations
                    .apply(&lampas_model::AnnotationRecord::decode(&chunk.data)?);
                continue;
            }
            let record = match md::Record::decode(chunk.id, &chunk.data) {
                Ok(record) => record,
                Err(lampas_model::Error::UnknownChunk(id)) => {
                    capture.warnings.push(format!("skipped unknown chunk {id}"));
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            match record {
                md::Record::CaptureInfo(info) => capture.info = Some(info),
                md::Record::CaptureEnvironment(info) => environment = Some(info),
                md::Record::Device(info) => capture.device = Some(info),
                md::Record::Resource {
                    id,
                    created,
                    resource,
                } => {
                    if capture
                        .resources
                        .insert(
                            id,
                            Resource {
                                id,
                                created,
                                resource,
                            },
                        )
                        .is_some()
                    {
                        return Err(Error::DuplicateObject {
                            kind: "resource",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::ObjectNamed { id, name } => {
                    capture.names.insert(id, name.clone());
                    if let Some(resource) = capture.resources.get_mut(&id) {
                        resource.resource.name = name;
                    }
                }
                md::Record::Library { id, library } => {
                    if capture.libraries.insert(id, library).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "library",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::DynamicLibrary { id, library } => {
                    if capture.dynamic_libraries.insert(id, library).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "dynamic library",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::Function { id, function } => {
                    if capture.functions.insert(id, function).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "function",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::FunctionDescriptor { id, descriptor } => {
                    if capture
                        .function_descriptors
                        .insert(id, descriptor)
                        .is_some()
                    {
                        return Err(Error::DuplicateObject {
                            kind: "function descriptor",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::BinaryFunction { id, binary } => {
                    if capture.binary_functions.insert(id, binary).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "binary function",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::FunctionHandle { id, handle } => {
                    if capture.function_handles.insert(id, handle).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "function handle",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::FunctionTableState {
                    frame,
                    table,
                    state,
                } => {
                    let entry = capture.frames.entry(frame).or_default();
                    if entry.function_tables.insert(table, state).is_some() {
                        return Err(Error::DuplicateFramePart {
                            frame,
                            part: "function table state",
                        });
                    }
                }
                md::Record::PipelineLinking { pipeline, linking } => {
                    if capture.pipeline_linking.insert(pipeline, linking).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "pipeline linking",
                            id: pipeline.raw(),
                        });
                    }
                }
                md::Record::PipelineSpecialization {
                    pipeline,
                    specialization,
                } => {
                    if capture
                        .pipeline_specializations
                        .insert(pipeline, specialization)
                        .is_some()
                    {
                        return Err(Error::DuplicateObject {
                            kind: "pipeline specialization",
                            id: pipeline.raw(),
                        });
                    }
                }
                md::Record::RenderPipeline { id, pipeline } => {
                    if capture.render_pipelines.insert(id, pipeline).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "render pipeline",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::ComputePipeline { id, desc } => {
                    if capture.compute_pipelines.insert(id, desc).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "compute pipeline",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::DepthStencilState { id, desc } => {
                    if capture.depth_stencil_states.insert(id, desc).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "depth stencil state",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::Sampler { id, desc } => {
                    if capture.samplers.insert(id, desc).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "sampler",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::ArgumentTable { id, desc } => {
                    if capture.argument_tables.insert(id, desc).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "argument table",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::FrameBegin(frame) => {
                    if frame == 0 {
                        return Err(Error::DuplicateFrame { frame });
                    }
                    let entry = capture.frames.entry(frame).or_default();
                    if entry.begun {
                        return Err(Error::DuplicateFrame { frame });
                    }
                    entry.begun = true;
                }
                md::Record::FrameEnd(frame) => {
                    let entry = capture.frames.entry(frame).or_default();
                    if entry.ended {
                        return Err(Error::DuplicateFramePart {
                            frame,
                            part: "end marker",
                        });
                    }
                    entry.ended = true;
                }
                md::Record::Commands { frame, commands } => {
                    capture
                        .frames
                        .entry(frame)
                        .or_default()
                        .commands
                        .extend(commands);
                }
                md::Record::IndirectCommands {
                    frame,
                    buffer,
                    slots,
                } => {
                    let entry = capture.frames.entry(frame).or_default();
                    if entry.indirect_commands.insert(buffer, slots).is_some() {
                        return Err(Error::DuplicateFramePart {
                            frame,
                            part: "indirect commands",
                        });
                    }
                }
                md::Record::Present { frame, texture } => {
                    let entry = capture.frames.entry(frame).or_default();
                    if entry.present.is_some() {
                        return Err(Error::DuplicateFramePart {
                            frame,
                            part: "present",
                        });
                    }
                    entry.present = Some(texture);
                }
                md::Record::GpuTiming { frame, timing } => {
                    capture
                        .frames
                        .entry(frame)
                        .or_default()
                        .gpu_timings
                        .push(timing);
                }
                md::Record::Content {
                    frame,
                    stage,
                    resource,
                    data,
                } => {
                    if capture
                        .contents
                        .insert((frame, resource, stage), data)
                        .is_some()
                    {
                        return Err(Error::DuplicateFramePart {
                            frame,
                            part: "content",
                        });
                    }
                }
                md::Record::ContentBlocks {
                    frame,
                    stage,
                    resource,
                    data_len,
                    keys,
                } => {
                    pending_blocks.push(PendingBlock {
                        frame,
                        stage,
                        resource,
                        data_len,
                        keys,
                    });
                }
                md::Record::ContentPart {
                    frame,
                    stage,
                    resource,
                    offset,
                    total,
                    data,
                } => {
                    pending_parts
                        .entry((frame, resource, stage))
                        .or_default()
                        .push(lampas_model::ContentFragment::data(offset, total, data));
                }
                md::Record::ContentPartBlocks {
                    frame,
                    stage,
                    resource,
                    offset,
                    total,
                    data_len,
                    keys,
                } => {
                    pending_part_blocks.push(PendingPartBlock {
                        frame,
                        stage,
                        resource,
                        offset,
                        total,
                        data_len,
                        keys,
                    });
                }
                md::Record::ContentReuse(reuse) => {
                    if !capture.resources.contains_key(&reuse.resource) {
                        return Err(Error::MissingObject {
                            kind: "resource",
                            id: reuse.resource.raw(),
                        });
                    }
                    if capture
                        .content_reuses
                        .insert((reuse.frame, reuse.resource, reuse.stage), reuse.source)
                        .is_some()
                    {
                        return Err(Error::DuplicateFramePart {
                            frame: reuse.frame,
                            part: "content reuse",
                        });
                    }
                    if reuse.stage == ContentStage::End
                        && reuse.source
                            == lampas_model::ContentSource::new(reuse.frame, ContentStage::Start)
                    {
                        capture
                            .content_reuses_start
                            .insert((reuse.frame, reuse.resource));
                    }
                }
                md::Record::ContentPartReuse(reuse) => {
                    if !capture.resources.contains_key(&reuse.resource) {
                        return Err(Error::MissingObject {
                            kind: "resource",
                            id: reuse.resource.raw(),
                        });
                    }
                    pending_parts
                        .entry((reuse.frame, reuse.resource, reuse.stage))
                        .or_default()
                        .push(lampas_model::ContentFragment::reuse(reuse));
                }
                md::Record::ContentStats { frame, stats } => {
                    if !stats.is_consistent() {
                        return Err(Error::InvalidContentStats { frame });
                    }
                    capture
                        .content_stats
                        .entry(frame)
                        .and_modify(|entry| entry.merge(&stats))
                        .or_insert(stats);
                }
                md::Record::Blocker(reason) => capture.blockers.push(reason),
                md::Record::Diagnostic(message) => capture.diagnostics.push(message),
                md::Record::Warning(reason) => capture.warnings.push(reason),
                md::Record::CallStack { id, stack } => {
                    capture.stacks.insert(id, stack);
                }
                md::Record::ResourceStack { resource, stack } => {
                    capture.resource_stacks.insert(resource, stack);
                }
                md::Record::EventStacks {
                    frame,
                    first,
                    stacks,
                } => {
                    let entry = capture.frames.entry(frame).or_default();
                    for (offset, stack) in stacks.into_iter().enumerate() {
                        if stack != 0 {
                            let event = first.saturating_add(offset as u32);
                            entry.event_stacks.insert(event, stack);
                        }
                    }
                }
                md::Record::MachineLearningPipeline { id, desc } => {
                    if capture
                        .machine_learning_pipelines
                        .insert(id, desc)
                        .is_some()
                    {
                        return Err(Error::DuplicateObject {
                            kind: "machine learning pipeline",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::HeapPlacement {
                    resource,
                    heap,
                    offset,
                } => {
                    if capture
                        .heap_placements
                        .insert(resource, md::HeapPlacement { heap, offset })
                        .is_some()
                    {
                        return Err(Error::DuplicateObject {
                            kind: "heap placement",
                            id: resource.raw(),
                        });
                    }
                }
                md::Record::TextureViewPool { id, desc } => {
                    if capture.texture_view_pools.insert(id, desc).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "texture view pool",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::TextureView { id, desc } => {
                    capture.texture_views.insert(id, desc);
                }
                md::Record::ResidencySet { id, desc } => {
                    if capture.residency_sets.insert(id, desc).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "residency set",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::ResidencySetState { set, state } => {
                    capture.residency_set_states.insert(set, state);
                }
                md::Record::ResidencySetQueueBinding { set, attached } => {
                    if attached {
                        capture.residency_set_attached.insert(set);
                    } else {
                        capture.residency_set_attached.remove(&set);
                    }
                }
            }
        }
        for PendingBlock {
            frame,
            stage,
            resource,
            data_len,
            keys,
        } in pending_blocks
        {
            let data = lampas_format::content::resolve_dedup_content(&mut reader, data_len, &keys)?;
            if capture
                .contents
                .insert((frame, resource, stage), data)
                .is_some()
            {
                return Err(Error::DuplicateFramePart {
                    frame,
                    part: "content",
                });
            }
        }
        for PendingPartBlock {
            frame,
            stage,
            resource,
            offset,
            total,
            data_len,
            keys,
        } in pending_part_blocks
        {
            let data = lampas_format::content::resolve_dedup_content(&mut reader, data_len, &keys)?;
            pending_parts
                .entry((frame, resource, stage))
                .or_default()
                .push(lampas_model::ContentFragment::data(offset, total, data));
        }
        capture.content_part_reuses = lampas_model::resolve_content_fragments(
            pending_parts,
            &mut capture.contents,
            &capture.content_reuses,
        )
        .map_err(|error| Error::Metal(format!("metal {error}")))?;
        for (object, name) in capture.annotations.renames() {
            capture.names.insert(*object, name.clone());
            if let Some(resource) = capture.resources.get_mut(object) {
                resource.resource.name = name.clone();
            }
        }
        let stats = reader.stats();
        capture.stats = stats;
        capture.file_bytes = reader.file_len();
        capture.stored_bytes = stats.stream.stored_bytes;
        capture.chunks = stats.chunks;
        capture.validate()?;
        capture.environment = environment.ok_or(Error::MissingEnvironment)?;
        Ok(capture)
    }

    fn validate(&self) -> Result<(), Error> {
        for (&id, table) in &self.argument_tables {
            if table.max_buffer_bind_count > 31
                || table.max_texture_bind_count > 128
                || table.max_sampler_state_bind_count > 16
            {
                return Err(Error::Metal(format!(
                    "metal argument table {} exceeds Metal 4 binding slot limits",
                    id.raw()
                )));
            }
        }
        for function in self.functions.values() {
            if !self.libraries.contains_key(&function.library) {
                return Err(Error::MissingObject {
                    kind: "library",
                    id: function.library.raw(),
                });
            }
        }
        for (&id, library) in &self.libraries {
            if library.library_type > md::LIBRARY_TYPE_DYNAMIC {
                return Err(Error::Metal(format!(
                    "metal library {} has unsupported type {}",
                    id.raw(),
                    library.library_type
                )));
            }
            if let Some(raw) = library.compile_options.language_version {
                let major = raw >> 16;
                let minor = raw & 0xffff;
                if major == 0 || minor > 9 {
                    return Err(Error::Metal(format!(
                        "metal library {} has invalid language version 0x{raw:x}",
                        id.raw()
                    )));
                }
            }
            let mut names = BTreeSet::new();
            for entry in &library.compile_options.preprocessor_macros {
                if entry.name.is_empty()
                    || !entry.name.bytes().enumerate().all(|(index, byte)| {
                        if index == 0 {
                            byte.is_ascii_alphabetic() || byte == b'_'
                        } else {
                            byte.is_ascii_alphanumeric() || byte == b'_'
                        }
                    })
                {
                    return Err(Error::Metal(format!(
                        "metal library {} has invalid preprocessor macro name {:?}",
                        id.raw(),
                        entry.name
                    )));
                }
                if !names.insert(entry.name.clone()) {
                    return Err(Error::Metal(format!(
                        "metal library {} defines preprocessor macro {} more than once",
                        id.raw(),
                        entry.name
                    )));
                }
                if entry.value.text().contains(['\n', '\r']) {
                    return Err(Error::Metal(format!(
                        "metal library {} preprocessor macro {} value contains a newline",
                        id.raw(),
                        entry.name
                    )));
                }
            }
            for &dependency in &library.dynamic_libraries {
                if !self.dynamic_libraries.contains_key(&dependency) {
                    return Err(Error::MissingObject {
                        kind: "dynamic library",
                        id: dependency.raw(),
                    });
                }
            }
        }
        for (&id, dynamic) in &self.dynamic_libraries {
            if dynamic.install_name.is_empty() {
                return Err(Error::Metal(format!(
                    "metal dynamic library {} has an empty install name",
                    id.raw()
                )));
            }
            match &dynamic.source {
                md::DynamicLibrarySource::Library(library) => {
                    let entry = self.libraries.get(library).ok_or(Error::MissingObject {
                        kind: "library",
                        id: library.raw(),
                    })?;
                    if entry.library_type != md::LIBRARY_TYPE_DYNAMIC {
                        return Err(Error::Metal(format!(
                            "metal dynamic library {} is created from library {} whose type is not dynamic",
                            id.raw(),
                            library.raw()
                        )));
                    }
                }
                md::DynamicLibrarySource::Binary(data) => {
                    if data.is_empty() {
                        return Err(Error::Metal(format!(
                            "metal dynamic library {} has no binary data",
                            id.raw()
                        )));
                    }
                }
            }
        }
        let mut library_visiting = Vec::new();
        let mut library_visited = BTreeSet::new();
        for &id in self.libraries.keys() {
            self.validate_library_chain(id, &mut library_visiting, &mut library_visited)?;
        }
        for (&id, descriptor) in &self.function_descriptors {
            self.require_function(id, "function descriptor")?;
            match descriptor {
                md::FunctionDescriptor::Specialized {
                    base, constants, ..
                } => {
                    self.require_function(*base, "specialized function base")?;
                    for constant in constants {
                        let expected = md::function_constant_data_size(constant.data_type)
                            .ok_or_else(|| {
                                Error::Metal(format!(
                                    "metal function constant type {} is not supported",
                                    constant.data_type
                                ))
                            })?;
                        if constant.data.len() != expected {
                            return Err(Error::Metal(format!(
                                "metal function constant holds {} bytes, expected {expected}",
                                constant.data.len()
                            )));
                        }
                    }
                }
                md::FunctionDescriptor::Legacy { constants, .. } => {
                    for constant in constants {
                        let expected = md::function_constant_data_size(constant.data_type)
                            .ok_or_else(|| {
                                Error::Metal(format!(
                                    "metal function constant type {} is not supported",
                                    constant.data_type
                                ))
                            })?;
                        if constant.data.len() != expected {
                            return Err(Error::Metal(format!(
                                "metal function constant holds {} bytes, expected {expected}",
                                constant.data.len()
                            )));
                        }
                    }
                }
                md::FunctionDescriptor::Stitched { functions, graph } => {
                    if functions.is_empty() {
                        return Err(Error::Metal(format!(
                            "metal stitched function descriptor {id} has no functions",
                            id = id.raw()
                        )));
                    }
                    for function in functions {
                        self.require_function(*function, "stitched function input")?;
                    }
                    let nodes = graph.nodes.len();
                    if graph
                        .output_node
                        .is_some_and(|index| index as usize >= nodes)
                    {
                        return Err(Error::Metal(format!(
                            "metal stitched function graph for {id} has an out-of-range output node",
                            id = id.raw()
                        )));
                    }
                    for node in &graph.nodes {
                        for argument in &node.arguments {
                            if let md::FunctionNodeArgument::Node(index) = argument
                                && *index as usize >= nodes
                            {
                                return Err(Error::Metal(format!(
                                    "metal stitched function graph for {id} references node {index} of {nodes}",
                                    id = id.raw()
                                )));
                            }
                        }
                        for dependency in &node.control_dependencies {
                            if *dependency as usize >= nodes {
                                return Err(Error::Metal(format!(
                                    "metal stitched function graph for {id} depends on node {dependency} of {nodes}",
                                    id = id.raw()
                                )));
                            }
                        }
                    }
                }
            }
        }
        let mut visiting = Vec::new();
        let mut visited = std::collections::BTreeSet::new();
        for &id in self.function_descriptors.keys() {
            self.validate_function_descriptor_chain(id, &mut visiting, &mut visited)?;
        }
        for binary in self.binary_functions.values() {
            self.require_function(binary.function, "binary function")?;
        }
        for (&id, handle) in &self.function_handles {
            self.validate_function_handle(id, handle)?;
        }
        for (&pipeline, linking) in &self.pipeline_linking {
            let render = self.render_pipelines.contains_key(&pipeline);
            let compute = self.compute_pipelines.contains_key(&pipeline);
            if !render && !compute {
                return Err(Error::MissingObject {
                    kind: "pipeline",
                    id: pipeline.raw(),
                });
            }
            let require_binary = |function: ObjectId| -> Result<(), Error> {
                if self.binary_functions.contains_key(&function) {
                    Ok(())
                } else {
                    Err(Error::MissingObject {
                        kind: "binary function",
                        id: function.raw(),
                    })
                }
            };
            let require_stage = |stage: &Option<Box<md::StageLinkingDesc>>| -> Result<(), Error> {
                if let Some(stage) = stage {
                    for &function in &stage.binary_functions {
                        require_binary(function)?;
                    }
                    for &library in &stage.preloaded_libraries {
                        if !self.dynamic_libraries.contains_key(&library) {
                            return Err(Error::MissingObject {
                                kind: "dynamic library",
                                id: library.raw(),
                            });
                        }
                    }
                }
                Ok(())
            };
            let require_static =
                |stage: &Option<Box<md::StageStaticLinking>>| -> Result<(), Error> {
                    if let Some(stage) = stage {
                        for function in stage
                            .function_descriptors
                            .iter()
                            .chain(&stage.private_function_descriptors)
                            .chain(stage.groups.iter().flat_map(|group| &group.functions))
                        {
                            self.require_function(*function, "static linked function")?;
                        }
                    }
                    Ok(())
                };
            let require_linked = |stage: &Option<Box<md::LinkedFunctionSet>>,
                                  what: &'static str|
             -> Result<(), Error> {
                if let Some(set) = stage {
                    for function in set
                        .functions
                        .iter()
                        .chain(&set.binary_functions)
                        .chain(&set.private_functions)
                        .chain(set.groups.iter().flat_map(|group| &group.functions))
                    {
                        self.require_function(*function, what)?;
                    }
                    for group in &set.groups {
                        if group.name.is_empty() {
                            return Err(Error::Metal(
                                "metal linked function group has an empty name".to_owned(),
                            ));
                        }
                    }
                }
                Ok(())
            };
            let require_libraries = |libraries: &[ObjectId]| -> Result<(), Error> {
                for &library in libraries {
                    if !self.dynamic_libraries.contains_key(&library) {
                        return Err(Error::MissingObject {
                            kind: "dynamic library",
                            id: library.raw(),
                        });
                    }
                }
                Ok(())
            };
            match linking {
                md::PipelineLinkingDesc::DynamicRender {
                    vertex,
                    fragment,
                    tile,
                    object,
                    mesh,
                    vertex_static,
                    fragment_static,
                    tile_static,
                    object_static,
                    mesh_static,
                    ..
                } => {
                    if !render {
                        return Err(Error::Metal(format!(
                            "metal pipeline linking for pipeline {} describes a render pipeline, but it is not a render pipeline",
                            pipeline.raw()
                        )));
                    }
                    for stage in [vertex, fragment, tile, object, mesh] {
                        require_stage(stage)?;
                    }
                    for stage in [
                        vertex_static,
                        fragment_static,
                        tile_static,
                        object_static,
                        mesh_static,
                    ] {
                        require_static(stage)?;
                    }
                }
                md::PipelineLinkingDesc::DynamicCompute {
                    stage,
                    static_linking,
                    ..
                } => {
                    if !compute {
                        return Err(Error::Metal(format!(
                            "metal pipeline linking for pipeline {} describes a compute pipeline, but it is not a compute pipeline",
                            pipeline.raw()
                        )));
                    }
                    require_stage(stage)?;
                    require_static(static_linking)?;
                }
                md::PipelineLinkingDesc::DerivedRender {
                    base,
                    vertex,
                    fragment,
                    tile,
                    object,
                    mesh,
                } => {
                    if !render || !self.render_pipelines.contains_key(base) {
                        return Err(Error::MissingObject {
                            kind: "render pipeline",
                            id: if render { base.raw() } else { pipeline.raw() },
                        });
                    }
                    for function in vertex
                        .iter()
                        .chain(fragment)
                        .chain(tile)
                        .chain(object)
                        .chain(mesh)
                    {
                        require_binary(*function)?;
                    }
                }
                md::PipelineLinkingDesc::DerivedCompute {
                    base,
                    binary_functions,
                } => {
                    if !compute || !self.compute_pipelines.contains_key(base) {
                        return Err(Error::MissingObject {
                            kind: "compute pipeline",
                            id: if compute { base.raw() } else { pipeline.raw() },
                        });
                    }
                    for function in binary_functions {
                        require_binary(*function)?;
                    }
                }
                md::PipelineLinkingDesc::LinkedRender {
                    vertex,
                    fragment,
                    tile,
                    object,
                    mesh,
                    preloaded_libraries,
                    ..
                } => {
                    let Some(desc) = self.render_pipelines.get(&pipeline) else {
                        return Err(Error::Metal(format!(
                            "metal pipeline linking for pipeline {} describes a render pipeline, but it is not a render pipeline",
                            pipeline.raw()
                        )));
                    };
                    require_linked(vertex, "vertex linked function")?;
                    require_linked(fragment, "fragment linked function")?;
                    require_linked(tile, "tile linked function")?;
                    require_linked(object, "object linked function")?;
                    require_linked(mesh, "mesh linked function")?;
                    require_libraries(preloaded_libraries)?;
                    let (allows_vertex, allows_tile, allows_mesh) = match desc {
                        md::RenderPipelineDesc::Vertex(_) => (true, false, false),
                        md::RenderPipelineDesc::Mesh(_) => (false, false, true),
                        md::RenderPipelineDesc::Tile(_) => (false, true, false),
                    };
                    if !allows_vertex && (vertex.is_some() || fragment.is_some()) {
                        return Err(Error::Metal(format!(
                            "metal linked render pipeline {} binds vertex or fragment functions to a non-vertex pipeline",
                            pipeline.raw()
                        )));
                    }
                    if !allows_mesh && (object.is_some() || mesh.is_some()) {
                        return Err(Error::Metal(format!(
                            "metal linked render pipeline {} binds object or mesh functions to a non-mesh pipeline",
                            pipeline.raw()
                        )));
                    }
                    if !allows_tile && tile.is_some() {
                        return Err(Error::Metal(format!(
                            "metal linked render pipeline {} binds tile functions to a non-tile pipeline",
                            pipeline.raw()
                        )));
                    }
                }
                md::PipelineLinkingDesc::LinkedCompute {
                    linked,
                    preloaded_libraries,
                    ..
                } => {
                    if !compute {
                        return Err(Error::Metal(format!(
                            "metal pipeline linking for pipeline {} describes a compute pipeline, but it is not a compute pipeline",
                            pipeline.raw()
                        )));
                    }
                    require_linked(linked, "compute linked function")?;
                    require_libraries(preloaded_libraries)?;
                }
                md::PipelineLinkingDesc::BinaryCompute { base, functions } => {
                    if !compute || !self.compute_pipelines.contains_key(base) {
                        return Err(Error::MissingObject {
                            kind: "compute pipeline",
                            id: if compute { base.raw() } else { pipeline.raw() },
                        });
                    }
                    for function in functions {
                        self.require_function(*function, "additional binary function")?;
                    }
                }
                md::PipelineLinkingDesc::BinaryRender {
                    base,
                    vertex,
                    fragment,
                    tile,
                } => {
                    if !render || !self.render_pipelines.contains_key(base) {
                        return Err(Error::MissingObject {
                            kind: "render pipeline",
                            id: if render { base.raw() } else { pipeline.raw() },
                        });
                    }
                    for function in vertex.iter().chain(fragment).chain(tile) {
                        self.require_function(*function, "additional binary function")?;
                    }
                }
            }
        }
        for (&pipeline, specialization) in &self.pipeline_specializations {
            self.validate_pipeline_specialization(pipeline, specialization)?;
        }
        for pipeline in self.render_pipelines.values() {
            match pipeline {
                md::RenderPipelineDesc::Vertex(pipeline) => {
                    self.require_function(pipeline.vertex_function, "vertex function")?;
                    if let Some(fragment) = pipeline.fragment_function {
                        self.require_function(fragment, "fragment function")?;
                    }
                    if pipeline.color_attachment_mapping_state
                        > md::COLOR_ATTACHMENT_MAPPING_INHERITED
                    {
                        return Err(Error::Metal(format!(
                            "metal render pipeline color attachment mapping state {} is invalid",
                            pipeline.color_attachment_mapping_state
                        )));
                    }
                    if let Some(descriptor) = &pipeline.vertex_descriptor {
                        if descriptor.attributes.len() > 31 || descriptor.layouts.len() > 31 {
                            return Err(Error::Metal(
                                "metal render pipeline vertex descriptor exceeds 31 entries"
                                    .to_owned(),
                            ));
                        }
                        for attribute in descriptor.attributes.iter().flatten() {
                            if attribute.format == 0 || attribute.buffer_index >= 31 {
                                return Err(Error::Metal(
                                    "metal render pipeline vertex attribute is out of range"
                                        .to_owned(),
                                ));
                            }
                        }
                        for layout in &descriptor.layouts {
                            if layout.step_function > 4 {
                                return Err(Error::Metal(
                                    "metal render pipeline vertex step function is out of range"
                                        .to_owned(),
                                ));
                            }
                        }
                    }
                }
                md::RenderPipelineDesc::Mesh(pipeline) => {
                    if let Some(object) = pipeline.object_function {
                        self.require_function(object, "object function")?;
                    }
                    if pipeline.color_attachment_mapping_state
                        > md::COLOR_ATTACHMENT_MAPPING_INHERITED
                    {
                        return Err(Error::Metal(format!(
                            "metal render pipeline color attachment mapping state {} is invalid",
                            pipeline.color_attachment_mapping_state
                        )));
                    }
                    if let Some(mesh) = pipeline.mesh_function {
                        self.require_function(mesh, "mesh function")?;
                    }
                    if let Some(fragment) = pipeline.fragment_function {
                        self.require_function(fragment, "fragment function")?;
                    }
                    if pipeline.payload_memory_length > 16 * 1024 {
                        return Err(Error::Metal(format!(
                            "metal mesh render pipeline payload is {} bytes, exceeding the 16384-byte limit",
                            pipeline.payload_memory_length
                        )));
                    }
                }
                md::RenderPipelineDesc::Tile(pipeline) => {
                    self.require_function(pipeline.tile_function, "tile function")?;
                }
            }
        }
        for pipeline in self.compute_pipelines.values() {
            self.require_function(pipeline.function, "compute function")?;
        }
        for (&id, pipeline) in &self.machine_learning_pipelines {
            self.require_function(pipeline.function, "machine learning function")?;
            let mut input_indices = BTreeSet::new();
            for input in &pipeline.input_dimensions {
                if input.buffer_index > 30 {
                    return Err(Error::Metal(format!(
                        "metal machine learning pipeline {} sets input dimensions for buffer index {} beyond 30",
                        id.raw(),
                        input.buffer_index
                    )));
                }
                if !input_indices.insert(input.buffer_index) {
                    return Err(Error::Metal(format!(
                        "metal machine learning pipeline {} sets input dimensions for buffer index {} more than once",
                        id.raw(),
                        input.buffer_index
                    )));
                }
                if input.dimensions.len() > md::MAX_TENSOR_RANK {
                    return Err(Error::Metal(format!(
                        "metal machine learning pipeline {} input dimensions have rank {} exceeding {}",
                        id.raw(),
                        input.dimensions.len(),
                        md::MAX_TENSOR_RANK
                    )));
                }
                if input.dimensions.contains(&0) {
                    return Err(Error::Metal(format!(
                        "metal machine learning pipeline {} input dimensions contain zero",
                        id.raw()
                    )));
                }
            }
            for binding in &pipeline.bindings {
                if binding.binding_type == md::BINDING_TYPE_TENSOR {
                    if binding.index > 30 {
                        return Err(Error::Metal(format!(
                            "metal machine learning pipeline {} binds tensor at buffer index {} beyond 30",
                            id.raw(),
                            binding.index
                        )));
                    }
                    let Some(data_type) = binding.tensor_data_type else {
                        return Err(Error::Metal(format!(
                            "metal machine learning pipeline {} tensor binding {:?} has no data type",
                            id.raw(),
                            binding.name
                        )));
                    };
                    if md::tensor_data_type_size(data_type).is_none() {
                        return Err(Error::Metal(format!(
                            "metal machine learning pipeline {} tensor binding {:?} has unsupported data type {}",
                            id.raw(),
                            binding.name,
                            data_type
                        )));
                    }
                    if let Some(dimensions) = &binding.dimensions {
                        if dimensions.len() > md::MAX_TENSOR_RANK {
                            return Err(Error::Metal(format!(
                                "metal machine learning pipeline {} tensor binding {:?} dimensions exceed rank {}",
                                id.raw(),
                                binding.name,
                                md::MAX_TENSOR_RANK
                            )));
                        }
                        if dimensions.contains(&0) {
                            return Err(Error::Metal(format!(
                                "metal machine learning pipeline {} tensor binding {:?} has a zero dimension",
                                id.raw(),
                                binding.name
                            )));
                        }
                    }
                } else if binding.tensor_data_type.is_some() || binding.dimensions.is_some() {
                    return Err(Error::Metal(format!(
                        "metal machine learning pipeline {} non-tensor binding {:?} carries tensor metadata",
                        id.raw(),
                        binding.name
                    )));
                }
            }
        }
        for resource in self.resources.values() {
            if let md::ResourceKind::AccelerationStructure(acceleration) = &resource.resource.kind
                && let Some(descriptor) = &acceleration.descriptor
            {
                self.validate_acceleration_descriptor(descriptor)?;
            }
            match &resource.resource.kind {
                md::ResourceKind::VisibleFunctionTable(desc)
                | md::ResourceKind::IntersectionFunctionTable(desc) => {
                    self.validate_function_table_desc(resource.id, desc)?;
                }
                md::ResourceKind::Tensor(desc) => {
                    self.validate_tensor_desc(resource.id, desc)?;
                }
                md::ResourceKind::Heap(desc) if desc.heap_type > 2 => {
                    return Err(Error::Metal(format!(
                        "metal heap {} has unsupported heap type {}",
                        resource.id.raw(),
                        desc.heap_type
                    )));
                }
                _ => {}
            }
        }
        for (&resource, placement) in &self.heap_placements {
            let heap = self.require_resource(placement.heap)?;
            let md::ResourceKind::Heap(heap_desc) = heap.resource.kind else {
                return Err(Error::Metal(format!(
                    "metal heap placement for resource {resource} references resource {} which is not a heap",
                    placement.heap.raw()
                )));
            };
            let entry = self.require_resource(resource)?;
            match &entry.resource.kind {
                md::ResourceKind::Buffer(desc) => {
                    if let Some(offset) = placement.offset
                        && offset
                            .checked_add(desc.length)
                            .is_none_or(|end| end > heap_desc.size)
                    {
                        return Err(Error::Metal(format!(
                            "metal buffer {resource} placement at offset {offset} with {} bytes exceeds heap {} of {} bytes",
                            desc.length,
                            placement.heap.raw(),
                            heap_desc.size
                        )));
                    }
                }
                md::ResourceKind::Texture(_) | md::ResourceKind::AccelerationStructure(_) => {
                    if let Some(offset) = placement.offset
                        && offset >= heap_desc.size
                    {
                        return Err(Error::Metal(format!(
                            "metal resource {resource} placement offset {offset} is outside heap {} of {} bytes",
                            placement.heap.raw(),
                            heap_desc.size
                        )));
                    }
                }
                _ => {
                    return Err(Error::Metal(format!(
                        "metal heap placement is attached to resource {resource} of kind {}",
                        entry.resource.kind.kind_name()
                    )));
                }
            }
        }
        let valid_allocation = |id: ObjectId| -> bool {
            matches!(
                self.resources.get(&id).map(|entry| &entry.resource.kind),
                Some(
                    md::ResourceKind::Buffer(_)
                        | md::ResourceKind::Texture(_)
                        | md::ResourceKind::IndirectCommandBuffer(_)
                        | md::ResourceKind::AccelerationStructure(_)
                        | md::ResourceKind::VisibleFunctionTable(_)
                        | md::ResourceKind::IntersectionFunctionTable(_)
                        | md::ResourceKind::Tensor(_)
                        | md::ResourceKind::Heap(_)
                )
            )
        };
        for (&id, pool) in &self.texture_view_pools {
            if pool.resource_view_count > 1_000_000 {
                return Err(Error::Metal(format!(
                    "metal texture view pool #{id} declares {} views, which exceeds 1000000",
                    pool.resource_view_count
                )));
            }
        }
        let mut view_slots = BTreeSet::new();
        for (&id, view) in &self.texture_views {
            let pool = self
                .texture_view_pools
                .get(&view.pool)
                .ok_or(Error::MissingObject {
                    kind: "texture view pool",
                    id: view.pool.raw(),
                })?;
            if view.index >= pool.resource_view_count {
                return Err(Error::Metal(format!(
                    "metal texture view #{id} uses slot {} beyond pool #{} with {} views",
                    view.index,
                    view.pool.raw(),
                    pool.resource_view_count
                )));
            }
            if !view_slots.insert((view.pool, view.index)) {
                return Err(Error::Metal(format!(
                    "metal texture view #{id} duplicates slot {} in pool #{}",
                    view.index,
                    view.pool.raw()
                )));
            }
            match &view.source {
                md::TextureViewSource::Texture {
                    texture,
                    descriptor,
                } => {
                    let entry = self.require_texture(*texture)?;
                    if let md::ResourceKind::Texture(source) = &entry.resource.kind
                        && let Some(descriptor) = descriptor
                    {
                        if descriptor.texture_type > 9 {
                            return Err(Error::Metal(format!(
                                "metal texture view #{id} has unsupported texture type {}",
                                descriptor.texture_type
                            )));
                        }
                        if descriptor.level_length == 0 || descriptor.slice_length == 0 {
                            return Err(Error::Metal(format!(
                                "metal texture view #{id} has an empty level or slice range"
                            )));
                        }
                        if descriptor
                            .level_location
                            .checked_add(descriptor.level_length)
                            .is_none_or(|end| end > source.mipmap_level_count.max(1))
                        {
                            return Err(Error::Metal(format!(
                                "metal texture view #{id} level range {}+{} exceeds {} mip levels of texture #{}",
                                descriptor.level_location,
                                descriptor.level_length,
                                source.mipmap_level_count.max(1),
                                texture.raw()
                            )));
                        }
                        let slice_limit = match source.texture_type {
                            5 => 6,
                            6 => source.array_length.max(1).saturating_mul(6),
                            7 => source.depth.max(1),
                            _ => source.array_length.max(1),
                        };
                        if descriptor
                            .slice_location
                            .checked_add(descriptor.slice_length)
                            .is_none_or(|end| end > slice_limit)
                        {
                            return Err(Error::Metal(format!(
                                "metal texture view #{id} slice range {}+{} exceeds {slice_limit} slices of texture #{}",
                                descriptor.slice_location,
                                descriptor.slice_length,
                                texture.raw()
                            )));
                        }
                        if descriptor.swizzle.iter().any(|value| *value > 5) {
                            return Err(Error::Metal(format!(
                                "metal texture view #{id} has an invalid swizzle component"
                            )));
                        }
                    }
                }
                md::TextureViewSource::Buffer {
                    buffer,
                    descriptor,
                    offset,
                    bytes_per_row,
                } => {
                    let length = self.buffer_length(*buffer)?;
                    if *offset > length {
                        return Err(Error::Metal(format!(
                            "metal texture view #{id} buffer offset {offset} exceeds buffer #{} length {length}",
                            buffer.raw()
                        )));
                    }
                    if *bytes_per_row == 0 {
                        return Err(Error::Metal(format!(
                            "metal texture view #{id} buffer view has zero bytesPerRow"
                        )));
                    }
                    if descriptor.texture_type > 9 {
                        return Err(Error::Metal(format!(
                            "metal texture view #{id} buffer view has unsupported texture type {}",
                            descriptor.texture_type
                        )));
                    }
                    if descriptor.width == 0
                        || descriptor.height == 0
                        || descriptor.depth == 0
                        || descriptor.mipmap_level_count == 0
                        || descriptor.sample_count == 0
                        || descriptor.array_length == 0
                    {
                        return Err(Error::Metal(format!(
                            "metal texture view #{id} buffer view has a zero descriptor dimension"
                        )));
                    }
                }
            }
        }
        for (&set, desc) in &self.residency_sets {
            if desc.initial_capacity > 1_000_000 {
                return Err(Error::Metal(format!(
                    "metal residency set #{set} initial capacity {} exceeds 1000000",
                    desc.initial_capacity
                )));
            }
        }
        for (&set, state) in &self.residency_set_states {
            if !self.residency_sets.contains_key(&set) {
                return Err(Error::MissingObject {
                    kind: "residency set",
                    id: set.raw(),
                });
            }
            for &resource in &state.resources {
                if !valid_allocation(resource) {
                    return Err(Error::MissingObject {
                        kind: "residency allocation",
                        id: resource.raw(),
                    });
                }
            }
        }
        for &set in &self.residency_set_attached {
            if !self.residency_sets.contains_key(&set) {
                return Err(Error::MissingObject {
                    kind: "residency set",
                    id: set.raw(),
                });
            }
        }
        for (&(frame, resource, stage), &source) in &self.content_reuses {
            let entry = self.require_resource(resource)?;
            if matches!(
                entry.resource.kind,
                md::ResourceKind::IndirectCommandBuffer(_)
                    | md::ResourceKind::AccelerationStructure(_)
                    | md::ResourceKind::VisibleFunctionTable(_)
                    | md::ResourceKind::IntersectionFunctionTable(_)
                    | md::ResourceKind::Heap(_)
                    | md::ResourceKind::Fence
                    | md::ResourceKind::Event(_)
            ) {
                return Err(Error::Metal(format!(
                    "metal frame {frame} reuses content for resource {} that carries no content",
                    resource.raw()
                )));
            }
            if let Err(message) = lampas_model::validate_content_reuse(
                &self.contents,
                &self.content_reuses,
                resource,
                frame,
                stage,
                source,
            ) {
                if stage == ContentStage::End
                    && source == lampas_model::ContentSource::new(frame, ContentStage::Start)
                {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} reuses missing start content for resource {}",
                        resource.raw()
                    )));
                }
                return Err(Error::Metal(format!(
                    "metal frame {frame} content reuse for resource {} at {stage} is invalid: {message}",
                    resource.raw()
                )));
            }
        }
        for ((frame, resource, _), data) in &self.contents {
            let entry = self.require_resource(*resource)?;
            if matches!(
                entry.resource.kind,
                md::ResourceKind::IndirectCommandBuffer(_)
            ) {
                return Err(Error::Metal(format!(
                    "metal frame {frame} holds content for indirect command buffer {}",
                    resource.raw()
                )));
            }
            if matches!(
                entry.resource.kind,
                md::ResourceKind::AccelerationStructure(_)
                    | md::ResourceKind::VisibleFunctionTable(_)
                    | md::ResourceKind::IntersectionFunctionTable(_)
                    | md::ResourceKind::Heap(_)
                    | md::ResourceKind::Fence
                    | md::ResourceKind::Event(_)
            ) {
                return Err(Error::Metal(format!(
                    "metal frame {frame} holds content for resource {} that carries no content",
                    resource.raw()
                )));
            }
            let expected = layout::content_size(&entry.resource).map_err(Error::Metal)?;
            if data.len() as u64 != expected {
                return Err(Error::Metal(format!(
                    "metal frame {frame} content for resource {} has {} bytes, expected {expected}",
                    resource.raw(),
                    data.len()
                )));
            }
            if !self.frames.contains_key(frame)
                && !self
                    .content_reuses
                    .values()
                    .any(|source| source.frame == *frame)
                && !self
                    .content_part_reuses
                    .values()
                    .flatten()
                    .any(|reuse| reuse.source.frame == *frame)
            {
                return Err(Error::MissingFrame { frame: *frame });
            }
        }
        for (&frame, entry) in &self.frames {
            if !entry.begun {
                return Err(Error::IncompleteFrame {
                    frame,
                    part: "begin marker",
                });
            }
            if !entry.ended {
                return Err(Error::IncompleteFrame {
                    frame,
                    part: "end marker",
                });
            }
            if let Some(texture) = entry.present {
                let resource = self.require_resource(texture)?;
                if !matches!(resource.resource.kind, md::ResourceKind::Texture(_)) {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} presents resource {} which is not a texture",
                        texture.raw()
                    )));
                }
                if resource.created > frame {
                    return Err(Error::MissingObject {
                        kind: "texture",
                        id: texture.raw(),
                    });
                }
            }
            for command in &entry.commands {
                self.validate_command(frame, command)?;
            }
            for (&table, state) in &entry.function_tables {
                self.validate_function_table_state(frame, table, state)?;
            }
            let command_count = u32::try_from(entry.commands.len()).unwrap_or(u32::MAX);
            for timing in &entry.gpu_timings {
                if timing.first_event == 0
                    || timing.last_event < timing.first_event
                    || timing.last_event > command_count
                {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} gpu timing events {}..{} are outside {} commands",
                        timing.first_event,
                        timing.last_event,
                        entry.commands.len()
                    )));
                }
                if timing.end_nanoseconds < timing.start_nanoseconds {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} gpu timing ends before it starts"
                    )));
                }
            }
            for (&buffer, slots) in &entry.indirect_commands {
                self.validate_indirect_commands(frame, buffer, slots)?;
            }
        }
        Ok(())
    }

    fn validate_indirect_commands(
        &self,
        frame: u32,
        buffer: ObjectId,
        slots: &[Vec<md::IndirectCommand>],
    ) -> Result<(), Error> {
        let entry = self.require_resource(buffer)?;
        let md::ResourceKind::IndirectCommandBuffer(desc) = entry.resource.kind else {
            return Err(Error::Metal(format!(
                "metal frame {frame} holds indirect commands for resource {}, which is not an indirect command buffer",
                buffer.raw()
            )));
        };
        if slots.len() > desc.max_command_count as usize {
            return Err(Error::Metal(format!(
                "metal frame {frame} indirect command buffer {} holds {} command slots, but its descriptor allows {}",
                buffer.raw(),
                slots.len(),
                desc.max_command_count
            )));
        }
        for commands in slots {
            for command in commands {
                if command.is_compute() != desc.compute() {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} indirect command buffer {} mixes render and compute commands",
                        buffer.raw()
                    )));
                }
                match command {
                    md::IndirectCommand::Render(command) => match command {
                        md::IndirectRenderCommand::SetRenderPipelineState(Some(pipeline))
                            if !self.render_pipelines.contains_key(pipeline) =>
                        {
                            return Err(Error::MissingObject {
                                kind: "render pipeline",
                                id: pipeline.raw(),
                            });
                        }
                        md::IndirectRenderCommand::SetVertexBuffer {
                            resource: Some(resource),
                            offset,
                            ..
                        }
                        | md::IndirectRenderCommand::SetVertexBufferStride {
                            resource: Some(resource),
                            offset,
                            ..
                        }
                        | md::IndirectRenderCommand::SetFragmentBuffer {
                            resource: Some(resource),
                            offset,
                            ..
                        }
                        | md::IndirectRenderCommand::SetObjectBuffer {
                            resource: Some(resource),
                            offset,
                            ..
                        }
                        | md::IndirectRenderCommand::SetMeshBuffer {
                            resource: Some(resource),
                            offset,
                            ..
                        } => {
                            self.validate_buffer_offset(*resource, *offset)?;
                        }
                        md::IndirectRenderCommand::DrawIndexedPrimitives(draw) => {
                            if let Some(buffer) = draw.index_buffer {
                                self.validate_buffer_offset(buffer, draw.index_buffer_offset)?;
                            }
                        }
                        md::IndirectRenderCommand::DrawPatches(draw) => {
                            if let Some(buffer) = draw.patch_index_buffer {
                                self.validate_buffer_offset(
                                    buffer,
                                    draw.patch_index_buffer_offset,
                                )?;
                            }
                            self.validate_buffer_offset(
                                draw.tessellation_factor_buffer,
                                draw.tessellation_factor_buffer_offset,
                            )?;
                        }
                        md::IndirectRenderCommand::DrawIndexedPatches(draw) => {
                            if let Some(buffer) = draw.patch_index_buffer {
                                self.validate_buffer_offset(
                                    buffer,
                                    draw.patch_index_buffer_offset,
                                )?;
                            }
                            self.validate_buffer_offset(
                                draw.control_point_index_buffer,
                                draw.control_point_index_buffer_offset,
                            )?;
                            self.validate_buffer_offset(
                                draw.tessellation_factor_buffer,
                                draw.tessellation_factor_buffer_offset,
                            )?;
                        }
                        md::IndirectRenderCommand::SetDepthStencilState(Some(state))
                            if !self.depth_stencil_states.contains_key(state) =>
                        {
                            return Err(Error::MissingObject {
                                kind: "depth stencil state",
                                id: state.raw(),
                            });
                        }
                        _ => {}
                    },
                    md::IndirectCommand::Compute(command) => match command {
                        md::IndirectComputeCommand::SetComputePipelineState(Some(pipeline))
                            if !self.compute_pipelines.contains_key(pipeline) =>
                        {
                            return Err(Error::MissingObject {
                                kind: "compute pipeline",
                                id: pipeline.raw(),
                            });
                        }
                        md::IndirectComputeCommand::SetKernelBuffer {
                            resource: Some(resource),
                            offset,
                            ..
                        }
                        | md::IndirectComputeCommand::SetKernelBufferStride {
                            resource: Some(resource),
                            offset,
                            ..
                        } => {
                            self.validate_buffer_offset(*resource, *offset)?;
                        }
                        _ => {}
                    },
                }
            }
        }
        Ok(())
    }

    fn validate_buffer_offset(&self, resource: ObjectId, offset: u64) -> Result<(), Error> {
        let entry = self.require_buffer(resource)?;
        match entry.resource.kind {
            md::ResourceKind::Buffer(desc) => {
                if offset > desc.length {
                    return Err(Error::Metal(format!(
                        "metal indirect command binds buffer {} at offset {offset} beyond its {}-byte length",
                        resource.raw(),
                        desc.length
                    )));
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn validate_command(&self, frame: u32, command: &md::Command) -> Result<(), Error> {
        match command {
            md::Command::BeginRenderPass(desc) => {
                if desc.encoder_options
                    & !(md::RENDER_ENCODER_OPTION_SUSPENDING | md::RENDER_ENCODER_OPTION_RESUMING)
                    != 0
                {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} render pass has unknown encoder options 0x{:x}",
                        desc.encoder_options
                    )));
                }
                for attachment in desc.color_attachments.iter().flatten() {
                    self.require_texture(attachment.texture)?;
                    if let Some(resolve) = attachment.resolve_texture {
                        self.require_texture(resolve)?;
                    }
                }
                if let Some(attachment) = &desc.depth_attachment {
                    self.require_texture(attachment.texture)?;
                    if let Some(resolve) = attachment.resolve_texture {
                        self.require_texture(resolve)?;
                    }
                }
                if let Some(attachment) = &desc.stencil_attachment {
                    self.require_texture(attachment.texture)?;
                    if let Some(resolve) = attachment.resolve_texture {
                        self.require_texture(resolve)?;
                    }
                }
                if let Some(buffer) = desc.visibility_result_buffer {
                    let _ = self.require_buffer(buffer)?;
                }
            }
            md::Command::SetVisibilityResultMode { offset, .. } => {
                if !offset.is_multiple_of(8) {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} visibility result offset {offset} is not a multiple of 8"
                    )));
                }
            }
            md::Command::SetRenderPipelineState(Some(pipeline)) => {
                if !self.render_pipelines.contains_key(pipeline) {
                    return Err(Error::MissingObject {
                        kind: "render pipeline",
                        id: pipeline.raw(),
                    });
                }
            }
            md::Command::SetComputePipelineState(Some(pipeline)) => {
                if !self.compute_pipelines.contains_key(pipeline) {
                    return Err(Error::MissingObject {
                        kind: "compute pipeline",
                        id: pipeline.raw(),
                    });
                }
            }
            md::Command::SetVertexBuffer {
                resource: Some(resource),
                offset,
                ..
            }
            | md::Command::SetFragmentBuffer {
                resource: Some(resource),
                offset,
                ..
            }
            | md::Command::SetObjectBuffer {
                resource: Some(resource),
                offset,
                ..
            }
            | md::Command::SetMeshBuffer {
                resource: Some(resource),
                offset,
                ..
            }
            | md::Command::SetTileBuffer {
                resource: Some(resource),
                offset,
                ..
            }
            | md::Command::SetComputeBuffer {
                resource: Some(resource),
                offset,
                ..
            } => {
                let _ = self.require_buffer(*resource)?;
                let length = self.buffer_length(*resource)?;
                if *offset > length {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} binds buffer {} at offset {offset} beyond its {length}-byte length",
                        resource.raw()
                    )));
                }
            }
            md::Command::SetVertexTexture {
                texture: Some(texture),
                ..
            }
            | md::Command::SetFragmentTexture {
                texture: Some(texture),
                ..
            }
            | md::Command::SetObjectTexture {
                texture: Some(texture),
                ..
            }
            | md::Command::SetMeshTexture {
                texture: Some(texture),
                ..
            }
            | md::Command::SetTileTexture {
                texture: Some(texture),
                ..
            }
            | md::Command::SetComputeTexture {
                texture: Some(texture),
                ..
            } => {
                self.require_texture(*texture)?;
            }
            md::Command::SetVertexSampler {
                sampler: Some(sampler),
                ..
            }
            | md::Command::SetFragmentSampler {
                sampler: Some(sampler),
                ..
            }
            | md::Command::SetObjectSampler {
                sampler: Some(sampler),
                ..
            }
            | md::Command::SetMeshSampler {
                sampler: Some(sampler),
                ..
            }
            | md::Command::SetTileSampler {
                sampler: Some(sampler),
                ..
            }
            | md::Command::SetComputeSampler {
                sampler: Some(sampler),
                ..
            } => {
                if !self.samplers.contains_key(sampler) {
                    return Err(Error::MissingObject {
                        kind: "sampler",
                        id: sampler.raw(),
                    });
                }
            }
            md::Command::SetDepthStencilState(Some(state)) => {
                if !self.depth_stencil_states.contains_key(state) {
                    return Err(Error::MissingObject {
                        kind: "depth stencil state",
                        id: state.raw(),
                    });
                }
            }
            md::Command::DrawIndexedPrimitives(draw) => {
                if let Some(buffer) = draw.index_buffer {
                    let length = self.buffer_length(buffer)?;
                    if draw.index_buffer_offset > length {
                        return Err(Error::Metal(format!(
                            "metal frame {frame} draws indexed from buffer {} at offset {} beyond its {length}-byte length",
                            buffer.raw(),
                            draw.index_buffer_offset
                        )));
                    }
                }
            }
            md::Command::DrawPatches(draw) => {
                if let Some(buffer) = draw.patch_index_buffer {
                    let length = self.buffer_length(buffer)?;
                    if draw.patch_index_buffer_offset > length {
                        return Err(Error::Metal(format!(
                            "metal frame {frame} draws patches from buffer {} at offset {} beyond its {length}-byte length",
                            buffer.raw(),
                            draw.patch_index_buffer_offset
                        )));
                    }
                }
                if draw.tessellation_factor_buffer == ObjectId::NONE {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} draws patches without a tessellation factor buffer"
                    )));
                }
                let length = self.buffer_length(draw.tessellation_factor_buffer)?;
                if draw.tessellation_factor_buffer_offset > length {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} draws patches with factor buffer {} at offset {} beyond its {length}-byte length",
                        draw.tessellation_factor_buffer.raw(),
                        draw.tessellation_factor_buffer_offset
                    )));
                }
            }
            md::Command::DrawIndexedPatches(draw) => {
                if let Some(buffer) = draw.patch_index_buffer {
                    let length = self.buffer_length(buffer)?;
                    if draw.patch_index_buffer_offset > length {
                        return Err(Error::Metal(format!(
                            "metal frame {frame} draws indexed patches from buffer {} at offset {} beyond its {length}-byte length",
                            buffer.raw(),
                            draw.patch_index_buffer_offset
                        )));
                    }
                }
                let length = self.buffer_length(draw.control_point_index_buffer)?;
                if draw.control_point_index_buffer_offset > length {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} draws indexed patches from control point buffer {} at offset {} beyond its {length}-byte length",
                        draw.control_point_index_buffer.raw(),
                        draw.control_point_index_buffer_offset
                    )));
                }
                if draw.tessellation_factor_buffer == ObjectId::NONE {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} draws indexed patches without a tessellation factor buffer"
                    )));
                }
                let length = self.buffer_length(draw.tessellation_factor_buffer)?;
                if draw.tessellation_factor_buffer_offset > length {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} draws indexed patches with factor buffer {} at offset {} beyond its {length}-byte length",
                        draw.tessellation_factor_buffer.raw(),
                        draw.tessellation_factor_buffer_offset
                    )));
                }
            }
            md::Command::CopyBufferToBuffer {
                source,
                source_offset,
                destination,
                destination_offset,
                size,
            } => {
                let source_length = self.buffer_length(*source)?;
                let destination_length = self.buffer_length(*destination)?;
                if source_offset.saturating_add(*size) > source_length
                    || destination_offset.saturating_add(*size) > destination_length
                {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} buffer copy exceeds source {source_length} or destination {destination_length} bytes"
                    )));
                }
            }
            md::Command::FillBuffer {
                buffer,
                location,
                length,
                ..
            } => {
                let buffer_length = self.buffer_length(*buffer)?;
                if location.saturating_add(*length) > buffer_length {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} buffer fill exceeds {buffer_length} bytes"
                    )));
                }
            }
            md::Command::CopyTextureToTexture {
                source,
                source_slice,
                source_level,
                source_origin,
                source_size,
                destination,
                destination_slice,
                destination_level,
                destination_origin,
            } => {
                let source_desc = self.validate_texture_region(
                    frame,
                    *source,
                    *source_slice,
                    *source_level,
                    *source_origin,
                    *source_size,
                    "texture copy source",
                )?;
                let destination_desc = self.validate_texture_region(
                    frame,
                    *destination,
                    *destination_slice,
                    *destination_level,
                    *destination_origin,
                    *source_size,
                    "texture copy destination",
                )?;
                if source_desc.pixel_format != destination_desc.pixel_format
                    || source_desc.sample_count != destination_desc.sample_count
                {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} texture copy formats or sample counts differ"
                    )));
                }
            }
            md::Command::CopyTextureToBuffer {
                source,
                source_slice,
                source_level,
                source_origin,
                source_size,
                destination,
                destination_offset,
                destination_bytes_per_row,
                destination_bytes_per_image,
                ..
            } => {
                let _ = self.validate_texture_region(
                    frame,
                    *source,
                    *source_slice,
                    *source_level,
                    *source_origin,
                    *source_size,
                    "texture to buffer copy source",
                )?;
                self.validate_texture_buffer_copy(
                    frame,
                    *destination,
                    *destination_offset,
                    *destination_bytes_per_row,
                    *destination_bytes_per_image,
                    source_size[1],
                    source_size[2],
                    "texture to buffer copy",
                )?;
            }
            md::Command::CopyBufferToTexture {
                source,
                source_offset,
                source_bytes_per_row,
                source_bytes_per_image,
                source_size,
                destination,
                destination_slice,
                destination_level,
                destination_origin,
                ..
            } => {
                let _ = self.validate_texture_region(
                    frame,
                    *destination,
                    *destination_slice,
                    *destination_level,
                    *destination_origin,
                    *source_size,
                    "buffer to texture copy destination",
                )?;
                self.validate_texture_buffer_copy(
                    frame,
                    *source,
                    *source_offset,
                    *source_bytes_per_row,
                    *source_bytes_per_image,
                    source_size[1],
                    source_size[2],
                    "buffer to texture copy",
                )?;
            }
            md::Command::CopyTextureWhole {
                source,
                destination,
            } => {
                let source_entry = self.require_texture(*source)?;
                let destination_entry = self.require_texture(*destination)?;
                let (
                    md::ResourceKind::Texture(source_desc),
                    md::ResourceKind::Texture(destination_desc),
                ) = (
                    &source_entry.resource.kind,
                    &destination_entry.resource.kind,
                )
                else {
                    unreachable!("require_texture validated texture kinds");
                };
                if source_desc.pixel_format != destination_desc.pixel_format
                    || source_desc.sample_count != destination_desc.sample_count
                {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} whole texture copy formats or sample counts differ"
                    )));
                }
            }
            md::Command::CopyTextureSlices {
                source,
                source_slice,
                source_level,
                destination,
                destination_slice,
                destination_level,
                slice_count,
                level_count,
            } => {
                let source_entry = self.require_texture(*source)?;
                let destination_entry = self.require_texture(*destination)?;
                let (
                    md::ResourceKind::Texture(source_desc),
                    md::ResourceKind::Texture(destination_desc),
                ) = (
                    &source_entry.resource.kind,
                    &destination_entry.resource.kind,
                )
                else {
                    unreachable!("require_texture validated texture kinds");
                };
                if source_desc.pixel_format != destination_desc.pixel_format
                    || source_desc.sample_count != destination_desc.sample_count
                {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} slice texture copy formats or sample counts differ"
                    )));
                }
                self.validate_texture_slice_range(
                    frame,
                    "slice copy source",
                    source_desc,
                    *source_slice,
                    *source_level,
                    *slice_count,
                    *level_count,
                )?;
                self.validate_texture_slice_range(
                    frame,
                    "slice copy destination",
                    destination_desc,
                    *destination_slice,
                    *destination_level,
                    *slice_count,
                    *level_count,
                )?;
            }
            md::Command::GenerateMipmaps { texture } => {
                let _ = self.require_texture(*texture)?;
            }
            md::Command::DrawPrimitivesIndirect {
                indirect_buffer,
                indirect_buffer_offset,
                ..
            } => {
                let length = self.buffer_length(*indirect_buffer)?;
                if *indirect_buffer_offset > length {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} indirect draw reads buffer {} at offset {indirect_buffer_offset} beyond its {length}-byte length",
                        indirect_buffer.raw()
                    )));
                }
            }
            md::Command::DrawIndexedPrimitivesIndirect {
                index_buffer,
                index_buffer_offset,
                indirect_buffer,
                indirect_buffer_offset,
                ..
            } => {
                if let Some(buffer) = index_buffer {
                    let length = self.buffer_length(*buffer)?;
                    if *index_buffer_offset > length {
                        return Err(Error::Metal(format!(
                            "metal frame {frame} indirect indexed draw reads buffer {} at offset {index_buffer_offset} beyond its {length}-byte length",
                            buffer.raw()
                        )));
                    }
                }
                let length = self.buffer_length(*indirect_buffer)?;
                if *indirect_buffer_offset > length {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} indirect indexed draw reads buffer {} at offset {indirect_buffer_offset} beyond its {length}-byte length",
                        indirect_buffer.raw()
                    )));
                }
            }
            md::Command::DispatchThreadgroupsIndirect {
                indirect_buffer,
                indirect_buffer_offset,
                ..
            } => {
                let length = self.buffer_length(*indirect_buffer)?;
                if *indirect_buffer_offset > length {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} indirect dispatch reads buffer {} at offset {indirect_buffer_offset} beyond its {length}-byte length",
                        indirect_buffer.raw()
                    )));
                }
            }
            md::Command::ExecuteIndirect { buffer, range } => {
                let entry = self.require_resource(*buffer)?;
                let md::ResourceKind::IndirectCommandBuffer(desc) = entry.resource.kind else {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} executes resource {} which is not an indirect command buffer",
                        buffer.raw()
                    )));
                };
                match range {
                    md::IndirectRange::Range { location, length } => {
                        let end = location.checked_add(*length).ok_or_else(|| {
                            Error::Metal(format!(
                                "metal frame {frame} indirect command range overflows"
                            ))
                        })?;
                        if end > desc.max_command_count {
                            return Err(Error::Metal(format!(
                                "metal frame {frame} indirect command range {location}+{length} exceeds the {} commands of buffer {}",
                                desc.max_command_count,
                                buffer.raw()
                            )));
                        }
                    }
                    md::IndirectRange::Buffer {
                        buffer: range_buffer,
                        offset,
                    } => {
                        let length = self.buffer_length(*range_buffer)?;
                        if offset.checked_add(8).is_none_or(|end| end > length) {
                            return Err(Error::Metal(format!(
                                "metal frame {frame} indirect command range buffer {} at offset {offset} does not hold an 8-byte execution range within its {length}-byte length",
                                range_buffer.raw()
                            )));
                        }
                    }
                }
            }
            md::Command::SetRenderArgumentTable { stages, table } => {
                if *stages == 0 || *stages & !0x1f != 0 {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} sets an invalid render argument table stage mask 0x{stages:x}"
                    )));
                }
                if !self.argument_tables.contains_key(table) {
                    return Err(Error::MissingObject {
                        kind: "argument table",
                        id: table.raw(),
                    });
                }
            }
            md::Command::SetComputeArgumentTable(Some(table)) => {
                if !self.argument_tables.contains_key(table) {
                    return Err(Error::MissingObject {
                        kind: "argument table",
                        id: table.raw(),
                    });
                }
            }
            md::Command::SetArgumentTableState { table, state } => {
                let desc = self
                    .argument_tables
                    .get(table)
                    .ok_or(Error::MissingObject {
                        kind: "argument table",
                        id: table.raw(),
                    })?;
                for (index, binding) in &state.buffers {
                    if *index >= desc.max_buffer_bind_count {
                        return Err(Error::Metal(format!(
                            "metal argument table {} binds buffer slot {index} beyond its {} slots",
                            table.raw(),
                            desc.max_buffer_bind_count
                        )));
                    }
                    match binding {
                        md::ArgumentBufferBinding::Cleared => {}
                        md::ArgumentBufferBinding::Resource { resource } => {
                            let entry = self.require_resource(*resource)?;
                            match entry.resource.kind {
                                md::ResourceKind::Buffer(desc) => {
                                    if desc.length == 0 {
                                        return Err(Error::Metal(format!(
                                            "metal argument table {} binds empty buffer {}",
                                            table.raw(),
                                            resource.raw()
                                        )));
                                    }
                                }
                                md::ResourceKind::AccelerationStructure(_)
                                | md::ResourceKind::IndirectCommandBuffer(_)
                                | md::ResourceKind::VisibleFunctionTable(_)
                                | md::ResourceKind::IntersectionFunctionTable(_)
                                | md::ResourceKind::Tensor(_) => {}
                                _ => {
                                    return Err(Error::Metal(format!(
                                        "metal argument table {} binds resource {} of kind {} in a buffer slot",
                                        table.raw(),
                                        resource.raw(),
                                        entry.resource.kind.kind_name()
                                    )));
                                }
                            }
                        }
                        md::ArgumentBufferBinding::Address {
                            buffer,
                            offset,
                            attribute_stride,
                        } => {
                            let length = self.buffer_length(*buffer)?;
                            if *offset > length {
                                return Err(Error::Metal(format!(
                                    "metal argument table {} binds buffer {} at offset {offset} beyond its {length}-byte length",
                                    table.raw(),
                                    buffer.raw()
                                )));
                            }
                            if attribute_stride.is_some() && !desc.support_attribute_strides {
                                return Err(Error::Metal(format!(
                                    "metal argument table {} binds an attribute stride but its descriptor disables attribute strides",
                                    table.raw()
                                )));
                            }
                        }
                    }
                }
                for (index, texture) in &state.textures {
                    if *index >= desc.max_texture_bind_count {
                        return Err(Error::Metal(format!(
                            "metal argument table {} binds texture slot {index} beyond its {} slots",
                            table.raw(),
                            desc.max_texture_bind_count
                        )));
                    }
                    if let Some(texture) = texture
                        && !matches!(
                            self.resources
                                .get(texture)
                                .map(|entry| &entry.resource.kind),
                            Some(md::ResourceKind::Texture(_))
                        )
                        && !self.texture_views.contains_key(texture)
                    {
                        return Err(Error::MissingObject {
                            kind: "texture",
                            id: texture.raw(),
                        });
                    }
                }
                for (index, sampler) in &state.samplers {
                    if *index >= desc.max_sampler_state_bind_count {
                        return Err(Error::Metal(format!(
                            "metal argument table {} binds sampler slot {index} beyond its {} slots",
                            table.raw(),
                            desc.max_sampler_state_bind_count
                        )));
                    }
                    if let Some(sampler) = sampler
                        && !self.samplers.contains_key(sampler)
                    {
                        return Err(Error::MissingObject {
                            kind: "sampler",
                            id: sampler.raw(),
                        });
                    }
                }
            }
            md::Command::DrawMeshThreadgroupsIndirect {
                indirect_buffer,
                indirect_buffer_offset,
                ..
            }
            | md::Command::DispatchThreadsIndirect {
                indirect_buffer,
                indirect_buffer_offset,
            } => {
                let length = self.buffer_length(*indirect_buffer)?;
                if *indirect_buffer_offset > length {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} indirect dispatch reads buffer {} at offset {indirect_buffer_offset} beyond its {length}-byte length",
                        indirect_buffer.raw()
                    )));
                }
            }
            md::Command::BeginAccelerationStructure => {}
            md::Command::BuildAccelerationStructure {
                destination,
                descriptor,
                scratch_buffer,
                scratch_offset,
            } => {
                self.require_acceleration_structure(*destination)?;
                let length = self.buffer_length(*scratch_buffer)?;
                if *scratch_offset > length {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} builds into acceleration structure {} with scratch buffer {} at offset {scratch_offset} beyond its {length}-byte length",
                        destination.raw(),
                        scratch_buffer.raw()
                    )));
                }
                self.validate_acceleration_descriptor(descriptor)?;
            }
            md::Command::RefitAccelerationStructure {
                source,
                descriptor,
                destination,
                scratch_buffer,
                scratch_offset,
                ..
            } => {
                self.require_acceleration_structure(*source)?;
                if let Some(destination) = destination {
                    self.require_acceleration_structure(*destination)?;
                }
                if let Some(scratch_buffer) = scratch_buffer {
                    let length = self.buffer_length(*scratch_buffer)?;
                    if *scratch_offset > length {
                        return Err(Error::Metal(format!(
                            "metal frame {frame} refits acceleration structure {} with scratch buffer {} at offset {scratch_offset} beyond its {length}-byte length",
                            source.raw(),
                            scratch_buffer.raw()
                        )));
                    }
                }
                self.validate_acceleration_descriptor(descriptor)?;
            }
            md::Command::CopyAccelerationStructure {
                source,
                destination,
            }
            | md::Command::CopyAndCompactAccelerationStructure {
                source,
                destination,
            } => {
                self.require_acceleration_structure(*source)?;
                self.require_acceleration_structure(*destination)?;
            }
            md::Command::WriteCompactedAccelerationStructureSize {
                acceleration_structure,
                buffer,
                offset,
                ..
            } => {
                self.require_acceleration_structure(*acceleration_structure)?;
                let length = self.buffer_length(*buffer)?;
                if *offset > length {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} writes the compacted size of acceleration structure {} to buffer {} at offset {offset} beyond its {length}-byte length",
                        acceleration_structure.raw(),
                        buffer.raw()
                    )));
                }
            }
            md::Command::SetRenderAccelerationStructure {
                stage,
                index,
                acceleration_structure,
            } => {
                if !md::is_render_binding_stage(*stage) {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} binds an acceleration structure with invalid render stage {stage}"
                    )));
                }
                if *index > 30 {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} binds an acceleration structure at buffer slot {index} beyond 30"
                    )));
                }
                if let Some(id) = acceleration_structure {
                    self.require_acceleration_structure(*id)?;
                }
            }
            md::Command::SetComputeAccelerationStructure {
                index,
                acceleration_structure,
            } => {
                if *index > 30 {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} binds an acceleration structure at buffer slot {index} beyond 30"
                    )));
                }
                if let Some(id) = acceleration_structure {
                    self.require_acceleration_structure(*id)?;
                }
            }
            md::Command::SetRenderVisibleFunctionTable {
                stage,
                index,
                table,
            }
            | md::Command::SetRenderIntersectionFunctionTable {
                stage,
                index,
                table,
            } => {
                if !md::is_render_binding_stage(*stage) {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} binds a function table with invalid render stage {stage}"
                    )));
                }
                if *index > 30 {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} binds a function table at buffer slot {index} beyond 30"
                    )));
                }
                let visible = matches!(command, md::Command::SetRenderVisibleFunctionTable { .. });
                if let Some(id) = table {
                    let entry = self.require_resource(*id)?;
                    let matches_kind = if visible {
                        matches!(
                            entry.resource.kind,
                            md::ResourceKind::VisibleFunctionTable(_)
                        )
                    } else {
                        matches!(
                            entry.resource.kind,
                            md::ResourceKind::IntersectionFunctionTable(_)
                        )
                    };
                    if !matches_kind {
                        return Err(Error::Metal(format!(
                            "metal frame {frame} binds resource {id} to a function table slot of the wrong kind"
                        )));
                    }
                }
            }
            md::Command::SetComputeVisibleFunctionTable { index, table }
            | md::Command::SetComputeIntersectionFunctionTable { index, table } => {
                if *index > 30 {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} binds a function table at buffer slot {index} beyond 30"
                    )));
                }
                let visible = matches!(command, md::Command::SetComputeVisibleFunctionTable { .. });
                if let Some(id) = table {
                    let entry = self.require_resource(*id)?;
                    let matches_kind = if visible {
                        matches!(
                            entry.resource.kind,
                            md::ResourceKind::VisibleFunctionTable(_)
                        )
                    } else {
                        matches!(
                            entry.resource.kind,
                            md::ResourceKind::IntersectionFunctionTable(_)
                        )
                    };
                    if !matches_kind {
                        return Err(Error::Metal(format!(
                            "metal frame {frame} binds resource {id} to a function table slot of the wrong kind"
                        )));
                    }
                }
            }
            md::Command::BeginMachineLearning => {}
            md::Command::SetMachineLearningPipelineState(Some(pipeline)) => {
                if !self.machine_learning_pipelines.contains_key(pipeline) {
                    return Err(Error::MissingObject {
                        kind: "machine learning pipeline",
                        id: pipeline.raw(),
                    });
                }
            }
            md::Command::SetMachineLearningArgumentTable(Some(table)) => {
                if !self.argument_tables.contains_key(table) {
                    return Err(Error::MissingObject {
                        kind: "argument table",
                        id: table.raw(),
                    });
                }
            }
            md::Command::SetColorAttachmentMap(None) => {}
            md::Command::SetColorAttachmentMap(Some(mapping)) => {
                if mapping
                    .physical
                    .iter()
                    .any(|value| *value as usize >= md::MAX_COLOR_ATTACHMENTS)
                {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} color attachment map exceeds {} attachments",
                        md::MAX_COLOR_ATTACHMENTS
                    )));
                }
            }
            md::Command::SetColorStoreAction { action, index } => {
                if *action > 5 {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} color store action {action} is invalid"
                    )));
                }
                if *index as usize >= md::MAX_COLOR_ATTACHMENTS {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} color store action index {index} exceeds {} attachments",
                        md::MAX_COLOR_ATTACHMENTS
                    )));
                }
            }
            md::Command::SetDepthStoreAction(action)
            | md::Command::SetStencilStoreAction(action) => {
                if *action > 5 {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} depth or stencil store action {action} is invalid"
                    )));
                }
            }
            md::Command::Barrier(barrier) => {
                if barrier.kind > md::BARRIER_ENCODER {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} barrier kind {} is invalid",
                        barrier.kind
                    )));
                }
                if barrier.visibility & !0x3 != 0 {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} barrier visibility options 0x{:x} are invalid",
                        barrier.visibility
                    )));
                }
                if !md::barrier_stages_valid(barrier.after_stages)
                    || !md::barrier_stages_valid(barrier.before_stages)
                {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} barrier stages 0x{:x}->0x{:x} are invalid",
                        barrier.after_stages, barrier.before_stages
                    )));
                }
            }
            md::Command::MemoryBarrier(barrier) => {
                if barrier.resources.is_empty() {
                    if !md::barrier_scope_valid(barrier.scope) {
                        return Err(Error::Metal(format!(
                            "metal frame {frame} memory barrier scope {:#x} is invalid",
                            barrier.scope
                        )));
                    }
                } else {
                    if barrier.scope != 0 {
                        return Err(Error::Metal(format!(
                            "metal frame {frame} resource memory barrier carries scope {:#x}",
                            barrier.scope
                        )));
                    }
                    for resource in &barrier.resources {
                        let entry = self.require_resource(*resource)?;
                        if !matches!(
                            entry.resource.kind,
                            md::ResourceKind::Buffer(_) | md::ResourceKind::Texture(_)
                        ) {
                            return Err(Error::Metal(format!(
                                "metal frame {frame} memory barrier targets resource {} of kind {}, which is not a buffer or texture",
                                resource.raw(),
                                entry.resource.kind.kind_name()
                            )));
                        }
                    }
                }
                if (barrier.after_stages == 0) != (barrier.before_stages == 0)
                    || (barrier.after_stages != 0
                        && (!md::render_stages_valid(barrier.after_stages)
                            || !md::render_stages_valid(barrier.before_stages)))
                {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} memory barrier stages 0x{:x}->0x{:x} are invalid",
                        barrier.after_stages, barrier.before_stages
                    )));
                }
            }
            md::Command::UpdateFence { fence, stages }
            | md::Command::WaitForFence { fence, stages } => {
                self.require_fence(*fence)?;
                if let Some(stages) = stages
                    && !md::render_stages_valid(*stages)
                {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} fence stages 0x{stages:x} are invalid"
                    )));
                }
            }
            md::Command::SignalEvent { event, .. } | md::Command::WaitEvent { event, .. } => {
                self.require_event(*event)?;
            }
            md::Command::DispatchNetwork { intermediates_heap } => {
                let entry = self.require_resource(*intermediates_heap)?;
                let md::ResourceKind::Heap(desc) = entry.resource.kind else {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} dispatches a machine learning network with resource {} which is not a heap",
                        intermediates_heap.raw()
                    )));
                };
                if desc.heap_type != 1 {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} dispatches a machine learning network with heap {} of type {}, which is not a placement heap",
                        intermediates_heap.raw(),
                        desc.heap_type
                    )));
                }
            }
            md::Command::CopyTensor {
                source,
                source_origin,
                source_dimensions,
                destination,
                destination_origin,
                destination_dimensions,
            } => {
                let source_desc = self.require_tensor(*source)?;
                let destination_desc = self.require_tensor(*destination)?;
                if !source_desc.contains_slice(source_origin, source_dimensions) {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} tensor copy source slice exceeds tensor {}",
                        source.raw()
                    )));
                }
                if !destination_desc.contains_slice(destination_origin, destination_dimensions) {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} tensor copy destination slice exceeds tensor {}",
                        destination.raw()
                    )));
                }
                if source_desc.data_type != destination_desc.data_type {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} tensor copy data types {} and {} differ",
                        source_desc.data_type, destination_desc.data_type
                    )));
                }
                let source_elements = md::TensorDesc::slice_elements(source_dimensions)
                    .ok_or_else(|| {
                        Error::Metal("metal tensor copy source size overflows".to_owned())
                    })?;
                let destination_elements = md::TensorDesc::slice_elements(destination_dimensions)
                    .ok_or_else(|| {
                    Error::Metal("metal tensor copy destination size overflows".to_owned())
                })?;
                if source_elements != destination_elements {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} tensor copy source holds {source_elements} elements but destination holds {destination_elements}"
                    )));
                }
            }
            md::Command::SetRenderPipelineState(None)
            | md::Command::SetComputePipelineState(None)
            | md::Command::SetComputeArgumentTable(None)
            | md::Command::SetMachineLearningPipelineState(None)
            | md::Command::SetMachineLearningArgumentTable(None)
            | md::Command::SetDepthBias { .. }
            | md::Command::SetDepthClipMode(_)
            | md::Command::SetStencilReferenceValue(_)
            | md::Command::SetStencilFrontBackReferenceValue { .. }
            | md::Command::DrawMeshThreadgroups { .. }
            | md::Command::DrawMeshThreads { .. }
            | md::Command::DispatchThreadsPerTile { .. }
            | md::Command::SetThreadgroupMemoryLength { .. }
            | md::Command::SetObjectThreadgroupMemoryLength { .. }
            | md::Command::SetRenderThreadgroupMemoryLength { .. }
            | md::Command::SetVertexBuffer { resource: None, .. }
            | md::Command::SetFragmentBuffer { resource: None, .. }
            | md::Command::SetObjectBuffer { resource: None, .. }
            | md::Command::SetMeshBuffer { resource: None, .. }
            | md::Command::SetTileBuffer { resource: None, .. }
            | md::Command::SetComputeBuffer { resource: None, .. }
            | md::Command::SetVertexTexture { texture: None, .. }
            | md::Command::SetFragmentTexture { texture: None, .. }
            | md::Command::SetObjectTexture { texture: None, .. }
            | md::Command::SetMeshTexture { texture: None, .. }
            | md::Command::SetTileTexture { texture: None, .. }
            | md::Command::SetComputeTexture { texture: None, .. }
            | md::Command::SetVertexSampler { sampler: None, .. }
            | md::Command::SetFragmentSampler { sampler: None, .. }
            | md::Command::SetObjectSampler { sampler: None, .. }
            | md::Command::SetMeshSampler { sampler: None, .. }
            | md::Command::SetTileSampler { sampler: None, .. }
            | md::Command::SetComputeSampler { sampler: None, .. }
            | md::Command::SetVertexBytes { .. }
            | md::Command::SetFragmentBytes { .. }
            | md::Command::SetObjectBytes { .. }
            | md::Command::SetMeshBytes { .. }
            | md::Command::SetTileBytes { .. }
            | md::Command::SetComputeBytes { .. }
            | md::Command::SetViewport(_)
            | md::Command::SetScissorRect(_)
            | md::Command::SetDepthStencilState(None)
            | md::Command::SetBlendColor(_)
            | md::Command::SetCullMode(_)
            | md::Command::SetFrontFacingWinding(_)
            | md::Command::SetTriangleFillMode(_)
            | md::Command::SetTessellationFactorScale(_)
            | md::Command::PushDebugGroup { .. }
            | md::Command::PopDebugGroup
            | md::Command::DrawPrimitives(_)
            | md::Command::DispatchThreadgroups { .. }
            | md::Command::DispatchThreads { .. }
            | md::Command::BeginCompute
            | md::Command::BeginBlit
            | md::Command::EndEncoding => {}
        }
        Ok(())
    }

    fn require_acceleration_structure(&self, resource: ObjectId) -> Result<&Resource, Error> {
        let entry = self.require_resource(resource)?;
        if matches!(
            &entry.resource.kind,
            md::ResourceKind::AccelerationStructure(_)
        ) {
            Ok(entry)
        } else {
            Err(Error::Metal(format!(
                "metal resource {} is not an acceleration structure",
                resource.raw()
            )))
        }
    }

    fn validate_buffer_slice(&self, slice: md::BufferSlice, what: &str) -> Result<(), Error> {
        let length = self.buffer_length(slice.buffer)?;
        if slice.offset > length {
            return Err(Error::Metal(format!(
                "metal acceleration structure {what} uses buffer {} at offset {} beyond its {length}-byte length",
                slice.buffer.raw(),
                slice.offset
            )));
        }
        Ok(())
    }

    fn validate_acceleration_descriptor(
        &self,
        descriptor: &md::AccelerationStructureDescriptor,
    ) -> Result<(), Error> {
        match descriptor {
            md::AccelerationStructureDescriptor::Primitive(primitive) => {
                if primitive.motion_keyframe_count == 0 {
                    return Err(Error::Metal(
                        "metal primitive acceleration structure declares zero motion keyframes"
                            .to_owned(),
                    ));
                }
                let keyframe_count = primitive.motion_keyframe_count as usize;
                for geometry in &primitive.geometries {
                    if let Some(slice) = geometry.primitive_data_buffer {
                        self.validate_buffer_slice(slice, "primitive data buffer")?;
                    }
                    match &geometry.geometry {
                        md::GeometryKind::Triangles(triangles) => {
                            if triangles.triangle_count > 0 && triangles.vertex_buffers.is_empty() {
                                return Err(Error::Metal(
                                    "metal triangle geometry has triangles but no vertex buffer"
                                        .to_owned(),
                                ));
                            }
                            if primitive.motion_keyframe_count > 1 {
                                if triangles.vertex_buffers.len() != keyframe_count {
                                    return Err(Error::Metal(format!(
                                        "metal triangle geometry has {} vertex buffers but its primitive acceleration structure declares {keyframe_count} motion keyframes",
                                        triangles.vertex_buffers.len()
                                    )));
                                }
                            } else if triangles.vertex_buffers.len() > 1 {
                                return Err(Error::Metal(format!(
                                    "metal triangle geometry has {} vertex buffers but its primitive acceleration structure declares one motion keyframe",
                                    triangles.vertex_buffers.len()
                                )));
                            }
                            for slice in &triangles.vertex_buffers {
                                self.validate_buffer_slice(*slice, "vertex buffer")?;
                            }
                            if let Some(slice) = triangles.index_buffer {
                                self.validate_buffer_slice(slice, "index buffer")?;
                            }
                            if let Some(slice) = triangles.transformation_matrix {
                                self.validate_buffer_slice(slice, "transformation matrix buffer")?;
                            }
                            if !matches!(
                                triangles.index_type,
                                md::acceleration::INDEX_TYPE_UINT16
                                    | md::acceleration::INDEX_TYPE_UINT32
                            ) {
                                return Err(Error::Metal(format!(
                                    "metal triangle geometry has unsupported index type {}",
                                    triangles.index_type
                                )));
                            }
                            if !matches!(
                                triangles.transformation_matrix_layout,
                                md::acceleration::MATRIX_LAYOUT_COLUMN_MAJOR
                                    | md::acceleration::MATRIX_LAYOUT_ROW_MAJOR
                            ) {
                                return Err(Error::Metal(format!(
                                    "metal triangle geometry has unsupported transformation matrix layout {}",
                                    triangles.transformation_matrix_layout
                                )));
                            }
                        }
                        md::GeometryKind::BoundingBoxes(boxes) => {
                            if boxes.count > 0 && boxes.bounding_box_buffers.is_empty() {
                                return Err(Error::Metal(
                                    "metal bounding box geometry has boxes but no bounding box buffer"
                                        .to_owned(),
                                ));
                            }
                            if primitive.motion_keyframe_count > 1 {
                                if boxes.bounding_box_buffers.len() != keyframe_count {
                                    return Err(Error::Metal(format!(
                                        "metal bounding box geometry has {} bounding box buffers but its primitive acceleration structure declares {keyframe_count} motion keyframes",
                                        boxes.bounding_box_buffers.len()
                                    )));
                                }
                            } else if boxes.bounding_box_buffers.len() > 1 {
                                return Err(Error::Metal(format!(
                                    "metal bounding box geometry has {} bounding box buffers but its primitive acceleration structure declares one motion keyframe",
                                    boxes.bounding_box_buffers.len()
                                )));
                            }
                            for slice in &boxes.bounding_box_buffers {
                                self.validate_buffer_slice(*slice, "bounding box buffer")?;
                            }
                            if boxes.stride < 24 {
                                return Err(Error::Metal(format!(
                                    "metal bounding box geometry stride {} is shorter than 24 bytes",
                                    boxes.stride
                                )));
                            }
                        }
                    }
                }
            }
            md::AccelerationStructureDescriptor::Instance(instance) => {
                let descriptor_size = md::acceleration::instance_descriptor_size(
                    instance.instance_descriptor_type,
                )
                .ok_or_else(|| {
                    Error::Metal(format!(
                        "metal instance acceleration structure has unsupported instance descriptor type {}",
                        instance.instance_descriptor_type
                    ))
                })?;
                let indirect_type = md::acceleration::instance_descriptor_uses_resource_id(
                    instance.instance_descriptor_type,
                );
                match (instance.form, &instance.count) {
                    (md::InstanceDescriptorForm::Instance, md::InstanceCount::Direct { .. }) => {}
                    (
                        md::InstanceDescriptorForm::IndirectInstance,
                        md::InstanceCount::Indirect { .. },
                    ) if indirect_type => {}
                    (md::InstanceDescriptorForm::Instance, md::InstanceCount::Indirect { .. }) => {
                        return Err(Error::Metal(
                            "metal instance acceleration structure uses an indirect instance count on a direct descriptor"
                                .to_owned(),
                        ));
                    }
                    (
                        md::InstanceDescriptorForm::IndirectInstance,
                        md::InstanceCount::Direct { .. },
                    ) => {
                        return Err(Error::Metal(
                            "metal indirect instance acceleration structure uses a direct instance count"
                                .to_owned(),
                        ));
                    }
                    (
                        md::InstanceDescriptorForm::IndirectInstance,
                        md::InstanceCount::Indirect { .. },
                    ) => {
                        return Err(Error::Metal(format!(
                            "metal indirect instance acceleration structure has unsupported instance descriptor type {}",
                            instance.instance_descriptor_type
                        )));
                    }
                }
                let instance_capacity = match instance.count {
                    md::InstanceCount::Direct { count } => count,
                    md::InstanceCount::Indirect { max_count, .. } => max_count,
                };
                if instance_capacity > 0 && instance.instance_descriptor_buffer.is_none() {
                    return Err(Error::Metal(
                        "metal instance acceleration structure has instances but no instance descriptor buffer"
                            .to_owned(),
                    ));
                }
                if let Some(slice) = instance.instance_descriptor_buffer {
                    self.validate_buffer_slice(slice, "instance descriptor buffer")?;
                }
                if let md::InstanceCount::Indirect { max_count, buffer } = &instance.count {
                    if let Some(slice) = buffer {
                        self.validate_buffer_slice(*slice, "instance count buffer")?;
                    } else if *max_count > 0 {
                        return Err(Error::Metal(
                            "metal indirect instance acceleration structure has instances but no instance count buffer"
                                .to_owned(),
                        ));
                    }
                }
                if instance.instance_descriptor_stride < descriptor_size {
                    return Err(Error::Metal(format!(
                        "metal instance acceleration structure stride {} is shorter than {descriptor_size} bytes",
                        instance.instance_descriptor_stride
                    )));
                }
                for structure in &instance.instanced_acceleration_structures {
                    self.require_acceleration_structure(*structure)?;
                }
                for structure in instance.resource_structures.values() {
                    self.require_acceleration_structure(*structure)?;
                }
                if md::acceleration::instance_descriptor_has_motion(
                    instance.instance_descriptor_type,
                ) {
                    let motion = instance.motion_transforms.as_ref().ok_or_else(|| {
                        Error::Metal(
                            "metal motion instance acceleration structure has no motion transforms"
                                .to_owned(),
                        )
                    })?;
                    let transform_size =
                        md::acceleration::motion_transform_size(motion.transform_type).ok_or_else(
                            || {
                                Error::Metal(format!(
                                    "metal motion instance acceleration structure has unsupported motion transform type {}",
                                    motion.transform_type
                                ))
                            },
                        )?;
                    if motion.count > 0 && motion.buffer.is_none() {
                        return Err(Error::Metal(
                            "metal motion instance acceleration structure has motion transforms but no motion transform buffer"
                                .to_owned(),
                        ));
                    }
                    if let Some(slice) = motion.buffer {
                        self.validate_buffer_slice(slice, "motion transform buffer")?;
                    }
                    if let Some(slice) = motion.count_buffer {
                        self.validate_buffer_slice(slice, "motion transform count buffer")?;
                    } else if matches!(instance.form, md::InstanceDescriptorForm::IndirectInstance)
                        && motion.count > 0
                        && indirect_type
                    {
                        return Err(Error::Metal(
                            "metal indirect motion instance acceleration structure has motion transforms but no motion transform count buffer"
                                .to_owned(),
                        ));
                    }
                    if motion.stride < transform_size {
                        return Err(Error::Metal(format!(
                            "metal motion instance acceleration structure motion transform stride {} is shorter than {transform_size} bytes",
                            motion.stride
                        )));
                    }
                } else if let Some(motion) = &instance.motion_transforms
                    && let Some(slice) = motion.buffer
                {
                    self.validate_buffer_slice(slice, "motion transform buffer")?;
                }
                if !matches!(
                    instance.transformation_matrix_layout,
                    md::acceleration::MATRIX_LAYOUT_COLUMN_MAJOR
                        | md::acceleration::MATRIX_LAYOUT_ROW_MAJOR
                ) {
                    return Err(Error::Metal(format!(
                        "metal instance acceleration structure has unsupported transformation matrix layout {}",
                        instance.transformation_matrix_layout
                    )));
                }
            }
        }
        Ok(())
    }

    fn require_resource(&self, resource: ObjectId) -> Result<&Resource, Error> {
        self.resources.get(&resource).ok_or(Error::MissingObject {
            kind: "resource",
            id: resource.raw(),
        })
    }

    fn require_buffer(&self, resource: ObjectId) -> Result<&Resource, Error> {
        let entry = self.require_resource(resource)?;
        if matches!(entry.resource.kind, md::ResourceKind::Buffer(_)) {
            Ok(entry)
        } else {
            Err(Error::Metal(format!(
                "metal resource {} is not a buffer",
                resource.raw()
            )))
        }
    }

    fn require_fence(&self, resource: ObjectId) -> Result<&Resource, Error> {
        let entry = self.require_resource(resource)?;
        if matches!(entry.resource.kind, md::ResourceKind::Fence) {
            Ok(entry)
        } else {
            Err(Error::Metal(format!(
                "metal resource {} is not a fence",
                resource.raw()
            )))
        }
    }

    fn require_event(&self, resource: ObjectId) -> Result<&Resource, Error> {
        let entry = self.require_resource(resource)?;
        if matches!(entry.resource.kind, md::ResourceKind::Event(_)) {
            Ok(entry)
        } else {
            Err(Error::Metal(format!(
                "metal resource {} is not an event",
                resource.raw()
            )))
        }
    }

    fn require_tensor(&self, resource: ObjectId) -> Result<&md::TensorDesc, Error> {
        let entry = self.require_resource(resource)?;
        let md::ResourceKind::Tensor(desc) = &entry.resource.kind else {
            return Err(Error::Metal(format!(
                "metal resource {} is not a tensor",
                resource.raw()
            )));
        };
        Ok(desc)
    }

    fn validate_tensor_desc(&self, id: ObjectId, desc: &md::TensorDesc) -> Result<(), Error> {
        if desc.dimensions.len() > md::MAX_TENSOR_RANK {
            return Err(Error::Metal(format!(
                "metal tensor {id} has rank {} exceeding {}",
                desc.dimensions.len(),
                md::MAX_TENSOR_RANK
            )));
        }
        if md::tensor_data_type_size(desc.data_type).is_none() {
            return Err(Error::Metal(format!(
                "metal tensor {id} has unsupported data type {}",
                desc.data_type
            )));
        }
        if desc.usage == 0 || desc.usage & !md::TENSOR_USAGE_ALL != 0 {
            return Err(Error::Metal(format!(
                "metal tensor {id} has unsupported usage flags {:#x}",
                desc.usage
            )));
        }
        if desc.dimensions.contains(&0) {
            return Err(Error::Metal(format!(
                "metal tensor {id} has a zero dimension"
            )));
        }
        let strides = desc.effective_strides().ok_or_else(|| {
            Error::Metal(format!(
                "metal tensor {id} has strides that do not match its rank"
            ))
        })?;
        if !desc.dimensions.is_empty() {
            if strides.first().copied() != Some(1) {
                return Err(Error::Metal(format!(
                    "metal tensor {id} innermost stride is not one"
                )));
            }
            for index in 1..strides.len() {
                let minimum = strides[index - 1]
                    .checked_mul(desc.dimensions[index - 1])
                    .ok_or_else(|| {
                        Error::Metal(format!("metal tensor {id} stride calculation overflows"))
                    })?;
                if strides[index] < minimum {
                    return Err(Error::Metal(format!(
                        "metal tensor {id} stride {} is smaller than the packed extent {minimum}",
                        strides[index]
                    )));
                }
            }
        }
        let bytes = desc
            .byte_len()
            .ok_or_else(|| Error::Metal(format!("metal tensor {id} content size overflows")))?;
        if let Some(backing) = desc.buffer {
            let length = self.buffer_length(backing.buffer)?;
            let end = backing.offset.checked_add(bytes).ok_or_else(|| {
                Error::Metal(format!("metal tensor {id} backing range overflows"))
            })?;
            if end > length {
                return Err(Error::Metal(format!(
                    "metal tensor {id} backing range {}..{end} exceeds buffer {} of {length} bytes",
                    backing.offset,
                    backing.buffer.raw()
                )));
            }
        }
        Ok(())
    }

    fn require_texture(&self, resource: ObjectId) -> Result<&Resource, Error> {
        let entry = self.require_resource(resource)?;
        if matches!(entry.resource.kind, md::ResourceKind::Texture(_)) {
            Ok(entry)
        } else {
            Err(Error::Metal(format!(
                "metal resource {} is not a texture",
                resource.raw()
            )))
        }
    }

    fn texture_slices(desc: &md::TextureDesc) -> u32 {
        match desc.texture_type {
            layout::TEXTURE_TYPE_CUBE | layout::TEXTURE_TYPE_CUBE_ARRAY => {
                desc.array_length.max(1).saturating_mul(6)
            }
            layout::TEXTURE_TYPE_3D => 1,
            _ => desc.array_length.max(1),
        }
    }

    fn validate_texture_region(
        &self,
        frame: u32,
        resource: ObjectId,
        slice: u32,
        level: u32,
        origin: [u32; 3],
        size: [u32; 3],
        what: &str,
    ) -> Result<md::TextureDesc, Error> {
        let entry = self.require_texture(resource)?;
        let md::ResourceKind::Texture(desc) = entry.resource.kind else {
            unreachable!("require_texture validated texture kind");
        };
        let levels = desc.mipmap_level_count.max(1);
        if level >= levels {
            return Err(Error::Metal(format!(
                "metal frame {frame} {what} level {level} exceeds {levels} mip levels of texture {}",
                resource.raw()
            )));
        }
        let slices = Self::texture_slices(&desc);
        if slice >= slices {
            return Err(Error::Metal(format!(
                "metal frame {frame} {what} slice {slice} exceeds {slices} slices of texture {}",
                resource.raw()
            )));
        }
        let (dimensions, extent) = match desc.texture_type {
            layout::TEXTURE_TYPE_1D | layout::TEXTURE_TYPE_1D_ARRAY => {
                (1usize, [(desc.width.max(1) >> level).max(1), 1, 1])
            }
            layout::TEXTURE_TYPE_3D => (
                3usize,
                [
                    (desc.width.max(1) >> level).max(1),
                    (desc.height.max(1) >> level).max(1),
                    (desc.depth.max(1) >> level).max(1),
                ],
            ),
            _ => (
                2usize,
                [
                    (desc.width.max(1) >> level).max(1),
                    (desc.height.max(1) >> level).max(1),
                    1,
                ],
            ),
        };
        for index in 0..3 {
            if size[index] == 0 {
                return Err(Error::Metal(format!(
                    "metal frame {frame} {what} has zero extent on dimension {index}"
                )));
            }
            if index >= dimensions {
                if size[index] != 1 || origin[index] != 0 {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} {what} uses dimension {index} beyond the texture type"
                    )));
                }
                continue;
            }
            let end = u64::from(origin[index]).saturating_add(u64::from(size[index]));
            if end > u64::from(extent[index]) {
                return Err(Error::Metal(format!(
                    "metal frame {frame} {what} region exceeds texture {} extent {} at level {level}",
                    resource.raw(),
                    extent[index]
                )));
            }
        }
        Ok(desc)
    }

    fn validate_texture_buffer_copy(
        &self,
        frame: u32,
        buffer: ObjectId,
        offset: u64,
        bytes_per_row: u64,
        bytes_per_image: u64,
        height: u32,
        depth: u32,
        what: &str,
    ) -> Result<(), Error> {
        let length = self.buffer_length(buffer)?;
        if bytes_per_row == 0 {
            return Err(Error::Metal(format!(
                "metal frame {frame} {what} has zero bytes per row"
            )));
        }
        let depth = u64::from(depth.max(1));
        let rows = u64::from(height.max(1));
        if depth > 1 && bytes_per_image == 0 {
            return Err(Error::Metal(format!(
                "metal frame {frame} {what} has zero bytes per image for depth {depth}"
            )));
        }
        let image_bytes = if depth > 1 {
            bytes_per_image.saturating_mul(depth - 1)
        } else {
            0
        };
        let row_bytes = bytes_per_row.checked_mul(rows).ok_or_else(|| {
            Error::Metal(format!("metal frame {frame} {what} row bytes overflow"))
        })?;
        let span = image_bytes
            .checked_add(row_bytes)
            .ok_or_else(|| Error::Metal(format!("metal frame {frame} {what} size overflow")))?;
        if offset.checked_add(span).is_none_or(|end| end > length) {
            return Err(Error::Metal(format!(
                "metal frame {frame} {what} exceeds buffer {} length {length}",
                buffer.raw()
            )));
        }
        Ok(())
    }

    fn validate_texture_slice_range(
        &self,
        frame: u32,
        what: &str,
        desc: &md::TextureDesc,
        slice: u32,
        level: u32,
        slice_count: u32,
        level_count: u32,
    ) -> Result<(), Error> {
        if slice_count == 0 || level_count == 0 {
            return Err(Error::Metal(format!(
                "metal frame {frame} {what} has a zero slice or level count"
            )));
        }
        let slices = Self::texture_slices(desc);
        let levels = desc.mipmap_level_count.max(1);
        if slice
            .checked_add(slice_count)
            .is_none_or(|end| end > slices)
        {
            return Err(Error::Metal(format!(
                "metal frame {frame} {what} slices {slice}+{slice_count} exceed {slices}"
            )));
        }
        if level
            .checked_add(level_count)
            .is_none_or(|end| end > levels)
        {
            return Err(Error::Metal(format!(
                "metal frame {frame} {what} levels {level}+{level_count} exceed {levels}"
            )));
        }
        Ok(())
    }

    fn buffer_length(&self, resource: ObjectId) -> Result<u64, Error> {
        let entry = self.require_buffer(resource)?;
        let md::ResourceKind::Buffer(desc) = entry.resource.kind else {
            return Err(Error::Metal(format!(
                "metal resource {} is not a buffer",
                resource.raw()
            )));
        };
        Ok(desc.length)
    }

    fn require_function(&self, function: ObjectId, kind: &'static str) -> Result<(), Error> {
        if self.functions.contains_key(&function) {
            Ok(())
        } else {
            Err(Error::MissingObject {
                kind,
                id: function.raw(),
            })
        }
    }

    fn require_compute_pipeline(&self, pipeline: ObjectId) -> Result<(), Error> {
        if self.compute_pipelines.contains_key(&pipeline) {
            Ok(())
        } else {
            Err(Error::MissingObject {
                kind: "compute pipeline",
                id: pipeline.raw(),
            })
        }
    }

    fn require_render_pipeline(&self, pipeline: ObjectId) -> Result<(), Error> {
        if self.render_pipelines.contains_key(&pipeline) {
            Ok(())
        } else {
            Err(Error::MissingObject {
                kind: "render pipeline",
                id: pipeline.raw(),
            })
        }
    }

    fn require_binary_function(&self, binary: ObjectId) -> Result<(), Error> {
        if self.binary_functions.contains_key(&binary) {
            Ok(())
        } else {
            Err(Error::MissingObject {
                kind: "binary function",
                id: binary.raw(),
            })
        }
    }

    fn validate_function_handle(
        &self,
        id: ObjectId,
        handle: &md::FunctionHandle,
    ) -> Result<(), Error> {
        match handle {
            md::FunctionHandle::Function { function } => {
                self.require_function(*function, "function handle function")?;
            }
            md::FunctionHandle::BinaryFunction { binary } => {
                self.require_binary_function(*binary)?;
            }
            md::FunctionHandle::ComputePipelineName { pipeline, name } => {
                self.require_compute_pipeline(*pipeline)?;
                if name.is_empty() {
                    return Err(Error::Metal(format!(
                        "metal function handle {id} has an empty function name"
                    )));
                }
            }
            md::FunctionHandle::ComputePipelineFunction { pipeline, function } => {
                self.require_compute_pipeline(*pipeline)?;
                self.require_function(*function, "function handle function")?;
            }
            md::FunctionHandle::ComputePipelineBinary { pipeline, binary } => {
                self.require_compute_pipeline(*pipeline)?;
                self.require_binary_function(*binary)?;
            }
            md::FunctionHandle::RenderPipelineName {
                pipeline,
                name,
                stage,
            } => {
                self.require_render_pipeline(*pipeline)?;
                if !md::is_render_stage(*stage) {
                    return Err(Error::Metal(format!(
                        "metal function handle {id} has invalid render stage {stage}"
                    )));
                }
                if name.is_empty() {
                    return Err(Error::Metal(format!(
                        "metal function handle {id} has an empty function name"
                    )));
                }
            }
            md::FunctionHandle::RenderPipelineFunction {
                pipeline,
                function,
                stage,
            } => {
                self.require_render_pipeline(*pipeline)?;
                if !md::is_render_stage(*stage) {
                    return Err(Error::Metal(format!(
                        "metal function handle {id} has invalid render stage {stage}"
                    )));
                }
                self.require_function(*function, "function handle function")?;
            }
            md::FunctionHandle::RenderPipelineBinary {
                pipeline,
                binary,
                stage,
            } => {
                self.require_render_pipeline(*pipeline)?;
                if !md::is_render_stage(*stage) {
                    return Err(Error::Metal(format!(
                        "metal function handle {id} has invalid render stage {stage}"
                    )));
                }
                self.require_binary_function(*binary)?;
            }
        }
        Ok(())
    }

    fn validate_function_table_desc(
        &self,
        id: ObjectId,
        desc: &md::FunctionTableDesc,
    ) -> Result<(), Error> {
        if desc.stage == 0 {
            self.require_compute_pipeline(desc.pipeline)?;
        } else if md::is_render_stage(desc.stage) {
            self.require_render_pipeline(desc.pipeline)?;
        } else {
            return Err(Error::Metal(format!(
                "metal function table {id} has invalid render stage {}",
                desc.stage
            )));
        }
        Ok(())
    }

    fn validate_function_table_state(
        &self,
        frame: u32,
        table: ObjectId,
        state: &md::FunctionTableState,
    ) -> Result<(), Error> {
        let entry = self.require_resource(table)?;
        let (count, visible) = match &entry.resource.kind {
            md::ResourceKind::VisibleFunctionTable(desc) => (desc.function_count, true),
            md::ResourceKind::IntersectionFunctionTable(desc) => (desc.function_count, false),
            _ => {
                return Err(Error::Metal(format!(
                    "metal frame {frame} holds function table state for resource {table} which is not a function table"
                )));
            }
        };
        let check_functions = |functions: &BTreeMap<u32, Option<ObjectId>>| -> Result<(), Error> {
            for (&index, handle) in functions {
                if index >= count {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} function table {table} sets function slot {index} beyond its {count} slots"
                    )));
                }
                if let Some(handle) = handle
                    && !self.function_handles.contains_key(handle)
                {
                    return Err(Error::MissingObject {
                        kind: "function handle",
                        id: handle.raw(),
                    });
                }
            }
            Ok(())
        };
        match state {
            md::FunctionTableState::Visible { functions } => {
                if !visible {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} stores visible function table state for intersection function table {table}"
                    )));
                }
                check_functions(functions)?;
            }
            md::FunctionTableState::Intersection {
                functions,
                buffers,
                visible_function_tables,
                opaque_triangles,
                opaque_curves,
            } => {
                if visible {
                    return Err(Error::Metal(format!(
                        "metal frame {frame} stores intersection function table state for visible function table {table}"
                    )));
                }
                check_functions(functions)?;
                for (&index, binding) in buffers {
                    if index > 30 {
                        return Err(Error::Metal(format!(
                            "metal frame {frame} intersection function table {table} sets buffer slot {index} beyond 30"
                        )));
                    }
                    if let Some(buffer) = binding.buffer {
                        let length = self.buffer_length(buffer)?;
                        if binding.offset > length {
                            return Err(Error::Metal(format!(
                                "metal frame {frame} intersection function table {table} binds buffer {buffer} at offset {} beyond its {length}-byte length",
                                binding.offset
                            )));
                        }
                    }
                }
                for (&index, value) in visible_function_tables {
                    if index > 30 {
                        return Err(Error::Metal(format!(
                            "metal frame {frame} intersection function table {table} sets visible function table slot {index} beyond 30"
                        )));
                    }
                    if let Some(id) = value {
                        let target = self.require_resource(*id)?;
                        if !matches!(
                            target.resource.kind,
                            md::ResourceKind::VisibleFunctionTable(_)
                        ) {
                            return Err(Error::Metal(format!(
                                "metal frame {frame} intersection function table {table} references resource {id} which is not a visible function table"
                            )));
                        }
                    }
                }
                for &index in opaque_triangles.keys() {
                    if index >= count {
                        return Err(Error::Metal(format!(
                            "metal frame {frame} intersection function table {table} sets opaque triangle slot {index} beyond its {count} slots"
                        )));
                    }
                }
                for &index in opaque_curves.keys() {
                    if index >= count {
                        return Err(Error::Metal(format!(
                            "metal frame {frame} intersection function table {table} sets opaque curve slot {index} beyond its {count} slots"
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    fn validate_library_chain(
        &self,
        id: ObjectId,
        visiting: &mut Vec<ObjectId>,
        visited: &mut BTreeSet<ObjectId>,
    ) -> Result<(), Error> {
        if visited.contains(&id) {
            return Ok(());
        }
        if let Some(position) = visiting.iter().position(|candidate| *candidate == id) {
            return Err(Error::Metal(format!(
                "metal library dependency cycle starts at {} via {}",
                visiting[position].raw(),
                id.raw()
            )));
        }
        let Some(library) = self.libraries.get(&id) else {
            return Ok(());
        };
        visiting.push(id);
        for &dependency in &library.dynamic_libraries {
            if let Some(dynamic) = self.dynamic_libraries.get(&dependency)
                && let md::DynamicLibrarySource::Library(source) = &dynamic.source
            {
                self.validate_library_chain(*source, visiting, visited)?;
            }
        }
        visiting.pop();
        visited.insert(id);
        Ok(())
    }

    fn validate_pipeline_specialization(
        &self,
        pipeline: ObjectId,
        specialization: &md::RenderPipelineSpecialization,
    ) -> Result<(), Error> {
        if !self.render_pipelines.contains_key(&pipeline) {
            return Err(Error::MissingObject {
                kind: "render pipeline",
                id: pipeline.raw(),
            });
        }
        let base = self
            .render_pipelines
            .get(&specialization.base)
            .ok_or(Error::MissingObject {
                kind: "render pipeline",
                id: specialization.base.raw(),
            })?;
        if self
            .pipeline_specializations
            .contains_key(&specialization.base)
        {
            return Err(Error::Metal(format!(
                "metal specialized render pipeline {} derives from already specialized pipeline {}",
                pipeline.raw(),
                specialization.base.raw()
            )));
        }
        if specialization.color_attachments.len() > 8 {
            return Err(Error::Metal(format!(
                "metal render pipeline specialization for {} lists {} color attachments",
                pipeline.raw(),
                specialization.color_attachments.len()
            )));
        }
        for (index, override_attachment) in specialization.color_attachments.iter().enumerate() {
            let Some(override_attachment) = override_attachment else {
                continue;
            };
            if override_attachment.is_empty() {
                continue;
            }
            match base {
                md::RenderPipelineDesc::Vertex(pipeline) => {
                    self.validate_attachment_specialization(
                        specialization.base,
                        index,
                        pipeline.color_attachments.get(index).copied().flatten(),
                        override_attachment,
                    )?;
                }
                md::RenderPipelineDesc::Mesh(pipeline) => {
                    self.validate_attachment_specialization(
                        specialization.base,
                        index,
                        pipeline.color_attachments.get(index).copied().flatten(),
                        override_attachment,
                    )?;
                }
                md::RenderPipelineDesc::Tile(pipeline) => {
                    if override_attachment.blending_state.is_some()
                        || override_attachment.source_rgb_blend_factor.is_some()
                        || override_attachment.destination_rgb_blend_factor.is_some()
                        || override_attachment.rgb_blend_operation.is_some()
                        || override_attachment.source_alpha_blend_factor.is_some()
                        || override_attachment.destination_alpha_blend_factor.is_some()
                        || override_attachment.alpha_blend_operation.is_some()
                        || override_attachment.write_mask.is_some()
                    {
                        return Err(Error::Metal(format!(
                            "metal tile render pipeline {} specialization only supports color attachment pixel formats",
                            specialization.base.raw()
                        )));
                    }
                    let Some(format) = override_attachment.pixel_format else {
                        continue;
                    };
                    let Some(base_format) =
                        pipeline.color_attachments.get(index).copied().flatten()
                    else {
                        return Err(Error::Metal(format!(
                            "metal tile render pipeline {} has no color attachment {index} to specialize",
                            specialization.base.raw()
                        )));
                    };
                    if base_format != md::PIXEL_FORMAT_UNSPECIALIZED {
                        return Err(Error::Metal(format!(
                            "metal tile render pipeline {} color attachment {index} pixel format is already specialized",
                            specialization.base.raw()
                        )));
                    }
                    if format == md::PIXEL_FORMAT_UNSPECIALIZED {
                        return Err(Error::Metal(format!(
                            "metal tile render pipeline {} color attachment {index} specialization keeps pixel format unspecialized",
                            specialization.base.raw()
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    fn validate_attachment_specialization(
        &self,
        base: ObjectId,
        index: usize,
        attachment: Option<md::ColorAttachmentDesc>,
        specialization: &md::ColorAttachmentSpecialization,
    ) -> Result<(), Error> {
        let attachment = attachment.ok_or_else(|| {
            Error::Metal(format!(
                "metal render pipeline {base} has no color attachment {index} to specialize",
                base = base.raw()
            ))
        })?;
        let field = |name: &str, base_value: u32, sentinel: u32, value: Option<u32>| {
            let Some(value) = value else {
                return Ok(());
            };
            if base_value != sentinel {
                return Err(Error::Metal(format!(
                    "metal render pipeline {} color attachment {index} {name} is already specialized",
                    base.raw()
                )));
            }
            if value == sentinel {
                return Err(Error::Metal(format!(
                    "metal render pipeline {} color attachment {index} {name} specialization keeps the value unspecialized",
                    base.raw()
                )));
            }
            Ok(())
        };
        field(
            "pixel format",
            attachment.pixel_format,
            md::PIXEL_FORMAT_UNSPECIALIZED,
            specialization.pixel_format,
        )?;
        field(
            "blending state",
            attachment.blending_state,
            md::BLEND_STATE_UNSPECIALIZED,
            specialization.blending_state,
        )?;
        if attachment.blending_state == md::BLEND_STATE_UNSPECIALIZED
            && specialization
                .blending_state
                .is_some_and(|state| state > md::BLEND_STATE_ENABLED)
        {
            return Err(Error::Metal(format!(
                "metal render pipeline {} color attachment {index} blending state {} is invalid",
                base.raw(),
                specialization.blending_state.unwrap_or_default()
            )));
        }
        field(
            "source RGB blend factor",
            attachment.source_rgb_blend_factor,
            md::BLEND_FACTOR_UNSPECIALIZED,
            specialization.source_rgb_blend_factor,
        )?;
        field(
            "destination RGB blend factor",
            attachment.destination_rgb_blend_factor,
            md::BLEND_FACTOR_UNSPECIALIZED,
            specialization.destination_rgb_blend_factor,
        )?;
        field(
            "RGB blend operation",
            attachment.rgb_blend_operation,
            md::BLEND_OPERATION_UNSPECIALIZED,
            specialization.rgb_blend_operation,
        )?;
        field(
            "source alpha blend factor",
            attachment.source_alpha_blend_factor,
            md::BLEND_FACTOR_UNSPECIALIZED,
            specialization.source_alpha_blend_factor,
        )?;
        field(
            "destination alpha blend factor",
            attachment.destination_alpha_blend_factor,
            md::BLEND_FACTOR_UNSPECIALIZED,
            specialization.destination_alpha_blend_factor,
        )?;
        field(
            "alpha blend operation",
            attachment.alpha_blend_operation,
            md::BLEND_OPERATION_UNSPECIALIZED,
            specialization.alpha_blend_operation,
        )?;
        if let Some(write_mask) = specialization.write_mask {
            if attachment.write_mask != md::WRITE_MASK_UNSPECIALIZED {
                return Err(Error::Metal(format!(
                    "metal render pipeline {} color attachment {index} write mask is already specialized",
                    base.raw()
                )));
            }
            if write_mask == md::WRITE_MASK_UNSPECIALIZED {
                return Err(Error::Metal(format!(
                    "metal render pipeline {} color attachment {index} write mask specialization keeps the value unspecialized",
                    base.raw()
                )));
            }
        }
        Ok(())
    }

    fn validate_function_descriptor_chain(
        &self,
        id: ObjectId,
        visiting: &mut Vec<ObjectId>,
        visited: &mut std::collections::BTreeSet<ObjectId>,
    ) -> Result<(), Error> {
        if visited.contains(&id) {
            return Ok(());
        }
        if let Some(position) = visiting.iter().position(|candidate| *candidate == id) {
            return Err(Error::Metal(format!(
                "metal function descriptor cycle starts at {} via {}",
                visiting[position].raw(),
                id.raw()
            )));
        }
        let Some(descriptor) = self.function_descriptors.get(&id) else {
            return Ok(());
        };
        visiting.push(id);
        match descriptor {
            md::FunctionDescriptor::Specialized { base, .. } => {
                self.validate_function_descriptor_chain(*base, visiting, visited)?;
            }
            md::FunctionDescriptor::Stitched { functions, .. } => {
                for &function in functions {
                    self.validate_function_descriptor_chain(function, visiting, visited)?;
                }
            }
            md::FunctionDescriptor::Legacy { .. } => {}
        }
        visiting.pop();
        visited.insert(id);
        Ok(())
    }

    pub fn frame_indices(&self) -> Vec<u32> {
        self.frames.keys().copied().collect()
    }

    pub fn select_frame(&self, requested: Option<u32>) -> Result<u32, Error> {
        match requested {
            Some(frame) => {
                if self.frames.contains_key(&frame) {
                    Ok(frame)
                } else {
                    Err(Error::MissingFrame { frame })
                }
            }
            None => self
                .frames
                .keys()
                .next_back()
                .copied()
                .ok_or(Error::MissingFrame { frame: 0 }),
        }
    }

    pub fn content(&self, frame: u32, resource: ObjectId, stage: ContentStage) -> Option<&[u8]> {
        lampas_model::resolve_content(&self.contents, &self.content_reuses, frame, resource, stage)
    }

    pub fn override_start_content(
        &mut self,
        frame: u32,
        resource: ObjectId,
        data: Vec<u8>,
    ) -> Result<(), Error> {
        if !self.frames.contains_key(&frame) {
            return Err(Error::MissingFrame { frame });
        }
        let entry = self.require_resource(resource)?;
        if matches!(
            entry.resource.kind,
            md::ResourceKind::IndirectCommandBuffer(_)
        ) {
            return Err(Error::Metal(format!(
                "Metal resource {} is an indirect command buffer and has no content",
                resource.raw()
            )));
        }
        if matches!(
            entry.resource.kind,
            md::ResourceKind::AccelerationStructure(_) | md::ResourceKind::Heap(_)
        ) {
            return Err(Error::Metal(format!(
                "Metal resource {} is an acceleration structure or heap and has no content",
                resource.raw()
            )));
        }
        if matches!(
            entry.resource.kind,
            md::ResourceKind::Fence | md::ResourceKind::Event(_)
        ) {
            return Err(Error::Metal(format!(
                "Metal resource {} is a synchronization object and has no content",
                resource.raw()
            )));
        }
        let expected = layout::content_size(&entry.resource).map_err(Error::Metal)?;
        if data.len() as u64 != expected {
            return Err(Error::Metal(format!(
                "start content override for resource {} has {} bytes, expected {expected}",
                resource.raw(),
                data.len()
            )));
        }
        self.contents
            .insert((frame, resource, ContentStage::Start), data);
        Ok(())
    }

    pub fn override_shader_library(
        &mut self,
        library: ObjectId,
        data: Vec<u8>,
    ) -> Result<(), Error> {
        if self.shader_overrides.contains(&library) {
            return Err(Error::InvalidOverride(format!(
                "library {} is replaced more than once",
                library.raw()
            )));
        }
        let entry = self.libraries.get(&library).ok_or_else(|| {
            Error::InvalidOverride(format!("Metal library {} is missing", library.raw()))
        })?;
        if data.is_empty() {
            return Err(Error::InvalidOverride(format!(
                "library {} replacement is empty",
                library.raw()
            )));
        }
        if entry.source && std::str::from_utf8(&data).is_err() {
            return Err(Error::InvalidOverride(format!(
                "library {} is Metal shader source and replacement must be valid UTF-8",
                library.raw()
            )));
        }
        self.libraries
            .get_mut(&library)
            .expect("library checked present")
            .data = data;
        self.shader_overrides.insert(library);
        Ok(())
    }

    pub fn override_shader_library_metallib(
        &mut self,
        library: ObjectId,
        data: Vec<u8>,
    ) -> Result<(), Error> {
        if self.shader_overrides.contains(&library) {
            return Err(Error::InvalidOverride(format!(
                "library {} is replaced more than once",
                library.raw()
            )));
        }
        let entry = self.libraries.get_mut(&library).ok_or_else(|| {
            Error::InvalidOverride(format!("Metal library {} is missing", library.raw()))
        })?;
        if data.is_empty() {
            return Err(Error::InvalidOverride(format!(
                "library {} replacement is empty",
                library.raw()
            )));
        }
        entry.source = false;
        entry.data = data;
        self.shader_overrides.insert(library);
        Ok(())
    }

    pub fn override_event_content(
        &mut self,
        frame: u32,
        event: u32,
        resource: ObjectId,
        data: Vec<u8>,
    ) -> Result<(), Error> {
        let frame_entry = self
            .frames
            .get(&frame)
            .ok_or(Error::MissingFrame { frame })?;
        let count = frame_entry.commands.len() as u32;
        if event == 0 || event > count {
            return Err(Error::InvalidOverride(format!(
                "event {event} does not exist in frame {frame} with {count} event(s)"
            )));
        }
        let entry = self.require_resource(resource)?;
        if matches!(
            entry.resource.kind,
            md::ResourceKind::IndirectCommandBuffer(_)
        ) {
            return Err(Error::InvalidOverride(format!(
                "resource {} is an indirect command buffer and has no editable content",
                resource.raw()
            )));
        }
        if matches!(
            entry.resource.kind,
            md::ResourceKind::AccelerationStructure(_) | md::ResourceKind::Heap(_)
        ) {
            return Err(Error::InvalidOverride(format!(
                "resource {} is an acceleration structure or heap and has no editable content",
                resource.raw()
            )));
        }
        if matches!(
            entry.resource.kind,
            md::ResourceKind::Fence | md::ResourceKind::Event(_)
        ) {
            return Err(Error::InvalidOverride(format!(
                "resource {} is a synchronization object and has no editable content",
                resource.raw()
            )));
        }
        let expected = layout::content_size(&entry.resource).map_err(|message| {
            Error::InvalidOverride(format!(
                "resource {} has no editable content shape: {message}",
                resource.raw()
            ))
        })?;
        if data.len() as u64 != expected {
            return Err(Error::InvalidOverride(format!(
                "event edit for resource {} has {} bytes, expected {expected}",
                resource.raw(),
                data.len()
            )));
        }
        if self.event_edits.contains_key(&(frame, event, resource)) {
            return Err(Error::InvalidOverride(format!(
                "resource {} content is replaced more than once at event {event}",
                resource.raw()
            )));
        }
        self.event_edits.insert((frame, event, resource), data);
        Ok(())
    }

    pub fn resource(&self, resource: ObjectId) -> Result<&Resource, Error> {
        self.require_resource(resource)
    }

    pub fn presented_image(&self, frame: u32) -> Option<ObjectId> {
        self.frames.get(&frame).and_then(|entry| entry.present)
    }

    pub fn content_end_resources(&self, frame: u32) -> BTreeSet<ObjectId> {
        let mut ids: BTreeSet<ObjectId> = self
            .contents
            .keys()
            .filter_map(|&(candidate, resource, stage)| {
                (candidate == frame && stage == ContentStage::End).then_some(resource)
            })
            .collect();
        ids.extend(
            self.content_reuses
                .iter()
                .filter_map(|(&(candidate, resource, stage), _)| {
                    (candidate == frame && stage == ContentStage::End).then_some(resource)
                }),
        );
        ids
    }

    pub fn check_replayable(&self, frame: u32) -> Result<&Frame, Error> {
        if let Some(blocker) = self.blockers.first() {
            return Err(Error::Blocker(blocker.clone()));
        }
        self.frames.get(&frame).ok_or(Error::MissingFrame { frame })
    }
}

pub fn write(path: &Path, records: &[md::Record]) -> Result<lampas_format::Written, Error> {
    write_limited(path, records, None)
}

pub fn write_limited(
    path: &Path,
    records: &[md::Record],
    max_bytes: Option<u64>,
) -> Result<lampas_format::Written, Error> {
    if !records
        .iter()
        .any(|record| matches!(record, md::Record::CaptureEnvironment(_)))
    {
        return Err(Error::MissingEnvironment);
    }
    let target = SpoolTarget::temporary();
    let mut objects = ChunkSpool::new(&target);
    let mut contents = ChunkSpool::new(&target);
    let mut recordings = ChunkSpool::new(&target);
    let mut frames = ChunkSpool::new(&target);
    let mut content_entries = Vec::new();
    for record in records {
        match record {
            md::Record::Content { data, .. } | md::Record::ContentPart { data, .. } => {
                content_entries.push((record.category(), data.as_slice()));
            }
            md::Record::ContentBlocks { .. } | md::Record::ContentPartBlocks { .. } => {
                return Err(Error::Metal(
                    "metal content blocks are generated from content records".to_owned(),
                ));
            }
            _ => {}
        }
    }
    let mut content_keys = if content_entries.is_empty() {
        Vec::new()
    } else {
        lampas_format::content::push_dedup_contents(&mut contents, &content_entries)?
    }
    .into_iter();
    for record in records {
        match record {
            md::Record::Content {
                frame,
                stage,
                resource,
                data,
            } => {
                let keys = content_keys
                    .next()
                    .expect("content keys match content records");
                let blocks = md::Record::ContentBlocks {
                    frame: *frame,
                    stage: *stage,
                    resource: *resource,
                    data_len: data.len() as u64,
                    keys,
                };
                let payload = blocks.encode()?;
                contents.push(blocks.chunk_id(), blocks.category(), &payload)?;
            }
            md::Record::ContentPart {
                frame,
                stage,
                resource,
                offset,
                total,
                data,
            } => {
                let keys = content_keys
                    .next()
                    .expect("content keys match content records");
                let blocks = md::Record::ContentPartBlocks {
                    frame: *frame,
                    stage: *stage,
                    resource: *resource,
                    offset: *offset,
                    total: *total,
                    data_len: data.len() as u64,
                    keys,
                };
                let payload = blocks.encode()?;
                contents.push(blocks.chunk_id(), blocks.category(), &payload)?;
            }
            md::Record::ContentBlocks { .. } | md::Record::ContentPartBlocks { .. } => {
                unreachable!("content blocks were rejected before writing records");
            }
            _ => {
                let payload = record.encode()?;
                let spool = match record {
                    md::Record::ContentReuse(_) | md::Record::ContentPartReuse(_) => &mut contents,
                    md::Record::Commands { .. }
                    | md::Record::IndirectCommands { .. }
                    | md::Record::Present { .. } => &mut recordings,
                    md::Record::FrameBegin(_) | md::Record::FrameEnd(_) => &mut frames,
                    _ => &mut objects,
                };
                spool.push(record.chunk_id(), record.category(), &payload)?;
            }
        }
    }
    lampas_format::write_limited(
        path,
        GraphicsApi::Metal,
        &[
            Section {
                kind: SectionKind::Objects,
                spool: &objects,
            },
            Section {
                kind: SectionKind::Contents,
                spool: &contents,
            },
            Section {
                kind: SectionKind::Recordings,
                spool: &recordings,
            },
            Section {
                kind: SectionKind::Frames,
                spool: &frames,
            },
        ],
        max_bytes,
    )
    .map_err(Error::from)
}

fn push_count(out: &mut String, name: &str, count: usize) {
    use std::fmt::Write as _;
    if count > 0 {
        let _ = writeln!(out, "{name} {count}");
    }
}

pub fn summary(capture: &Capture) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(out, "file {}", capture.path.display());
    let _ = writeln!(out, "size {} chunks={}", capture.file_bytes, capture.chunks);
    let _ = writeln!(out, "api {}", GraphicsApi::Metal);
    let _ = writeln!(out, "origin {}", capture.environment.describe());
    if let Some(info) = &capture.info {
        let _ = writeln!(out, "executable {}", info.executable);
    }
    if let Some(device) = &capture.device {
        let _ = writeln!(out, "device {}", device.name);
        let _ = writeln!(out, "registryId 0x{:016x}", device.registry_id);
    }
    push_count(&mut out, "resources", capture.resources.len());
    push_count(&mut out, "libraries", capture.libraries.len());
    push_count(
        &mut out,
        "dynamicLibraries",
        capture.dynamic_libraries.len(),
    );
    push_count(&mut out, "functions", capture.functions.len());
    push_count(
        &mut out,
        "functionDescriptors",
        capture.function_descriptors.len(),
    );
    push_count(&mut out, "binaryFunctions", capture.binary_functions.len());
    push_count(&mut out, "functionHandles", capture.function_handles.len());
    push_count(
        &mut out,
        "pipelineSpecializations",
        capture.pipeline_specializations.len(),
    );
    push_count(&mut out, "pipelineLinking", capture.pipeline_linking.len());
    push_count(&mut out, "renderPipelines", capture.render_pipelines.len());
    push_count(
        &mut out,
        "computePipelines",
        capture.compute_pipelines.len(),
    );
    push_count(
        &mut out,
        "machineLearningPipelines",
        capture.machine_learning_pipelines.len(),
    );
    push_count(&mut out, "heapPlacements", capture.heap_placements.len());
    push_count(
        &mut out,
        "textureViewPools",
        capture.texture_view_pools.len(),
    );
    push_count(&mut out, "textureViews", capture.texture_views.len());
    push_count(&mut out, "residencySets", capture.residency_sets.len());
    for (&set, desc) in &capture.residency_sets {
        let state = capture.residency_set_states.get(&set);
        let _ = writeln!(
            out,
            "residencySet {set} capacity {} resources {} committed {} requested {} attached {}",
            desc.initial_capacity,
            state.map_or(0, |state| state.resources.len()),
            state.is_some_and(|state| state.committed),
            state.is_some_and(|state| state.requested),
            capture.residency_set_attached.contains(&set)
        );
    }
    push_count(
        &mut out,
        "depthStencilStates",
        capture.depth_stencil_states.len(),
    );
    push_count(&mut out, "samplers", capture.samplers.len());
    push_count(&mut out, "argumentTables", capture.argument_tables.len());
    let _ = writeln!(out, "frames {}", capture.frames.len());
    for (&frame, entry) in &capture.frames {
        let _ = writeln!(out, "frame {frame} commands {}", entry.commands.len());
        if let Some(image) = entry.present {
            let _ = writeln!(out, "frame {frame} present image {}", image.raw());
        }
    }
    let content_bytes: u64 = capture
        .contents
        .values()
        .map(|data| data.len() as u64)
        .sum();
    if content_bytes > 0 {
        let _ = writeln!(out, "contentBytes {content_bytes}");
    }
    let stats = content_capture_stats(capture);
    if stats != ContentCaptureStats::default() {
        let _ = writeln!(out, "contentCapture {}", stats.summary());
    }
    let stream = capture.stats.stream;
    if stream.dedup_blocks > 0
        || stream.dedup_references > 0
        || stream.dedup_raw_bytes > 0
        || stream.dedup_stored_bytes > 0
        || stream.dedup_reused_blocks > 0
    {
        let _ = writeln!(out, "contentDedup {}", stream.dedup_summary(content_bytes));
    }
    if !capture.warnings.is_empty() {
        let _ = writeln!(out, "warnings {}", capture.warnings.len());
        for warning in &capture.warnings {
            let _ = writeln!(out, "warning {warning}");
        }
    }
    if !capture.blockers.is_empty() {
        let _ = writeln!(out, "blockers {}", capture.blockers.len());
        for blocker in &capture.blockers {
            let _ = writeln!(out, "blocker {blocker}");
        }
    }
    out
}

pub fn content_capture_stats(capture: &Capture) -> ContentCaptureStats {
    if !capture.content_stats.is_empty() {
        let mut stats = ContentCaptureStats::default();
        for entry in capture.content_stats.values() {
            stats.merge(entry);
        }
        return stats;
    }
    let mut resources: BTreeSet<(u32, ObjectId)> = capture
        .contents
        .keys()
        .map(|&(frame, resource, _)| (frame, resource))
        .collect();
    resources.extend(
        capture
            .content_reuses
            .keys()
            .map(|&(frame, resource, _)| (frame, resource)),
    );
    let mut stats = ContentCaptureStats {
        captured: u32::try_from(resources.len()).unwrap_or(u32::MAX),
        ..ContentCaptureStats::default()
    };
    for (frame, resource) in resources {
        let bytes = capture
            .content(frame, resource, ContentStage::End)
            .or_else(|| capture.content(frame, resource, ContentStage::Start))
            .map_or(0, |data| data.len() as u64);
        stats.captured_bytes = stats.captured_bytes.saturating_add(bytes);
        let reused = capture
            .content_reuses
            .contains_key(&(frame, resource, ContentStage::Start))
            || capture
                .content_reuses
                .contains_key(&(frame, resource, ContentStage::End));
        if reused {
            stats.reused = stats.reused.saturating_add(1);
            stats.reused_bytes = stats.reused_bytes.saturating_add(bytes);
        }
    }
    stats
}

pub fn validate_text(capture: &Capture) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(out, "valid {}", capture.path.display());
    let _ = writeln!(out, "api {}", GraphicsApi::Metal);
    let _ = writeln!(out, "chunks {}", capture.chunks);
    let _ = writeln!(
        out,
        "raw {} stored {}",
        capture.stats.stream.raw_bytes, capture.stored_bytes
    );
    push_count(&mut out, "resources", capture.resources.len());
    push_count(&mut out, "libraries", capture.libraries.len());
    push_count(
        &mut out,
        "dynamicLibraries",
        capture.dynamic_libraries.len(),
    );
    push_count(&mut out, "functions", capture.functions.len());
    push_count(
        &mut out,
        "functionDescriptors",
        capture.function_descriptors.len(),
    );
    push_count(&mut out, "binaryFunctions", capture.binary_functions.len());
    push_count(&mut out, "functionHandles", capture.function_handles.len());
    push_count(
        &mut out,
        "pipelineSpecializations",
        capture.pipeline_specializations.len(),
    );
    push_count(&mut out, "pipelineLinking", capture.pipeline_linking.len());
    push_count(&mut out, "renderPipelines", capture.render_pipelines.len());
    push_count(
        &mut out,
        "computePipelines",
        capture.compute_pipelines.len(),
    );
    push_count(
        &mut out,
        "machineLearningPipelines",
        capture.machine_learning_pipelines.len(),
    );
    push_count(&mut out, "heapPlacements", capture.heap_placements.len());
    push_count(
        &mut out,
        "textureViewPools",
        capture.texture_view_pools.len(),
    );
    push_count(&mut out, "textureViews", capture.texture_views.len());
    push_count(&mut out, "residencySets", capture.residency_sets.len());
    for (&set, desc) in &capture.residency_sets {
        let state = capture.residency_set_states.get(&set);
        let _ = writeln!(
            out,
            "residencySet {set} capacity {} resources {} committed {} requested {} attached {}",
            desc.initial_capacity,
            state.map_or(0, |state| state.resources.len()),
            state.is_some_and(|state| state.committed),
            state.is_some_and(|state| state.requested),
            capture.residency_set_attached.contains(&set)
        );
    }
    push_count(&mut out, "samplers", capture.samplers.len());
    push_count(&mut out, "argumentTables", capture.argument_tables.len());
    let content_bytes: u64 = capture
        .contents
        .values()
        .map(|data| data.len() as u64)
        .sum();
    let content_stats = content_capture_stats(capture);
    if content_stats != ContentCaptureStats::default() {
        let _ = writeln!(out, "contentCapture {}", content_stats.summary());
    }
    let stream = capture.stats.stream;
    if stream.dedup_blocks > 0
        || stream.dedup_references > 0
        || stream.dedup_raw_bytes > 0
        || stream.dedup_stored_bytes > 0
        || stream.dedup_reused_blocks > 0
    {
        let _ = writeln!(out, "contentDedup {}", stream.dedup_summary(content_bytes));
    }
    let _ = writeln!(out, "frames {}", capture.frames.len());
    if !capture.blockers.is_empty() {
        let _ = writeln!(out, "blockers {}", capture.blockers.len());
        for blocker in &capture.blockers {
            let _ = writeln!(out, "blocker {blocker}");
        }
    }
    if !capture.warnings.is_empty() {
        let _ = writeln!(out, "warnings {}", capture.warnings.len());
        for warning in &capture.warnings {
            let _ = writeln!(out, "warning {warning}");
        }
    }
    out
}
