use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use godray_core::{CallStack, CaptureEnvironment, GraphicsApi, ObjectId};
use godray_format::{CaptureReader, Verification};
use godray_model::ContentCaptureStats;
use godray_model::Record;
use godray_model::annotation::Annotations;
use godray_model::vulkan::{
    AccelerationStructureBuild, Acquire, BuildGeometry, CaptureInfo, CombinedImageSamplerIndex,
    Command, Content, ContentSnapshot, ContentStage, CustomBorderColorEvent, DescriptorBinding,
    DescriptorBindingContent, DescriptorContent, DescriptorSetContent, DeviceFaultEvent,
    DeviceInfo, DriverState, HostDescriptorWrite, HostEvent, ImageViewAddress, ImageViewHandleKey,
    InstanceInfo, LayoutRange, MemoryBinding, Object, PhysicalDeviceInfo, Present,
    PresentTimingEvent, QueueInfo, Recording, RecordingBegin, Submission,
};
use thiserror::Error;

use crate::frame::stream::CommandRunEntry;

#[derive(Debug, Error)]
pub enum Error {
    #[error("capture: {0}")]
    Capture(#[from] godray_format::Error),
    #[error("capture carries no capture environment record")]
    MissingEnvironment,
    #[error("record: {0}")]
    Model(#[from] godray_model::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("record {chunk}: {source}")]
    Record {
        chunk: godray_format::ChunkId,
        source: godray_model::Error,
    },
    #[error("binary: {0}")]
    Binary(#[from] godray_core::binary::Error),
    #[error("record type {chunk} is not part of this build's capture model")]
    UnknownRecord { chunk: godray_format::ChunkId },
    #[error(
        "the frame expands past {limit} executed commands; recording {recording} stopped at command {ordinal}, so the frame was not built"
    )]
    CommandBudget {
        recording: u32,
        ordinal: u32,
        limit: u32,
    },
    #[error("recording {recording} command stream ended before its indexed command count")]
    StreamTruncated { recording: u32 },
    #[error("recording {recording} command stream carries unexpected chunk {chunk}")]
    StreamOrder {
        recording: u32,
        chunk: godray_format::ChunkId,
    },
    #[error("command stream for recording {expected} carries commands of recording {found}")]
    StreamRecording { expected: u32, found: u32 },
    #[error("recording {recording} command block count exceeds the indexed commands")]
    StreamCount { recording: u32 },
    #[error("recording {recording} has no command index entry")]
    MissingRun { recording: u32 },
    #[error(
        "recording {recording} command {command} has no resolved acceleration command layout in the capture"
    )]
    MissingAccelerationLayout { recording: u32, command: u32 },
    #[error(
        "buffer {buffer} span at offset {offset} plus {size} bytes exceeds its {capacity} captured bytes"
    )]
    BufferSpanOutOfRange {
        buffer: ObjectId,
        offset: u64,
        size: u64,
        capacity: u64,
    },
    #[error("recording {recording} was executed but the capture holds no command stream for it")]
    MissingRecording { recording: u32 },
    #[error("recording {recording} executes itself recursively")]
    RecursiveRecording { recording: u32 },
    #[error("execution nesting reached {depth} recordings, past the supported depth")]
    ExecutionDepth { depth: u32 },
    #[error("descriptor set {set} layout is missing from the capture")]
    MissingDescriptorLayout { set: ObjectId },
    #[error("indirect commands layout #{0} is missing from the capture or carries no action token")]
    InvalidGeneratedCommands(ObjectId),
    #[error("descriptor set {set} binding {binding} is not a declared dynamic binding")]
    UndeclaredDynamicBinding { set: ObjectId, binding: u32 },
    #[error(
        "descriptor set {set} binding {binding} array index {array_index} exceeds its declared count {count}"
    )]
    DynamicOffsetOutOfRange {
        set: ObjectId,
        binding: u32,
        array_index: u32,
        count: u32,
    },
    #[error(
        "descriptor binding carries {actual} dynamic offsets for {expected} declared dynamic descriptors"
    )]
    DynamicCountMismatch { expected: usize, actual: usize },
    #[error("descriptor offset {offset} plus dynamic offset {addition} overflows")]
    OffsetOverflow { offset: u64, addition: u64 },
    #[error("descriptor set slot {first_set} plus position {position} overflows")]
    DescriptorSlotOutOfRange { first_set: u32, position: u32 },
    #[error(
        "content at frame {frame} for resource #{resource} references start content the capture does not contain"
    )]
    MissingContentSource { frame: u32, resource: u32 },
    #[error(
        "sparse content at frame {frame} for resource #{resource} does not match its start content"
    )]
    InvalidSparseContent { frame: u32, resource: u32 },
    #[error(
        "frame {frame} content capture statistics count more reused content than captured content"
    )]
    InvalidContentStats { frame: u32 },
    #[error("host write in frame {frame} targets frame that the capture does not contain")]
    HostWriteFrameMissing { frame: u32 },
    #[error(
        "host write in frame {frame} targets object {object}, which is not a buffer, image or memory in the capture"
    )]
    HostWriteTargetInvalid { frame: u32, object: u32 },
    #[error(
        "host write in frame {frame} to object #{resource} at offset {offset} with {size} bytes exceeds its {capacity}-byte range"
    )]
    HostWriteOutOfRange {
        frame: u32,
        resource: u32,
        offset: u64,
        size: u64,
        capacity: u64,
    },
    #[error(
        "host write in frame {frame} targets memory #{memory}, which is not a memory object in the capture"
    )]
    HostWriteMemoryInvalid { frame: u32, memory: u32 },
    #[error(
        "host write in frame {frame} to memory #{memory} at offset {offset} with {size} bytes exceeds its {capacity}-byte allocation"
    )]
    HostWriteMemoryOutOfRange {
        frame: u32,
        memory: u32,
        offset: u64,
        size: u64,
        capacity: u64,
    },
    #[error(
        "host image operation in frame {frame} targets frame that the capture does not contain"
    )]
    HostImageFrameMissing { frame: u32 },
    #[error(
        "host image operation in frame {frame} targets image #{image}, which is not an image in the capture"
    )]
    HostImageTargetInvalid { frame: u32, image: u32 },
    #[error("host image upload in frame {frame} carries no bytes for image #{image}")]
    HostImageUploadEmpty { frame: u32, image: u32 },
}

#[derive(Clone, Debug, Default)]
pub struct ResourceContent {
    pub start: Option<ContentSnapshot>,
    pub end: Option<ContentSnapshot>,
    pub end_reuses_start: bool,
}

pub struct LossyContent {
    pub resource: ObjectId,
    pub stage: ContentStage,
    pub source_samples: u32,
    pub samples: godray_model::vulkan::ContentSamples,
}

#[derive(Clone, Copy, Debug)]
pub struct ContentSummary {
    pub bytes: u64,
    pub source_samples: u32,
    pub samples: godray_model::vulkan::ContentSamples,
}

impl ContentSummary {
    pub fn lossy(&self) -> bool {
        self.samples.stored_samples() < self.source_samples
    }
}

impl ResourceContent {
    pub fn at(&self, stage: ContentStage) -> Option<&ContentSnapshot> {
        match stage {
            ContentStage::Start => self.start.as_ref(),
            ContentStage::End => self.end.as_ref().or_else(|| {
                self.end_reuses_start
                    .then_some(self.start.as_ref())
                    .flatten()
            }),
        }
    }

    pub fn preferred(&self) -> Option<&ContentSnapshot> {
        self.at(ContentStage::End).or(self.start.as_ref())
    }

