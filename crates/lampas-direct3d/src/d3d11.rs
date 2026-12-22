use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use lampas_core::{CallStack, CaptureEnvironment, GraphicsApi, ObjectId};
use lampas_format::{
    CaptureReader, CaptureStats, ChunkSpool, Section, SectionKind, SpoolTarget, Verification,
};
use lampas_image::{ImageAspect, PixelFormat};
use lampas_model::ContentCaptureStats;
use lampas_model::ContentRange;
use lampas_model::ContentStage;
use lampas_model::annotation::Annotations;
use lampas_model::direct3d::{Present, SwapchainDesc};
use lampas_model::direct3d11 as md;

use crate::file::Error;

#[derive(Clone, Debug)]
pub struct Resource {
    pub id: ObjectId,
    pub resource: md::ResourceDesc,
}

#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub commands: Vec<md::Command>,
    pub present: Option<Present>,
    pub query_results: Vec<md::QueryResult>,
    pub event_stacks: BTreeMap<u32, u32>,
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
    pub shaders: BTreeMap<ObjectId, md::Shader>,
    pub input_layouts: BTreeMap<ObjectId, md::InputLayout>,
    pub views: BTreeMap<ObjectId, md::View>,
    pub states: BTreeMap<ObjectId, md::StateObject>,
    pub class_linkages: BTreeSet<ObjectId>,
    pub class_instances: BTreeMap<ObjectId, (ObjectId, md::ClassInstanceDesc)>,
    pub queries: BTreeMap<ObjectId, (md::QueryDesc, bool)>,
    pub counters: BTreeMap<ObjectId, md::CounterDesc>,
    pub context_states: BTreeMap<ObjectId, md::ContextStateDesc>,
    pub fences: BTreeMap<ObjectId, md::FenceDesc>,
    pub video_objects: BTreeMap<ObjectId, md::VideoObject>,
    pub tile_operations: Vec<(u32, md::TileOperation)>,
    pub command_lists: BTreeMap<ObjectId, md::CommandList>,
    pub swapchains: BTreeMap<ObjectId, SwapchainDesc>,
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
    pub faults: Vec<lampas_model::direct3d::D3dFaultReport>,
    pub debug_files: BTreeMap<String, Vec<u8>>,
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
        if api != GraphicsApi::Direct3D11 {
            return Err(Error::UnexpectedApi {
                actual: api,
                expected: GraphicsApi::Direct3D11,
            });
        }
        let mut capture = Self {
            info: None,
            environment: CaptureEnvironment::current(),
            device: None,
            resources: BTreeMap::new(),
            names: BTreeMap::new(),
            shaders: BTreeMap::new(),
            input_layouts: BTreeMap::new(),
            views: BTreeMap::new(),
            states: BTreeMap::new(),
            class_linkages: BTreeSet::new(),
            class_instances: BTreeMap::new(),
            queries: BTreeMap::new(),
            counters: BTreeMap::new(),
            context_states: BTreeMap::new(),
            fences: BTreeMap::new(),
            video_objects: BTreeMap::new(),
            tile_operations: Vec::new(),
            command_lists: BTreeMap::new(),
            swapchains: BTreeMap::new(),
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
            faults: Vec::new(),
            debug_files: BTreeMap::new(),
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
                md::Record::Resource { id, resource } => {
                    if capture
                        .resources
                        .insert(id, Resource { id, resource })
                        .is_some()
                    {
                        return Err(Error::DuplicateObject {
                            kind: "resource",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::ObjectNamed { id, name } => {
                    capture.names.insert(id, name);
                }
                md::Record::Shader { id, shader } => {
                    if capture.shaders.insert(id, shader).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "shader",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::InputLayout { id, layout } => {
                    if capture.input_layouts.insert(id, layout).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "input layout",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::View { id, view } => {
                    if capture.views.insert(id, view).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "view",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::State { id, state } => {
                    if capture.states.insert(id, state).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "state",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::ClassLinkage { id } => {
                    if !capture.class_linkages.insert(id) {
                        return Err(Error::DuplicateObject {
                            kind: "class linkage",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::ClassInstance { id, linkage, desc } => {
                    if capture
                        .class_instances
                        .insert(id, (linkage, desc))
                        .is_some()
                    {
                        return Err(Error::DuplicateObject {
                            kind: "class instance",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::Query {
                    id,
                    desc,
                    predicate,
                } => {
                    if capture.queries.insert(id, (desc, predicate)).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "query",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::QueryResult { frame, result } => {
                    if !capture.queries.contains_key(&result.query) {
                        return Err(Error::MissingObject {
                            kind: "query",
                            id: result.query.raw(),
                        });
                    }
                    capture
                        .frames
                        .entry(frame)
                        .or_default()
                        .query_results
                        .push(result);
                }
                md::Record::Counter { id, desc } => {
                    if capture.counters.insert(id, desc).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "counter",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::ContextState { id, desc } => {
                    if capture.context_states.insert(id, desc).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "context state",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::Fence { id, desc } => {
                    if capture.fences.insert(id, desc).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "fence",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::Video { id, object } => {
                    if capture.video_objects.insert(id, object).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "video object",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::TileOperation { frame, operation } => {
                    capture.tile_operations.push((frame, operation));
                }
                md::Record::CommandList { id, list } => {
                    if capture.command_lists.insert(id, list).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "command list",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::Swapchain { id, swapchain } => {
                    if capture.swapchains.insert(id, swapchain).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "swapchain",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::SwapchainResized { id, swapchain } => {
                    let Some(existing) = capture.swapchains.get_mut(&id) else {
                        return Err(Error::MissingObject {
                            kind: "swapchain",
                            id: id.raw(),
                        });
                    };
                    *existing = swapchain;
                }
                md::Record::FrameBegin(frame) => {
                    let entry = capture.frames.entry(frame).or_default();
                    if entry.begun {
                        return Err(Error::DuplicateFramePart {
                            frame,
                            part: "frame begin",
                        });
                    }
                    entry.begun = true;
                }
                md::Record::Commands { frame, commands } => {
                    let entry = capture.frames.entry(frame).or_default();
                    if !entry.commands.is_empty() {
                        return Err(Error::DuplicateFramePart {
                            frame,
                            part: "commands",
                        });
                    }
                    entry.commands = commands;
                }
                md::Record::Present { frame, present } => {
                    let entry = capture.frames.entry(frame).or_default();
                    if entry.present.is_some() {
                        return Err(Error::DuplicateFramePart {
                            frame,
                            part: "present",
                        });
                    }
                    entry.present = Some(present);
                }
                md::Record::FrameEnd(frame) => {
                    let entry = capture.frames.entry(frame).or_default();
                    if entry.ended {
                        return Err(Error::DuplicateFramePart {
                            frame,
                            part: "frame end",
                        });
                    }
                    entry.ended = true;
                }
                md::Record::Content {
                    frame,
                    stage,
                    resource,
                    data,
                } => {
                    if !capture.resources.contains_key(&resource) {
                        return Err(Error::MissingObject {
                            kind: "resource",
                            id: resource.raw(),
                        });
                    }
                    if capture
                        .contents
                        .insert((frame, resource, stage), data)
                        .is_some()
                    {
                        return Err(Error::DuplicateObject {
                            kind: "content",
                            id: resource.raw(),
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
                    if !capture.resources.contains_key(&resource) {
                        return Err(Error::MissingObject {
                            kind: "resource",
                            id: resource.raw(),
                        });
                    }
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
                    if !capture.resources.contains_key(&resource) {
                        return Err(Error::MissingObject {
                            kind: "resource",
                            id: resource.raw(),
                        });
                    }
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
                    if !capture.resources.contains_key(&resource) {
                        return Err(Error::MissingObject {
                            kind: "resource",
                            id: resource.raw(),
                        });
                    }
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
                        return Err(Error::DuplicateObject {
                            kind: "content reuse",
                            id: reuse.resource.raw(),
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
                md::Record::Diagnostic(message) => capture.diagnostics.push(message),
                md::Record::Fault(report) => capture.faults.push(report),
                md::Record::DebugFile(file) => {
                    if capture
                        .debug_files
                        .insert(file.path.clone(), file.data)
                        .is_some()
                    {
                        return Err(Error::DuplicateDebugFile { path: file.path });
                    }
                }
                md::Record::Blocker(reason) => capture.blockers.push(reason),
                md::Record::Warning(message) => capture.warnings.push(message),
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
                return Err(Error::DuplicateObject {
                    kind: "content",
                    id: resource.raw(),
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
        .map_err(|error| Error::Windows(format!("Direct3D 11 {error}")))?;
        for (&(frame, resource, stage), &source) in &capture.content_reuses {
            if let Err(message) = lampas_model::validate_content_reuse(
                &capture.contents,
                &capture.content_reuses,
                resource,
                frame,
                stage,
                source,
            ) {
                return Err(Error::Windows(format!(
                    "Direct3D 11 frame {frame} content reuse for resource {} at {stage} is invalid: {message}",
                    resource.raw()
                )));
            }
        }
        for (object, name) in capture.annotations.renames() {
            capture.names.insert(*object, name.clone());
        }
        let stats = reader.stats();
        capture.stats = stats;
        capture.file_bytes = reader.file_len();
        capture.stored_bytes = stats.stream.stored_bytes;
        capture.chunks = stats.chunks;
        for (&frame, entry) in &capture.frames {
            if !entry.begun {
                return Err(Error::IncompleteFrame {
                    frame,
                    part: "frame begin",
                });
            }
            if !entry.ended {
                return Err(Error::IncompleteFrame {
                    frame,
                    part: "frame end",
                });
            }
            let commands = u32::try_from(entry.commands.len()).unwrap_or(u32::MAX);
            for result in &entry.query_results {
                if result.event == 0 || result.event > commands {
                    return Err(Error::InvalidQueryResultEvent {
                        frame,
                        event: result.event,
                        commands,
                    });
                }
            }
        }
        for (_, operation) in &capture.tile_operations {
            capture.validate_tile_operation(operation)?;
        }
        capture.validate_video()?;
        capture.validate_class_linkages()?;
        capture.environment = environment.ok_or(Error::MissingEnvironment)?;
        Ok(capture)
    }

    fn validate_class_linkages(&self) -> Result<(), Error> {
        for (linkage, _) in self.class_instances.values() {
            if !self.class_linkages.contains(linkage) {
                return Err(Error::MissingObject {
                    kind: "class linkage",
                    id: linkage.raw(),
                });
            }
        }
        for shader in self.shaders.values() {
            if let Some(linkage) = shader.class_linkage
                && !self.class_linkages.contains(&linkage)
            {
                return Err(Error::MissingObject {
                    kind: "class linkage",
                    id: linkage.raw(),
                });
            }
        }
        let commands = self
            .frames
            .values()
            .flat_map(|frame| frame.commands.iter())
            .chain(
                self.command_lists
                    .values()
                    .flat_map(|list| list.commands.iter()),
            );
        for command in commands {
            let md::Command::SetShader {
                stage,
                shader,
                class_instances,
            } = command
            else {
                continue;
            };
            let linkage = shader
                .and_then(|id| self.shaders.get(&id))
                .and_then(|shader| shader.class_linkage);
            for instance in class_instances.iter().flatten() {
                let Some((instance_linkage, _)) = self.class_instances.get(instance) else {
                    return Err(Error::MissingObject {
                        kind: "class instance",
                        id: instance.raw(),
                    });
                };
                if let Some(linkage) = linkage
                    && *instance_linkage != linkage
                {
                    return Err(Error::Windows(format!(
                        "Direct3D 11 {} shader class instance {} uses linkage {} instead of {}",
                        stage.name(),
                        instance.raw(),
                        instance_linkage.raw(),
                        linkage.raw()
                    )));
                }
            }
        }
        Ok(())
    }

    fn validate_video(&self) -> Result<(), Error> {
        for object in self.video_objects.values() {
            match object {
                md::VideoObject::Processor { enumerator, .. }
                | md::VideoObject::ProcessorInputView { enumerator, .. }
                | md::VideoObject::ProcessorOutputView { enumerator, .. } => {
                    if !matches!(
                        self.video_objects.get(enumerator),
                        Some(md::VideoObject::ProcessorEnumerator(_))
                    ) {
                        return Err(Error::MissingObject {
                            kind: "video processor enumerator",
                            id: enumerator.raw(),
                        });
                    }
                }
                md::VideoObject::Decoder { .. } | md::VideoObject::ProcessorEnumerator(_) => {}
                md::VideoObject::DecoderOutputView { .. } => {}
                md::VideoObject::CryptoSession { .. }
                | md::VideoObject::AuthenticatedChannel { .. } => {}
            }
            match object {
                md::VideoObject::DecoderOutputView { resource, .. }
                | md::VideoObject::ProcessorInputView { resource, .. }
                | md::VideoObject::ProcessorOutputView { resource, .. } => {
                    self.require_resource(*resource)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn validate_tile_operation(&self, operation: &md::TileOperation) -> Result<(), Error> {
        match operation {
            md::TileOperation::Update(update) => {
                self.require_resource(update.resource)?;
                if let Some(tile_pool) = update.tile_pool {
                    self.require_resource(tile_pool)?;
                }
            }
            md::TileOperation::Copy(copy) => {
                self.require_resource(copy.destination)?;
                self.require_resource(copy.source)?;
            }
            md::TileOperation::Resize {
                tile_pool,
                new_size,
            } => {
                let entry = self.resource(*tile_pool)?;
                if !matches!(
                    &entry.resource.kind,
                    md::ResourceKind::Buffer(buffer)
                        if buffer.misc_flags & 0x2_0000 != 0
                ) {
                    return Err(Error::Windows(format!(
                        "Direct3D 11 tile resize references resource {} which is not a tile pool",
                        tile_pool.raw()
                    )));
                }
                if !new_size.is_multiple_of(65536) {
                    return Err(Error::Windows(format!(
                        "Direct3D 11 tile pool {} resize {new_size} is not a multiple of 65536",
                        tile_pool.raw()
                    )));
                }
            }
        }
        Ok(())
    }

    fn require_resource(&self, resource: ObjectId) -> Result<(), Error> {
        if self.resources.contains_key(&resource) {
            Ok(())
        } else {
            Err(Error::MissingObject {
                kind: "resource",
                id: resource.raw(),
            })
        }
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
        let entry = self.resources.get(&resource).ok_or(Error::MissingObject {
            kind: "resource",
            id: resource.raw(),
        })?;
        let expected = crate::d3d11::canonical_size(&entry.resource).map_err(Error::Windows)?;
        if data.len() as u64 != expected {
            return Err(Error::Windows(format!(
                "start content override for resource {} has {} bytes, expected {expected}",
                resource.raw(),
                data.len()
            )));
        }
        self.contents
            .insert((frame, resource, ContentStage::Start), data);
        Ok(())
    }

    pub fn override_shader(&mut self, id: ObjectId, bytecode: Vec<u8>) -> Result<(), Error> {
        if self.shader_overrides.contains(&id) {
            return Err(Error::InvalidOverride(format!(
                "shader {} is replaced more than once",
                id.raw()
            )));
        }
        if !self.shaders.contains_key(&id) {
            return Err(Error::InvalidOverride(format!(
                "Direct3D 11 shader {} is missing",
                id.raw()
            )));
        }
        if bytecode.len() < 32 {
            return Err(Error::InvalidOverride(format!(
                "shader {} replacement carries {} bytes, expected at least a 32 byte DXBC container",
                id.raw(),
                bytecode.len()
            )));
        }
        if &bytecode[..4] != b"DXBC" {
            return Err(Error::InvalidOverride(format!(
                "shader {} replacement is not a DXBC container",
                id.raw()
            )));
        }
        self.shaders
            .get_mut(&id)
            .expect("shader checked present")
            .bytecode = bytecode;
        self.shader_overrides.insert(id);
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
        let entry = self.resource(resource)?;
        let expected = crate::d3d11::canonical_size(&entry.resource).map_err(|message| {
            Error::InvalidOverride(format!(
                "resource {} has no editable content shape: {message}",
                resource.raw()
            ))
        })?;
        let (usage, cpu_access_flags, misc_flags) = match &entry.resource.kind {
            md::ResourceKind::Buffer(desc) => (desc.usage, desc.cpu_access_flags, desc.misc_flags),
            md::ResourceKind::Texture1D(desc) => {
                (desc.usage, desc.cpu_access_flags, desc.misc_flags)
            }
            md::ResourceKind::Texture2D(desc) => {
                (desc.usage, desc.cpu_access_flags, desc.misc_flags)
            }
            md::ResourceKind::Texture3D(desc) => {
                (desc.usage, desc.cpu_access_flags, desc.misc_flags)
            }
        };
        if usage == 1 {
            return Err(Error::InvalidOverride(format!(
                "resource {} is immutable and cannot be edited",
                resource.raw()
            )));
        }
        if misc_flags & 0x2_0000 != 0 {
            return Err(Error::InvalidOverride(format!(
                "resource {} is a tile pool and has no editable content",
                resource.raw()
            )));
        }
        if (usage == 2 || usage == 3) && cpu_access_flags & 0x1_0000 == 0 {
            return Err(Error::InvalidOverride(format!(
                "resource {} uses {usage} usage without CPU write access",
                resource.raw()
            )));
        }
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
        self.resources.get(&resource).ok_or(Error::MissingObject {
            kind: "resource",
            id: resource.raw(),
        })
    }

    pub fn presented_image(&self, frame: u32) -> Option<ObjectId> {
        self.frames
            .get(&frame)
            .and_then(|entry| entry.present)
            .map(|present| present.image)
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
                return Err(Error::Windows(
                    "Direct3D 11 content blocks are generated from content records".to_owned(),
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
                    md::Record::Commands { .. } | md::Record::Present { .. } => &mut recordings,
                    md::Record::FrameBegin(_)
                    | md::Record::FrameEnd(_)
                    | md::Record::QueryResult { .. } => &mut frames,
                    _ => &mut objects,
                };
                spool.push(record.chunk_id(), record.category(), &payload)?;
            }
        }
    }
    lampas_format::write_limited(
        path,
        GraphicsApi::Direct3D11,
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
    let _ = writeln!(out, "api {}", GraphicsApi::Direct3D11);
    let _ = writeln!(out, "origin {}", capture.environment.describe());
    if let Some(info) = &capture.info {
        let _ = writeln!(out, "executable {}", info.executable);
        let _ = writeln!(out, "featureLevel 0x{:x}", info.feature_level);
    }
    if let Some(device) = &capture.device {
        let _ = writeln!(out, "device {}", device.name);
        let _ = writeln!(out, "adapterLuid 0x{:016x}", device.adapter_luid);
    }
    push_count(&mut out, "resources", capture.resources.len());
    push_count(&mut out, "shaders", capture.shaders.len());
    push_count(&mut out, "classLinkages", capture.class_linkages.len());
    push_count(&mut out, "classInstances", capture.class_instances.len());
    push_count(&mut out, "inputLayouts", capture.input_layouts.len());
    push_count(&mut out, "views", capture.views.len());
    push_count(&mut out, "states", capture.states.len());
    push_count(&mut out, "queries", capture.queries.len());
    push_count(&mut out, "counters", capture.counters.len());
    push_count(&mut out, "contextStates", capture.context_states.len());
    push_count(&mut out, "fences", capture.fences.len());
    push_count(&mut out, "video", capture.video_objects.len());
    push_count(&mut out, "tileOperations", capture.tile_operations.len());
    push_count(&mut out, "commandLists", capture.command_lists.len());
    push_count(&mut out, "diagnostics", capture.diagnostics.len());
    push_count(&mut out, "faults", capture.faults.len());
    push_count(&mut out, "swapchains", capture.swapchains.len());
    let _ = writeln!(out, "frames {}", capture.frames.len());
    for (&frame, entry) in &capture.frames {
        let _ = writeln!(out, "frame {frame} commands {}", entry.commands.len());
        if let Some(present) = entry.present {
            let _ = writeln!(
                out,
                "frame {frame} present {} image {}",
                present.swapchain.raw(),
                present.image.raw()
            );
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

pub fn validate_text(capture: &Capture) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(out, "valid {}", capture.path.display());
    let _ = writeln!(out, "api {}", GraphicsApi::Direct3D11);
    let _ = writeln!(out, "chunks {}", capture.chunks);
    let _ = writeln!(
        out,
        "raw {} stored {}",
        capture.stats.stream.raw_bytes, capture.stored_bytes
    );
    push_count(&mut out, "resources", capture.resources.len());
    push_count(&mut out, "shaders", capture.shaders.len());
    push_count(&mut out, "classLinkages", capture.class_linkages.len());
    push_count(&mut out, "classInstances", capture.class_instances.len());
    push_count(&mut out, "inputLayouts", capture.input_layouts.len());
    push_count(&mut out, "views", capture.views.len());
    push_count(&mut out, "states", capture.states.len());
    push_count(&mut out, "queries", capture.queries.len());
    push_count(&mut out, "counters", capture.counters.len());
    push_count(&mut out, "contextStates", capture.context_states.len());
    push_count(&mut out, "fences", capture.fences.len());
    push_count(&mut out, "video", capture.video_objects.len());
    push_count(&mut out, "tileOperations", capture.tile_operations.len());
    push_count(&mut out, "commandLists", capture.command_lists.len());
    push_count(&mut out, "diagnostics", capture.diagnostics.len());
    push_count(&mut out, "swapchains", capture.swapchains.len());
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubresourceLayout {
    pub subresource: u32,
    pub mip: u32,
    pub layer: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub samples: u32,
    pub row_bytes: u32,
    pub rows: u32,
    pub offset: u64,
    pub len: u64,
}

fn mip_count(width: u32, height: u32, depth: u32) -> u32 {
    let extent = width.max(height).max(depth).max(1);
    u32::BITS - extent.leading_zeros()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlanarSlice {
    pub plane: u32,
    pub aspect: ImageAspect,
    pub layer: u32,
    pub extent: [u32; 3],
    pub row_bytes: u32,
    pub rows: u32,
    pub offset: u64,
    pub len: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlanarPlane {
    pub plane: u32,
    pub aspect: ImageAspect,
    pub row_bytes: u32,
    pub rows: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanarLayout {
    pub width: u32,
    pub height: u32,
    pub layers: u32,
    pub planes: Vec<PlanarPlane>,
    pub slices: Vec<PlanarSlice>,
    pub total_bytes: u64,
}

impl PlanarLayout {
    pub fn native_pitch(&self) -> Result<u32, String> {
        let row_bytes = self
            .planes
            .iter()
            .map(|plane| plane.row_bytes)
            .max()
            .ok_or_else(|| "Direct3D 11 planar layout has no plane".to_owned())?;
        row_bytes
            .checked_add(3)
            .map(|value| value / 4 * 4)
            .ok_or_else(|| "Direct3D 11 planar row pitch overflow".to_owned())
    }

    pub fn native_layer_size(&self, pitch: u32) -> Result<usize, String> {
        let rows = self
            .planes
            .iter()
            .map(|plane| plane.rows)
            .try_fold(0u32, |total, rows| total.checked_add(rows))
            .ok_or_else(|| "Direct3D 11 planar row count overflow".to_owned())?;
        let bytes = u64::from(pitch)
            .checked_mul(u64::from(rows))
            .ok_or_else(|| "Direct3D 11 planar layer size overflow".to_owned())?;
        usize::try_from(bytes)
            .map_err(|_| "Direct3D 11 planar layer size does not fit this host".to_owned())
    }

    pub fn layer_slices(&self, layer: u32) -> impl Iterator<Item = &PlanarSlice> {
        self.slices.iter().filter(move |slice| slice.layer == layer)
    }

    pub fn native_row_base(&self, slice: &PlanarSlice) -> Result<u32, String> {
        let plane = usize::try_from(slice.plane)
            .map_err(|_| "Direct3D 11 planar plane index does not fit this host".to_owned())?;
        self.planes
            .get(..plane)
            .ok_or_else(|| format!("Direct3D 11 planar plane {} is out of range", slice.plane))?
            .iter()
            .map(|plane| plane.rows)
            .try_fold(0u32, |total, rows| total.checked_add(rows))
            .ok_or_else(|| "Direct3D 11 planar row offset overflow".to_owned())
    }

    pub fn layer_canonical_bytes(&self, layer: u32) -> Result<u64, String> {
        if layer >= self.layers {
            return Err(format!("Direct3D 11 planar layer {layer} is out of range"));
        }
        self.layer_slices(layer)
            .map(|slice| slice.len)
            .try_fold(0u64, |total, len| total.checked_add(len))
            .ok_or_else(|| "Direct3D 11 planar layer size overflow".to_owned())
    }

    pub fn pack_layer_subresource(
        &self,
        layer: u32,
        mapped: &[u8],
        pitch: u32,
    ) -> Result<Vec<u8>, String> {
        let size = usize::try_from(self.layer_canonical_bytes(layer)?)
            .map_err(|_| "Direct3D 11 planar layer size does not fit this host".to_owned())?;
        let mut output = vec![0u8; size];
        let needed = self.native_layer_size(pitch)?;
        if mapped.len() < needed {
            return Err(format!(
                "Direct3D 11 planar mapped layer has {} bytes, needs {needed}",
                mapped.len()
            ));
        }
        let mut cursor = 0usize;
        for slice in self.layer_slices(layer) {
            let base = usize::try_from(self.native_row_base(slice)?)
                .ok()
                .and_then(|rows| rows.checked_mul(pitch as usize))
                .ok_or_else(|| "Direct3D 11 planar row offset overflow".to_owned())?;
            for row in 0..slice.rows as usize {
                let source_start = base + row * pitch as usize;
                let source_end = source_start + slice.row_bytes as usize;
                let source = mapped
                    .get(source_start..source_end)
                    .ok_or_else(|| "Direct3D 11 planar mapped layer is truncated".to_owned())?;
                output[cursor..cursor + slice.row_bytes as usize].copy_from_slice(source);
                cursor += slice.row_bytes as usize;
            }
        }
        Ok(output)
    }

    pub fn unpack_layer_subresource(
        &self,
        layer: u32,
        data: &[u8],
        pitch: u32,
        mapped: &mut [u8],
    ) -> Result<(), String> {
        let expected = self.layer_canonical_bytes(layer)?;
        if data.len() as u64 != expected {
            return Err(format!(
                "Direct3D 11 planar layer content has {} bytes, expected {expected}",
                data.len()
            ));
        }
        let needed = self.native_layer_size(pitch)?;
        if mapped.len() < needed {
            return Err(format!(
                "Direct3D 11 planar mapped layer has {} bytes, needs {needed}",
                mapped.len()
            ));
        }
        let mut cursor = 0usize;
        for slice in self.layer_slices(layer) {
            let base = usize::try_from(self.native_row_base(slice)?)
                .ok()
                .and_then(|rows| rows.checked_mul(pitch as usize))
                .ok_or_else(|| "Direct3D 11 planar row offset overflow".to_owned())?;
            for row in 0..slice.rows as usize {
                let destination = base + row * pitch as usize;
                let destination = mapped
                    .get_mut(destination..destination + slice.row_bytes as usize)
                    .ok_or_else(|| "Direct3D 11 planar mapped layer is truncated".to_owned())?;
                destination.copy_from_slice(&data[cursor..cursor + slice.row_bytes as usize]);
                cursor += slice.row_bytes as usize;
            }
        }
        Ok(())
    }

    pub fn pack_layer(
        &self,
        layer: u32,
        mapped: &[u8],
        pitch: u32,
        canonical: &mut [u8],
    ) -> Result<(), String> {
        if canonical.len() as u64 != self.total_bytes {
            return Err(format!(
                "Direct3D 11 planar content has {} bytes, expected {}",
                canonical.len(),
                self.total_bytes
            ));
        }
        let needed = self.native_layer_size(pitch)?;
        if mapped.len() < needed {
            return Err(format!(
                "Direct3D 11 planar mapped layer has {} bytes, needs {needed}",
                mapped.len()
            ));
        }
        for slice in self.layer_slices(layer) {
            let base = usize::try_from(self.native_row_base(slice)?)
                .ok()
                .and_then(|rows| rows.checked_mul(pitch as usize))
                .ok_or_else(|| "Direct3D 11 planar row offset overflow".to_owned())?;
            let target = usize::try_from(slice.offset)
                .map_err(|_| "Direct3D 11 planar content offset overflow".to_owned())?;
            for row in 0..slice.rows as usize {
                let source_start = base + row * pitch as usize;
                let source_end = source_start + slice.row_bytes as usize;
                let source = mapped
                    .get(source_start..source_end)
                    .ok_or_else(|| "Direct3D 11 planar mapped layer is truncated".to_owned())?;
                let destination = target + row * slice.row_bytes as usize;
                let destination = canonical
                    .get_mut(destination..destination + slice.row_bytes as usize)
                    .ok_or_else(|| "Direct3D 11 planar content is truncated".to_owned())?;
                destination.copy_from_slice(source);
            }
        }
        Ok(())
    }

    pub fn unpack_layer(
        &self,
        layer: u32,
        canonical: &[u8],
        pitch: u32,
        mapped: &mut [u8],
    ) -> Result<(), String> {
        if canonical.len() as u64 != self.total_bytes {
            return Err(format!(
                "Direct3D 11 planar content has {} bytes, expected {}",
                canonical.len(),
                self.total_bytes
            ));
        }
        let needed = self.native_layer_size(pitch)?;
        if mapped.len() < needed {
            return Err(format!(
                "Direct3D 11 planar mapped layer has {} bytes, needs {needed}",
                mapped.len()
            ));
        }
        for slice in self.layer_slices(layer) {
            let base = usize::try_from(self.native_row_base(slice)?)
                .ok()
                .and_then(|rows| rows.checked_mul(pitch as usize))
                .ok_or_else(|| "Direct3D 11 planar row offset overflow".to_owned())?;
            let source = usize::try_from(slice.offset)
                .map_err(|_| "Direct3D 11 planar content offset overflow".to_owned())?;
            for row in 0..slice.rows as usize {
                let source_start = source + row * slice.row_bytes as usize;
                let source = canonical
                    .get(source_start..source_start + slice.row_bytes as usize)
                    .ok_or_else(|| "Direct3D 11 planar content is truncated".to_owned())?;
                let destination = base + row * pitch as usize;
                let destination = mapped
                    .get_mut(destination..destination + slice.row_bytes as usize)
                    .ok_or_else(|| "Direct3D 11 planar mapped layer is truncated".to_owned())?;
                destination.copy_from_slice(source);
            }
        }
        Ok(())
    }
}

pub fn planar_layout(kind: &md::ResourceKind) -> Result<Option<PlanarLayout>, String> {
    let md::ResourceKind::Texture2D(desc) = kind else {
        return Ok(None);
    };
    let format = PixelFormat::from_dxgi_code(desc.format).ok_or_else(|| {
        format!(
            "Direct3D 11 texture format 0x{:x} has no pixel layout",
            desc.format
        )
    })?;
    let Some(plane_count) = format.plane_count() else {
        return Ok(None);
    };
    if !(2..=3).contains(&plane_count) {
        return Err(format!(
            "Direct3D 11 planar format {format} has {plane_count} planes, which is not supported"
        ));
    }
    if desc.sample_count > 1 {
        return Err(format!(
            "Direct3D 11 multisampled texture format {format} with {} samples is not supported",
            desc.sample_count
        ));
    }
    if desc.mip_levels != 1 {
        return Err(format!(
            "Direct3D 11 planar texture format {format} requires exactly one mip level, not {}",
            desc.mip_levels
        ));
    }
    if desc.width == 0 || desc.height == 0 || desc.array_size == 0 {
        return Err(format!(
            "Direct3D 11 planar texture format {format} has an empty extent or array"
        ));
    }
    let layers = desc.array_size;
    let extent = [desc.width, desc.height, 1];
    let mut planes = Vec::with_capacity(plane_count as usize);
    let mut slices = Vec::with_capacity(plane_count as usize * layers as usize);
    let mut offset = 0u64;
    for plane in 0..plane_count {
        let aspect = match plane {
            0 => ImageAspect::Plane0,
            1 => ImageAspect::Plane1,
            2 => ImageAspect::Plane2,
            _ => return Err("Direct3D 11 planar plane index is out of range".to_owned()),
        };
        let layout = format.aspect_layout(aspect).ok_or_else(|| {
            format!(
                "Direct3D 11 format {format} has no {} aspect layout",
                aspect.name()
            )
        })?;
        let geometry = layout.geometry(extent, 0);
        let len = u64::from(geometry.row_bytes)
            .checked_mul(u64::from(geometry.rows))
            .ok_or_else(|| "Direct3D 11 planar plane size overflow".to_owned())?;
        planes.push(PlanarPlane {
            plane,
            aspect,
            row_bytes: geometry.row_bytes,
            rows: geometry.rows,
        });
        for layer in 0..layers {
            let end = offset
                .checked_add(len)
                .ok_or_else(|| "Direct3D 11 planar content size overflow".to_owned())?;
            slices.push(PlanarSlice {
                plane,
                aspect,
                layer,
                extent,
                row_bytes: geometry.row_bytes,
                rows: geometry.rows,
                offset,
                len,
            });
            offset = end;
        }
    }
    Ok(Some(PlanarLayout {
        width: desc.width,
        height: desc.height,
        layers,
        planes,
        slices,
        total_bytes: offset,
    }))
}

fn pixel_format(format: u32) -> Result<PixelFormat, String> {
    let format = PixelFormat::from_dxgi_code(format)
        .ok_or_else(|| format!("Direct3D 11 texture format 0x{format:x} has no pixel layout"))?;
    if format.is_multiplanar() {
        return Err(format!(
            "Direct3D 11 planar format {format} requires the planar texture layout"
        ));
    }
    Ok(format)
}

fn push_slices(
    slices: &mut Vec<SubresourceLayout>,
    format: PixelFormat,
    width: u32,
    height: u32,
    depth: u32,
    mips: u32,
    layers: u32,
    samples: u32,
) -> Result<(), String> {
    let block = format.block();
    let mut offset = slices.last().map_or(0, |slice| slice.offset + slice.len);
    for layer in 0..layers {
        for mip in 0..mips {
            let width = (width >> mip).max(1);
            let height = (height >> mip).max(1);
            let depth = (depth >> mip).max(1);
            let blocks_x = width.div_ceil(block.width);
            let blocks_y = height.div_ceil(block.height);
            let row_bytes = blocks_x
                .checked_mul(block.bytes)
                .ok_or_else(|| "Direct3D 11 texture row size overflow".to_owned())?;
            let rows = blocks_y;
            let len = u64::from(row_bytes)
                .checked_mul(u64::from(rows))
                .and_then(|value| value.checked_mul(u64::from(depth)))
                .and_then(|value| value.checked_mul(u64::from(samples)))
                .ok_or_else(|| "Direct3D 11 texture slice size overflow".to_owned())?;
            let end = offset
                .checked_add(len)
                .ok_or_else(|| "Direct3D 11 texture content size overflow".to_owned())?;
            let subresource = if layers > 1 { mip + layer * mips } else { mip };
            slices.push(SubresourceLayout {
                subresource,
                mip,
                layer,
                width,
                height,
                depth,
                samples,
                row_bytes,
                rows,
                offset,
                len,
            });
            offset = end;
        }
    }
    Ok(())
}

pub fn resource_layout(kind: &md::ResourceKind) -> Result<Vec<SubresourceLayout>, String> {
    let mut slices = Vec::new();
    match kind {
        md::ResourceKind::Buffer(_) => {}
        md::ResourceKind::Texture1D(desc) => {
            let format = pixel_format(desc.format)?;
            let mips = if desc.mip_levels == 0 {
                mip_count(desc.width, 1, 1)
            } else {
                desc.mip_levels
            };
            push_slices(
                &mut slices,
                format,
                desc.width,
                1,
                1,
                mips,
                desc.array_size.max(1),
                1,
            )?;
        }
        md::ResourceKind::Texture2D(desc) => {
            let format = pixel_format(desc.format)?;
            if desc.sample_count > 1 {
                return Err(format!(
                    "Direct3D 11 multisampled texture format {format} with {} samples requires the multisample layout",
                    desc.sample_count
                ));
            }
            let mips = if desc.mip_levels == 0 {
                mip_count(desc.width, desc.height, 1)
            } else {
                desc.mip_levels
            };
            push_slices(
                &mut slices,
                format,
                desc.width,
                desc.height,
                1,
                mips,
                desc.array_size.max(1),
                1,
            )?;
        }
        md::ResourceKind::Texture3D(desc) => {
            let format = pixel_format(desc.format)?;
            let mips = if desc.mip_levels == 0 {
                mip_count(desc.width, desc.height, desc.depth)
            } else {
                desc.mip_levels
            };
            push_slices(
                &mut slices,
                format,
                desc.width,
                desc.height,
                desc.depth,
                mips,
                1,
                1,
            )?;
        }
    }
    Ok(slices)
}

pub fn canonical_size(resource: &md::ResourceDesc) -> Result<u64, String> {
    if let Some(layout) = planar_layout(&resource.kind)? {
        return Ok(layout.total_bytes);
    }
    match &resource.kind {
        md::ResourceKind::Buffer(desc) => Ok(u64::from(desc.byte_width)),
        md::ResourceKind::Texture2D(desc) if desc.sample_count > 1 => {
            Ok(crate::layout::msaa_layout11(desc)?.total_bytes)
        }
        kind => {
            let slices = resource_layout(kind)?;
            Ok(slices.last().map_or(0, |slice| slice.offset + slice.len))
        }
    }
}

pub fn content_ranges(desc: &md::ResourceDesc) -> Option<Vec<ContentRange>> {
    if matches!(desc.kind, md::ResourceKind::Buffer(_)) {
        return None;
    }
    if let md::ResourceKind::Texture2D(texture) = &desc.kind
        && texture.sample_count > 1
    {
        let layout = crate::layout::msaa_layout11(texture).ok()?;
        let ranges: Vec<ContentRange> = layout
            .slices
            .iter()
            .map(|slice| ContentRange::new(slice.offset, slice.padded_len))
            .collect();
        return (ranges.len() > 1).then_some(ranges);
    }
    if let Ok(Some(layout)) = planar_layout(&desc.kind) {
        let ranges: Vec<ContentRange> = layout
            .slices
            .iter()
            .map(|slice| ContentRange::new(slice.offset, slice.len))
            .collect();
        return (ranges.len() > 1).then_some(ranges);
    }
    let slices = resource_layout(&desc.kind).ok()?;
    let ranges: Vec<ContentRange> = slices
        .iter()
        .map(|slice| ContentRange::new(slice.offset, slice.len))
        .collect();
    (ranges.len() > 1).then_some(ranges)
}

pub fn resource_slices<'a>(
    kind: &md::ResourceKind,
    data: &'a [u8],
) -> Result<Vec<(SubresourceLayout, &'a [u8])>, String> {
    let layouts = resource_layout(kind)?;
    let mut slices = Vec::with_capacity(layouts.len());
    for layout in layouts {
        let start = usize::try_from(layout.offset)
            .map_err(|_| "Direct3D 11 texture slice offset overflow".to_owned())?;
        let len = usize::try_from(layout.len)
            .map_err(|_| "Direct3D 11 texture slice size overflow".to_owned())?;
        let end = start
            .checked_add(len)
            .ok_or_else(|| "Direct3D 11 texture slice end overflow".to_owned())?;
        let slice = data.get(start..end).ok_or_else(|| {
            format!(
                "Direct3D 11 texture content has {} bytes and is truncated at subresource {}",
                data.len(),
                layout.subresource
            )
        })?;
        slices.push((layout, slice));
    }
    if let Some(last) = slices.last() {
        let expected = usize::try_from(last.0.offset + last.0.len).unwrap_or(usize::MAX);
        if expected != data.len() {
            return Err(format!(
                "Direct3D 11 texture content has {} bytes, expected {expected}",
                data.len()
            ));
        }
    }
    Ok(slices)
}

pub fn frame_resource_ids(capture: &Capture, frame: u32) -> BTreeSet<ObjectId> {
    capture
        .contents
        .keys()
        .filter_map(|&(candidate, resource, _)| (candidate == frame).then_some(resource))
        .chain(
            capture
                .content_reuses
                .iter()
                .filter_map(|(&(candidate, resource, _), _)| {
                    (candidate == frame).then_some(resource)
                }),
        )
        .collect()
}

pub fn content_end_resources(capture: &Capture, frame: u32) -> BTreeSet<ObjectId> {
    let mut ids: BTreeSet<ObjectId> = capture
        .contents
        .keys()
        .filter_map(|&(candidate, resource, stage)| {
            (candidate == frame && stage == ContentStage::End).then_some(resource)
        })
        .collect();
    ids.extend(
        capture
            .content_reuses
            .iter()
            .filter_map(|(&(candidate, resource, stage), _)| {
                (candidate == frame && stage == ContentStage::End).then_some(resource)
            }),
    );
    ids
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
