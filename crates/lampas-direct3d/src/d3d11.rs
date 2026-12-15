use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use lampas_core::{GraphicsApi, ObjectId};
use lampas_format::{
    CaptureReader, CaptureStats, ChunkSpool, Section, SectionKind, SpoolTarget, Verification,
};
use lampas_image::PixelFormat;
use lampas_model::ContentStage;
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
    pub begun: bool,
    pub ended: bool,
}

#[derive(Clone, Debug)]
pub struct Capture {
    pub info: Option<md::CaptureInfo>,
    pub device: Option<md::DeviceInfo>,
    pub resources: BTreeMap<ObjectId, Resource>,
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
    pub tile_mappings: Vec<(u32, md::TileMappingOperation)>,
    pub command_lists: BTreeMap<ObjectId, md::CommandList>,
    pub swapchains: BTreeMap<ObjectId, SwapchainDesc>,
    pub frames: BTreeMap<u32, Frame>,
    pub contents: BTreeMap<(u32, ObjectId, ContentStage), Vec<u8>>,
    pub shader_overrides: BTreeSet<ObjectId>,
    pub event_edits: BTreeMap<(u32, u32, ObjectId), Vec<u8>>,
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
            device: None,
            resources: BTreeMap::new(),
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
            tile_mappings: Vec::new(),
            command_lists: BTreeMap::new(),
            swapchains: BTreeMap::new(),
            frames: BTreeMap::new(),
            contents: BTreeMap::new(),
            shader_overrides: BTreeSet::new(),
            event_edits: BTreeMap::new(),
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
        while let Some(chunk) = reader.next_metadata_chunk()? {
            capture.chunks += 1;
            let record = md::Record::decode(chunk.id, &chunk.data)?;
            match record {
                md::Record::CaptureInfo(info) => capture.info = Some(info),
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
                md::Record::TileMapping { frame, operation } => {
                    capture.tile_mappings.push((frame, operation));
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
                md::Record::Blocker(reason) => capture.blockers.push(reason),
                md::Record::Warning(message) => capture.warnings.push(message),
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
        for (_, operation) in &capture.tile_mappings {
            capture.validate_tile_mapping(operation)?;
        }
        Ok(capture)
    }

    fn validate_tile_mapping(&self, operation: &md::TileMappingOperation) -> Result<(), Error> {
        match operation {
            md::TileMappingOperation::Update(update) => {
                self.require_resource(update.resource)?;
                if let Some(tile_pool) = update.tile_pool {
                    self.require_resource(tile_pool)?;
                }
            }
            md::TileMappingOperation::Copy(copy) => {
                self.require_resource(copy.destination)?;
                self.require_resource(copy.source)?;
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
        self.contents
            .get(&(frame, resource, stage))
            .map(Vec::as_slice)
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
    let target = SpoolTarget::temporary();
    let mut objects = ChunkSpool::new(&target);
    let mut contents = ChunkSpool::new(&target);
    let mut recordings = ChunkSpool::new(&target);
    let mut frames = ChunkSpool::new(&target);
    for record in records {
        let payload = record.encode()?;
        let spool = match record {
            md::Record::Content { .. } => &mut contents,
            md::Record::Commands { .. } | md::Record::Present { .. } => &mut recordings,
            md::Record::FrameBegin(_) | md::Record::FrameEnd(_) => &mut frames,
            _ => &mut objects,
        };
        spool.push(record.chunk_id(), record.category(), &payload)?;
    }
    lampas_format::write(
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
    )
    .map_err(Error::from)
}

pub fn summary(capture: &Capture) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(out, "capture {}\n", capture.path.display());
    let _ = writeln!(out, "graphics {}\n", GraphicsApi::Direct3D11);
    if let Some(info) = &capture.info {
        let _ = writeln!(out, "executable {}\n", info.executable);
        let _ = writeln!(out, "featureLevel 0x{:x}\n", info.feature_level);
    }
    if let Some(device) = &capture.device {
        let _ = writeln!(out, "device {}\n", device.name);
        let _ = writeln!(out, "adapterLuid 0x{:016x}\n", device.adapter_luid);
    }
    let _ = writeln!(out, "resources {}\n", capture.resources.len());
    let _ = writeln!(out, "shaders {}\n", capture.shaders.len());
    let _ = writeln!(out, "inputLayouts {}\n", capture.input_layouts.len());
    let _ = writeln!(out, "views {}\n", capture.views.len());
    let _ = writeln!(out, "states {}\n", capture.states.len());
    let _ = writeln!(out, "queries {}\n", capture.queries.len());
    let _ = writeln!(out, "counters {}\n", capture.counters.len());
    let _ = writeln!(out, "contextStates {}\n", capture.context_states.len());
    let _ = writeln!(out, "fences {}\n", capture.fences.len());
    let _ = writeln!(out, "tileMappings {}\n", capture.tile_mappings.len());
    let _ = writeln!(out, "commandLists {}\n", capture.command_lists.len());
    let _ = writeln!(out, "swapchains {}\n", capture.swapchains.len());
    let _ = writeln!(out, "frames {}\n", capture.frames.len());
    for (&frame, entry) in &capture.frames {
        let _ = writeln!(out, "frame {frame} commands {}\n", entry.commands.len());
        if let Some(present) = entry.present {
            let _ = writeln!(
                out,
                "frame {frame} present {} image {}\n",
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
    let _ = writeln!(out, "contentBytes {content_bytes}\n");
    for warning in &capture.warnings {
        let _ = writeln!(out, "warning {warning}\n");
    }
    for blocker in &capture.blockers {
        let _ = writeln!(out, "blocker {blocker}\n");
    }
    out
}

pub fn validate_text(capture: &Capture) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(out, "valid {}\n", capture.path.display());
    let _ = writeln!(out, "api {}\n", GraphicsApi::Direct3D11);
    let _ = writeln!(out, "chunks {}\n", capture.chunks);
    let _ = writeln!(
        out,
        "raw {} stored {}\n",
        capture.stats.stream.raw_bytes, capture.stored_bytes
    );
    let _ = writeln!(out, "resources {}\n", capture.resources.len());
    let _ = writeln!(out, "shaders {}\n", capture.shaders.len());
    let _ = writeln!(out, "inputLayouts {}\n", capture.input_layouts.len());
    let _ = writeln!(out, "views {}\n", capture.views.len());
    let _ = writeln!(out, "states {}\n", capture.states.len());
    let _ = writeln!(out, "queries {}\n", capture.queries.len());
    let _ = writeln!(out, "counters {}\n", capture.counters.len());
    let _ = writeln!(out, "contextStates {}\n", capture.context_states.len());
    let _ = writeln!(out, "fences {}\n", capture.fences.len());
    let _ = writeln!(out, "tileMappings {}\n", capture.tile_mappings.len());
    let _ = writeln!(out, "commandLists {}\n", capture.command_lists.len());
    let _ = writeln!(out, "swapchains {}\n", capture.swapchains.len());
    let _ = writeln!(out, "frames {}\n", capture.frames.len());
    if !capture.blockers.is_empty() {
        let _ = writeln!(out, "blockers {}\n", capture.blockers.len());
        for blocker in &capture.blockers {
            let _ = writeln!(out, "blocker {blocker}\n");
        }
    }
    if !capture.warnings.is_empty() {
        let _ = writeln!(out, "warnings {}\n", capture.warnings.len());
        for warning in &capture.warnings {
            let _ = writeln!(out, "warning {warning}\n");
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

fn pixel_format(format: u32) -> Result<PixelFormat, String> {
    let format = PixelFormat::from_dxgi_code(format)
        .ok_or_else(|| format!("Direct3D 11 texture format 0x{format:x} has no pixel layout"))?;
    if format.is_multiplanar() {
        return Err(format!(
            "Direct3D 11 multiplanar format {format} is not supported yet"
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
        .collect()
}