    pub fn insert(&mut self, snapshot: ContentSnapshot) {
        if let Content::Alias {
            resource, source, ..
        } = &snapshot.content
        {
            assert_eq!(*resource, snapshot.resource());
            assert_eq!(snapshot.stage, ContentStage::End);
            assert_eq!(*source, ContentStage::Start);
            self.end = None;
            self.end_reuses_start = true;
            return;
        }
        assert!(
            !matches!(snapshot.content, Content::Sparse { .. }),
            "godray sparse content must be materialized before it reaches resource content"
        );
        match snapshot.stage {
            ContentStage::Start => self.start = Some(snapshot),
            ContentStage::End => {
                self.end = Some(snapshot);
                self.end_reuses_start = false;
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct ObjectEntry {
    pub id: ObjectId,
    pub device: Option<u32>,
    pub name: String,
    pub object: Object,
    pub bindings: Vec<DescriptorBindingContent>,
    pub binding_sequence: u64,
    pub destroyed: bool,
}

#[derive(Clone, Debug)]
pub struct RecordingInfo {
    pub buffer: ObjectId,
    pub level: u32,
    pub begin: RecordingBegin,
}

#[derive(Clone, Debug, Default)]
pub struct ObjectTable {
    entries: BTreeMap<ObjectId, ObjectEntry>,
}

impl ObjectTable {
    pub fn get(&self, id: ObjectId) -> Option<&ObjectEntry> {
        self.entries.get(&id)
    }

    pub fn name_of(&self, id: ObjectId) -> Option<&str> {
        self.entries
            .get(&id)
            .map(|entry| entry.name.as_str())
            .filter(|name| !name.is_empty())
    }

    pub fn insert(&mut self, id: ObjectId, device: Option<u32>, name: String, object: Object) {
        self.entries.insert(
            id,
            ObjectEntry {
                id,
                device,
                name,
                object,
                bindings: Vec::new(),
                binding_sequence: 0,
                destroyed: false,
            },
        );
    }

    pub fn mark_destroyed(&mut self, id: ObjectId) {
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.destroyed = true;
        }
    }

    pub fn rename(&mut self, id: ObjectId, name: String) {
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.name = name;
        }
    }

    pub fn set_memory(&mut self, id: ObjectId, binding: MemoryBinding) {
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.object.set_memory(binding);
        }
    }

    pub fn apply_descriptor_snapshot(
        &mut self,
        id: ObjectId,
        sequence: u64,
        bindings: &[DescriptorBindingContent],
    ) {
        let Some(entry) = self.entries.get_mut(&id) else {
            return;
        };
        if entry.binding_sequence > sequence {
            return;
        }
        entry.binding_sequence = sequence;
        entry.bindings = bindings.to_vec();
    }

    pub fn iter(&self) -> impl Iterator<Item = &ObjectEntry> {
        self.entries.values()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn descriptor_content(&self, id: ObjectId) -> Option<&[DescriptorBindingContent]> {
        self.entries.get(&id).map(|entry| entry.bindings.as_slice())
    }

    pub fn count_of(&self, kind: godray_core::ObjectKind) -> usize {
        self.entries
            .values()
            .filter(|entry| entry.object.kind() == kind)
            .count()
    }
}

#[derive(Clone, Debug)]
pub enum FrameOp {
    Submit(Submission),
    Acquire(Acquire),
    Present(Present),
    HostEvent(HostEvent),
    EventStates(godray_model::vulkan::EventStates),
    HostImage(godray_model::vulkan::HostImageEvent),
    HostWrite(godray_model::vulkan::HostWrite),
    QueryPoolReset(godray_model::vulkan::QueryPoolReset),
    SparseBind(godray_model::vulkan::SparseBind),
}

impl FrameOp {
    pub fn sequence(&self) -> u64 {
        match self {
            Self::Submit(submission) => submission.sequence,
            Self::Acquire(acquire) => acquire.sequence,
            Self::Present(present) => present.sequence,
            Self::HostEvent(event) => event.sequence,
            Self::EventStates(states) => states.sequence,
            Self::HostImage(event) => event.sequence,
            Self::HostWrite(write) => write.sequence,
            Self::QueryPoolReset(reset) => reset.sequence,
            Self::SparseBind(bind) => bind.sequence,
        }
    }

    pub fn frame_index(&self) -> u32 {
        match self {
            Self::Submit(submission) => submission.frame_index,
            Self::Acquire(acquire) => acquire.frame_index,
            Self::Present(present) => present.frame_index,
            Self::HostEvent(event) => event.frame_index,
            Self::EventStates(states) => states.frame_index,
            Self::HostImage(event) => event.frame_index,
            Self::HostWrite(write) => write.frame_index,
            Self::QueryPoolReset(reset) => reset.frame_index,
            Self::SparseBind(bind) => bind.frame_index,
        }
    }
}
#[derive(Clone, Debug)]
pub struct Capture {
    pub api: GraphicsApi,
    pub info: Option<CaptureInfo>,
    pub environment: CaptureEnvironment,
    pub instance: Option<InstanceInfo>,
    pub physical_devices: Vec<PhysicalDeviceInfo>,
    pub driver_states: BTreeMap<u32, DriverState>,
    pub devices: Vec<DeviceInfo>,
    pub queues: BTreeMap<u32, QueueInfo>,
    pub objects: ObjectTable,
    pub recordings: BTreeMap<u32, RecordingInfo>,
    pub descriptor_snapshots: BTreeMap<(ObjectId, u64), Vec<DescriptorBindingContent>>,
    pub descriptor_buffer_sets: BTreeMap<(ObjectId, u64, ObjectId, u64), DescriptorSetContent>,
    pub descriptor_sequences: BTreeMap<u64, u64>,
    pub command_runs: BTreeMap<u32, CommandRunEntry>,
    pub contents: BTreeMap<(u32, ObjectId), ResourceContent>,
    pub content_summaries: BTreeMap<(u32, ObjectId, ContentStage), ContentSummary>,
    pub content_resources: BTreeSet<ObjectId>,
    pub content_stats: BTreeMap<u32, ContentCaptureStats>,
    pub image_layouts: BTreeMap<ObjectId, Vec<LayoutRange>>,
    pub linear_images: BTreeMap<ObjectId, godray_model::vulkan::LinearImageMemory>,
    pub sparse_images: BTreeMap<ObjectId, godray_model::vulkan::SparseImageMemory>,
    pub sparse_buffers: BTreeMap<ObjectId, godray_model::vulkan::SparseBufferMemory>,
    pub query_results: Vec<crate::frame::QueryResult>,
    pub query_clocks: Vec<crate::frame::QueryClock>,
    pub query_index: BTreeMap<(ObjectId, u32), Vec<usize>>,
    pub query_origin: BTreeMap<u32, f64>,
    pub frame_ops: Vec<FrameOp>,
    pub signaled_semaphores: BTreeMap<u32, BTreeSet<ObjectId>>,
    pub timeline_values: BTreeMap<u32, BTreeMap<ObjectId, u64>>,
    pub semaphore_external: BTreeMap<ObjectId, Vec<godray_model::vulkan::SemaphoreExternal>>,
    pub warnings: Vec<String>,
    pub frames: Vec<u32>,
    pub path: PathBuf,
    pub stored_bytes: u64,
    pub file_bytes: u64,
    pub chunks: u64,
    pub stats: godray_format::CaptureStats,
    pub overhead: Option<godray_model::vulkan::CaptureOverhead>,
    pub shader_group_handles: BTreeMap<ObjectId, BTreeMap<u32, (u32, Vec<u8>)>>,
    pub acceleration_builds: BTreeMap<ObjectId, Vec<AccelerationStructureBuild>>,
    pub micromap_builds: BTreeMap<ObjectId, Vec<godray_model::vulkan::MicromapBuild>>,
    pub buffer_addresses: BTreeMap<ObjectId, u64>,
    pub image_view_handles: BTreeMap<ImageViewHandleKey, u64>,
    pub image_view_addresses: BTreeMap<ObjectId, ImageViewAddress>,
    pub combined_image_sampler_indices: BTreeMap<(u32, u64, u64), u64>,
    pub internal_handles: BTreeMap<godray_model::vulkan::InternalHandleTarget, u64>,
    pub device_faults: Vec<DeviceFaultEvent>,
    pub diagnostics: Vec<godray_model::DiagnosticMessage>,
    pub shader_instrumentation_values: Vec<godray_model::vulkan::ShaderInstrumentationValues>,
    pub present_timing: Vec<PresentTimingEvent>,
    pub host_descriptor_writes: Vec<HostDescriptorWrite>,
    pub border_color_events: Vec<CustomBorderColorEvent>,
    pub indirect2_layouts: BTreeMap<(u32, u32), godray_model::vulkan::Indirect2Dispatch>,
    pub indirect_acceleration_layouts: BTreeMap<(u32, u32), godray_model::vulkan::ExecutionLayout>,
    pub stacks: BTreeMap<u32, CallStack>,
    pub resource_stacks: BTreeMap<ObjectId, u32>,
    pub command_stacks: std::collections::HashMap<u32, Vec<u32>>,
    pub annotations: Annotations,
    pub blockers: Vec<String>,
    command_cache: CommandCache,
    dynamic_layouts: DynamicLayoutCache,
    frame_op_index: FrameOpIndexCache,
    frontier_cache: FrontierCache,
}

type FrontierStamp = (usize, usize, usize, usize);
type FrontierCacheEntry = Option<(FrontierStamp, crate::frame::frontier::FrontierState)>;

#[derive(Clone, Default)]
struct FrontierCache {
    entries: std::sync::Arc<std::sync::RwLock<FrontierCacheEntry>>,
}

impl std::fmt::Debug for FrontierCache {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let built = self
            .entries
            .read()
            .map(|entries| entries.is_some())
            .unwrap_or(false);
        write!(formatter, "FrontierCache({built})")
    }
}

pub const COMMAND_CACHE_BYTES: u64 = 64 * 1024 * 1024;

struct CommandCacheEntry {
    commands: std::sync::Arc<Vec<godray_model::vulkan::Command>>,
    weighted_bytes: u64,
    last_use: u64,
}

#[derive(Default)]
struct CommandCacheInner {
    entries: BTreeMap<u32, CommandCacheEntry>,
    total_weighted_bytes: u64,
    tick: u64,
}

#[derive(Clone)]
pub struct CommandCache {
    inner: std::sync::Arc<std::sync::RwLock<CommandCacheInner>>,
    budget: u64,
}

impl Default for CommandCache {
    fn default() -> Self {
        Self::with_budget(COMMAND_CACHE_BYTES)
    }
}

impl std::fmt::Debug for CommandCache {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let count = self
            .inner
            .read()
            .map(|inner| inner.entries.len())
            .unwrap_or(0);
        write!(formatter, "CommandCache({count})")
    }
}

impl CommandCache {
    fn with_budget(budget: u64) -> Self {
        Self {
            inner: std::sync::Arc::new(std::sync::RwLock::new(CommandCacheInner::default())),
            budget,
        }
    }

    fn get(&self, recording: u32) -> Option<std::sync::Arc<Vec<godray_model::vulkan::Command>>> {
        let mut inner = self
            .inner
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.tick = inner.tick.saturating_add(1);
        let tick = inner.tick;
        let entry = inner.entries.get_mut(&recording)?;
        entry.last_use = tick;
        Some(std::sync::Arc::clone(&entry.commands))
    }

    fn insert(&self, recording: u32, commands: std::sync::Arc<Vec<godray_model::vulkan::Command>>) {
        let weighted_bytes = commands.iter().fold(0u64, |total, command| {
            total.saturating_add(command.deep_bytes())
        });
        if weighted_bytes > self.budget {
            return;
        }
        let mut inner = self
            .inner
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(previous) = inner.entries.remove(&recording) {
            inner.total_weighted_bytes = inner
                .total_weighted_bytes
                .saturating_sub(previous.weighted_bytes);
        }
        while inner.total_weighted_bytes.saturating_add(weighted_bytes) > self.budget {
            let Some(oldest) = inner
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_use)
                .map(|(id, _)| *id)
            else {
                break;
            };
            if let Some(evicted) = inner.entries.remove(&oldest) {
                inner.total_weighted_bytes = inner
                    .total_weighted_bytes
                    .saturating_sub(evicted.weighted_bytes);
            }
        }
        inner.tick = inner.tick.saturating_add(1);
        let tick = inner.tick;
        inner.total_weighted_bytes = inner.total_weighted_bytes.saturating_add(weighted_bytes);
        inner.entries.insert(
            recording,
            CommandCacheEntry {
                commands,
                weighted_bytes,
                last_use: tick,
            },
        );
    }
}

#[derive(Clone, Debug)]
pub struct DynamicLayout {
    pub by_binding: BTreeMap<u32, (u32, u32)>,
    pub total: u32,
}

type DynamicLayoutEntry = Option<(
    usize,
    std::sync::Arc<BTreeMap<ObjectId, std::sync::Arc<DynamicLayout>>>,
)>;

#[derive(Clone, Default)]
struct DynamicLayoutCache {
    entries: std::sync::Arc<std::sync::RwLock<DynamicLayoutEntry>>,
}

impl std::fmt::Debug for DynamicLayoutCache {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let built = self
            .entries
            .read()
            .map(|entries| entries.is_some())
            .unwrap_or(false);
        write!(formatter, "DynamicLayoutCache({built})")
    }
}

impl DynamicLayoutCache {
    fn layout(
        &self,
        objects: &ObjectTable,
        layout: ObjectId,
    ) -> Option<std::sync::Arc<DynamicLayout>> {
        let stamp = objects.len();
        {
            let entries = self
                .entries
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some((cached_stamp, layouts)) = entries.as_ref()
                && *cached_stamp == stamp
            {
                return layouts.get(&layout).cloned();
            }
        }
        let mut layouts: BTreeMap<ObjectId, std::sync::Arc<DynamicLayout>> = BTreeMap::new();
        for entry in objects.iter() {
            let Object::DescriptorSetLayout(descriptor_layout) = &entry.object else {
                continue;
            };
            let mut dynamic: Vec<&DescriptorBinding> = descriptor_layout
                .bindings
                .iter()
                .filter(|candidate| is_dynamic(candidate.descriptor_type))
                .collect();
            dynamic.sort_by_key(|candidate| candidate.binding);
            let mut by_binding: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
            let mut ordinal = 0u32;
            for candidate in dynamic {
                by_binding.insert(candidate.binding, (ordinal, candidate.count));
                ordinal = ordinal.saturating_add(candidate.count);
            }
            layouts.insert(
                entry.id,
                std::sync::Arc::new(DynamicLayout {
                    by_binding,
                    total: ordinal,
                }),
            );
        }
        let layouts = std::sync::Arc::new(layouts);
        let found = layouts.get(&layout).cloned();
        let mut entries = self
            .entries
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *entries = Some((stamp, layouts));
        found
    }
}

