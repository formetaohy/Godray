use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use godray_core::{CallStack, CaptureEnvironment, GraphicsApi, ObjectId};
use godray_format::{
    CaptureReader, CaptureStats, ChunkSpool, Section, SectionKind, SpoolTarget, Verification,
};
use godray_image::{ImageAspect, ImageSlice, PixelFormat, SliceData, SliceRange, mip_extent};
use godray_model::ContentCaptureStats;
use godray_model::ContentStage;
use godray_model::annotation::Annotations;
use godray_model::opengl as md;

use crate::Error;

#[derive(Clone, Debug)]
pub struct Resource {
    pub id: ObjectId,
    pub resource: md::ResourceDesc,
}

#[derive(Clone, Debug)]
pub struct ShaderRecord {
    pub stage: md::ShaderStage,
    pub source: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub commands: Vec<md::Command>,
    pub present: Option<md::Present>,
    pub query_results: Vec<md::QueryResult>,
    pub event_stacks: BTreeMap<u32, u32>,
    pub begun: bool,
    pub ended: bool,
}

#[derive(Clone, Debug)]
pub struct ContentEdit {
    pub resource: ObjectId,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Capture {
    pub info: Option<md::CaptureInfo>,
    pub environment: CaptureEnvironment,
    pub device: Option<md::DeviceInfo>,
    pub resources: BTreeMap<ObjectId, Resource>,
    pub names: BTreeMap<ObjectId, String>,
    pub shaders: BTreeMap<ObjectId, ShaderRecord>,
    pub programs: BTreeMap<ObjectId, md::ProgramInfo>,
    pub frames: BTreeMap<u32, Frame>,
    pub contents: BTreeMap<(u32, ObjectId, ContentStage), Vec<u8>>,
    pub content_reuses_start: BTreeSet<(u32, ObjectId)>,
    pub content_reuses: godray_model::ContentReuseMap,
    pub content_part_reuses: godray_model::ContentPartReuseMap,
    pub content_stats: BTreeMap<u32, ContentCaptureStats>,
    pub edits: BTreeMap<u32, Vec<ContentEdit>>,
    pub stacks: BTreeMap<u32, CallStack>,
    pub resource_stacks: BTreeMap<ObjectId, u32>,
    pub annotations: Annotations,
    pub diagnostics: Vec<godray_model::DiagnosticMessage>,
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
        Self::load_with(path, verification, true)
    }

    pub fn load_unannotated(path: &Path, verification: Verification) -> Result<Self, Error> {
        Self::load_with(path, verification, false)
    }

