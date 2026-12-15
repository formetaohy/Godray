use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use lampas_core::{GraphicsApi, ObjectId};
use lampas_format::{
    CaptureReader, CaptureStats, ChunkSpool, Section, SectionKind, SpoolTarget, Verification,
};
use lampas_model::ContentStage;
use lampas_model::direct3d as md;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("capture: {0}")]
    Capture(#[from] lampas_format::Error),
    #[error("model: {0}")]
    Model(#[from] lampas_model::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("capture names graphics API {0}, expected Direct3D 12")]
    WrongApi(GraphicsApi),
    #[error("direct3d capture frame {frame} is missing")]
    MissingFrame { frame: u32 },
    #[error("direct3d capture resource {resource} is missing")]
    MissingResource { resource: u32 },
    #[error("direct3d capture root signature {root_signature} is missing")]
    MissingRootSignature { root_signature: u32 },
    #[error("direct3d capture pipeline {pipeline} is missing")]
    MissingPipeline { pipeline: u32 },
    #[error("direct3d capture descriptor heap {heap} is missing")]
    MissingDescriptorHeap { heap: u32 },
    #[error("direct3d capture duplicates frame {frame}")]
    DuplicateFrame { frame: u32 },
    #[error("direct3d capture duplicates resource {resource}")]
    DuplicateResource { resource: u32 },
    #[error("direct3d capture duplicates root signature {root_signature}")]
    DuplicateRootSignature { root_signature: u32 },
    #[error("direct3d capture duplicates pipeline {pipeline}")]
    DuplicatePipeline { pipeline: u32 },
    #[error("direct3d capture duplicates descriptor heap {heap}")]
    DuplicateDescriptorHeap { heap: u32 },
    #[error("direct3d capture frame {frame} is missing its {part}")]
    IncompleteFrame { frame: u32, part: &'static str },
    #[error("direct3d capture carries blocker: {0}")]
    Blocker(String),
    #[error("direct3d windows: {0}")]
    Windows(String),
}

#[derive(Clone, Debug)]
pub struct Resource {
    pub id: ObjectId,
    pub name: String,
    pub resource: md::ResourceDesc,
    pub created: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub submission: Option<md::Submission>,
    pub begun: bool,
    pub ended: bool,
}

#[derive(Clone, Debug)]
pub struct Capture {
    pub info: Option<md::CaptureInfo>,
    pub device: Option<md::DeviceInfo>,
    pub resources: BTreeMap<ObjectId, Resource>,
    pub root_signatures: BTreeMap<ObjectId, md::RootSignature>,
    pub pipelines: BTreeMap<ObjectId, md::PipelineDesc>,
    pub descriptor_heaps: BTreeMap<ObjectId, md::DescriptorHeapDesc>,
    pub descriptors: BTreeMap<(u32, md::DescriptorRef), md::Descriptor>,
    pub frames: BTreeMap<u32, Frame>,
    pub contents: BTreeMap<(u32, ObjectId, ContentStage), Vec<u8>>,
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
        if api != GraphicsApi::Direct3D12 {
            return Err(Error::WrongApi(api));
        }
        let mut capture = Self {
            info: None,
            device: None,
            resources: BTreeMap::new(),
            root_signatures: BTreeMap::new(),
            pipelines: BTreeMap::new(),
            descriptor_heaps: BTreeMap::new(),
            descriptors: BTreeMap::new(),
            frames: BTreeMap::new(),
            contents: BTreeMap::new(),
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
        let mut current_frame: u32 = 0;
        while let Some(chunk) = reader.next_metadata_chunk()? {
            let record = md::Record::decode(chunk.id, &chunk.data)?;
            match record {
                md::Record::CaptureInfo(info) => capture.info = Some(info),
                md::Record::Device(info) => capture.device = Some(info),
                md::Record::Resource { id, resource } => {
                    let name = resource.name.clone();
                    if capture
                        .resources
                        .insert(
                            id,
                            Resource {
                                id,
                                name,
                                resource,
                                created: current_frame.max(1),
                            },
                        )
                        .is_some()
                    {
                        return Err(Error::DuplicateResource { resource: id.raw() });
                    }
                }
                md::Record::RootSignature { id, root_signature } => {
                    if capture.root_signatures.insert(id, root_signature).is_some() {
                        return Err(Error::DuplicateRootSignature {
                            root_signature: id.raw(),
                        });
                    }
                }
                md::Record::Pipeline { id, pipeline } => {
                    if capture.pipelines.insert(id, pipeline).is_some() {
                        return Err(Error::DuplicatePipeline { pipeline: id.raw() });
                    }
                }
                md::Record::DescriptorHeap { id, heap } => {
                    if capture.descriptor_heaps.insert(id, heap).is_some() {
                        return Err(Error::DuplicateDescriptorHeap { heap: id.raw() });
                    }
                }
                md::Record::Descriptor {
                    frame,
                    heap,
                    index,
                    descriptor,
                } => {
                    capture
                        .descriptors
                        .insert((frame, md::DescriptorRef { heap, index }), descriptor);
                }
                md::Record::Submission { frame, submission } => {
                    let entry = capture.frames.entry(frame).or_default();
                    if entry.submission.is_some() {
                        return Err(Error::DuplicateFrame { frame });
                    }
                    entry.submission = Some(submission);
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
                    current_frame = current_frame.max(frame);
                }
                md::Record::FrameEnd(frame) => {
                    capture.frames.entry(frame).or_default().ended = true;
                }
                md::Record::Content {
                    frame,
                    stage,
                    resource,
                    data,
                } => {
                    capture.contents.insert((frame, resource, stage), data);
                }
                md::Record::Blocker(reason) => capture.blockers.push(reason),
                md::Record::Warning(reason) => capture.warnings.push(reason),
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
                    part: "begin marker",
                });
            }
            if !entry.ended {
                return Err(Error::IncompleteFrame {
                    frame,
                    part: "end marker",
                });
            }
            if entry.submission.is_none() {
                return Err(Error::IncompleteFrame {
                    frame,
                    part: "submission",
                });
            }
        }
        for (_, reference) in capture.descriptors.keys() {
            if !capture.descriptor_heaps.contains_key(&reference.heap) {
                return Err(Error::MissingDescriptorHeap {
                    heap: reference.heap.raw(),
                });
            }
        }
        for (&frame, entry) in &capture.frames {
            let submission = entry.submission.as_ref().expect("submission exists");
            capture.validate_commands(frame, submission)?;
        }
        Ok(capture)
    }

    fn validate_commands(&self, frame: u32, submission: &md::Submission) -> Result<(), Error> {
        for command in &submission.commands {
            match command {
                md::Command::Barrier(md::ResourceBarrier::Transition { resource, .. }) => {
                    self.require_resource(*resource)?;
                }
                md::Command::Barrier(md::ResourceBarrier::Uav {
                    resource: Some(resource),
                }) => {
                    self.require_resource(*resource)?;
                }
                md::Command::Barrier(md::ResourceBarrier::Aliasing { before, after }) => {
                    if let Some(resource) = before {
                        self.require_resource(*resource)?;
                    }
                    if let Some(resource) = after {
                        self.require_resource(*resource)?;
                    }
                }
                md::Command::Barrier(md::ResourceBarrier::Uav { resource: None }) => {}
                md::Command::CopyBufferRegion {
                    destination,
                    source,
                    ..
                }
                | md::Command::CopyResource {
                    destination,
                    source,
                } => {
                    self.require_resource(*destination)?;
                    self.require_resource(*source)?;
                }
                md::Command::CopyTextureRegion {
                    destination,
                    source,
                    ..
                } => {
                    self.require_copy_location(destination)?;
                    self.require_copy_location(source)?;
                }
                md::Command::SetPipelineState {
                    pipeline: Some(pipeline),
                } => {
                    if !self.pipelines.contains_key(pipeline) {
                        return Err(Error::MissingPipeline {
                            pipeline: pipeline.raw(),
                        });
                    }
                }
                md::Command::SetPipelineState { pipeline: None } => {}
                md::Command::SetDescriptorHeaps { heaps } => {
                    for heap in heaps {
                        self.require_heap(*heap)?;
                    }
                }
                md::Command::SetGraphicsRootSignature {
                    root_signature: Some(root),
                }
                | md::Command::SetComputeRootSignature {
                    root_signature: Some(root),
                } => {
                    if !self.root_signatures.contains_key(root) {
                        return Err(Error::MissingRootSignature {
                            root_signature: root.raw(),
                        });
                    }
                }
                md::Command::SetGraphicsRootSignature {
                    root_signature: None,
                }
                | md::Command::SetComputeRootSignature {
                    root_signature: None,
                } => {}
                md::Command::SetGraphicsRootDescriptorTable { base, .. }
                | md::Command::SetComputeRootDescriptorTable { base, .. } => {
                    self.require_descriptor(frame, *base)?;
                }
                md::Command::SetGraphicsRootBufferView { resource, .. }
                | md::Command::SetComputeRootBufferView { resource, .. } => {
                    self.require_resource(*resource)?;
                }
                md::Command::IASetVertexBuffers { views, .. } => {
                    for view in views {
                        self.require_resource(view.resource)?;
                    }
                }
                md::Command::IASetIndexBuffer { view } => {
                    self.require_resource(view.resource)?;
                }
                md::Command::OMSetRenderTargets {
                    render_targets,
                    depth_stencil,
                } => {
                    for target in render_targets {
                        self.require_descriptor(frame, *target)?;
                    }
                    if let Some(target) = depth_stencil {
                        self.require_descriptor(frame, *target)?;
                    }
                }
                md::Command::ClearDepthStencilView { view, .. }
                | md::Command::ClearRenderTargetView { view, .. } => {
                    self.require_descriptor(frame, *view)?;
                }
                md::Command::ClearUnorderedAccessViewUint {
                    gpu_view,
                    cpu_view,
                    resource,
                    ..
                }
                | md::Command::ClearUnorderedAccessViewFloat {
                    gpu_view,
                    cpu_view,
                    resource,
                    ..
                } => {
                    self.require_descriptor(frame, *gpu_view)?;
                    self.require_descriptor(frame, *cpu_view)?;
                    self.require_resource(*resource)?;
                }
                md::Command::SetGraphicsRoot32BitConstant { .. }
                | md::Command::SetComputeRoot32BitConstant { .. }
                | md::Command::SetGraphicsRoot32BitConstants { .. }
                | md::Command::SetComputeRoot32BitConstants { .. }
                | md::Command::IASetPrimitiveTopology { .. }
                | md::Command::RSSetViewports { .. }
                | md::Command::RSSetScissorRects { .. }
                | md::Command::OMSetBlendFactor { .. }
                | md::Command::OMSetStencilRef { .. }
                | md::Command::DrawInstanced { .. }
                | md::Command::DrawIndexedInstanced { .. }
                | md::Command::Dispatch { .. } => {}
            }
        }
        Ok(())
    }

    fn require_copy_location(&self, location: &md::TextureCopyLocation) -> Result<(), Error> {
        match location {
            md::TextureCopyLocation::Resource { resource, .. }
            | md::TextureCopyLocation::PlacedFootprint { resource, .. } => {
                self.require_resource(*resource)
            }
        }
    }

    fn require_resource(&self, resource: ObjectId) -> Result<(), Error> {
        if self.resources.contains_key(&resource) {
            Ok(())
        } else {
            Err(Error::MissingResource {
                resource: resource.raw(),
            })
        }
    }

    fn require_heap(&self, heap: ObjectId) -> Result<(), Error> {
        if self.descriptor_heaps.contains_key(&heap) {
            Ok(())
        } else {
            Err(Error::MissingDescriptorHeap { heap: heap.raw() })
        }
    }

    fn require_descriptor(&self, frame: u32, reference: md::DescriptorRef) -> Result<(), Error> {
        self.require_heap(reference.heap)?;
        if self.descriptors.contains_key(&(frame, reference)) {
            Ok(())
        } else {
            Err(Error::Windows(format!(
                "direct3d frame {frame} command references unrecorded descriptor {}:{}",
                reference.heap.raw(),
                reference.index
            )))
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

    pub fn resource(&self, resource: ObjectId) -> Result<&Resource, Error> {
        self.resources.get(&resource).ok_or(Error::MissingResource {
            resource: resource.raw(),
        })
    }

    pub fn descriptors_for_frame(
        &self,
        frame: u32,
    ) -> BTreeMap<md::DescriptorRef, &md::Descriptor> {
        self.descriptors
            .range(
                (
                    frame,
                    md::DescriptorRef {
                        heap: ObjectId::from_raw(0),
                        index: 0,
                    },
                )..,
            )
            .take_while(|((candidate, _), _)| *candidate == frame)
            .map(|((_, reference), descriptor)| (*reference, descriptor))
            .collect()
    }

    pub fn check_replayable(&self, frame: u32) -> Result<&md::Submission, Error> {
        if let Some(blocker) = self.blockers.first() {
            return Err(Error::Blocker(blocker.clone()));
        }
        self.frames
            .get(&frame)
            .and_then(|entry| entry.submission.as_ref())
            .ok_or(Error::MissingFrame { frame })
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
            md::Record::Submission { .. } => &mut recordings,
            md::Record::FrameBegin(_) | md::Record::FrameEnd(_) => &mut frames,
            _ => &mut objects,
        };
        spool.push(record.chunk_id(), record.category(), &payload)?;
    }
    let sections = [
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
    ];
    Ok(lampas_format::write(
        path,
        GraphicsApi::Direct3D12,
        &sections,
    )?)
}

pub fn summary(capture: &Capture) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(out, "capture {}\n", capture.path.display());
    let _ = writeln!(out, "graphics {}\n", GraphicsApi::Direct3D12);
    if let Some(info) = &capture.info {
        let _ = writeln!(out, "executable {}\n", info.executable);
        let _ = writeln!(out, "featureLevel 0x{:x}\n", info.feature_level);
    }
    if let Some(device) = &capture.device {
        let _ = writeln!(out, "device {}\n", device.name);
        let _ = writeln!(out, "adapterLuid 0x{:016x}\n", device.adapter_luid);
    }
    let _ = writeln!(out, "resources {}\n", capture.resources.len());
    let _ = writeln!(out, "rootSignatures {}\n", capture.root_signatures.len());
    let _ = writeln!(out, "pipelines {}\n", capture.pipelines.len());
    let _ = writeln!(out, "descriptorHeaps {}\n", capture.descriptor_heaps.len());
    let _ = writeln!(out, "frames {}\n", capture.frames.len());
    for (&frame, entry) in &capture.frames {
        let count = entry
            .submission
            .as_ref()
            .map_or(0, |submission| submission.commands.len());
        let _ = writeln!(out, "frame {frame} commands {count}\n");
    }
    let content_bytes: u64 = capture
        .contents
        .values()
        .map(|data| data.len() as u64)
        .sum();
    let _ = writeln!(out, "contentBytes {}\n", content_bytes);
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
    let _ = writeln!(out, "api {}\n", GraphicsApi::Direct3D12);
    let _ = writeln!(out, "chunks {}\n", capture.chunks);
    let _ = writeln!(
        out,
        "raw {} stored {}\n",
        capture.stats.stream.raw_bytes, capture.stored_bytes
    );
    let _ = writeln!(out, "resources {}\n", capture.resources.len());
    let _ = writeln!(out, "rootSignatures {}\n", capture.root_signatures.len());
    let _ = writeln!(out, "pipelines {}\n", capture.pipelines.len());
    let _ = writeln!(out, "descriptorHeaps {}\n", capture.descriptor_heaps.len());
    let _ = writeln!(out, "descriptors {}\n", capture.descriptors.len());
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

pub fn frame_resources(capture: &Capture, frame: u32) -> Vec<ObjectId> {
    let mut ids = BTreeSet::new();
    for &(candidate, resource, stage) in capture.contents.keys() {
        if candidate == frame && stage == ContentStage::End {
            ids.insert(resource);
        }
    }
    ids.into_iter().collect()
}