#[derive(Default)]
struct FrameOpBucket {
    positions: Vec<usize>,
    waited: BTreeSet<ObjectId>,
    current: BTreeSet<ObjectId>,
    acquires: Vec<(usize, Option<ObjectId>)>,
}

struct FrameOpIndex {
    buckets: BTreeMap<u32, FrameOpBucket>,
    sparse: Vec<usize>,
}

type FrameOpIndexEntry = Option<(usize, std::sync::Arc<FrameOpIndex>)>;

#[derive(Clone, Default)]
struct FrameOpIndexCache {
    entries: std::sync::Arc<std::sync::RwLock<FrameOpIndexEntry>>,
}

impl std::fmt::Debug for FrameOpIndexCache {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let built = self
            .entries
            .read()
            .map(|entries| entries.is_some())
            .unwrap_or(false);
        write!(formatter, "FrameOpIndexCache({built})")
    }
}

impl FrameOpIndexCache {
    fn build(&self, ops: &[FrameOp]) -> std::sync::Arc<FrameOpIndex> {
        let stamp = ops.len();
        {
            let entries = self
                .entries
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some((cached_stamp, index)) = entries.as_ref()
                && *cached_stamp == stamp
            {
                return index.clone();
            }
        }
        let mut buckets: BTreeMap<u32, FrameOpBucket> = BTreeMap::new();
        let mut sparse = Vec::new();
        for (position, operation) in ops.iter().enumerate() {
            let bucket = buckets.entry(operation.frame_index()).or_default();
            bucket.positions.push(position);
            match operation {
                FrameOp::Submit(submission) => {
                    for wait in &submission.waits {
                        bucket.waited.insert(wait.semaphore);
                    }
                }
                FrameOp::Acquire(acquire) => {
                    bucket.acquires.push((position, acquire.semaphore));
                    if let Some(semaphore) = acquire.semaphore {
                        bucket.current.insert(semaphore);
                    }
                }
                FrameOp::SparseBind(_) => sparse.push(position),
                FrameOp::HostEvent(event)
                    if matches!(
                        &event.kind,
                        godray_model::vulkan::HostEventKind::OpticalFlowBind { .. }
                            | godray_model::vulkan::HostEventKind::BuildAccelerationStructures { .. }
                            | godray_model::vulkan::HostEventKind::CopyAccelerationStructure { .. }
                            | godray_model::vulkan::HostEventKind::CopyAccelerationStructureToMemory { .. }
                            | godray_model::vulkan::HostEventKind::CopyMemoryToAccelerationStructure { .. }
                            | godray_model::vulkan::HostEventKind::BuildMicromaps { .. }
                            | godray_model::vulkan::HostEventKind::CopyMicromap { .. }
                            | godray_model::vulkan::HostEventKind::CopyMicromapToMemory { .. }
                            | godray_model::vulkan::HostEventKind::CopyMemoryToMicromap { .. }
                            | godray_model::vulkan::HostEventKind::WriteAccelerationStructuresProperties { .. }
                            | godray_model::vulkan::HostEventKind::WriteMicromapsProperties { .. }
                            | godray_model::vulkan::HostEventKind::DeferredOperationCreate { .. }
                            | godray_model::vulkan::HostEventKind::DeferredOperationDestroy { .. }
                            | godray_model::vulkan::HostEventKind::DeferredOperationSubmit { .. }
                            | godray_model::vulkan::HostEventKind::DeferredOperationMaxConcurrency { .. }
                            | godray_model::vulkan::HostEventKind::DeferredOperationJoin { .. }
                            | godray_model::vulkan::HostEventKind::DeferredOperationResult { .. }
                    ) =>
                {
                    sparse.push(position);
                }
                FrameOp::Present(_)
                | FrameOp::HostEvent(_)
                | FrameOp::EventStates(_)
                | FrameOp::HostImage(_)
                | FrameOp::HostWrite(_)
                | FrameOp::QueryPoolReset(_) => {}
            }
        }
        let index = std::sync::Arc::new(FrameOpIndex { buckets, sparse });
        let mut entries = self
            .entries
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *entries = Some((stamp, index.clone()));
        index
    }
}

impl Capture {
    pub fn blank(api: GraphicsApi) -> Self {
        Self {
            api,
            info: None,
            environment: CaptureEnvironment::current(),
            instance: None,
            physical_devices: Vec::new(),
            driver_states: BTreeMap::new(),
            devices: Vec::new(),
            queues: BTreeMap::new(),
            objects: ObjectTable::default(),
            recordings: BTreeMap::new(),
            descriptor_snapshots: BTreeMap::new(),
            descriptor_buffer_sets: BTreeMap::new(),
            descriptor_sequences: BTreeMap::new(),
            command_runs: BTreeMap::new(),
            contents: BTreeMap::new(),
            content_summaries: BTreeMap::new(),
            content_resources: BTreeSet::new(),
            content_stats: BTreeMap::new(),
            image_layouts: BTreeMap::new(),
            linear_images: BTreeMap::new(),
            sparse_images: BTreeMap::new(),
            sparse_buffers: BTreeMap::new(),
            query_results: Vec::new(),
            query_clocks: Vec::new(),
            query_index: BTreeMap::new(),
            query_origin: BTreeMap::new(),
            frame_ops: Vec::new(),
            signaled_semaphores: BTreeMap::new(),
            timeline_values: BTreeMap::new(),
            semaphore_external: BTreeMap::new(),
            warnings: Vec::new(),
            frames: Vec::new(),
            path: PathBuf::new(),
            stored_bytes: 0,
            file_bytes: 0,
            chunks: 0,
            stats: godray_format::CaptureStats {
                api,
                chunks: 0,
                stream: godray_format::StreamStats::default(),
            },
            overhead: None,
            shader_group_handles: BTreeMap::new(),
            acceleration_builds: BTreeMap::new(),
            micromap_builds: BTreeMap::new(),
            buffer_addresses: BTreeMap::new(),
            image_view_handles: BTreeMap::new(),
            image_view_addresses: BTreeMap::new(),
            combined_image_sampler_indices: BTreeMap::new(),
            internal_handles: BTreeMap::new(),
            device_faults: Vec::new(),
            diagnostics: Vec::new(),
            shader_instrumentation_values: Vec::new(),
            present_timing: Vec::new(),
            host_descriptor_writes: Vec::new(),
            border_color_events: Vec::new(),
            indirect2_layouts: BTreeMap::new(),
            indirect_acceleration_layouts: BTreeMap::new(),
            stacks: BTreeMap::new(),
            resource_stacks: BTreeMap::new(),
            command_stacks: std::collections::HashMap::new(),
            annotations: Annotations::default(),
            blockers: Vec::new(),
            command_cache: CommandCache::default(),
            dynamic_layouts: DynamicLayoutCache::default(),
            frame_op_index: FrameOpIndexCache::default(),
            frontier_cache: FrontierCache::default(),
        }
    }

    pub fn load_metadata(path: &Path) -> Result<Self, Error> {
        Self::load_with_options(path, Verification::Structural, &[], None, true)
    }

    pub fn load_metadata_unannotated(path: &Path) -> Result<Self, Error> {
        Self::load_with_options(path, Verification::Structural, &[], None, false)
    }

    pub fn load_verified(path: &Path) -> Result<Self, Error> {
        Self::load_with_sink(
            path,
            Verification::Complete,
            &[],
            Some(Box::new(ContentCheck::new())),
        )
    }

    pub fn load_catalog(path: &Path) -> Result<Self, Error> {
        Self::load_with(
            path,
            Verification::Structural,
            &[godray_format::SectionKind::Recordings],
        )
    }

    pub fn load_content(path: &Path, resources: &BTreeSet<ObjectId>) -> Result<Self, Error> {
        let mut capture = Self::load_catalog(path)?;
        capture.attach_content(path, |_, resource, _stage| resources.contains(&resource))?;
        Ok(capture)
    }

    pub fn load_content_of(
        path: &Path,
        choose: impl FnOnce(&Self) -> ObjectId,
    ) -> Result<Self, Error> {
        let mut capture = Self::load_catalog(path)?;
        let resource = choose(&capture);
        capture.attach_content(path, |_, candidate, _stage| candidate == resource)?;
        Ok(capture)
    }