    fn load_with(
        path: &Path,
        verification: Verification,
        apply_annotations: bool,
    ) -> Result<Self, Error> {
        let mut reader = CaptureReader::open(path, verification)?;
        let api = reader.api();
        if api != GraphicsApi::OpenGL {
            return Err(Error::UnexpectedApi {
                actual: api,
                expected: GraphicsApi::OpenGL,
            });
        }
        let mut capture = Self {
            info: None,
            environment: CaptureEnvironment::current(),
            device: None,
            resources: BTreeMap::new(),
            names: BTreeMap::new(),
            shaders: BTreeMap::new(),
            programs: BTreeMap::new(),
            frames: BTreeMap::new(),
            contents: BTreeMap::new(),
            content_reuses_start: BTreeSet::new(),
            content_reuses: godray_model::ContentReuseMap::new(),
            content_part_reuses: BTreeMap::new(),
            content_stats: BTreeMap::new(),
            edits: BTreeMap::new(),
            stacks: BTreeMap::new(),
            resource_stacks: BTreeMap::new(),
            annotations: Annotations::default(),
            diagnostics: Vec::new(),
            blockers: Vec::new(),
            warnings: Vec::new(),
            stats: CaptureStats {
                api,
                chunks: 0,
                stream: godray_format::StreamStats::default(),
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
            Vec<godray_model::ContentFragment>,
        > = BTreeMap::new();
        while let Some(chunk) = reader.next_metadata_chunk()? {
            capture.chunks += 1;
            if chunk.id == godray_format::ids::ANNOTATION {
                capture
                    .annotations
                    .apply(&godray_model::AnnotationRecord::decode(&chunk.data)?);
                continue;
            }
            let record = match md::Record::decode(chunk.id, &chunk.data) {
                Ok(record) => record,
                Err(godray_model::Error::UnknownChunk(id)) => {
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
                md::Record::Shader { id, stage, source } => {
                    if capture
                        .shaders
                        .insert(id, ShaderRecord { stage, source })
                        .is_some()
                    {
                        return Err(Error::DuplicateObject {
                            kind: "shader",
                            id: id.raw(),
                        });
                    }
                }
                md::Record::Program { id, info } => {
                    if capture.programs.insert(id, info).is_some() {
                        return Err(Error::DuplicateObject {
                            kind: "program",
                            id: id.raw(),
                        });
                    }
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
                        .push(godray_model::ContentFragment::data(offset, total, data));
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
                            == godray_model::ContentSource::new(reuse.frame, ContentStage::Start)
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
                        .push(godray_model::ContentFragment::reuse(reuse));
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
                md::Record::QueryResult { frame, result } => {
                    capture
                        .frames
                        .entry(frame)
                        .or_default()
                        .query_results
                        .push(result);
                }
                md::Record::Diagnostic(message) => capture.diagnostics.push(message),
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
            let data = godray_format::content::resolve_dedup_content(&mut reader, data_len, &keys)?;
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
            let data = godray_format::content::resolve_dedup_content(&mut reader, data_len, &keys)?;
            pending_parts
                .entry((frame, resource, stage))
                .or_default()
                .push(godray_model::ContentFragment::data(offset, total, data));
        }
        capture.content_part_reuses = godray_model::resolve_content_fragments(
            pending_parts,
            &mut capture.contents,
            &capture.content_reuses,
        )
        .map_err(|error| Error::Windows(format!("OpenGL {error}")))?;
        for (&(frame, resource, stage), &source) in &capture.content_reuses {
            if let Err(message) = godray_model::validate_content_reuse(
                &capture.contents,
                &capture.content_reuses,
                resource,
                frame,
                stage,
                source,
            ) {
                return Err(Error::Windows(format!(
                    "OpenGL frame {frame} content reuse for resource {} at {stage} is invalid: {message}",
                    resource.raw()
                )));
            }
        }
        if apply_annotations {
            for (object, name) in capture.annotations.renames() {
                capture.names.insert(*object, name.clone());
            }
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
        }
        for &resource in capture.contents.keys().map(|(_, resource, _)| resource) {
            if !capture.resources.contains_key(&resource) {
                return Err(Error::MissingObject {
                    kind: "resource",
                    id: resource.raw(),
                });
            }
        }
        capture.environment = environment.ok_or(Error::MissingEnvironment)?;
        Ok(capture)
    }

    pub fn frame_indices(&self) -> Vec<u32> {
        self.frames.keys().copied().collect()
    }

    pub fn select_frame(&self, requested: Option<u32>) -> Result<u32, Error> {
        match requested {
            Some(frame) if self.frames.contains_key(&frame) => Ok(frame),
            Some(frame) => Err(Error::UnknownFrame {
                frame,
                available: self
                    .frames
                    .keys()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(" "),
            }),
            None => self
                .frames
                .keys()
                .next_back()
                .copied()
                .ok_or(Error::MissingFrame { frame: 0 }),
        }
    }

    pub fn content(&self, frame: u32, resource: ObjectId, stage: ContentStage) -> Option<&[u8]> {
        godray_model::resolve_content(&self.contents, &self.content_reuses, frame, resource, stage)
    }

    pub fn resource(&self, resource: ObjectId) -> Result<&Resource, Error> {
        self.resources.get(&resource).ok_or(Error::MissingObject {
            kind: "resource",
            id: resource.raw(),
        })
    }

    pub fn presented_image(&self, frame: u32) -> Option<ObjectId> {
        self.frames
            .get(&frame)?
            .present
            .map(|present| present.image)
    }

    pub fn check_replayable(&self, frame: u32) -> Result<&Frame, Error> {
        self.frames.get(&frame).ok_or(Error::MissingFrame { frame })
    }
}

pub fn write(path: &Path, records: &[md::Record]) -> Result<godray_format::Written, Error> {
    write_limited(path, records, None)
}

pub fn write_limited(
    path: &Path,
    records: &[md::Record],
    max_bytes: Option<u64>,
) -> Result<godray_format::Written, Error> {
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
                    "OpenGL content blocks are generated from content records".to_owned(),
                ));
            }
            _ => {}
        }
    }
    let mut content_keys = if content_entries.is_empty() {
        Vec::new()
    } else {
        godray_format::content::push_dedup_contents(&mut contents, &content_entries)?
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
    godray_format::write_limited(
        path,
        GraphicsApi::OpenGL,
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
    let _ = writeln!(out, "api {}", GraphicsApi::OpenGL);
    let _ = writeln!(out, "origin {}", capture.environment.describe());
    if let Some(info) = &capture.info {
        let _ = writeln!(out, "executable {}", info.executable);
    }
    if let Some(device) = &capture.device {
        let _ = writeln!(out, "device {}", device.name);
        let _ = writeln!(out, "vendor {}", device.vendor);
        let _ = writeln!(out, "version {}", device.version);
        let _ = writeln!(out, "glslVersion {}", device.glsl_version);
    }
    push_count(&mut out, "resources", capture.resources.len());
    push_count(&mut out, "shaders", capture.shaders.len());
    push_count(&mut out, "programs", capture.programs.len());
    push_count(&mut out, "diagnostics", capture.diagnostics.len());
    let _ = writeln!(out, "frames {}", capture.frames.len());
    for (&frame, entry) in &capture.frames {
        let _ = writeln!(out, "frame {frame} commands {}", entry.commands.len());
        if let Some(present) = entry.present {
            let _ = writeln!(
                out,
                "frame {frame} present {}x{} image {}",
                present.width,
                present.height,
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
    let _ = writeln!(out, "api {}", GraphicsApi::OpenGL);
    let _ = writeln!(out, "chunks {}", capture.chunks);
    let _ = writeln!(
        out,
        "raw {} stored {}",
        capture.stats.stream.raw_bytes, capture.stored_bytes
    );
    push_count(&mut out, "resources", capture.resources.len());
    push_count(&mut out, "shaders", capture.shaders.len());
    push_count(&mut out, "programs", capture.programs.len());
    push_count(&mut out, "diagnostics", capture.diagnostics.len());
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

pub fn content_capture_stats(capture: &Capture) -> ContentCaptureStats {
    let mut stats = ContentCaptureStats::default();
    for entry in capture.content_stats.values() {
        stats.merge(entry);
    }
    stats
}

pub fn frame_resource_ids(capture: &Capture, frame: u32) -> BTreeSet<ObjectId> {
    let mut ids = BTreeSet::new();
    let Some(entry) = capture.frames.get(&frame) else {
        return ids;
    };
    for command in &entry.commands {
        match command {
            md::Command::BindTexture { texture, .. }
            | md::Command::UseProgram { program: texture }
            | md::Command::BindSampler {
                sampler: texture, ..
            }
            | md::Command::BindImageTexture { texture, .. } => {
                ids.insert(*texture);
            }
            md::Command::BindBuffer { buffer, .. }
            | md::Command::BindBufferBase { buffer, .. }
            | md::Command::BindBufferRange { buffer, .. } => {
                ids.insert(*buffer);
            }
            md::Command::BindVertexArray { array } => {
                ids.insert(*array);
            }
            md::Command::BindFramebuffer { framebuffer, .. }
            | md::Command::ClearFramebuffer { framebuffer, .. }
            | md::Command::DrawBuffers { framebuffer, .. }
            | md::Command::ReadBuffer { framebuffer, .. }
            | md::Command::FramebufferParameter { framebuffer, .. } => {
                ids.insert(*framebuffer);
            }
            md::Command::TexStorage { texture, .. }
            | md::Command::TexImage { texture, .. }
            | md::Command::TexSubImage { texture, .. }
            | md::Command::CompressedTexImage { texture, .. }
            | md::Command::CompressedTexSubImage { texture, .. }
            | md::Command::GenerateMipmap { texture }
            | md::Command::TextureParameter { texture, .. }
            | md::Command::TextureParameterFloat { texture, .. }
            | md::Command::TextureParameterFloats { texture, .. }
            | md::Command::TextureBuffer { texture, .. }
            | md::Command::CopyTexSubImage { texture, .. } => {
                ids.insert(*texture);
            }
            md::Command::FramebufferTexture {
                framebuffer,
                texture,
                ..
            } => {
                ids.insert(*framebuffer);
                ids.insert(*texture);
            }
            md::Command::FramebufferRenderbuffer {
                framebuffer,
                renderbuffer,
                ..
            } => {
                ids.insert(*framebuffer);
                ids.insert(*renderbuffer);
            }
            md::Command::BufferData { buffer, .. }
            | md::Command::BufferSubData { buffer, .. }
            | md::Command::BufferStorage { buffer, .. }
            | md::Command::BindVertexBuffer { buffer, .. }
            | md::Command::DrawArraysIndirect { buffer, .. }
            | md::Command::DrawElementsIndirect { buffer, .. }
            | md::Command::DispatchComputeIndirect { buffer, .. } => {
                ids.insert(*buffer);
            }
            md::Command::CopyBufferSubData {
                read_buffer,
                write_buffer,
                ..
            } => {
                ids.insert(*read_buffer);
                ids.insert(*write_buffer);
            }
            md::Command::RenderbufferStorage { renderbuffer, .. } => {
                ids.insert(*renderbuffer);
            }
            md::Command::CopyImageSubData {
                source,
                destination,
                ..
            } => {
                ids.insert(*source);
                ids.insert(*destination);
            }
            md::Command::Uniform { program, .. } | md::Command::LinkProgram { program } => {
                ids.insert(*program);
            }
            md::Command::AttachShader { program, shader } => {
                ids.insert(*program);
                ids.insert(*shader);
            }
            md::Command::ShaderSource { shader, .. } => {
                ids.insert(*shader);
            }
            md::Command::SamplerParameter { sampler, .. }
            | md::Command::SamplerParameterFloat { sampler, .. }
            | md::Command::SamplerParameterFloats { sampler, .. } => {
                ids.insert(*sampler);
            }
            md::Command::BeginQuery { query, .. }
            | md::Command::QueryCounter { query, .. }
            | md::Command::FenceSync { sync: query, .. } => {
                ids.insert(*query);
            }
            md::Command::BlitFramebuffer {
                read_framebuffer,
                draw_framebuffer,
                ..
            } => {
                ids.insert(*read_framebuffer);
                ids.insert(*draw_framebuffer);
            }
            _ => {}
        }
    }
    if let Some(present) = entry.present {
        ids.insert(present.image);
    }
    ids
}

pub struct SliceLayout {
    pub aspect: ImageAspect,
    pub layer: u32,
    pub mip: u32,
    pub extent: [u32; 3],
    pub row_bytes: u32,
    pub size: u64,
    pub offset: u64,
}

pub fn texture_layout(desc: &md::TextureDesc) -> Result<Vec<SliceLayout>, String> {
    let format = desc.pixel_format.ok_or_else(|| {
        format!(
            "OpenGL texture internal format 0x{:x} has no pixel decoder",
            desc.internal_format
        )
    })?;
    let info = md::names::format_info(desc.internal_format).ok_or_else(|| {
        format!(
            "OpenGL texture internal format 0x{:x} has no format mapping",
            desc.internal_format
        )
    })?;
    let base_extent = desc.base_extent();
    let layers = desc.volume_layers();
    let mips = desc.mip_levels.max(1);
    let mut slices = Vec::new();
    let mut offset = 0u64;
    for plane in info.planes {
        let layout = format.aspect_layout(plane.aspect).ok_or_else(|| {
            format!(
                "OpenGL texture format {format} has no {} aspect",
                plane.aspect.name()
            )
        })?;
        for layer in 0..layers {
            for mip in 0..mips {
                let extent = mip_extent(base_extent, mip);
                let geometry = layout.geometry(base_extent, mip);
                let size = geometry.bytes();
                slices.push(SliceLayout {
                    aspect: plane.aspect,
                    layer,
                    mip,
                    extent,
                    row_bytes: geometry.row_bytes,
                    size,
                    offset,
                });
                offset = offset
                    .checked_add(size)
                    .ok_or_else(|| "OpenGL texture layout size overflow".to_owned())?;
            }
        }
    }
    Ok(slices)
}

pub fn canonical_size(desc: &md::ResourceDesc) -> Result<u64, String> {
    match &desc.kind {
        md::ResourceKind::Buffer(buffer) => Ok(buffer.size),
        md::ResourceKind::Texture(texture) => {
            let slices = texture_layout(texture)?;
            Ok(slices.last().map_or(0, |slice| slice.offset + slice.size))
        }
        md::ResourceKind::Renderbuffer(_) => Ok(0),
        _ => Ok(0),
    }
}

pub fn resource_slices<'a>(
    desc: &md::ResourceDesc,
    data: &'a [u8],
) -> Result<Vec<ImageSlice<'a>>, String> {
    let md::ResourceKind::Texture(texture) = &desc.kind else {
        return Err("OpenGL resource is not a texture".to_owned());
    };
    let format = texture.pixel_format.ok_or_else(|| {
        format!(
            "OpenGL texture internal format 0x{:x} has no pixel decoder",
            texture.internal_format
        )
    })?;
    let layout = texture_layout(texture)?;
    let mut slices = Vec::with_capacity(layout.len());
    for slice in layout {
        let start = usize::try_from(slice.offset)
            .map_err(|_| "OpenGL texture slice offset overflow".to_owned())?;
        let len = usize::try_from(slice.size)
            .map_err(|_| "OpenGL texture slice size overflow".to_owned())?;
        let end = start
            .checked_add(len)
            .ok_or_else(|| "OpenGL texture slice offset overflow".to_owned())?;
        let bytes = data.get(start..end).ok_or_else(|| {
            format!(
                "OpenGL texture content has {} bytes, needs at least {end}",
                data.len()
            )
        })?;
        slices.push(ImageSlice {
            aspect: slice.aspect,
            mip_level: slice.mip,
            array_layer: slice.layer,
            sample: 0,
            format,
            extent: slice.extent,
            row_pitch: slice.row_bytes,
            source: Some(SliceRange::new(slice.offset, slice.size)),
            data: SliceData::Borrowed(bytes),
        });
    }
    if slices.last().map_or(0, |slice| slice.source.unwrap().end()) != data.len() as u64 {
        return Err(format!(
            "OpenGL texture content has {} bytes, expected {}",
            data.len(),
            slices.last().map_or(0, |slice| slice.source.unwrap().end())
        ));
    }
    Ok(slices)
}

pub fn pixel_format(format: &md::ResourceDesc) -> Option<PixelFormat> {
    format.pixel_format()
}