    pub fn attach_acceleration_instance_content(
        &mut self,
        path: &Path,
        frame: u32,
    ) -> Result<(), Error> {
        let mut pending: Vec<u32> = self
            .frame_ops_for(frame)
            .filter_map(|operation| match operation {
                FrameOp::Submit(submission) => Some(
                    submission
                        .command_buffers
                        .iter()
                        .map(|recording| recording.recording)
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .flatten()
            .collect();
        let mut visited = BTreeSet::new();
        let mut buffers = BTreeSet::new();
        while let Some(recording) = pending.pop() {
            if !visited.insert(recording) || !self.recordings.contains_key(&recording) {
                continue;
            }
            let mut stream = self.command_stream(recording)?;
            while let Some(command) = stream.next_command() {
                let command = command?;
                match command.as_ref() {
                    Command::BuildAccelerationStructures { builds } => {
                        for build in builds.iter() {
                            for geometry in &build.geometries {
                                if let BuildGeometry::Instances { instances, .. } = geometry
                                    && !instances.buffer.is_none()
                                {
                                    buffers.insert(instances.buffer);
                                }
                            }
                        }
                    }
                    Command::ExecuteCommands { command_buffers } => {
                        pending.extend(command_buffers.iter().map(|recording| recording.recording));
                    }
                    _ => {}
                }
            }
        }
        let missing: BTreeSet<ObjectId> = buffers
            .into_iter()
            .filter(|buffer| self.resource_content(frame, *buffer).is_none())
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        self.attach_content(path, |candidate, resource, _stage| {
            candidate == frame && missing.contains(&resource)
        })
    }

    pub fn attach_content(
        &mut self,
        path: &Path,
        filter: impl Fn(u32, ObjectId, ContentStage) -> bool,
    ) -> Result<(), Error> {
        let mut reader = CaptureReader::open(path, Verification::Content)?;
        let locations = reader.collect_content()?.to_vec();
        let offsets: BTreeMap<(u32, u32, u8), u64> = locations
            .iter()
            .map(|location| {
                (
                    (location.frame, location.resource, location.stage),
                    location.offset,
                )
            })
            .collect();
        for location in locations {
            let resource = ObjectId::from_raw(location.resource);
            let Some(stage) = ContentStage::from_code(location.stage) else {
                continue;
            };
            if !filter(location.frame, resource, stage) {
                continue;
            }
            let Some(content) = Self::read_content(&mut reader, location.offset)? else {
                continue;
            };
            self.insert_content(location.frame, content, &mut reader, &offsets)?;
        }
        Ok(())
    }

    fn insert_content(
        &mut self,
        frame: u32,
        content: ContentSnapshot,
        reader: &mut CaptureReader,
        offsets: &BTreeMap<(u32, u32, u8), u64>,
    ) -> Result<(), Error> {
        let resource = content.resource();
        let stage = content.stage;
        let source_start = matches!(
            &content.content,
            Content::Alias {
                source: ContentStage::Start,
                ..
            } | Content::Sparse {
                source: ContentStage::Start,
                ..
            }
        );
        if source_start
            && self
                .contents
                .get(&(frame, resource))
                .and_then(|entry| entry.start.as_ref())
                .is_none()
        {
            let offset = offsets
                .get(&(frame, resource.raw(), ContentStage::Start.code()))
                .copied()
                .ok_or(Error::MissingContentSource {
                    frame,
                    resource: resource.raw(),
                })?;
            let start = Self::read_content(reader, offset)?.ok_or(Error::MissingContentSource {
                frame,
                resource: resource.raw(),
            })?;
            self.content_resources.insert(start.resource());
            self.contents
                .entry((frame, start.resource()))
                .or_default()
                .insert(start);
        }
        if let Content::Sparse {
            ranges,
            bytes,
            source,
            ..
        } = &content.content
        {
            assert_eq!(*source, ContentStage::Start);
            let start = self
                .contents
                .get(&(frame, resource))
                .and_then(|entry| entry.start.as_ref())
                .ok_or(Error::MissingContentSource {
                    frame,
                    resource: resource.raw(),
                })?;
            if !start.is_complete() {
                return Err(Error::InvalidSparseContent {
                    frame,
                    resource: resource.raw(),
                });
            }
            let Content::Buffer { data: base, .. } = &start.content else {
                return Err(Error::InvalidSparseContent {
                    frame,
                    resource: resource.raw(),
                });
            };
            if base.len() as u64 != *bytes {
                return Err(Error::InvalidSparseContent {
                    frame,
                    resource: resource.raw(),
                });
            }
            let mut data = base.clone();
            for range in ranges {
                let offset =
                    usize::try_from(range.offset).map_err(|_| Error::InvalidSparseContent {
                        frame,
                        resource: resource.raw(),
                    })?;
                let end =
                    offset
                        .checked_add(range.data.len())
                        .ok_or(Error::InvalidSparseContent {
                            frame,
                            resource: resource.raw(),
                        })?;
                let target = data
                    .get_mut(offset..end)
                    .ok_or(Error::InvalidSparseContent {
                        frame,
                        resource: resource.raw(),
                    })?;
                target.copy_from_slice(&range.data);
            }
            let materialized = ContentSnapshot {
                stage,
                layouts: content.layouts.clone(),
                content: Content::Buffer {
                    buffer: resource,
                    data,
                },
                completeness: content.completeness.clone(),
            };
            self.content_resources.insert(resource);
            self.contents
                .entry((frame, resource))
                .or_default()
                .insert(materialized);
            return Ok(());
        }
        self.content_resources.insert(resource);
        self.contents
            .entry((frame, resource))
            .or_default()
            .insert(content);
        Ok(())
    }

    fn read_content(
        reader: &mut CaptureReader,
        offset: u64,
    ) -> Result<Option<ContentSnapshot>, Error> {
        let chunk = reader.read_record_at(offset)?;
        if chunk.id != godray_format::ids::CONTENT {
            return Ok(None);
        }
        let flat = godray_model::vulkan::manifest::expand_manifest(&chunk.data, |key| {
            reader.read_block(key)
        })
        .map_err(|failure| match failure {
            godray_model::vulkan::manifest::ExpandFailure::Manifest(error) => Error::Model(error),
            godray_model::vulkan::manifest::ExpandFailure::Resolve(error) => Error::Capture(error),
        })?;
        let chunk = godray_format::Chunk {
            id: chunk.id,
            data: flat,
            offset: chunk.offset,
        };
        let Some(Record::Content(content)) = decode_record(&chunk)? else {
            return Ok(None);
        };
        Ok(Some(content))
    }

    fn load_with(
        path: &Path,
        verification: Verification,
        skipped: &[godray_format::SectionKind],
    ) -> Result<Self, Error> {
        Self::load_with_options(path, verification, skipped, None, true)
    }

    fn load_with_sink(
        path: &Path,
        verification: Verification,
        skipped: &[godray_format::SectionKind],
        sink: Option<Box<dyn godray_format::ContentSink>>,
    ) -> Result<Self, Error> {
        Self::load_with_options(path, verification, skipped, sink, true)
    }

    fn load_with_options(
        path: &Path,
        verification: Verification,
        skipped: &[godray_format::SectionKind],
        sink: Option<Box<dyn godray_format::ContentSink>>,
        apply_annotations: bool,
    ) -> Result<Self, Error> {
        let mut reader = CaptureReader::open_with_sink(path, verification, sink)?;
        for kind in skipped {
            reader.skip_section(*kind)?;
        }
        reader.skip_command_payloads();
        let api = reader.api();
        let recordings_section = reader
            .directory()
            .find(godray_format::SectionKind::Recordings);
        let recordings_base = recordings_section.map(|section| section.offset);
        let recordings_end = recordings_section.map(|section| section.end());
        let mut capture = Self::blank(api);
        capture.path = path.to_owned();
        let mut environment = None;
        let mut physical_device_index: BTreeMap<u32, usize> = BTreeMap::new();
        while let Some(chunk) = reader.next_metadata_chunk()? {
            if chunk.id == godray_format::ids::ANNOTATION {
                capture
                    .annotations
                    .apply(&godray_model::AnnotationRecord::decode(&chunk.data)?);
                continue;
            }
            let record = match Record::decode(chunk.id, &chunk.data) {
                Ok(record) => record,
                Err(godray_model::Error::UnknownChunk(id)) => {
                    capture.warnings.push(format!("skipped unknown chunk {id}"));
                    continue;
                }
                Err(source) => {
                    return Err(Error::Record {
                        chunk: chunk.id,
                        source,
                    });
                }
            };
            match record {
                Record::CaptureInfo(info) => capture.info = Some(info),
                Record::CaptureEnvironment(info) => environment = Some(info),
                Record::Instance(info) => capture.instance = Some(info),
                Record::PhysicalDevice(info) => match physical_device_index.get(&info.index) {
                    Some(position) => {
                        merge_physical_device(&mut capture.physical_devices[*position], info)
                    }
                    None => {
                        physical_device_index.insert(info.index, capture.physical_devices.len());
                        capture.physical_devices.push(info);
                    }
                },
                Record::Device(info) => capture.devices.push(info),
                Record::DriverState(state) => {
                    capture.driver_states.insert(state.physical_device, state);
                }
                Record::Queue(info) => {
                    capture.queues.insert(info.id, info);
                }
                Record::ObjectCreated {
                    id,
                    device,
                    name,
                    object,
                } => {
                    capture.objects.insert(id, device, name, *object);
                }
                Record::ObjectDestroyed(id) => capture.objects.mark_destroyed(id),
                Record::ObjectNamed { id, name } => capture.objects.rename(id, name),
                Record::ObjectMemory { id, binding } => {
                    capture.objects.set_memory(id, binding);
                }
                Record::DescriptorSetSnapshot {
                    set,
                    sequence,
                    bindings,
                } => {
                    capture
                        .descriptor_snapshots
                        .insert((set, sequence), bindings);
                }
                Record::DescriptorBufferSet {
                    buffer,
                    offset,
                    layout,
                    sequence,
                    set,
                } => {
                    capture
                        .descriptor_buffer_sets
                        .insert((buffer, offset, layout, sequence), set);
                }
                Record::ImageLayout(layout) => {
                    capture.image_layouts.insert(layout.image, layout.ranges);
                }
                Record::LinearImageMemory(memory) => {
                    capture.linear_images.insert(memory.image, memory);
                }
                Record::SparseImageMemory(memory) => {
                    capture.sparse_images.insert(memory.image, memory);
                }
                Record::SparseBufferMemory(memory) => {
                    capture.sparse_buffers.insert(memory.buffer, memory);
                }
                Record::CaptureOverhead(overhead) => {
                    capture.overhead = Some(overhead);
                }
                Record::ContentSummary {
                    resource,
                    stage,
                    frame,
                    bytes,
                    source_samples,
                    samples,
                } => {
                    capture.record_content_summary(
                        frame,
                        resource,
                        stage,
                        bytes,
                        source_samples,
                        samples,
                    );
                    capture.content_resources.insert(resource);
                }
                Record::ContentStats { frame, stats } => {
                    if !stats.is_consistent() {
                        return Err(Error::InvalidContentStats { frame });
                    }
                    capture
                        .content_stats
                        .entry(frame)
                        .and_modify(|entry| entry.merge(&stats))
                        .or_insert(stats);
                }
                Record::Content(_) | Record::ContentHeader { .. } => {}
                Record::CommandBuffer {
                    id,
                    recording,
                    level,
                    begin,
                } => {
                    capture.recordings.insert(
                        recording,
                        RecordingInfo {
                            buffer: id,
                            level,
                            begin,
                        },
                    );
                }
                Record::CommandIndex { runs } => {
                    let base = recordings_base.unwrap_or(0);
                    let end = recordings_end.unwrap_or(0);
                    for run in runs {
                        let offset = base.checked_add(run.offset).ok_or(
                            godray_format::Error::OffsetBeyondSection {
                                section: "recordings",
                                offset: run.offset,
                                end,
                            },
                        )?;
                        if offset >= end {
                            return Err(godray_format::Error::OffsetBeyondSection {
                                section: "recordings",
                                offset,
                                end,
                            }
                            .into());
                        }
                        capture.command_runs.insert(
                            run.recording,
                            CommandRunEntry {
                                offset,
                                commands: run.commands,
                            },
                        );
                    }
                }
                Record::Submit(submission) => {
                    capture
                        .descriptor_sequences
                        .insert(submission.sequence, submission.descriptor_sequence);
                    capture.frame_ops.push(FrameOp::Submit(submission));
                }
                Record::Acquire(acquire) => {
                    capture.frame_ops.push(FrameOp::Acquire(acquire));
                }
                Record::Present(present) => {
                    capture.frame_ops.push(FrameOp::Present(present));
                }
                Record::HostEvent(event) => {
                    capture.frame_ops.push(FrameOp::HostEvent(event));
                }
                Record::EventStates(states) => {
                    capture.frame_ops.push(FrameOp::EventStates(states));
                }
                Record::QueryPoolReset(reset) => {
                    capture.frame_ops.push(FrameOp::QueryPoolReset(reset));
                }
                Record::SparseBind(bind) => {
                    capture.frame_ops.push(FrameOp::SparseBind(bind));
                }
                Record::HostImage(event) => capture.frame_ops.push(FrameOp::HostImage(event)),
                Record::HostDescriptor(event) => capture.host_descriptor_writes.push(event),
                Record::HostBorderColor(event) => capture.border_color_events.push(event),
                Record::HostWrite(write) => capture.frame_ops.push(FrameOp::HostWrite(write)),
                Record::QueryResult(result) => capture.query_results.push(result),
                Record::QueryClock(clock) => capture.query_clocks.push(clock),
                Record::ShaderGroupHandles {
                    pipeline,
                    first,
                    groups,
                    data,
                } => {
                    capture
                        .shader_group_handles
                        .entry(pipeline)
                        .or_default()
                        .insert(first, (groups, data));
                }
                Record::AccelerationStructureBuilds { structure, builds } => {
                    capture.acceleration_builds.insert(structure, builds);
                }
                Record::MicromapBuilds { micromap, builds } => {
                    capture.micromap_builds.insert(micromap, builds);
                }
                Record::BufferAddress { buffer, address } => {
                    capture.buffer_addresses.insert(buffer, address);
                }
                Record::ImageViewHandle(handle) => {
                    capture.image_view_handles.insert(handle.key, handle.value);
                }
                Record::ImageViewAddress(address) => {
                    capture.image_view_addresses.insert(address.view, address);
                }
                Record::CombinedImageSamplerIndex(CombinedImageSamplerIndex {
                    device,
                    image_view_index,
                    sampler_index,
                    index,
                }) => {
                    capture
                        .combined_image_sampler_indices
                        .insert((device, image_view_index, sampler_index), index);
                }
                Record::InternalHandle(handle) => {
                    capture
                        .internal_handles
                        .insert(handle.target, handle.handle);
                }
                Record::DeviceFault(fault) => capture.device_faults.push(fault),
                Record::Diagnostic(message) => capture.diagnostics.push(message),
                Record::ShaderInstrumentationValues(values) => {
                    capture.shader_instrumentation_values.push(values);
                }
                Record::PresentTiming(timing) => capture.present_timing.push(timing),
                Record::Indirect2Layout {
                    recording,
                    command,
                    dispatch,
                } => {
                    capture
                        .indirect2_layouts
                        .insert((recording, command), dispatch);
                }
                Record::IndirectAccelerationLayout {
                    recording,
                    command,
                    layout,
                } => {
                    capture
                        .indirect_acceleration_layouts
                        .insert((recording, command), layout);
                }
                Record::ReplayBlocker(reason) => {
                    capture.warnings.push(reason.clone());
                    capture.blockers.push(reason);
                }
                Record::FrameBegin(index) => capture.frames.push(index),
                Record::FrameEnd(_) => {}
                Record::FrameSemaphores { frame, signaled } => {
                    capture
                        .signaled_semaphores
                        .insert(frame, signaled.into_iter().collect());
                }
                Record::FrameTimeline { frame, values } => {
                    capture
                        .timeline_values
                        .insert(frame, values.into_iter().collect());
                }
                Record::SemaphoreExternal(external) => {
                    capture
                        .semaphore_external
                        .entry(external.exported)
                        .or_default()
                        .push(external);
                }
                Record::Warning(message) => capture.warnings.push(message),
                Record::CallStack { id, stack } => {
                    capture.stacks.insert(id, stack);
                }
                Record::ResourceStack { resource, stack } => {
                    capture.resource_stacks.insert(resource, stack);
                }
                Record::CommandStacks {
                    recording,
                    command,
                    stacks,
                } => {
                    let entry = capture.command_stacks.entry(recording).or_default();
                    let start = command as usize;
                    if entry.len() < start {
                        entry.resize(start, 0);
                    }
                    let end = start + stacks.len();
                    if entry.len() < end {
                        entry.resize(end, 0);
                    }
                    entry[start..end].copy_from_slice(&stacks);
                }
            }
        }
        let remap_physical = |index: &mut u32| {
            if let Some(position) = physical_device_index.get(index) {
                *index = *position as u32;
            }
        };
        for (position, physical) in capture.physical_devices.iter_mut().enumerate() {
            physical.index = position as u32;
        }
        for device in &mut capture.devices {
            remap_physical(&mut device.physical_device);
            for member in &mut device.group_physical_devices {
                remap_physical(member);
            }
        }
        let driver_states = std::mem::take(&mut capture.driver_states);
        for (mut key, mut state) in driver_states {
            remap_physical(&mut key);
            remap_physical(&mut state.physical_device);
            capture.driver_states.insert(key, state);
        }
        if apply_annotations {
            for (object, name) in capture.annotations.renames() {
                capture.objects.rename(*object, name.clone());
            }
        }
        let stats = reader.stats();
        capture.file_bytes = reader.file_len();
        capture.stored_bytes = stats.stream.stored_bytes;
        capture.chunks = stats.chunks;
        capture.stats = stats;
        let mut latest: BTreeMap<ObjectId, u64> = BTreeMap::new();
        for (set, sequence) in capture.descriptor_snapshots.keys() {
            let entry = latest.entry(*set).or_insert(*sequence);
            if *sequence > *entry {
                *entry = *sequence;
            }
        }
        for (set, sequence) in latest {
            if let Some(bindings) = capture.descriptor_snapshots.get(&(set, sequence)) {
                capture
                    .objects
                    .apply_descriptor_snapshot(set, sequence, bindings);
            }
        }
        if capture.frame_ops.is_empty() && capture.frames.is_empty() {
            capture.warnings.push(
                "the capture records no queue activity, so it carries no replayable frame"
                    .to_owned(),
            );
        }
        capture.frame_ops.sort_by_key(FrameOp::sequence);
        capture.validate_host_writes()?;
        capture.build_query_index();
        capture.environment = environment.ok_or(Error::MissingEnvironment)?;
        Ok(capture)
    }

    fn validate_host_writes(&self) -> Result<(), Error> {
        let frames: BTreeSet<u32> = self.frames.iter().copied().collect();
        for operation in &self.frame_ops {
            let FrameOp::HostWrite(write) = operation else {
                continue;
            };
            if !frames.contains(&write.frame_index) {
                return Err(Error::HostWriteFrameMissing {
                    frame: write.frame_index,
                });
            }
            let size = u64::try_from(write.data.len()).unwrap_or(u64::MAX);
            let resource_capacity = match self.objects.get(write.resource) {
                Some(entry) => match &entry.object {
                    Object::Buffer(buffer) => Some(buffer.size),
                    Object::Image(image) => Some(image.memory.size),
                    Object::Memory(memory) => Some(memory.allocation_size),
                    _ => None,
                },
                None => None,
            };
            let Some(capacity) = resource_capacity else {
                return Err(Error::HostWriteTargetInvalid {
                    frame: write.frame_index,
                    object: write.resource.raw(),
                });
            };
            if write.offset.saturating_add(size) > capacity {
                return Err(Error::HostWriteOutOfRange {
                    frame: write.frame_index,
                    resource: write.resource.raw(),
                    offset: write.offset,
                    size,
                    capacity,
                });
            }
            let memory_capacity = match self.objects.get(write.memory) {
                Some(entry) => match &entry.object {
                    Object::Memory(memory) => Some(memory.allocation_size),
                    _ => None,
                },
                None => None,
            };
            let Some(capacity) = memory_capacity else {
                return Err(Error::HostWriteMemoryInvalid {
                    frame: write.frame_index,
                    memory: write.memory.raw(),
                });
            };
            if write.memory_offset.saturating_add(size) > capacity {
                return Err(Error::HostWriteMemoryOutOfRange {
                    frame: write.frame_index,
                    memory: write.memory.raw(),
                    offset: write.memory_offset,
                    size,
                    capacity,
                });
            }
        }
        for operation in &self.frame_ops {
            let FrameOp::HostImage(event) = operation else {
                continue;
            };
            if !frames.contains(&event.frame_index) {
                return Err(Error::HostImageFrameMissing {
                    frame: event.frame_index,
                });
            }
            for image in event.images() {
                let valid = self
                    .objects
                    .get(image)
                    .is_some_and(|entry| matches!(&entry.object, Object::Image(_)));
                if !valid {
                    return Err(Error::HostImageTargetInvalid {
                        frame: event.frame_index,
                        image: image.raw(),
                    });
                }
            }
            if let godray_model::vulkan::HostImageOp::Upload(writes) = &event.op {
                for write in writes {
                    if write.data.is_empty() {
                        return Err(Error::HostImageUploadEmpty {
                            frame: event.frame_index,
                            image: write.image.raw(),
                        });
                    }
                }
            }
        }
        Ok(())
    }

    fn build_query_index(&mut self) {
        let timestamps: BTreeSet<ObjectId> = self
            .objects
            .iter()
            .filter(|entry| {
                matches!(&entry.object, Object::QueryPool(pool) if pool.kind == crate::frame::QueryKind::Timestamp)
            })
            .map(|entry| entry.id)
            .collect();
        for (index, result) in self.query_results.iter().enumerate() {
            for query in result.first..result.end() {
                self.query_index
                    .entry((result.pool, query))
                    .or_default()
                    .push(index);
            }
        }
        let mut origin: BTreeMap<u32, f64> = BTreeMap::new();
        for result in &self.query_results {
            if !timestamps.contains(&result.pool) {
                continue;
            }
            for query in result.first..result.end() {
                let Some(ticks) = result.ticks(query) else {
                    continue;
                };
                if ticks == 0 {
                    continue;
                }
                let nanoseconds = ticks as f64 * f64::from(result.period);
                let entry = origin.entry(result.device).or_insert(nanoseconds);
                if nanoseconds < *entry {
                    *entry = nanoseconds;
                }
            }
        }
        self.query_origin = origin;
    }

    pub fn frame_index(&self) -> Option<u32> {
        self.frames.last().copied()
    }

    pub fn unknown_features(&self) -> &[u32] {
        self.devices
            .first()
            .map_or(&[], |device| device.unknown_features.as_slice())
    }

    pub fn selected_frame(&self, frame: Option<u32>) -> Option<u32> {
        match frame {
            Some(frame) if self.frames.contains(&frame) => Some(frame),
            Some(_) => None,
            None => self.frames.last().copied(),
        }
    }

    pub(crate) fn frontier_cache_lock(
        &self,
    ) -> std::sync::RwLockWriteGuard<'_, FrontierCacheEntry> {
        self.frontier_cache
            .entries
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn ops_of_frame(&self, frame: u32) -> Vec<&FrameOp> {
        let index = self.frame_op_index.build(&self.frame_ops);
        match index.buckets.get(&frame) {
            Some(bucket) => bucket
                .positions
                .iter()
                .map(|&position| &self.frame_ops[position])
                .collect(),
            None => Vec::new(),
        }
    }

    pub fn frame_ops_for(&self, frame: u32) -> impl Iterator<Item = &FrameOp> {
        let index = self.frame_op_index.build(&self.frame_ops);
        let ops = &self.frame_ops;
        let mut positions: Vec<usize> = Vec::new();
        let bucket = index.buckets.get(&frame);
        if let Some(bucket) = bucket {
            positions.extend(bucket.positions.iter().copied());
        }
        positions.extend(
            index
                .sparse
                .iter()
                .copied()
                .filter(|&position| ops[position].frame_index() < frame),
        );
        if let Some(bucket) = bucket
            && !bucket.waited.is_empty()
        {
            for prior in index.buckets.range(..frame).map(|(_, bucket)| bucket) {
                for &(position, semaphore) in &prior.acquires {
                    if semaphore.is_some_and(|semaphore| {
                        bucket.waited.contains(&semaphore) && !bucket.current.contains(&semaphore)
                    }) {
                        positions.push(position);
                    }
                }
            }
        }
        positions.sort_unstable();
        positions.into_iter().map(move |position| &ops[position])
    }

    pub fn presented_image(&self, frame: u32) -> Option<ObjectId> {
        self.frame_ops
            .iter()
            .filter_map(|operation| match operation {
                FrameOp::Present(present) if present.frame_index == frame => Some(present),
                FrameOp::Submit(_)
                | FrameOp::Acquire(_)
                | FrameOp::Present(_)
                | FrameOp::HostEvent(_)
                | FrameOp::EventStates(_)
                | FrameOp::HostImage(_)
                | FrameOp::HostWrite(_)
                | FrameOp::QueryPoolReset(_)
                | FrameOp::SparseBind(_) => None,
            })
            .next_back()
            .and_then(|present| present.presented())
    }

    pub fn shader_group_handles(&self, pipeline: ObjectId) -> Option<Vec<u8>> {
        let ranges = self.shader_group_handles.get(&pipeline)?;
        let mut data = Vec::new();
        let mut expected = 0u32;
        for (first, (groups, bytes)) in ranges {
            if *first != expected || *groups == 0 {
                return None;
            }
            data.extend_from_slice(bytes);
            expected = expected.checked_add(*groups)?;
        }
        Some(data)
    }

    pub fn seed_commands(
        &mut self,
        recording: u32,
        buffer: ObjectId,
        commands: Vec<godray_model::vulkan::Command>,
    ) {
        let count = u32::try_from(commands.len()).unwrap_or(u32::MAX);
        self.recordings.insert(
            recording,
            RecordingInfo {
                buffer,
                level: 0,
                begin: RecordingBegin::default(),
            },
        );
        self.command_runs.insert(
            recording,
            CommandRunEntry {
                offset: 0,
                commands: count,
            },
        );
        self.command_cache
            .insert(recording, std::sync::Arc::new(commands));
    }

    pub fn command_stream(
        &self,
        recording: u32,
    ) -> Result<crate::frame::stream::CommandStream, Error> {
        let entry = self
            .command_runs
            .get(&recording)
            .copied()
            .ok_or(Error::MissingRun { recording })?;
        if let Some(commands) = self.command_cache.get(recording) {
            return Ok(crate::frame::stream::CommandStream::cached(
                recording, commands,
            ));
        }
        let mut stream = crate::frame::stream::CommandStream::open(&self.path, recording, entry)?;
        let mut decoded: Vec<godray_model::vulkan::Command> =
            Vec::with_capacity(stream.len() as usize);
        while let Some(command) = stream.next_command() {
            decoded.push(command?.into_owned());
        }
        let commands = std::sync::Arc::new(decoded);
        self.command_cache
            .insert(recording, std::sync::Arc::clone(&commands));
        Ok(crate::frame::stream::CommandStream::cached(
            recording, commands,
        ))
    }

    pub fn recording_objects(&self, recording: u32) -> Result<BTreeSet<ObjectId>, Error> {
        let Some(entry) = self.command_runs.get(&recording).copied() else {
            return Ok(BTreeSet::new());
        };
        let mut stream = crate::frame::stream::CommandStream::open(&self.path, recording, entry)?;
        let (result, references) =
            godray_model::vulkan::command::collect_object_references(|| -> Result<(), Error> {
                while let Some(command) = stream.next_command() {
                    command?;
                }
                Ok(())
            });
        result?;
        Ok(references.into_iter().filter(|id| !id.is_none()).collect())
    }

    pub fn command_count(&self, recording: u32) -> u32 {
        self.command_runs
            .get(&recording)
            .map(|entry| entry.commands)
            .unwrap_or(0)
    }

    fn any_command(
        &self,
        test: impl Fn(&godray_model::vulkan::Command) -> bool,
    ) -> Result<bool, Error> {
        for recording in self.command_runs.keys() {
            let mut stream = self.command_stream(*recording)?;
            while let Some(command) = stream.next_command() {
                let command = command?;
                if test(&command) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub fn uses_primitive_restart_index(&self) -> Result<bool, Error> {
        self.any_command(godray_model::vulkan::Command::uses_primitive_restart_index)
    }

    pub fn uses_depth_clamp_zero_one(&self) -> Result<bool, Error> {
        if self.objects.iter().any(|entry| {
            matches!(
                &entry.object,
                godray_model::vulkan::Object::GraphicsPipeline(pipeline) if pipeline.depth_clamp
            )
        }) {
            return Ok(true);
        }
        self.any_command(|command| {
            matches!(
                command,
                godray_model::vulkan::Command::SetDynamic(
                    godray_model::vulkan::DynamicState::DepthClampEnable(true)
                )
            )
        })
    }

    pub fn uses_primitive_topology_list_restart(&self) -> Result<(bool, bool), Error> {
        fn classify(topology: u32) -> (bool, bool) {
            match topology {
                0 | 1 | 3 | 6 | 8 => (true, false),
                10 => (false, true),
                _ => (false, false),
            }
        }
        let mut list = false;
        let mut patch = false;
        for entry in self.objects.iter() {
            let godray_model::vulkan::Object::GraphicsPipeline(pipeline) = &entry.object else {
                continue;
            };
            if !pipeline.primitive_restart {
                continue;
            }
            let (has_list, has_patch) = classify(pipeline.topology);
            list |= has_list;
            patch |= has_patch;
        }
        if !(list && patch) {
            for recording in self.command_runs.keys() {
                let mut stream = self.command_stream(*recording)?;
                let mut topology = 0u32;
                let mut restart = false;
                while let Some(command) = stream.next_command() {
                    let command = command?;
                    match command.as_ref() {
                        godray_model::vulkan::Command::BindPipeline {
                            bind_point: 0,
                            pipeline,
                        }
                        | godray_model::vulkan::Command::BindPipelineShaderGroup {
                            bind_point: 0,
                            pipeline,
                            ..
                        } => match self.objects.get(*pipeline).map(|entry| &entry.object) {
                            Some(godray_model::vulkan::Object::GraphicsPipeline(pipeline)) => {
                                topology = pipeline.topology;
                                restart = pipeline.primitive_restart;
                            }
                            _ => {
                                topology = 0;
                                restart = false;
                            }
                        },
                        godray_model::vulkan::Command::SetDynamic(
                            godray_model::vulkan::DynamicState::PrimitiveTopology(value),
                        ) => topology = *value,
                        godray_model::vulkan::Command::SetDynamic(
                            godray_model::vulkan::DynamicState::PrimitiveRestartEnable(value),
                        ) => restart = *value,
                        godray_model::vulkan::Command::Draw { .. }
                        | godray_model::vulkan::Command::DrawIndexed { .. }
                        | godray_model::vulkan::Command::DrawIndirect { .. }
                        | godray_model::vulkan::Command::DrawIndirectCount { .. }
                        | godray_model::vulkan::Command::DrawIndirectByteCount { .. }
                        | godray_model::vulkan::Command::DrawMulti { .. }
                        | godray_model::vulkan::Command::DrawMultiIndexed { .. }
                        | godray_model::vulkan::Command::DrawCluster { .. }
                        | godray_model::vulkan::Command::DrawClusterIndirect { .. }
                            if restart =>
                        {
                            let (has_list, has_patch) = classify(topology);
                            list |= has_list;
                            patch |= has_patch;
                        }
                        _ => {}
                    }
                    if list && patch {
                        break;
                    }
                }
                if list && patch {
                    break;
                }
            }
        }
        Ok((list, patch))
    }

    pub fn uses_tensor_controls(&self) -> bool {
        self.objects.iter().any(|entry| match &entry.object {
            godray_model::vulkan::Object::Tensor(tensor) => {
                (tensor.tiling != godray_model::vulkan::tensor::TENSOR_TILING_OPTIMAL_ARM
                    && tensor.tiling != godray_model::vulkan::tensor::TENSOR_TILING_LINEAR_ARM)
                    || tensor.rolling_backing.is_some()
            }
            _ => false,
        })
    }

    pub fn uses_video_encode_feedback2(&self) -> bool {
        self.objects.iter().any(|entry| match &entry.object {
            godray_model::vulkan::Object::QueryPool(pool) => {
                pool.kind == godray_model::vulkan::QueryKind::VideoEncodeFeedback
                    && (pool.video_encode_per_partition_feedback.is_some()
                        || pool
                            .video_encode_feedback
                            .is_some_and(|flags| flags & !0x7 != 0))
            }
            _ => false,
        })
    }

    pub fn uses_video_encode_rate_limited_quantization_map(&self) -> Result<bool, Error> {
        self.any_command(|command| {
            matches!(
                command,
                godray_model::vulkan::Command::EncodeVideo { info }
                    if info.rate_limited_quantization_map.is_some()
            )
        })
    }

    pub fn uses_render_pass_performance_counters(&self) -> Result<bool, Error> {
        self.any_command(|command| {
            matches!(
                command,
                godray_model::vulkan::Command::BeginRenderPass {
                    performance_counters: Some(_),
                    ..
                } | godray_model::vulkan::Command::BeginRendering {
                    performance_counters: Some(_),
                    ..
                }
            )
        })
    }

    pub fn uses_device_address_commands(&self) -> Result<bool, Error> {
        if self.objects.iter().any(|entry| {
            matches!(
                &entry.object,
                Object::AccelerationStructure(structure)
                    if structure.kind
                        == godray_model::vulkan::acceleration::ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR
            )
        }) {
            return Ok(true);
        }
        self.any_command(godray_model::vulkan::Command::uses_device_address_commands)
    }

    pub fn recording_buffer(&self, recording: u32) -> Option<ObjectId> {
        self.recordings.get(&recording).map(|info| info.buffer)
    }

    pub fn recording_level(&self, recording: u32) -> Option<u32> {
        self.recordings.get(&recording).map(|info| info.level)
    }

    pub fn recording_begin(&self, recording: u32) -> Option<RecordingBegin> {
        self.recordings
            .get(&recording)
            .map(|info| info.begin.clone())
    }

    pub fn content(&self, frame: u32, id: ObjectId) -> Option<&Content> {
        self.contents
            .get(&(frame, id))
            .and_then(ResourceContent::preferred)
            .map(|snapshot| &snapshot.content)
    }

    pub fn lossy_content(&self, frame: u32) -> Vec<LossyContent> {
        let mut lossy = Vec::new();
        for ((content_frame, resource, stage), summary) in &self.content_summaries {
            if *content_frame != frame || !summary.lossy() {
                continue;
            }
            lossy.push(LossyContent {
                resource: *resource,
                stage: *stage,
                source_samples: summary.source_samples,
                samples: summary.samples,
            });
        }
        lossy
    }

    pub fn content_at(
        &self,
        frame: u32,
        id: ObjectId,
        stage: ContentStage,
    ) -> Option<&ContentSnapshot> {
        self.contents
            .get(&(frame, id))
            .and_then(|content| content.at(stage))
    }

    pub fn resource_content(&self, frame: u32, id: ObjectId) -> Option<&ResourceContent> {
        self.contents.get(&(frame, id))
    }

    pub fn content_size(&self, frame: u32, id: ObjectId, stage: ContentStage) -> Option<u64> {
        self.content_summaries
            .get(&(frame, id, stage))
            .map(|summary| summary.bytes)
    }

    pub fn content_summary(
        &self,
        frame: u32,
        id: ObjectId,
        stage: ContentStage,
    ) -> Option<&ContentSummary> {
        self.content_summaries.get(&(frame, id, stage))
    }

    pub fn preferred_content_summary(&self, frame: u32, id: ObjectId) -> Option<&ContentSummary> {
        self.content_summary(frame, id, ContentStage::End)
            .or_else(|| self.content_summary(frame, id, ContentStage::Start))
    }

    pub fn preferred_content_size(&self, frame: u32, id: ObjectId) -> Option<u64> {
        self.preferred_content_summary(frame, id)
            .map(|summary| summary.bytes)
    }

    pub fn content_bytes(&self) -> u64 {
        self.content_summaries
            .values()
            .map(|summary| summary.bytes)
            .sum()
    }

    pub fn content_capture_stats(&self) -> ContentCaptureStats {
        if !self.content_stats.is_empty() {
            let mut stats = ContentCaptureStats::default();
            for entry in self.content_stats.values() {
                stats.merge(entry);
            }
            return stats;
        }
        let mut stats = ContentCaptureStats {
            captured: u32::try_from(self.content_resources.len()).unwrap_or(u32::MAX),
            captured_bytes: self.content_bytes(),
            ..ContentCaptureStats::default()
        };
        if !self.contents.is_empty() {
            let resources: BTreeSet<(u32, ObjectId)> = self.contents.keys().copied().collect();
            stats.captured = u32::try_from(resources.len()).unwrap_or(u32::MAX);
        }
        for ((_, _), content) in &self.contents {
            if content.end_reuses_start {
                stats.reused = stats.reused.saturating_add(1);
                if let Some(start) = content.start.as_ref() {
                    stats.reused_bytes = stats.reused_bytes.saturating_add(start.byte_len());
                }
            }
        }
        stats
    }

    pub fn content_count(&self) -> usize {
        self.content_resources.len()
    }

    pub fn content_stage_count(&self, stage: ContentStage) -> usize {
        self.content_summaries
            .keys()
            .filter(|(_, _, candidate)| *candidate == stage)
            .count()
    }

    fn record_content_summary(
        &mut self,
        frame: u32,
        resource: ObjectId,
        stage: ContentStage,
        bytes: u64,
        source_samples: u32,
        samples: godray_model::vulkan::ContentSamples,
    ) {
        self.content_summaries
            .entry((frame, resource, stage))
            .or_insert(ContentSummary {
                bytes,
                source_samples,
                samples,
            });
    }

    pub fn image_layouts(&self, id: ObjectId) -> &[LayoutRange] {
        self.image_layouts
            .get(&id)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn linear_image(&self, id: ObjectId) -> Option<&godray_model::vulkan::LinearImageMemory> {
        self.linear_images.get(&id)
    }

    pub fn object_label(&self, id: ObjectId) -> String {
        if id.is_none() {
            return "<unknown>".to_owned();
        }
        match self.objects.get(id) {
            Some(entry) if !entry.name.is_empty() => entry.name.clone(),
            Some(entry) => format!("#{} {}", entry.id, entry.object.kind().name()),
            None => format!("#{id}"),
        }
    }

    pub fn render_pass(&self, id: ObjectId) -> Option<&godray_model::vulkan::RenderPass> {
        match self.objects.get(id).map(|entry| &entry.object) {
            Some(Object::RenderPass(render_pass)) => Some(render_pass),
            _ => None,
        }
    }

    pub fn framebuffer(&self, id: ObjectId) -> Option<&godray_model::vulkan::Framebuffer> {
        match self.objects.get(id).map(|entry| &entry.object) {
            Some(Object::Framebuffer(framebuffer)) => Some(framebuffer),
            _ => None,
        }
    }

    pub fn image_of_view(&self, view: ObjectId) -> Option<ObjectId> {
        match self.objects.get(view).map(|entry| &entry.object) {
            Some(Object::ImageView(image_view)) if !image_view.image.is_none() => {
                Some(image_view.image)
            }
            _ => None,
        }
    }

    pub fn buffer_of_view(&self, view: ObjectId) -> Option<ObjectId> {
        match self.objects.get(view).map(|entry| &entry.object) {
            Some(Object::BufferView(buffer_view)) if !buffer_view.buffer.is_none() => {
                Some(buffer_view.buffer)
            }
            _ => None,
        }
    }

    pub fn tensor_of_view(&self, view: ObjectId) -> Option<ObjectId> {
        match self.objects.get(view).map(|entry| &entry.object) {
            Some(Object::TensorView(view)) if !view.tensor.is_none() => Some(view.tensor),
            _ => None,
        }
    }

    pub fn image_view(&self, view: ObjectId) -> Option<&godray_model::vulkan::ImageView> {
        match self.objects.get(view).map(|entry| &entry.object) {
            Some(Object::ImageView(image_view)) => Some(image_view),
            _ => None,
        }
    }

    pub fn image_levels(&self, id: ObjectId) -> Option<(u32, u32)> {
        match self.objects.get(id).map(|entry| &entry.object) {
            Some(Object::Image(image)) => Some((image.mip_levels, image.array_layers)),
            _ => None,
        }
    }

    pub fn image_layout_levels(&self, id: ObjectId) -> Option<(u32, u32)> {
        match self.objects.get(id).map(|entry| &entry.object) {
            Some(Object::Image(image)) => Some((image.mip_levels, image.layout_layers())),
            _ => None,
        }
    }

    pub fn image(&self, id: ObjectId) -> Option<&godray_model::vulkan::Image> {
        match self.objects.get(id).map(|entry| &entry.object) {
            Some(Object::Image(image)) => Some(image),
            _ => None,
        }
    }

    pub fn buffer_span(&self, id: ObjectId) -> Option<u64> {
        match self.objects.get(id).map(|entry| &entry.object) {
            Some(Object::Buffer(buffer)) => Some(buffer.size),
            _ => None,
        }
    }

    pub fn descriptor_bindings(
        &self,
        set: ObjectId,
        sequence: u64,
    ) -> Option<&[DescriptorBindingContent]> {
        self.descriptor_snapshots
            .range((set, 0)..=(set, sequence))
            .next_back()
            .map(|(_, bindings)| bindings.as_slice())
    }

    pub fn descriptor_buffer_bindings(
        &self,
        buffer: ObjectId,
        offset: u64,
        layout: ObjectId,
        sequence: u64,
    ) -> Option<&DescriptorSetContent> {
        self.descriptor_buffer_sets
            .range((buffer, offset, layout, 0)..=(buffer, offset, layout, sequence))
            .next_back()
            .map(|(_, set)| set)
    }

    pub fn descriptor_sequence(&self, submission: u64) -> u64 {
        self.descriptor_sequences
            .get(&submission)
            .copied()
            .unwrap_or(0)
    }

    pub fn descriptor_content(
        &self,
        set: ObjectId,
        sequence: u64,
        binding: u32,
        array_index: u32,
    ) -> Option<&DescriptorContent> {
        self.descriptor_bindings(set, sequence)?
            .iter()
            .find(|entry| entry.binding == binding && entry.array_index == array_index)
            .map(|entry| &entry.content)
    }

    fn dynamic_layout_of(&self, set: ObjectId) -> Option<std::sync::Arc<DynamicLayout>> {
        let layout = self.descriptor_layout_of(set)?;
        self.dynamic_layouts.layout(&self.objects, layout)
    }

    fn descriptor_layout_of(&self, set: ObjectId) -> Option<ObjectId> {
        let Some(Object::DescriptorSet(descriptor_set)) =
            self.objects.get(set).map(|entry| &entry.object)
        else {
            return None;
        };
        Some(descriptor_set.layout)
    }

    pub fn dynamic_index(&self, set: ObjectId, binding: u32, array_index: u32) -> Option<u32> {
        let layout = self.dynamic_layout_of(set)?;
        let (ordinal, count) = layout.by_binding.get(&binding).copied()?;
        if array_index >= count {
            return None;
        }
        Some(ordinal + array_index)
    }

    pub fn dynamic_count(&self, set: ObjectId) -> Option<u32> {
        self.dynamic_layout_of(set).map(|layout| layout.total)
    }

    pub fn dynamic_ordinal(
        &self,
        set: ObjectId,
        binding: u32,
        array_index: u32,
    ) -> Result<u32, Error> {
        let Some(layout) = self.dynamic_layout_of(set) else {
            return Err(Error::MissingDescriptorLayout { set });
        };
        let Some(&(ordinal, count)) = layout.by_binding.get(&binding) else {
            return Err(Error::UndeclaredDynamicBinding { set, binding });
        };
        if array_index >= count {
            return Err(Error::DynamicOffsetOutOfRange {
                set,
                binding,
                array_index,
                count,
            });
        }
        Ok(ordinal + array_index)
    }

    pub fn dynamic_total(&self, set: ObjectId) -> Result<u32, Error> {
        self.dynamic_layout_of(set)
            .map(|layout| layout.total)
            .ok_or(Error::MissingDescriptorLayout { set })
    }

    pub fn descriptor_content_label(
        &self,
        content: &DescriptorContent,
        dynamic: Option<u32>,
    ) -> String {
        match content {
            DescriptorContent::Unused => String::new(),
            DescriptorContent::Buffer {
                buffer,
                offset,
                size,
            } => {
                let range = if *size == u64::MAX || *size == 0 {
                    "whole".to_owned()
                } else {
                    format!("{size} B")
                };
                let offset = offset + u64::from(dynamic.unwrap_or(0));
                format!("{} +{offset} ({range})", self.object_label(*buffer))
            }
            DescriptorContent::Image { view, sampler, .. } => match (view.is_none(), sampler) {
                (true, Some(sampler)) => self.object_label(*sampler),
                (false, Some(sampler)) => {
                    format!(
                        "{}, {}",
                        self.object_label(*view),
                        self.object_label(*sampler)
                    )
                }
                (_, None) => self.object_label(*view),
            },
            DescriptorContent::TexelBuffer { view } => self.object_label(*view),
            DescriptorContent::TexelBufferRange {
                buffer,
                offset,
                size,
                format,
            } => {
                let range = if *size == u64::MAX || *size == 0 {
                    "whole".to_owned()
                } else {
                    format!("{size} B")
                };
                format!(
                    "{} +{offset} ({range}, format {format})",
                    self.object_label(*buffer)
                )
            }
            DescriptorContent::AccelerationStructure {
                acceleration_structure,
            } => self.object_label(*acceleration_structure),
            DescriptorContent::DeviceAddress { buffer, offset } => {
                format!("{} +{offset}", self.object_label(*buffer))
            }
            DescriptorContent::InlineUniform { bytes } => format!("{} B inline", bytes.len()),
            DescriptorContent::Tensor { view } => self.object_label(*view),
        }
    }

    pub fn descriptor_label(
        &self,
        set: ObjectId,
        sequence: u64,
        binding: u32,
        array_index: u32,
        dynamic: Option<u32>,
    ) -> String {
        self.descriptor_content(set, sequence, binding, array_index)
            .map(|content| self.descriptor_content_label(content, dynamic))
            .unwrap_or_default()
    }

    pub fn query_kind(&self, pool: ObjectId) -> Option<crate::frame::QueryKind> {
        match self.objects.get(pool).map(|entry| &entry.object) {
            Some(Object::QueryPool(query)) => Some(query.kind),
            _ => None,
        }
    }

    pub fn query_result_at(
        &self,
        frame: u32,
        pool: ObjectId,
        query: u32,
    ) -> Option<&crate::frame::QueryResult> {
        let candidates = self.query_index.get(&(pool, query))?;
        let index = candidates
            .iter()
            .copied()
            .filter(|index| self.query_results[*index].frame_index <= frame)
            .max_by_key(|index| self.query_results[*index].sequence)?;
        self.query_results.get(index)
    }

    pub fn query_ticks(&self, frame: u32, pool: ObjectId, query: u32) -> Option<u64> {
        self.query_result_at(frame, pool, query)?.ticks(query)
    }

    pub fn query_span(&self, frame: u32, pool: ObjectId, first: u32, last: u32) -> Option<f64> {
        let result = self.query_result_at(frame, pool, last)?;
        let period = f64::from(result.period);
        let mask = result.mask();
        let start = self.query_ticks(frame, pool, first)?;
        let end = result.ticks(last)?;
        let delta = if end >= start {
            end - start
        } else {
            mask.wrapping_sub(start).wrapping_add(end).wrapping_add(1)
        };
        Some(delta as f64 * period)
    }

    pub fn query_duration(&self, frame: u32, pool: ObjectId, query: u32) -> Option<f64> {
        let result = self.query_result_at(frame, pool, query)?;
        let ticks = result.ticks(query)?;
        let period = f64::from(result.period);
        (period.is_finite() && period > 0.0).then_some(ticks as f64 * period)
    }

    pub fn query_elapsed(&self, frame: u32, pool: ObjectId, query: u32) -> Option<f64> {
        if self.query_kind(pool) == Some(crate::frame::QueryKind::TimeElapsed) {
            return self.query_duration(frame, pool, query);
        }
        let result = self.query_result_at(frame, pool, query)?;
        let ticks = result.ticks(query)?;
        let absolute = ticks as f64 * f64::from(result.period);
        let origin = *self.query_origin.get(&result.device)?;
        Some(absolute - origin)
    }

    pub fn query_clock(&self, device: u32) -> Option<&crate::frame::QueryClock> {
        self.query_clocks
            .iter()
            .find(|clock| clock.device == device)
    }

    pub fn recording_label(&self, recording: Recording) -> String {
        match self.recording_buffer(recording.recording) {
            Some(buffer) => self.object_label(buffer),
            None => format!("#{}", recording.buffer),
        }
    }
}

fn is_dynamic(descriptor_type: u32) -> bool {
    const UNIFORM_BUFFER_DYNAMIC: u32 = 8;
    const STORAGE_BUFFER_DYNAMIC: u32 = 9;
    descriptor_type == UNIFORM_BUFFER_DYNAMIC || descriptor_type == STORAGE_BUFFER_DYNAMIC
}

#[derive(Default)]
struct ContentCheck {
    verifier: Option<godray_model::vulkan::ContentVerifier>,
}

impl ContentCheck {
    fn new() -> Self {
        Self {
            verifier: Some(godray_model::vulkan::ContentVerifier::manifest()),
        }
    }
}

impl godray_format::ContentSink for ContentCheck {
    fn begin(&mut self) {
        self.verifier = Some(godray_model::vulkan::ContentVerifier::manifest());
    }

    fn fragment(&mut self, payload: &[u8]) {
        if let Some(verifier) = self.verifier.as_mut() {
            verifier.feed(payload);
        }
    }

    fn end(&mut self, resource: u32, _frame: u32, stage: u8) -> std::result::Result<(), String> {
        let Some(verifier) = self.verifier.take() else {
            return Err("content record carries no payload".to_owned());
        };
        let (recorded_stage, recorded_resource) =
            verifier.finish().map_err(|error| error.to_string())?;
        if recorded_resource.raw() != resource || recorded_stage.code() != stage {
            return Err(format!(
                "the record decodes resource {} of stage {}, but its header announces resource {resource} of stage {stage}",
                recorded_resource.raw(),
                recorded_stage.code()
            ));
        }
        Ok(())
    }
}

fn decode_record(chunk: &godray_format::Chunk) -> Result<Option<Record>, Error> {
    match Record::decode(chunk.id, &chunk.data) {
        Ok(record) => Ok(Some(record)),
        Err(godray_model::Error::UnknownChunk(id)) => Err(Error::UnknownRecord { chunk: id }),
        Err(source) => Err(Error::Record {
            chunk: chunk.id,
            source,
        }),
    }
}

fn merge_physical_device(target: &mut PhysicalDeviceInfo, incoming: PhysicalDeviceInfo) {
    if !incoming.name.is_empty() {
        target.name = incoming.name;
    }
    if incoming.vendor_id != 0 {
        target.vendor_id = incoming.vendor_id;
    }
    if incoming.device_id != 0 {
        target.device_id = incoming.device_id;
    }
    if incoming.driver_version != 0 {
        target.driver_version = incoming.driver_version;
    }
    if incoming.device_type != 0 {
        target.device_type = incoming.device_type;
    }
    if incoming.api_version != 0 {
        target.api_version = incoming.api_version;
    }
    if !incoming.driver_name.is_empty() {
        target.driver_name = incoming.driver_name;
    }
    if !incoming.driver_info.is_empty() {
        target.driver_info = incoming.driver_info;
    }
    if !incoming.memory_heaps.is_empty() {
        target.memory_heaps = incoming.memory_heaps;
    }
    if !incoming.memory_types.is_empty() {
        target.memory_types = incoming.memory_types;
    }
    if !incoming.queue_families.is_empty() {
        target.queue_families = incoming.queue_families;
    }
    if incoming.noncoherent_atom != 0 {
        target.noncoherent_atom = incoming.noncoherent_atom;
    }
    if incoming.timestamp_period != 0.0 {
        target.timestamp_period = incoming.timestamp_period;
    }
    if incoming.device_uuid != [0; 16] {
        target.device_uuid = incoming.device_uuid;
    }
    if incoming.driver_uuid != [0; 16] {
        target.driver_uuid = incoming.driver_uuid;
    }
    if incoming.push_constant_bank.is_some() {
        target.push_constant_bank = incoming.push_constant_bank;
    }
    if incoming.pipeline_binary.is_some() {
        target.pipeline_binary = incoming.pipeline_binary;
    }
    if incoming.shader_instrumentation.is_some() {
        target.shader_instrumentation = incoming.shader_instrumentation;
    }
    if !incoming.shader_instrumentation_metrics.is_empty() {
        target.shader_instrumentation_metrics = incoming.shader_instrumentation_metrics;
    }
    if incoming.external_compute_queue.is_some() {
        target.external_compute_queue = incoming.external_compute_queue;
    }
    if incoming.shader_tile_image.is_some() {
        target.shader_tile_image = incoming.shader_tile_image;
    }
    if incoming.ray_tracing_invocation_reorder.is_some() {
        target.ray_tracing_invocation_reorder = incoming.ray_tracing_invocation_reorder;
    }
    if incoming.shader_split_barrier.is_some() {
        target.shader_split_barrier = incoming.shader_split_barrier;
    }
    if incoming.shader_abort.is_some() {
        target.shader_abort = incoming.shader_abort;
    }
    if incoming.ycbcr_image_mipmaps.is_some() {
        target.ycbcr_image_mipmaps = incoming.ycbcr_image_mipmaps;
    }
    for format in incoming.ycbcr_image_mipmap_formats {
        let same = |candidate: &godray_model::vulkan::YcbcrImageMipmapFormat| {
            candidate.format == format.format
                && candidate.image_type == format.image_type
                && candidate.tiling == format.tiling
                && candidate.usage == format.usage
                && candidate.flags == format.flags
                && candidate.pnext == format.pnext
        };
        if let Some(existing) = target
            .ycbcr_image_mipmap_formats
            .iter_mut()
            .find(|candidate| same(candidate))
        {
            *existing = format;
        } else {
            target.ycbcr_image_mipmap_formats.push(format);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_address_command_use_is_detected_from_recorded_commands() {
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        capture.seed_commands(
            0,
            ObjectId::NONE,
            vec![godray_model::vulkan::Command::BindIndexBuffer {
                buffer: ObjectId::NONE,
                offset: 0,
                index_type: 0,
                size: None,
                address_flags: 0,
            }],
        );
        assert!(!capture.uses_device_address_commands().unwrap());
        capture.seed_commands(
            0,
            ObjectId::NONE,
            vec![godray_model::vulkan::Command::BindIndexBuffer {
                buffer: ObjectId::NONE,
                offset: 0,
                index_type: 0,
                size: None,
                address_flags: 1,
            }],
        );
        assert!(capture.uses_device_address_commands().unwrap());
    }
}
