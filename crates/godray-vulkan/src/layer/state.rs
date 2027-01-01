use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock};

use ash::vk::{self, Handle};
use godray_core::binary::Writer;
use godray_core::{GraphicsApi, ObjectAllocator, ObjectId, ObjectKind};
use godray_format::{ChunkSpool, LiveWriter, SectionKind, SpoolTarget};
use godray_image::{ClearValue, PixelFormat};
use godray_model::Record;
use godray_model::vulkan::{
    AccelerationStructureBuild, Acquire, ClusterBuild, CustomBorderColorEvent, CustomBorderColorOp,
    DescriptorBindingContent, DescriptorContent, DescriptorCounts, DescriptorKind, DeviceInfo,
    HostDescriptorWrite, LinearImageMemory, MemoryBinding, MemoryHeap, MemoryType, Object,
    PartitionedBuild, PhysicalDeviceInfo, QueryCalibration, QueryClock, QueryOrigin, QueryResult,
    QueueFamilyInfo, QueueInfo, ResourceDescriptor, SubresourceLayouts, SubresourceMemory,
    SubresourceRange,
};

struct ImageAspectSet {
    color: bool,
    depth: bool,
    stencil: bool,
    planes: [bool; 3],
}

impl ImageAspectSet {
    fn of(format: PixelFormat) -> Self {
        Self {
            color: format
                .aspect_bytes(godray_image::ImageAspect::Color)
                .is_some(),
            depth: format
                .aspect_bytes(godray_image::ImageAspect::Depth)
                .is_some(),
            stencil: format
                .aspect_bytes(godray_image::ImageAspect::Stencil)
                .is_some(),
            planes: [
                format
                    .aspect_bytes(godray_image::ImageAspect::Plane0)
                    .is_some(),
                format
                    .aspect_bytes(godray_image::ImageAspect::Plane1)
                    .is_some(),
                format
                    .aspect_bytes(godray_image::ImageAspect::Plane2)
                    .is_some(),
            ],
        }
    }
}

use crate::layer::ffi::{DeviceNext, InstanceNext};
use crate::layer::host::CaptureRequest;

#[derive(Clone, Copy)]
pub struct InstanceData {
    pub next: InstanceNext,
    pub api_version: u32,
    pub debug_messenger: Option<vk::DebugUtilsMessengerEXT>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FormatQuery {
    physical: usize,
    format: i32,
    image_type: i32,
    tiling: i32,
    usage: u32,
    flags: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DeviceFeatures {
    pub dynamic_rendering: bool,
    pub separate_depth_stencil_layouts: bool,
    pub depth_resolve_modes: u32,
    pub stencil_resolve_modes: u32,
}

impl DeviceFeatures {
    pub fn supports_depth_resolve(self) -> bool {
        self.dynamic_rendering && (self.depth_resolve_modes != 0 || self.stencil_resolve_modes != 0)
    }
}

pub struct DeviceData {
    pub next: Arc<DeviceNext>,
    pub instance: InstanceNext,
    pub physical_device: vk::PhysicalDevice,
    pub features: DeviceFeatures,
    pub ash: Arc<ash::Device>,
    pub sync: Arc<crate::layer::timelines::DeviceSync>,
    pub index: u32,
    pub info: DeviceInfo,
    pub has_swapchain: bool,
}

pub struct QueueData {
    pub next: Arc<DeviceNext>,
    pub info: QueueInfo,
    pub device: usize,
    pub sync: Option<Arc<crate::layer::timelines::QueueSync>>,
}
pub struct CommandBufferData {
    pub id: ObjectId,
    pub recording: u32,
    pub level: u32,
    pub pool: usize,
    pub descriptor_buffers: Vec<godray_model::vulkan::DescriptorBufferBinding>,
    pub entry: Option<Arc<Mutex<RecordingBuffer>>>,
    pub next: Arc<DeviceNext>,
    pub epoch: Arc<CommandBufferEpoch>,
}

#[derive(Default)]
pub struct DescriptorSetState {
    pub bindings: Arc<Vec<DescriptorBindingContent>>,
    pub generation: u32,
    pub pool: usize,
}

#[derive(Clone, Debug)]
pub struct DescriptorWrite {
    pub size: u64,
    pub kind: DescriptorKind,
    pub content: DescriptorContent,
    pub bytes: Vec<u8>,
}

#[derive(Clone)]
pub struct DescriptorBufferSetResolve {
    pub bindings: Vec<DescriptorBindingContent>,
    pub counts: DescriptorCounts,
    pub missing: usize,
}

type DescriptorResolveKey = (ObjectId, u64, ObjectId);
type DescriptorResolveValue = (u64, Result<DescriptorBufferSetResolve, String>);

fn descriptor_resolve_cache()
-> &'static RwLock<HashMap<DescriptorResolveKey, DescriptorResolveValue>> {
    static CACHE: OnceLock<RwLock<HashMap<DescriptorResolveKey, DescriptorResolveValue>>> =
        OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

pub fn clear_descriptor_resolve_cache() {
    descriptor_resolve_cache()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
}

pub fn resolve_descriptor_buffer_cached(
    buffer: ObjectId,
    offset: u64,
    layout: ObjectId,
) -> Result<DescriptorBufferSetResolve, String> {
    let generation = descriptor_write_generation();
    let key = (buffer, offset, layout);
    let hit = {
        let cache = descriptor_resolve_cache()
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache
            .get(&key)
            .filter(|(cached_generation, _)| *cached_generation == generation)
            .map(|(_, resolved)| resolved.clone())
    };
    if let Some(resolved) = hit {
        return resolved;
    }
    let resolved = resolve_descriptor_buffer_set_shared(buffer, offset, layout);
    descriptor_resolve_cache()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, (generation, resolved.clone()));
    resolved
}

#[derive(Clone, Copy)]
pub struct BindingCapacity {
    pub binding: u32,
    pub count: u32,
    pub inline: bool,
}

fn consecutive_targets(
    capacity: &[BindingCapacity],
    binding: u32,
    array_element: u32,
    count: usize,
) -> Vec<(u32, u32)> {
    let Some(position) = capacity.iter().position(|entry| entry.binding == binding) else {
        return Vec::new();
    };
    let inline = capacity[position].inline;
    let mut remaining = count as u64;
    let mut targets = Vec::with_capacity(count);
    let mut start = u64::from(array_element);
    for entry in &capacity[position..] {
        if remaining == 0 {
            break;
        }
        let available = u64::from(entry.count);
        if start >= available {
            start = 0;
            if inline {
                return Vec::new();
            }
            continue;
        }
        let take = remaining.min(available - start);
        for offset in 0..take {
            targets.push((
                entry.binding,
                u32::try_from(start + offset).unwrap_or(u32::MAX),
            ));
        }
        remaining -= take;
        start = 0;
    }
    targets
}

#[derive(Clone, Copy, Debug)]
pub struct UpdateTemplateEntry {
    pub binding: u32,
    pub array_element: u32,
    pub descriptor_type: u32,
    pub offset: u64,
    pub stride: u64,
    pub count: u32,
}

#[derive(Clone, Debug)]
pub struct UpdateTemplateData {
    pub bind_point: u32,
    pub entries: Vec<UpdateTemplateEntry>,
}

#[derive(Clone)]
pub struct PhysicalDeviceData {
    pub index: u32,
    pub name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub driver_version: u32,
    pub device_type: u32,
    pub api_version: u32,
    pub driver_name: String,
    pub driver_info: String,
    pub memory_heaps: Vec<MemoryHeap>,
    pub memory_types: Vec<MemoryType>,
    pub queue_families: Vec<QueueFamilyInfo>,
    pub query_period: f32,
    pub query_valid_bits: u32,
    pub noncoherent_atom: u64,
    pub device_uuid: [u8; 16],
    pub driver_uuid: [u8; 16],
    pub depth_resolve_modes: u32,
    pub stencil_resolve_modes: u32,
    pub resolve_modes_known: bool,
    pub driver_state_captured: bool,
    pub push_constant_bank: Option<godray_model::vulkan::PushConstantBankProperties>,
    pub pipeline_binary: Option<godray_model::vulkan::PipelineBinaryProperties>,
    pub shader_instrumentation: Option<godray_model::vulkan::ShaderInstrumentationProperties>,
    pub shader_instrumentation_metrics: Vec<godray_model::vulkan::ShaderInstrumentationMetric>,
    pub external_compute_queue: Option<godray_model::vulkan::ExternalComputeQueueProperties>,
    pub shader_tile_image: Option<godray_model::vulkan::ShaderTileImageProperties>,
    pub ray_tracing_invocation_reorder:
        Option<godray_model::vulkan::RayTracingInvocationReorderProperties>,
    pub shader_split_barrier: Option<godray_model::vulkan::ShaderSplitBarrierProperties>,
    pub shader_abort: Option<godray_model::vulkan::ShaderAbortProperties>,
    pub ycbcr_image_mipmap_formats: Vec<godray_model::vulkan::YcbcrImageMipmapFormat>,
    pub ycbcr_image_mipmaps: Option<godray_model::vulkan::YcbcrImageMipmapsFeature>,
}

impl PhysicalDeviceData {
    fn new(index: u32) -> Self {
        Self {
            index,
            name: String::new(),
            vendor_id: 0,
            device_id: 0,
            driver_version: 0,
            device_type: 0,
            api_version: 0,
            driver_name: String::new(),
            driver_info: String::new(),
            memory_heaps: Vec::new(),
            memory_types: Vec::new(),
            queue_families: Vec::new(),
            query_period: 0.0,
            query_valid_bits: 0,
            noncoherent_atom: 1,
            device_uuid: [0; 16],
            driver_uuid: [0; 16],
            depth_resolve_modes: 0,
            stencil_resolve_modes: 0,
            resolve_modes_known: false,
            driver_state_captured: false,
            push_constant_bank: None,
            pipeline_binary: None,
            shader_instrumentation: None,
            shader_instrumentation_metrics: Vec::new(),
            external_compute_queue: None,
            shader_tile_image: None,
            ray_tracing_invocation_reorder: None,
            shader_split_barrier: None,
            shader_abort: None,
            ycbcr_image_mipmap_formats: Vec::new(),
            ycbcr_image_mipmaps: None,
        }
    }

    fn snapshot(&self) -> PhysicalDeviceInfo {
        PhysicalDeviceInfo {
            index: self.index,
            name: self.name.clone(),
            vendor_id: self.vendor_id,
            device_id: self.device_id,
            driver_version: self.driver_version,
            device_type: self.device_type,
            api_version: self.api_version,
            driver_name: self.driver_name.clone(),
            driver_info: self.driver_info.clone(),
            memory_heaps: self.memory_heaps.clone(),
            memory_types: self.memory_types.clone(),
            queue_families: self.queue_families.clone(),
            noncoherent_atom: self.noncoherent_atom,
            timestamp_period: self.query_period,
            device_uuid: self.device_uuid,
            driver_uuid: self.driver_uuid,
            push_constant_bank: self.push_constant_bank,
            pipeline_binary: self.pipeline_binary,
            shader_instrumentation: self.shader_instrumentation,
            shader_instrumentation_metrics: self.shader_instrumentation_metrics.clone(),
            external_compute_queue: self.external_compute_queue,
            shader_tile_image: self.shader_tile_image,
            ray_tracing_invocation_reorder: self.ray_tracing_invocation_reorder,
            shader_split_barrier: self.shader_split_barrier,
            shader_abort: self.shader_abort,
            ycbcr_image_mipmap_formats: self.ycbcr_image_mipmap_formats.clone(),
            ycbcr_image_mipmaps: self.ycbcr_image_mipmaps,
        }
    }
}

pub fn record_ycbcr_image_mipmap_format(
    physical_device: vk::PhysicalDevice,
    entry: godray_model::vulkan::YcbcrImageMipmapFormat,
) {
    update_physical_device_shared(physical_device, |data| {
        let key = |candidate: &godray_model::vulkan::YcbcrImageMipmapFormat| {
            (
                candidate.format,
                candidate.image_type,
                candidate.tiling,
                candidate.usage,
                candidate.flags,
                candidate.pnext.clone(),
            )
        };
        if let Some(existing) = data
            .ycbcr_image_mipmap_formats
            .iter_mut()
            .find(|candidate| key(candidate) == key(&entry))
        {
            if *existing == entry {
                return false;
            }
            *existing = entry;
            return true;
        }
        data.ycbcr_image_mipmap_formats.push(entry);
        true
    });
}

pub fn record_ycbcr_image_mipmaps_feature(
    physical_device: vk::PhysicalDevice,
    feature: Option<godray_model::vulkan::YcbcrImageMipmapsFeature>,
) {
    update_physical_device_shared(physical_device, |data| {
        if data.ycbcr_image_mipmaps == feature {
            return false;
        }
        data.ycbcr_image_mipmaps = feature;
        true
    });
}

pub fn record_shader_instrumentation_metrics(
    physical_device: vk::PhysicalDevice,
    metrics: Vec<godray_model::vulkan::ShaderInstrumentationMetric>,
) {
    if metrics.is_empty() {
        return;
    }
    update_physical_device_shared(physical_device, |data| {
        if data.shader_instrumentation_metrics == metrics {
            return false;
        }
        data.shader_instrumentation_metrics = metrics;
        true
    });
}

#[derive(Clone, Copy, Debug)]
pub struct AttachmentLayouts {
    pub color: u32,
    pub stencil: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct SwapchainTemplate {
    pub format: u32,
    pub extent: [u32; 2],
    pub usage: u32,
    pub readable: bool,
    pub array_layers: u32,
    pub flags: u32,
    pub compression: Option<godray_model::vulkan::ImageCompressionControl>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ownership {
    Unused,
    Shared,
    Exclusive {
        family: u32,
        queue: Option<usize>,
        released_from: Option<u32>,
    },
}

impl Ownership {
    pub fn of(sharing_mode: vk::SharingMode) -> Self {
        match sharing_mode {
            vk::SharingMode::CONCURRENT => Self::Shared,
            _ => Self::Unused,
        }
    }

    pub fn queue(self) -> Option<usize> {
        match self {
            Self::Exclusive { queue, .. } => queue,
            Self::Unused | Self::Shared => None,
        }
    }

    pub fn owner_family(self) -> Option<u32> {
        match self {
            Self::Exclusive {
                family,
                released_from,
                ..
            } => Some(released_from.unwrap_or(family)),
            Self::Unused | Self::Shared => None,
        }
    }

    pub fn claimed(self, family: u32, queue: usize) -> Self {
        if self == Self::Shared {
            return self;
        }
        Self::Exclusive {
            family,
            queue: Some(queue),
            released_from: None,
        }
    }

    pub fn released(self, family: u32, from: u32, queue: usize) -> Self {
        if self == Self::Shared {
            return self;
        }
        Self::Exclusive {
            family,
            queue: Some(queue),
            released_from: Some(from),
        }
    }

    pub fn acquired(self, family: u32, queue: usize) -> Self {
        if self == Self::Shared {
            return self;
        }
        Self::Exclusive {
            family,
            queue: Some(queue),
            released_from: None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum ResourceEntry {
    Buffer {
        device: usize,
        size: u64,
        sparse: bool,
        readable: bool,
        owner: Ownership,
    },
    Image {
        device: usize,
        format: u32,
        pixel_format: Option<PixelFormat>,
        extent: [u32; 3],
        mip_levels: u32,
        array_layers: u32,
        samples: u32,
        usage: u32,
        linear: bool,
        sparse: bool,
        layouts: SubresourceLayouts,
        swapchain: bool,
        readable: bool,
        sampled: bool,
        mutable: bool,
        owner: Ownership,
        android: Option<crate::layer::android::AndroidImport>,
        sampled_migration: Option<u64>,
    },
    View {
        image: ObjectId,
    },
    BufferView {
        buffer: ObjectId,
    },
    Pool {
        device: usize,
    },
    Other,
}

impl ResourceEntry {
    pub fn device(&self) -> Option<usize> {
        match self {
            Self::Buffer { device, .. } | Self::Image { device, .. } | Self::Pool { device } => {
                Some(*device)
            }
            Self::View { .. } | Self::BufferView { .. } | Self::Other => None,
        }
    }

    pub fn sparse(&self) -> bool {
        matches!(
            self,
            Self::Buffer { sparse: true, .. } | Self::Image { sparse: true, .. }
        )
    }

    pub fn pool(&self) -> Option<usize> {
        match self {
            Self::Pool { device } => Some(*device),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MemoryObject {
    pub handle: usize,
    pub device: usize,
    pub size: u64,
    pub memory_type_index: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct MemoryOwner {
    pub resource: ObjectId,
}

#[derive(Clone, Copy, Debug)]
pub struct SparseBindEntry {
    pub memory: Option<ObjectId>,
    pub memory_offset: u64,
    pub resource_offset: u64,
    pub size: u64,
    pub texel: Option<SparseTexelBind>,
}

#[derive(Clone, Copy, Debug)]
pub struct SparseTexelBind {
    pub aspect: u32,
    pub mip_level: u32,
    pub array_layer: u32,
    pub offset: [i32; 3],
    pub extent: [u32; 3],
    pub metadata: bool,
}

impl SparseBindEntry {
    pub fn memory(
        memory: Option<ObjectId>,
        memory_offset: u64,
        resource_offset: u64,
        size: u64,
    ) -> Self {
        Self {
            memory,
            memory_offset,
            resource_offset,
            size,
            texel: None,
        }
    }

    pub fn texel(
        memory: Option<ObjectId>,
        memory_offset: u64,
        bind: godray_model::vulkan::SparseImageBind,
    ) -> Self {
        Self {
            memory,
            memory_offset,
            resource_offset: 0,
            size: 0,
            texel: Some(SparseTexelBind {
                aspect: bind.aspect,
                mip_level: bind.mip_level,
                array_layer: bind.array_layer,
                offset: bind.offset,
                extent: bind.extent,
                metadata: bind.metadata,
            }),
        }
    }
}

pub struct PendingObject {
    pub device: Option<u32>,
    pub name: String,
    pub object: Object,
    pub written: bool,
    pub stack: u32,
}

#[derive(Default)]
pub struct ObjectGraph {
    pub references: HashMap<ObjectId, Vec<ObjectId>>,
    pub history: HashMap<ObjectId, Vec<ObjectId>>,
    pub referrers: HashMap<ObjectId, usize>,
    pub retired: HashMap<ObjectId, PendingObject>,
}

#[derive(Clone)]
pub enum RecordingUpdate {
    Layout {
        image: ObjectId,
        range: godray_model::vulkan::SubresourceRange,
        layout: u32,
    },
    Transfer {
        resource: ObjectId,
        source: Option<u32>,
        destination: Option<u32>,
    },
    Execute {
        recording: u32,
    },
}

#[derive(Clone)]
pub enum ColorState {
    Absent,
    Views(Vec<ObjectId>),
    RenderPass { render_pass: ObjectId, subpass: u32 },
    InheritedFormats(Vec<u32>),
}

pub struct JournalVec<T> {
    sealed: Vec<Arc<Vec<T>>>,
    open: Vec<T>,
}

impl<T> Default for JournalVec<T> {
    fn default() -> Self {
        Self {
            sealed: Vec::new(),
            open: Vec::new(),
        }
    }
}

impl<T> JournalVec<T> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, value: T) {
        self.open.push(value);
    }

    pub fn insert(&mut self, value: T) {
        self.open.push(value);
    }
}

impl<T> Extend<T> for JournalVec<T> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) {
        self.open.extend(iter);
    }
}

impl<T: Clone> JournalVec<T> {
    fn seal(&mut self) -> JournalSnapshot<T> {
        if !self.open.is_empty() {
            self.sealed.push(Arc::new(std::mem::take(&mut self.open)));
        }
        if self.sealed.len() > 64 {
            let total: usize = self.sealed.iter().map(|chunk| chunk.len()).sum();
            let mut merged = Vec::with_capacity(total);
            for chunk in self.sealed.drain(..) {
                merged.extend_from_slice(&chunk);
            }
            self.sealed.push(Arc::new(merged));
        }
        JournalSnapshot {
            chunks: Arc::new(self.sealed.clone()),
            total: self.sealed.iter().map(|chunk| chunk.len()).sum(),
        }
    }
}

#[derive(Clone)]
pub struct JournalSnapshot<T> {
    chunks: Arc<Vec<Arc<Vec<T>>>>,
    total: usize,
}

impl<T> JournalSnapshot<T> {
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.chunks.iter().flat_map(|chunk| chunk.iter())
    }

    pub fn is_empty(&self) -> bool {
        self.total == 0
    }

    pub fn len(&self) -> usize {
        self.total
    }
}

enum QueryEvent {
    Note(ObjectId, Vec<u32>),
    Reset(ObjectId, u32, u32),
}

#[derive(Default)]
pub struct QueryJournal {
    pending: Vec<QueryEvent>,
}

impl QueryJournal {
    pub fn note(&mut self, pool: ObjectId, indices: impl IntoIterator<Item = u32>) {
        self.pending
            .push(QueryEvent::Note(pool, indices.into_iter().collect()));
    }

    pub fn reset(&mut self, pool: ObjectId, first: u32, count: u32) {
        self.pending.push(QueryEvent::Reset(pool, first, count));
    }
}

pub const DGC_TOKEN_BIND: u8 = 0;
pub const DGC_TOKEN_COUNT: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DgcTokenRange {
    pub stream: godray_core::ObjectId,
    pub base: u64,
    pub stride: u64,
    pub sequences: u32,
    pub token_offset: u32,
    pub count_buffer: godray_core::ObjectId,
    pub count_offset: u64,
    pub index_buffer: godray_core::ObjectId,
    pub index_offset: u64,
    pub kind: u8,
}

pub struct RecordingScan {
    pub generation: u32,
    pub resources: JournalSnapshot<ObjectId>,
    pub updates: JournalSnapshot<RecordingUpdate>,
    pub children: JournalSnapshot<u32>,
    pub descriptor_sets: JournalSnapshot<ObjectId>,
    pub descriptor_buffers: JournalSnapshot<(ObjectId, u64, ObjectId)>,
    pub pushed_descriptors: JournalSnapshot<DescriptorBindingContent>,
    pub storage_targets: JournalSnapshot<ObjectId>,
    pub queries: Arc<BTreeMap<ObjectId, BTreeSet<u32>>>,
    pub indirect2: JournalSnapshot<(u32, godray_model::vulkan::BufferSlice)>,
    pub range_arrays: JournalSnapshot<(godray_core::ObjectId, u64, u64)>,
    pub instance_pointers: JournalSnapshot<(godray_core::ObjectId, u64, u64)>,
    pub dgc_tokens: JournalSnapshot<DgcTokenRange>,
    pub memory_indirect: JournalSnapshot<MemoryIndirectRequest>,
    pub structured_indirect: JournalSnapshot<StructuredIndirectRequest>,
    pub transfer_writes: JournalSnapshot<WriteNote>,
    pub shader_writes: bool,
    pub conservative_shader_writes: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct MemoryIndirectRequest {
    pub ordinal: u32,
    pub kind: u8,
    pub commands: godray_model::vulkan::BufferSlice,
    pub count: Option<godray_model::vulkan::BufferSlice>,
    pub copy_count: u32,
    pub commands_size: u64,
    pub stride: u64,
    pub max_count: Option<u32>,
}

pub const MEMORY_INDIRECT_COPY_MEMORY: u8 = 0;
pub const MEMORY_INDIRECT_COPY_IMAGE: u8 = 1;
pub const MEMORY_INDIRECT_DECOMPRESS_NV: u8 = 2;
pub const MEMORY_INDIRECT_DECOMPRESS_EXT: u8 = 3;

#[derive(Clone, Debug)]
pub enum StructuredIndirectRequest {
    Cluster {
        ordinal: u32,
        build: ClusterBuild,
    },
    Partitioned {
        ordinal: u32,
        build: PartitionedBuild,
    },
}

impl StructuredIndirectRequest {
    pub const fn ordinal(&self) -> u32 {
        match self {
            Self::Cluster { ordinal, .. } | Self::Partitioned { ordinal, .. } => *ordinal,
        }
    }

    pub const fn is_cluster(&self) -> bool {
        matches!(self, Self::Cluster { .. })
    }
}

#[derive(Clone, Copy, Debug)]
pub enum WriteNote {
    Bytes {
        resource: ObjectId,
        start: u64,
        end: u64,
    },
    ImageCells {
        resource: ObjectId,
        range: godray_model::vulkan::SubresourceRange,
    },
}

impl WriteNote {
    pub fn bytes(resource: ObjectId, start: u64, end: u64) -> Self {
        Self::Bytes {
            resource,
            start,
            end,
        }
    }

    pub fn image(resource: ObjectId, range: godray_model::vulkan::SubresourceRange) -> Self {
        Self::ImageCells { resource, range }
    }

    pub fn whole_image(resource: ObjectId) -> Self {
        Self::ImageCells {
            resource,
            range: godray_model::vulkan::SubresourceRange {
                aspect: u32::MAX,
                base_mip_level: 0,
                level_count: godray_model::vulkan::layout::REMAINING_MIP_LEVELS,
                base_array_layer: 0,
                layer_count: godray_model::vulkan::layout::REMAINING_ARRAY_LAYERS,
            },
        }
    }

    pub fn resource(&self) -> ObjectId {
        match *self {
            Self::Bytes { resource, .. } | Self::ImageCells { resource, .. } => resource,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoundDescriptorSet {
    Classic(ObjectId),
    DescriptorBuffer {
        buffer: ObjectId,
        offset: u64,
        layout: ObjectId,
    },
}

pub struct RecordingState {
    pub updates: JournalVec<RecordingUpdate>,
    pub resources: JournalVec<ObjectId>,
    pub passes: Vec<(ObjectId, ObjectId, Vec<ObjectId>)>,
    pub colors: ColorState,
    pub children: JournalVec<u32>,
    pub descriptor_sets: JournalVec<ObjectId>,
    pub descriptor_buffers: JournalVec<(ObjectId, u64, ObjectId)>,
    pub pushed_descriptors: JournalVec<DescriptorBindingContent>,
    pub storage_targets: JournalVec<ObjectId>,
    pub queries: QueryJournal,
    pub indirect2: JournalVec<(u32, godray_model::vulkan::BufferSlice)>,
    pub range_arrays: JournalVec<(godray_core::ObjectId, u64, u64)>,
    pub instance_pointers: JournalVec<(godray_core::ObjectId, u64, u64)>,
    pub dgc_tokens: JournalVec<DgcTokenRange>,
    pub memory_indirect: JournalVec<MemoryIndirectRequest>,
    pub structured_indirect: JournalVec<StructuredIndirectRequest>,
    pub transfer_writes: JournalVec<WriteNote>,
    pub shader_writes: bool,
    pub conservative_shader_writes: bool,
    pub bound_pipelines: BTreeMap<u32, ObjectId>,
    pub bound_descriptor_sets: BTreeMap<(u32, u32), BoundDescriptorSet>,
    pub pushed_descriptor_sets:
        BTreeMap<(u32, u32), BTreeMap<(u32, u32), DescriptorBindingContent>>,
    pub bound_shader_objects: BTreeMap<u32, ObjectId>,
    pub resource_heap: Option<BoundHeap>,
    pub sampler_heap: Option<BoundHeap>,
    pub commands: u32,
}

impl RecordingState {
    pub fn new(colors: ColorState) -> Self {
        Self {
            updates: JournalVec::new(),
            resources: JournalVec::new(),
            passes: Vec::new(),
            colors,
            children: JournalVec::new(),
            descriptor_sets: JournalVec::new(),
            descriptor_buffers: JournalVec::new(),
            pushed_descriptors: JournalVec::new(),
            storage_targets: JournalVec::new(),
            queries: QueryJournal::default(),
            indirect2: JournalVec::new(),
            range_arrays: JournalVec::new(),
            instance_pointers: JournalVec::new(),
            dgc_tokens: JournalVec::new(),
            memory_indirect: JournalVec::new(),
            structured_indirect: JournalVec::new(),
            transfer_writes: JournalVec::new(),
            shader_writes: false,
            conservative_shader_writes: false,
            bound_pipelines: BTreeMap::new(),
            bound_descriptor_sets: BTreeMap::new(),
            pushed_descriptor_sets: BTreeMap::new(),
            bound_shader_objects: BTreeMap::new(),
            resource_heap: None,
            sampler_heap: None,
            commands: 0,
        }
    }

    pub fn bind_resource_heap(&mut self, buffer: ObjectId, offset: u64, size: u64) {
        self.resource_heap = Some(BoundHeap {
            buffer,
            offset,
            size,
        });
    }

    pub fn bind_sampler_heap(&mut self, buffer: ObjectId, offset: u64, size: u64) {
        self.sampler_heap = Some(BoundHeap {
            buffer,
            offset,
            size,
        });
    }

    pub fn use_resource(&mut self, resource: ObjectId) {
        self.resources.push(resource);
    }

    pub fn bind_pipeline(&mut self, bind_point: u32, pipeline: ObjectId) {
        if pipeline.is_none() {
            self.bound_pipelines.remove(&bind_point);
        } else {
            self.bound_pipelines.insert(bind_point, pipeline);
            self.resources.push(pipeline);
        }
    }

    pub fn bind_descriptor_sets(&mut self, bind_point: u32, first_set: u32, sets: &[ObjectId]) {
        for (index, set) in sets.iter().enumerate() {
            let Some(slot) = first_set.checked_add(index as u32) else {
                self.conservative_shader_writes = true;
                continue;
            };
            self.pushed_descriptor_sets.remove(&(bind_point, slot));
            if set.is_none() {
                self.bound_descriptor_sets.remove(&(bind_point, slot));
            } else {
                self.bound_descriptor_sets
                    .insert((bind_point, slot), BoundDescriptorSet::Classic(*set));
                self.resources.push(*set);
            }
        }
    }

    pub fn bind_descriptor_buffer_set(
        &mut self,
        bind_point: u32,
        set: &godray_model::vulkan::DescriptorBufferSet,
    ) {
        self.pushed_descriptor_sets.remove(&(bind_point, set.set));
        if set.buffer.is_none() {
            self.bound_descriptor_sets.remove(&(bind_point, set.set));
            return;
        }
        self.bound_descriptor_sets.insert(
            (bind_point, set.set),
            BoundDescriptorSet::DescriptorBuffer {
                buffer: set.buffer,
                offset: set.offset,
                layout: set.layout,
            },
        );
        self.resources.push(set.layout);
    }

    pub fn bind_embedded_samplers(&mut self, bind_point: u32, set: u32) {
        self.pushed_descriptor_sets.remove(&(bind_point, set));
        self.bound_descriptor_sets.remove(&(bind_point, set));
    }

    pub fn push_descriptor_bindings(
        &mut self,
        bind_point: u32,
        set: u32,
        bindings: &[DescriptorBindingContent],
    ) {
        let slot = self
            .pushed_descriptor_sets
            .entry((bind_point, set))
            .or_default();
        for binding in bindings {
            slot.insert((binding.binding, binding.array_index), binding.clone());
        }
        for binding in bindings {
            self.pushed_descriptors.push(binding.clone());
        }
    }

    pub fn bind_shader_objects(&mut self, stages: &[u32], shaders: &[ObjectId]) {
        for (stage, shader) in stages.iter().zip(shaders.iter()) {
            if shader.is_none() {
                self.bound_shader_objects.remove(stage);
            } else {
                self.bound_shader_objects.insert(*stage, *shader);
                self.resources.push(*shader);
            }
        }
    }

    pub fn note_conservative_shader_writes(&mut self) {
        self.shader_writes = true;
        self.conservative_shader_writes = true;
    }

    fn resolve_bound_set(
        &self,
        bind_point: u32,
        set: u32,
        target: &BoundDescriptorSet,
    ) -> Option<Vec<DescriptorBindingContent>> {
        let base = match target {
            BoundDescriptorSet::Classic(set_id) => descriptor_bindings(*set_id)?.to_vec(),
            BoundDescriptorSet::DescriptorBuffer {
                buffer,
                offset,
                layout,
            } => {
                crate::layer::state::resolve_descriptor_buffer_cached(*buffer, *offset, *layout)
                    .ok()?
                    .bindings
            }
        };
        let pushed = self.pushed_descriptor_sets.get(&(bind_point, set));
        Some(crate::layer::shaderaccess::overlay_pushed(&base, pushed))
    }

    pub fn note_shader_writes(&mut self, bind_point: u32) {
        self.shader_writes = true;
        let mut writable = BTreeSet::new();
        let mut heap_kinds = BTreeSet::new();
        let mut known = false;
        let mut conservative = false;
        if let Some(pipeline) = self.bound_pipelines.get(&bind_point).copied() {
            known = true;
            match crate::layer::shaderaccess::pipeline_writable(pipeline) {
                Some(targets) => {
                    writable.extend(targets.bindings.iter().copied());
                    heap_kinds.extend(targets.heap.iter().copied());
                }
                None => conservative = true,
            }
        }
        for (stage, module) in self.bound_shader_objects.clone() {
            if !crate::layer::shaderaccess::stage_matches_bind_point(bind_point, stage) {
                continue;
            }
            known = true;
            match crate::layer::shaderaccess::module_writable(module) {
                Some(targets) => {
                    writable.extend(targets.bindings.iter().copied());
                    heap_kinds.extend(targets.heap.iter().copied());
                }
                None => conservative = true,
            }
        }
        if !known {
            conservative = true;
        }
        let mut targets = Vec::new();
        if let Some(heap) = self.resource_heap {
            if conservative {
                let kinds = [
                    crate::layer::shaderaccess::HeapWriteKind::Buffer,
                    crate::layer::shaderaccess::HeapWriteKind::Image,
                ];
                collect_heap_targets(heap, &kinds, &mut targets);
            } else if !heap_kinds.is_empty() {
                let kinds: Vec<_> = heap_kinds.into_iter().collect();
                collect_heap_targets(heap, &kinds, &mut targets);
            }
        }
        if conservative {
            self.conservative_shader_writes = true;
            self.storage_targets.extend(targets);
            return;
        }
        if !writable.is_empty() {
            let writable: Vec<_> = writable.into_iter().collect();
            let slots: BTreeSet<(u32, u32)> = self
                .bound_descriptor_sets
                .keys()
                .chain(self.pushed_descriptor_sets.keys())
                .filter(|(point, _)| *point == bind_point)
                .copied()
                .collect();
            for (_, set) in slots {
                let Some(bound) = self.bound_descriptor_sets.get(&(bind_point, set)).copied()
                else {
                    let Some(pushed) = self.pushed_descriptor_sets.get(&(bind_point, set)) else {
                        continue;
                    };
                    let merged = crate::layer::shaderaccess::overlay_pushed(&[], Some(pushed));
                    crate::layer::shaderaccess::collect_targets(
                        &merged,
                        &writable,
                        set,
                        &mut targets,
                    );
                    continue;
                };
                let Some(bindings) = self.resolve_bound_set(bind_point, set, &bound) else {
                    self.conservative_shader_writes = true;
                    self.storage_targets.extend(targets);
                    return;
                };
                crate::layer::shaderaccess::collect_targets(
                    &bindings,
                    &writable,
                    set,
                    &mut targets,
                );
            }
        }
        self.storage_targets.extend(targets);
    }
}

pub fn collect_heap_targets(
    heap: BoundHeap,
    kinds: &[crate::layer::shaderaccess::HeapWriteKind],
    targets: &mut Vec<ObjectId>,
) {
    let Some((memory, memory_offset, _)) = binding_of(heap.buffer) else {
        return;
    };
    let start = memory_offset.saturating_add(heap.offset);
    let end = start.saturating_add(heap.size);
    tables()
        .host_descriptors
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .collect_targets(memory, start, end, kinds, targets);
}

pub struct RecordingBuffer {
    pub recording: u32,
    pub stream: ChunkSpool,
    pub block: godray_model::CommandBlockEncoder,
    pub sink: crate::layer::blockpipe::BlockSink,
    pub commands: u32,
    pub stack_batch: Vec<u32>,
    pub stack_batch_start: u32,
    pub stack_batches: Vec<(u32, Vec<u32>)>,
    pub state: RecordingState,
    pub submitted: bool,
    pub superseded: bool,
    pub referenced: bool,
    pub scan_cache: Option<Arc<RecordingScan>>,
    pub query_mirror: BTreeMap<ObjectId, BTreeSet<u32>>,
}

impl RecordingBuffer {
    pub fn scan(&mut self) -> Arc<RecordingScan> {
        if let Some(cache) = &self.scan_cache
            && cache.generation == self.commands
        {
            return Arc::clone(cache);
        }
        let queries = if self.state.queries.pending.is_empty() {
            match &self.scan_cache {
                Some(cache) => Arc::clone(&cache.queries),
                None => Arc::new(BTreeMap::new()),
            }
        } else {
            for event in std::mem::take(&mut self.state.queries.pending) {
                match event {
                    QueryEvent::Note(pool, indices) => {
                        self.query_mirror.entry(pool).or_default().extend(indices);
                    }
                    QueryEvent::Reset(pool, first, count) => {
                        if let Some(indices) = self.query_mirror.get_mut(&pool) {
                            let end = first.saturating_add(count);
                            indices.retain(|index| *index < first || *index >= end);
                        }
                    }
                }
            }
            Arc::new(self.query_mirror.clone())
        };
        let scan = Arc::new(RecordingScan {
            generation: self.commands,
            resources: self.state.resources.seal(),
            updates: self.state.updates.seal(),
            children: self.state.children.seal(),
            descriptor_sets: self.state.descriptor_sets.seal(),
            descriptor_buffers: self.state.descriptor_buffers.seal(),
            pushed_descriptors: self.state.pushed_descriptors.seal(),
            storage_targets: self.state.storage_targets.seal(),
            queries,
            indirect2: self.state.indirect2.seal(),
            range_arrays: self.state.range_arrays.seal(),
            instance_pointers: self.state.instance_pointers.seal(),
            dgc_tokens: self.state.dgc_tokens.seal(),
            memory_indirect: self.state.memory_indirect.seal(),
            structured_indirect: self.state.structured_indirect.seal(),
            transfer_writes: self.state.transfer_writes.seal(),
            shader_writes: self.state.shader_writes,
            conservative_shader_writes: self.state.conservative_shader_writes,
        });
        self.scan_cache = Some(Arc::clone(&scan));
        scan
    }

    pub fn emit<R>(&mut self, write: impl FnOnce(&mut RecordingState, &mut Writer) -> R) -> R {
        if self.block.commands() > 0
            && self.block.bytes() >= godray_model::COMMAND_BLOCK_TARGET_BYTES
        {
            self.seal();
        }
        self.state.commands = self.commands;
        if tables().capturing() {
            let stack = tables().capture_stack();
            if self.stack_batch.is_empty() {
                self.stack_batch_start = self.commands;
            }
            self.stack_batch.push(stack);
            if self.stack_batch.len() >= STACK_BATCH_COMMANDS {
                self.flush_stacks();
            }
        }
        let state = &mut self.state;
        let result = self.block.emit(|writer| write(state, writer));
        self.commands = self.commands.saturating_add(1);
        result
    }

    pub fn flush_stacks(&mut self) {
        if self.stack_batch.is_empty() {
            return;
        }
        let stacks = std::mem::take(&mut self.stack_batch);
        self.stack_batches.push((self.stack_batch_start, stacks));
    }

    pub fn seal(&mut self) {
        self.flush_stacks();
        self.sink.drain(&mut self.stream);
        if self.block.commands() == 0 {
            return;
        }
        let block = std::mem::replace(
            &mut self.block,
            godray_model::CommandBlockEncoder::with_capacity(
                self.recording,
                godray_model::COMMAND_BLOCK_TARGET_BYTES,
            ),
        );
        let payload = block.finish();
        self.sink.submit(
            godray_format::ids::COMMAND,
            godray_format::Category::Command,
            payload,
        );
    }

    pub fn flush_blocks(&mut self) {
        self.sink.flush(&mut self.stream);
    }
}

#[derive(Default, Clone, Copy)]
pub struct FxHasher {
    hash: u64,
}

impl FxHasher {
    const SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;

    fn add(&mut self, word: u64) {
        self.hash = (self.hash.rotate_left(5) ^ word).wrapping_mul(Self::SEED);
    }
}

impl std::hash::Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.add(u64::from_le_bytes(word));
        }
    }

    fn finish(&self) -> u64 {
        self.hash
    }
}

#[derive(Default, Clone, Copy)]
pub struct FxBuildHasher;

impl std::hash::BuildHasher for FxBuildHasher {
    type Hasher = FxHasher;

    fn build_hasher(&self) -> FxHasher {
        FxHasher::default()
    }
}

pub const HANDLE_SHARDS: usize = 64;

type HandleMap = HashMap<(ObjectKind, usize), ObjectId, FxBuildHasher>;

pub struct HandleTable {
    shards: [RwLock<HandleMap>; HANDLE_SHARDS],
    handles: RwLock<HashMap<ObjectId, usize, FxBuildHasher>>,
    allocator: Mutex<ObjectAllocator>,
}

impl HandleTable {
    fn new() -> Self {
        Self {
            shards: std::array::from_fn(|_| RwLock::new(HashMap::default())),
            handles: RwLock::new(HashMap::default()),
            allocator: Mutex::new(ObjectAllocator::default()),
        }
    }

    fn shard(kind: ObjectKind, handle: usize) -> usize {
        let mixed = (handle as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ (kind as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
        (mixed >> (64 - HANDLE_SHARDS.trailing_zeros())) as usize
    }

    pub fn id(&self, kind: ObjectKind, handle: usize) -> Option<ObjectId> {
        self.shards[Self::shard(kind, handle)]
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&(kind, handle))
            .copied()
    }

    pub fn contains(&self, kind: ObjectKind, handle: usize) -> bool {
        self.shards[Self::shard(kind, handle)]
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains_key(&(kind, handle))
    }

    pub fn handle(&self, id: ObjectId) -> Option<usize> {
        self.handles
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&id)
            .copied()
    }

    pub fn register(&self, kind: ObjectKind, handle: usize) -> ObjectId {
        let id = self
            .allocator
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .allocate();
        self.shards[Self::shard(kind, handle)]
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert((kind, handle), id);
        self.handles
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(id, handle);
        id
    }

    pub fn unregister(&self, kind: ObjectKind, handle: usize) -> Option<ObjectId> {
        let id = self.shards[Self::shard(kind, handle)]
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&(kind, handle))?;
        self.handles
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&id);
        Some(id)
    }

    pub fn clear(&self) {
        for shard in &self.shards {
            shard
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clear();
        }
        self.handles
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }
}

pub const REFERENCED_SHARDS: usize = 32;

struct ReferencedShard {
    segments: Vec<Box<[std::sync::atomic::AtomicU64; 1024]>>,
}

impl ReferencedShard {
    const BITS: usize = 1024 * 64;

    fn new() -> Self {
        Self {
            segments: Vec::new(),
        }
    }

    fn insert(&self, index: usize) -> bool {
        let segment = index / Self::BITS;
        let Some(bits) = self.segments.get(segment) else {
            return false;
        };
        bits[index % Self::BITS / 64]
            .fetch_or(1u64 << (index % 64), std::sync::atomic::Ordering::Relaxed);
        true
    }

    fn grow(&mut self, index: usize) {
        let segment = index / Self::BITS;
        while self.segments.len() <= segment {
            self.segments.push(Box::new(
                [const { std::sync::atomic::AtomicU64::new(0) }; 1024],
            ));
        }
        self.insert(index);
    }

    fn remove(&mut self, index: usize) {
        let segment = index / Self::BITS;
        if let Some(bits) = self.segments.get(segment) {
            bits[index % Self::BITS / 64].fetch_and(
                !(1u64 << (index % 64)),
                std::sync::atomic::Ordering::Relaxed,
            );
        }
    }

    fn drain(&mut self, shard: usize, referenced: &mut HashSet<ObjectId>) {
        for (segment, bits) in self.segments.iter().enumerate() {
            for (word, value) in bits.iter().enumerate() {
                let value = value.swap(0, std::sync::atomic::Ordering::Relaxed);
                if value == 0 {
                    continue;
                }
                for bit in 0..64 {
                    if value & (1u64 << bit) != 0 {
                        let index = segment * Self::BITS + word * 64 + bit;
                        let raw = index * REFERENCED_SHARDS + shard;
                        referenced.insert(ObjectId::from_raw(raw as u32 + 1));
                    }
                }
            }
        }
        self.segments.clear();
    }
}

pub struct ReferencedSet {
    shards: [RwLock<ReferencedShard>; REFERENCED_SHARDS],
}

impl Default for ReferencedSet {
    fn default() -> Self {
        Self::new()
    }
}

impl ReferencedSet {
    pub fn new() -> Self {
        Self {
            shards: std::array::from_fn(|_| RwLock::new(ReferencedShard::new())),
        }
    }

    fn shard_of(id: ObjectId) -> usize {
        id.index().saturating_sub(1) % REFERENCED_SHARDS
    }

    fn index_of(id: ObjectId) -> usize {
        id.index().saturating_sub(1) / REFERENCED_SHARDS
    }

    pub fn insert(&self, id: ObjectId) {
        if id.is_none() {
            return;
        }
        let index = Self::index_of(id);
        let shard = &self.shards[Self::shard_of(id)];
        if shard
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(index)
        {
            return;
        }
        shard
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .grow(index);
    }

    pub fn remove(&self, id: ObjectId) {
        if id.is_none() {
            return;
        }
        self.shards[Self::shard_of(id)]
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(Self::index_of(id));
    }

    pub fn take(&self) -> HashSet<ObjectId> {
        let mut guards: Vec<_> = self
            .shards
            .iter()
            .map(|shard| {
                shard
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
            })
            .collect();
        let mut referenced = HashSet::new();
        for (shard, guard) in guards.iter_mut().enumerate() {
            guard.drain(shard, &mut referenced);
        }
        referenced
    }

    pub fn clear(&self) {
        for shard in &self.shards {
            shard
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .segments
                .clear();
        }
    }
}

type WriteEntry = ((ObjectId, u64), DescriptorWrite);

pub struct DescriptorWriteTable {
    pub writes: BTreeMap<(ObjectId, u64), DescriptorWrite>,
    pub opaque: BTreeMap<ObjectId, Vec<(u64, u64)>>,
    pub molested: BTreeMap<ObjectId, Vec<(u64, u64)>>,
    pub descriptor_memories: BTreeSet<ObjectId>,
    pub generation: u64,
}

impl DescriptorWriteTable {
    pub(crate) fn opaque_insert(&mut self, memory: ObjectId, start: u64, end: u64) {
        if end <= start {
            return;
        }
        let spans = self.opaque.entry(memory).or_default();
        spans.push((start, end));
        crate::layer::sparse::merge_ranges(spans);
    }

    pub(crate) fn opaque_clip(&mut self, memory: ObjectId, start: u64, end: u64) {
        if end <= start {
            return;
        }
        let Some(spans) = self.opaque.get_mut(&memory) else {
            return;
        };
        let mut clipped: Vec<(u64, u64)> = Vec::with_capacity(spans.len());
        for &(span_start, span_end) in spans.iter() {
            if span_end <= start || span_start >= end {
                clipped.push((span_start, span_end));
                continue;
            }
            if span_start < start {
                clipped.push((span_start, start));
            }
            if span_end > end {
                clipped.push((end, span_end));
            }
        }
        *spans = clipped;
    }

    pub fn opaque_intersects(&self, memory: ObjectId, start: u64, end: u64) -> bool {
        if end <= start {
            return false;
        }
        let Some(spans) = self.opaque.get(&memory) else {
            return false;
        };
        spans
            .iter()
            .any(|&(span_start, span_end)| span_end > start && span_start < end)
    }

    pub(crate) fn molest(&mut self, memory: ObjectId, start: u64, end: u64) {
        if end <= start {
            return;
        }
        let spans = self.molested.entry(memory).or_default();
        spans.push((start, end));
        crate::layer::sparse::merge_ranges(spans);
    }

    pub(crate) fn heal(&mut self, memory: ObjectId, start: u64, end: u64) {
        if end <= start {
            return;
        }
        let Some(spans) = self.molested.get_mut(&memory) else {
            return;
        };
        let mut clipped: Vec<(u64, u64)> = Vec::with_capacity(spans.len());
        for &(span_start, span_end) in spans.iter() {
            if span_end <= start || span_start >= end {
                clipped.push((span_start, span_end));
                continue;
            }
            if span_start < start {
                clipped.push((span_start, start));
            }
            if span_end > end {
                clipped.push((end, span_end));
            }
        }
        *spans = clipped;
    }
}

#[derive(Clone)]
pub struct HostDescriptorRecord {
    pub size: u64,
    pub resource: ResourceDescriptor,
}

#[derive(Clone)]
pub struct HostDescriptorSamplerRecord {
    pub size: u64,
    pub sampler: godray_model::vulkan::Sampler,
}

#[derive(Default)]
pub struct HostDescriptorTable {
    records: BTreeMap<(ObjectId, u64), HostDescriptorRecord>,
    samplers: BTreeMap<(ObjectId, u64), HostDescriptorSamplerRecord>,
    spans: BTreeMap<ObjectId, Vec<(u64, u64)>>,
}

impl HostDescriptorTable {
    pub fn apply(&mut self, write: &HostDescriptorWrite) {
        for range in &write.ranges {
            let start = range.offset;
            let end = range.offset.saturating_add(range.size);
            if end > start {
                let spans = self.spans.entry(range.memory).or_default();
                spans.push((start, end));
                crate::layer::sparse::merge_ranges(spans);
            }
            let stale: Vec<(ObjectId, u64)> = self
                .records
                .range((range.memory, 0)..(range.memory, end))
                .filter(|((memory, offset), record)| {
                    *memory == range.memory
                        && *offset < end
                        && offset.saturating_add(record.size.max(1)) > start
                })
                .map(|(key, _)| *key)
                .collect();
            for key in stale {
                self.records.remove(&key);
            }
            let stale: Vec<(ObjectId, u64)> = self
                .samplers
                .range((range.memory, 0)..(range.memory, end))
                .filter(|((memory, offset), record)| {
                    *memory == range.memory
                        && *offset < end
                        && offset.saturating_add(record.size.max(1)) > start
                })
                .map(|(key, _)| *key)
                .collect();
            for key in stale {
                self.samplers.remove(&key);
            }
        }
        for (resource, range) in write.resources.iter().zip(write.ranges.iter()) {
            self.records.insert(
                (range.memory, range.offset),
                HostDescriptorRecord {
                    size: range.size,
                    resource: resource.clone(),
                },
            );
        }
        for (sampler, range) in write.samplers.iter().zip(write.ranges.iter()) {
            self.samplers.insert(
                (range.memory, range.offset),
                HostDescriptorSamplerRecord {
                    size: range.size,
                    sampler: sampler.clone(),
                },
            );
        }
    }

    pub fn baseline_writes(&self) -> Vec<HostDescriptorWrite> {
        let mut writes = Vec::with_capacity(self.records.len() + self.samplers.len());
        let mut sequence = 0u64;
        for (&(memory, offset), record) in &self.records {
            writes.push(HostDescriptorWrite {
                sequence,
                frame_index: 0,
                resources: vec![record.resource.clone()],
                samplers: Vec::new(),
                ranges: vec![godray_model::vulkan::HostDescriptorRange {
                    memory,
                    offset,
                    size: record.size,
                }],
            });
            sequence = sequence.saturating_add(1);
        }
        for (&(memory, offset), record) in &self.samplers {
            writes.push(HostDescriptorWrite {
                sequence,
                frame_index: 0,
                resources: Vec::new(),
                samplers: vec![record.sampler.clone()],
                ranges: vec![godray_model::vulkan::HostDescriptorRange {
                    memory,
                    offset,
                    size: record.size,
                }],
            });
            sequence = sequence.saturating_add(1);
        }
        writes
    }

    pub fn spans_of(&self, memory: ObjectId) -> Vec<(u64, u64)> {
        self.spans.get(&memory).cloned().unwrap_or_default()
    }

    pub fn remove_memory(&mut self, memory: ObjectId) {
        self.records
            .retain(|(candidate, _), _| *candidate != memory);
        self.samplers
            .retain(|(candidate, _), _| *candidate != memory);
        self.spans.remove(&memory);
    }

    pub fn collect_targets(
        &self,
        memory: ObjectId,
        start: u64,
        end: u64,
        kinds: &[crate::layer::shaderaccess::HeapWriteKind],
        targets: &mut Vec<ObjectId>,
    ) {
        for (&(candidate, offset), record) in self.records.range((memory, 0)..(memory, end)) {
            if candidate != memory {
                continue;
            }
            if offset.saturating_add(record.size.max(1)) <= start {
                continue;
            }
            match &record.resource {
                ResourceDescriptor::Buffer {
                    buffer,
                    descriptor_type,
                    ..
                } => {
                    if buffer.is_none() {
                        continue;
                    }
                    let Some(descriptor) = DescriptorKind::from_vulkan(*descriptor_type) else {
                        continue;
                    };
                    if kinds.iter().any(|kind| kind.matches(descriptor)) {
                        targets.push(*buffer);
                    }
                }
                ResourceDescriptor::Image {
                    image,
                    descriptor_type,
                    ..
                } => {
                    if image.is_none() {
                        continue;
                    }
                    let Some(descriptor) = DescriptorKind::from_vulkan(*descriptor_type) else {
                        continue;
                    };
                    if kinds.iter().any(|kind| kind.matches(descriptor)) {
                        targets.push(*image);
                    }
                }
                ResourceDescriptor::AccelerationStructure { .. }
                | ResourceDescriptor::AccelerationStructureNv { .. }
                | ResourceDescriptor::Tensor { .. } => {}
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoundHeap {
    pub buffer: ObjectId,
    pub offset: u64,
    pub size: u64,
}

#[derive(Default)]
pub struct FrameResources {
    recorded: BTreeSet<ObjectId>,
    host: BTreeSet<ObjectId>,
}

impl FrameResources {
    pub fn insert(&mut self, id: ObjectId) -> bool {
        self.recorded.insert(id)
    }

    pub fn insert_all(&mut self, ids: impl IntoIterator<Item = ObjectId>) {
        self.recorded.extend(ids);
    }

    pub fn insert_host(&mut self, id: ObjectId) {
        self.host.insert(id);
    }

    pub fn drain_host(&mut self) -> BTreeSet<ObjectId> {
        std::mem::take(&mut self.host)
    }

    pub fn contains(&self, id: ObjectId) -> bool {
        self.recorded.contains(&id) || self.host.contains(&id)
    }

    pub fn iter(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.recorded.iter().chain(self.host.iter()).copied()
    }

    pub fn clear(&mut self) {
        self.recorded.clear();
        self.host.clear();
    }
}

#[derive(Default)]
pub struct HostWriteRanges {
    ranges: BTreeMap<ObjectId, crate::layer::dirty::IntervalMap>,
}

impl HostWriteRanges {
    pub fn insert(&mut self, memory: ObjectId, start: u64, end: u64) {
        self.ranges.entry(memory).or_default().insert(start, end);
    }

    pub fn of(&self, memory: ObjectId) -> Vec<(u64, u64)> {
        self.ranges
            .get(&memory)
            .map(|map| map.ranges())
            .unwrap_or_default()
    }

    pub fn intersects(&self, memory: ObjectId, start: u64, end: u64) -> bool {
        self.ranges
            .get(&memory)
            .is_some_and(|map| map.intersects(start, end))
    }

    pub fn remove(&mut self, memory: ObjectId) {
        self.ranges.remove(&memory);
    }
}

#[derive(Default)]
pub struct AddressTable {
    pub buffer_addresses: BTreeMap<u64, usize>,
    pub buffer_address_of_handle: HashMap<usize, u64>,
    pub acceleration_structures: BTreeMap<u64, ObjectId>,
}

#[derive(Default)]
pub struct MemoryMapTable {
    pub memory_maps: HashMap<usize, crate::layer::memory::Mapping>,
    pub memory_map_counts: HashMap<usize, u32>,
    pub mapping_starts: BTreeMap<usize, usize>,
}

#[derive(Default)]
pub struct ExternalSemaphores {
    handles: BTreeMap<(u8, usize), ObjectId>,
    aliases: BTreeMap<ObjectId, ObjectId>,
    unpaired: BTreeSet<ObjectId>,
}

#[derive(Default)]
pub struct BinarySemaphores {
    signaled: BTreeSet<ObjectId>,
    unknown: BTreeSet<ObjectId>,
}

impl BinarySemaphores {
    fn observe(
        &mut self,
        waits: &[godray_model::vulkan::SemaphoreSignal],
        signals: &[godray_model::vulkan::SemaphoreSignal],
    ) {
        for wait in waits {
            if !binary(wait.semaphore) || self.unknown.contains(&wait.semaphore) {
                continue;
            }
            if !self.signaled.remove(&wait.semaphore) {
                self.unknown.insert(wait.semaphore);
            }
        }
        for signal in signals {
            if !binary(signal.semaphore) || self.unknown.contains(&signal.semaphore) {
                continue;
            }
            if !self.signaled.insert(signal.semaphore) {
                self.unknown.insert(signal.semaphore);
            }
        }
    }

    fn acquire(&mut self, semaphore: ObjectId) {
        if !binary(semaphore) || self.unknown.contains(&semaphore) {
            return;
        }
        if !self.signaled.insert(semaphore) {
            self.unknown.insert(semaphore);
        }
    }

    fn unknown(&mut self, semaphore: ObjectId) {
        if !semaphore.is_none() {
            self.signaled.remove(&semaphore);
            self.unknown.insert(semaphore);
        }
    }

    fn forget(&mut self, semaphore: ObjectId) {
        self.signaled.remove(&semaphore);
        self.unknown.remove(&semaphore);
    }

    fn snapshot(&self) -> Vec<ObjectId> {
        self.signaled.iter().copied().collect()
    }
}

fn binary(semaphore: ObjectId) -> bool {
    matches!(
        object_clone_of(semaphore),
        Some(godray_model::vulkan::Object::Semaphore(entry)) if !entry.timeline
    )
}

pub type OpticalFlowBindings = [Option<(ObjectId, u32)>; 9];

pub type DataGraphIdentifierOrigin = (
    godray_model::vulkan::DataGraphPipelineSource,
    Vec<godray_model::vulkan::DataGraphResource>,
);

pub struct Tables {
    pub spool: SpoolTarget,
    request: std::sync::Mutex<Option<CaptureRequest>>,
    request_active: std::sync::atomic::AtomicBool,
    pub capture_phase: std::sync::atomic::AtomicU8,
    pub device_lost_recorded: std::sync::atomic::AtomicBool,
    pub recording_sequence: std::sync::atomic::AtomicU32,
    pub overhead_record_commands: std::sync::atomic::AtomicU64,
    pub overhead_record_nanos: std::sync::atomic::AtomicU64,
    pub copy_bytes: std::sync::atomic::AtomicU64,
    pub copy_bytes_full: std::sync::atomic::AtomicU64,
    pub copy_buffer_bytes: std::sync::atomic::AtomicU64,
    pub copy_buffer_full: std::sync::atomic::AtomicU64,
    pub copy_memory_bytes: std::sync::atomic::AtomicU64,
    pub copy_memory_full: std::sync::atomic::AtomicU64,
    pub copy_image_bytes: std::sync::atomic::AtomicU64,
    pub copy_image_full: std::sync::atomic::AtomicU64,
    pub stitch_bytes: std::sync::atomic::AtomicU64,
    pub overhead_drain_nanos: std::sync::atomic::AtomicU64,
    pub overhead_gate_nanos: std::sync::atomic::AtomicU64,
    pub overhead_join_nanos: std::sync::atomic::AtomicU64,
    pub overhead_finalize_nanos: std::sync::atomic::AtomicU64,
    pub queue_sequence: std::sync::atomic::AtomicU32,
    pub handles: HandleTable,
    pub referenced: ReferencedSet,
    pub pending: RwLock<BTreeMap<ObjectId, PendingObject>>,
    pub object_graph: RwLock<ObjectGraph>,
    pub resources: RwLock<HashMap<ObjectId, ResourceEntry>>,
    pub descriptor_sets: RwLock<BTreeMap<ObjectId, DescriptorSetState>>,
    pub descriptor_writes: RwLock<DescriptorWriteTable>,
    pub host_descriptors: RwLock<HostDescriptorTable>,
    pub framebuffer_images: RwLock<HashMap<ObjectId, Vec<ObjectId>>>,
    pub render_pass_final_layouts: RwLock<HashMap<ObjectId, Vec<AttachmentLayouts>>>,
    pub command_buffers: RwLock<HashMap<usize, CommandBufferData>>,
    pub recordings: RwLock<BTreeMap<u32, Arc<Mutex<RecordingBuffer>>>>,
    pub addresses: RwLock<AddressTable>,
    pub memory_maps: RwLock<MemoryMapTable>,
    pub sparse_binds: RwLock<BTreeMap<ObjectId, Vec<SparseBindEntry>>>,
    pub sparse_images: RwLock<HashMap<ObjectId, godray_model::vulkan::SparseImageMemory>>,
    pub sparse_buffers: RwLock<HashMap<ObjectId, godray_model::vulkan::SparseBufferMemory>>,
    pub memory_objects: RwLock<HashMap<ObjectId, MemoryObject>>,
    pub memory_owners: RwLock<HashMap<ObjectId, Vec<MemoryOwner>>>,
    pub external_semaphores: Mutex<ExternalSemaphores>,
    pub binary_semaphores: Mutex<BinarySemaphores>,
    pub host_write_ranges: RwLock<HostWriteRanges>,
    pub acceleration_builds: RwLock<BTreeMap<ObjectId, Vec<AccelerationStructureBuild>>>,
    pub micromap_builds: RwLock<BTreeMap<ObjectId, Vec<godray_model::vulkan::MicromapBuild>>>,
    pub serialized_host_spans: RwLock<Vec<(usize, u64)>>,
    pub optical_flow_sessions: RwLock<HashMap<ObjectId, OpticalFlowBindings>>,
    pub data_graph_identifiers: RwLock<HashMap<Vec<u8>, DataGraphIdentifierOrigin>>,
    pub update_templates: RwLock<HashMap<usize, UpdateTemplateData>>,
    pub warnings: Mutex<(HashSet<String>, Vec<String>)>,
    pub blockers: Mutex<(HashSet<String>, Vec<String>)>,
    pub pending_diagnostics: Mutex<Vec<godray_model::DiagnosticMessage>>,
    pub diagnostic_frame: std::sync::atomic::AtomicU32,
    pub content: Mutex<Option<Arc<LiveWriter>>>,
    pub object_spools: [Mutex<godray_format::ChunkSpool>; OBJECT_SPOOL_SHARDS],
    pub event_spools: [Mutex<godray_format::ChunkSpool>; OBJECT_SPOOL_SHARDS],
    pub border_colors: Mutex<BTreeMap<(u32, u32), godray_model::vulkan::SamplerCustomBorderColor>>,
    pub swapchains: RwLock<HashMap<usize, (SwapchainTemplate, Vec<ObjectId>)>>,
    pub linear_memory: RwLock<HashMap<ObjectId, Arc<godray_model::vulkan::LinearImageMemory>>>,
    pub format_caches: RwLock<FormatCaches>,
    pub descriptor_sequences: RwLock<HashMap<(ObjectId, u32), u64>>,
    pub registry: RwLock<Registry>,
    pub stacks: Mutex<StackTable>,
    pub blockpipe: crate::layer::blockpipe::BlockPipe,
}

#[derive(Default)]
pub struct StackTable {
    ids: std::collections::HashMap<godray_core::CallStack, u32>,
    raw: std::collections::HashMap<godray_core::StackAddresses, u32>,
    next: u32,
}

pub const OBJECT_SPOOL_SHARDS: usize = 16;
pub const STACK_BATCH_COMMANDS: usize = 4096;

pub const CAPTURE_INACTIVE: u8 = 0;
pub const CAPTURE_ACTIVE: u8 = 1;
pub const CAPTURE_FINISHED: u8 = 2;
pub const CAPTURE_FAULTED: u8 = 3;

#[derive(Default)]
pub struct FormatCaches {
    pub image_format: HashMap<FormatQuery, bool>,
    pub format_properties: HashMap<(usize, i32), vk::FormatProperties>,
}

#[derive(Default)]
pub struct Registry {
    pub instances: HashMap<usize, InstanceData>,
    pub devices: HashMap<usize, DeviceData>,
    pub queues: HashMap<usize, QueueData>,
    pub physical_devices: HashMap<usize, PhysicalDeviceData>,
    pub physical_device_instances: HashMap<usize, vk::Instance>,
    pub device_sequence: u32,
}

impl Tables {
    fn new(spool: SpoolTarget, request: Option<CaptureRequest>) -> Self {
        let active = request.is_some();
        Self::new_with_active(spool, request, active)
    }

    fn armed(spool: SpoolTarget) -> Self {
        Self::new_with_active(spool, None, true)
    }

    fn new_with_active(spool: SpoolTarget, request: Option<CaptureRequest>, active: bool) -> Self {
        let requested = request.is_some();
        let content = request.as_ref().map(|request| {
            Arc::new(LiveWriter::new(
                &request.path,
                GraphicsApi::Vulkan,
                &SectionKind::ALL,
                Some(SectionKind::Contents),
                request.max_bytes,
            ))
        });
        let object_spools =
            std::array::from_fn(|_| Mutex::new(godray_format::ChunkSpool::new(&spool)));
        let event_spools =
            std::array::from_fn(|_| Mutex::new(godray_format::ChunkSpool::new(&spool)));
        Self {
            spool,
            content: Mutex::new(content),
            request: std::sync::Mutex::new(request),
            request_active: std::sync::atomic::AtomicBool::new(requested),
            capture_phase: std::sync::atomic::AtomicU8::new(if active {
                CAPTURE_ACTIVE
            } else {
                CAPTURE_INACTIVE
            }),
            device_lost_recorded: std::sync::atomic::AtomicBool::new(false),
            recording_sequence: std::sync::atomic::AtomicU32::new(0),
            overhead_record_commands: std::sync::atomic::AtomicU64::new(0),
            overhead_record_nanos: std::sync::atomic::AtomicU64::new(0),
            copy_bytes: std::sync::atomic::AtomicU64::new(0),
            copy_bytes_full: std::sync::atomic::AtomicU64::new(0),
            copy_buffer_bytes: std::sync::atomic::AtomicU64::new(0),
            copy_buffer_full: std::sync::atomic::AtomicU64::new(0),
            copy_memory_bytes: std::sync::atomic::AtomicU64::new(0),
            copy_memory_full: std::sync::atomic::AtomicU64::new(0),
            copy_image_bytes: std::sync::atomic::AtomicU64::new(0),
            copy_image_full: std::sync::atomic::AtomicU64::new(0),
            stitch_bytes: std::sync::atomic::AtomicU64::new(0),
            overhead_drain_nanos: std::sync::atomic::AtomicU64::new(0),
            overhead_gate_nanos: std::sync::atomic::AtomicU64::new(0),
            overhead_join_nanos: std::sync::atomic::AtomicU64::new(0),
            overhead_finalize_nanos: std::sync::atomic::AtomicU64::new(0),
            queue_sequence: std::sync::atomic::AtomicU32::new(0),
            handles: HandleTable::new(),
            referenced: ReferencedSet::new(),
            pending: RwLock::new(BTreeMap::new()),
            object_graph: RwLock::new(ObjectGraph::default()),
            resources: RwLock::new(HashMap::new()),
            descriptor_sets: RwLock::new(BTreeMap::new()),
            descriptor_writes: RwLock::new(DescriptorWriteTable {
                writes: BTreeMap::new(),
                opaque: BTreeMap::new(),
                molested: BTreeMap::new(),
                descriptor_memories: BTreeSet::new(),
                generation: 0,
            }),
            host_descriptors: RwLock::new(HostDescriptorTable::default()),
            framebuffer_images: RwLock::new(HashMap::new()),
            render_pass_final_layouts: RwLock::new(HashMap::new()),
            command_buffers: RwLock::new(HashMap::new()),
            recordings: RwLock::new(BTreeMap::new()),
            addresses: RwLock::new(AddressTable::default()),
            memory_maps: RwLock::new(MemoryMapTable::default()),
            sparse_binds: RwLock::new(BTreeMap::new()),
            sparse_images: RwLock::new(HashMap::new()),
            sparse_buffers: RwLock::new(HashMap::new()),
            memory_objects: RwLock::new(HashMap::new()),
            external_semaphores: Mutex::new(ExternalSemaphores::default()),
            binary_semaphores: Mutex::new(BinarySemaphores::default()),
            memory_owners: RwLock::new(HashMap::new()),
            host_write_ranges: RwLock::new(HostWriteRanges::default()),
            acceleration_builds: RwLock::new(BTreeMap::new()),
            micromap_builds: RwLock::new(BTreeMap::new()),
            serialized_host_spans: RwLock::new(Vec::new()),
            optical_flow_sessions: RwLock::new(HashMap::new()),
            data_graph_identifiers: RwLock::new(HashMap::new()),
            update_templates: RwLock::new(HashMap::new()),
            warnings: Mutex::new((HashSet::new(), Vec::new())),
            blockers: Mutex::new((HashSet::new(), Vec::new())),
            pending_diagnostics: Mutex::new(Vec::new()),
            diagnostic_frame: std::sync::atomic::AtomicU32::new(0),
            object_spools,
            event_spools,
            border_colors: Mutex::new(BTreeMap::new()),
            swapchains: RwLock::new(HashMap::new()),
            linear_memory: RwLock::new(HashMap::new()),
            format_caches: RwLock::new(FormatCaches::default()),
            descriptor_sequences: RwLock::new(HashMap::new()),
            registry: RwLock::new(Registry::default()),
            stacks: Mutex::new(StackTable::default()),
            blockpipe: crate::layer::blockpipe::BlockPipe::new(),
        }
    }

    pub fn capture_stack(&self) -> u32 {
        if !self.capturing() {
            return 0;
        }
        let addresses = godray_core::capture_addresses(0);
        if addresses.is_empty() {
            return 0;
        }
        let mut table = self
            .stacks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(id) = table.raw.get(&addresses) {
            return *id;
        }
        let stack = godray_core::resolve_addresses(&addresses);
        if stack.is_empty() {
            table.raw.insert(addresses, 0);
            return 0;
        }
        if let Some(id) = table.ids.get(&stack) {
            let id = *id;
            table.raw.insert(addresses, id);
            return id;
        }
        let id = table.next.max(1);
        table.next = id.saturating_add(1);
        table.ids.insert(stack, id);
        table.raw.insert(addresses, id);
        id
    }

    pub fn push_call_stacks(&self) {
        let table = self
            .stacks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for (stack, &id) in table.ids.iter() {
            self.push_final_meta_record(Record::CallStack {
                id,
                stack: stack.clone(),
            });
        }
    }

    pub fn content_stream(&self) -> Option<godray_format::ContentStream> {
        self.content
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .map(|writer| writer.content())
    }

    pub fn request_path(&self) -> Option<PathBuf> {
        self.request
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .map(|request| request.path.clone())
    }

    pub fn set_request(&self, request: Option<CaptureRequest>) {
        self.request_active
            .store(request.is_some(), std::sync::atomic::Ordering::Release);
        *self
            .request
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = request;
    }

    pub fn request_active(&self) -> bool {
        self.request_active
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn take_content(&self) -> Option<Arc<LiveWriter>> {
        self.content
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
    }

    pub fn abort_content(&self) {
        if let Some(writer) = self.take_content() {
            writer.abort();
        }
    }

    pub fn replace_content(&self, content: Arc<LiveWriter>) {
        let previous = self
            .content
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .replace(content);
        if let Some(previous) = previous {
            previous.abort();
        }
    }

    pub fn registry_read(&self) -> std::sync::RwLockReadGuard<'_, Registry> {
        self.registry
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn registry_write(&self) -> std::sync::RwLockWriteGuard<'_, Registry> {
        self.registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn push_object_record_for(&self, object: ObjectId, record: Record) {
        if !self.capturing() {
            return;
        }
        if let Err(error) = self.append_object_record(object, record) {
            self.fault(format!(
                "capture object record could not be stored: {error}"
            ));
        }
    }

    fn append_object_record(
        &self,
        object: ObjectId,
        record: Record,
    ) -> Result<(), godray_format::Error> {
        let payload = record.encode().map_err(record_error)?;
        let encoded =
            godray_format::ChunkSpool::encode(record.chunk_id(), record.category(), &payload)?;
        let shards = if record_is_persistent(&record) {
            &self.object_spools
        } else {
            &self.event_spools
        };
        let shard = &shards[object.raw() as usize % OBJECT_SPOOL_SHARDS];
        let mut spool = shard
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for unit in encoded {
            spool.append_encoded(unit)?;
        }
        Ok(())
    }

    pub fn push_meta_record(&self, record: Record) {
        if !self.capturing() {
            return;
        }
        if let Err(error) = self.append_meta_record(record) {
            self.fault(format!(
                "capture metadata record could not be stored: {error}"
            ));
        }
    }

    pub fn push_final_meta_record(&self, record: Record) {
        if let Err(error) = self.append_meta_record(record) {
            self.fault(format!(
                "capture metadata record could not be stored: {error}"
            ));
        }
    }

    pub fn push_setup_record(&self, record: Record) {
        if let Err(error) = self.append_meta_record(record) {
            eprintln!("w capture setup record could not be stored: {error}");
        }
    }

    fn append_meta_record(&self, record: Record) -> Result<(), godray_format::Error> {
        let payload = record.encode().map_err(record_error)?;
        let encoded =
            godray_format::ChunkSpool::encode(record.chunk_id(), record.category(), &payload)?;
        let shards = if record_is_persistent(&record) {
            &self.object_spools
        } else {
            &self.event_spools
        };
        let mut spool = shards[0]
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for unit in encoded {
            spool.append_encoded(unit)?;
        }
        Ok(())
    }

    pub fn reset_object_spools(&self) {
        for shard in &self.object_spools {
            let mut spool = shard
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *spool = godray_format::ChunkSpool::new(&self.spool);
        }
        for shard in &self.event_spools {
            let mut spool = shard
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *spool = godray_format::ChunkSpool::new(&self.spool);
        }
        *self
            .stacks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = StackTable::default();
    }

    pub fn reset_capture_objects(&self, live: &std::collections::HashSet<ObjectId>) {
        for shard in &self.object_spools {
            let mut spool = shard
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if spool.is_empty() {
                continue;
            }
            let Ok(filtered) = spool.filter(|id, payload| {
                let Ok(record) = Record::decode(id, payload) else {
                    return true;
                };
                if record_is_setup(&record) || matches!(record, Record::CallStack { .. }) {
                    return true;
                }
                if matches!(
                    record,
                    Record::ObjectCreated { .. }
                        | Record::ObjectDestroyed(_)
                        | Record::ObjectNamed { .. }
                        | Record::ObjectMemory { .. }
                        | Record::ResourceStack { .. }
                        | Record::DescriptorSetSnapshot { .. }
                        | Record::DescriptorBufferSet { .. }
                        | Record::ImageLayout(_)
                        | Record::Device(_)
                        | Record::Queue(_)
                ) {
                    return false;
                }
                match record_object_key(&record) {
                    Some(owner) => live.contains(&owner),
                    None => true,
                }
            }) else {
                continue;
            };
            *spool = filtered;
        }
        for shard in &self.event_spools {
            let mut spool = shard
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *spool = godray_format::ChunkSpool::new(&self.spool);
        }
    }

    pub fn snapshot_object_spools(
        &self,
        keep: &HashSet<ObjectId>,
    ) -> Result<godray_format::ChunkSpool, godray_format::Error> {
        let mut merged = godray_format::ChunkSpool::new(&self.spool);
        for shard in &self.object_spools {
            let mut spool = shard
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if spool.is_empty() && !spool.is_faulted() {
                continue;
            }
            let filtered = spool.filter(|id, payload| keep_object_record(id, payload, keep))?;
            *spool = filtered;
            let copy = spool.duplicate()?;
            drop(spool);
            merged.merge(copy)?;
        }
        for shard in &self.event_spools {
            let mut spool = shard
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if spool.is_empty() && !spool.is_faulted() {
                continue;
            }
            let taken = std::mem::replace(&mut *spool, godray_format::ChunkSpool::new(&self.spool));
            drop(spool);
            let filtered = taken.filter(|id, payload| keep_object_record(id, payload, keep))?;
            merged.merge(filtered)?;
        }
        Ok(merged)
    }

    pub fn reset_capture_counters(&self) {
        use std::sync::atomic::Ordering::Relaxed;
        self.device_lost_recorded.store(false, Relaxed);
        self.overhead_record_commands.store(0, Relaxed);
        self.overhead_record_nanos.store(0, Relaxed);
        self.copy_bytes.store(0, Relaxed);
        self.copy_bytes_full.store(0, Relaxed);
        self.copy_buffer_bytes.store(0, Relaxed);
        self.copy_buffer_full.store(0, Relaxed);
        self.copy_memory_bytes.store(0, Relaxed);
        self.copy_memory_full.store(0, Relaxed);
        self.copy_image_bytes.store(0, Relaxed);
        self.copy_image_full.store(0, Relaxed);
        self.stitch_bytes.store(0, Relaxed);
        self.overhead_drain_nanos.store(0, Relaxed);
        self.overhead_gate_nanos.store(0, Relaxed);
        self.overhead_join_nanos.store(0, Relaxed);
        self.overhead_finalize_nanos.store(0, Relaxed);
    }

    pub fn clear_capture_messages(&self) {
        {
            let mut warnings = self
                .warnings
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            warnings.0.clear();
            warnings.1.clear();
        }
        {
            let mut blockers = self
                .blockers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            blockers.0.clear();
            blockers.1.clear();
        }
        self.pending_diagnostics
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self.diagnostic_frame
            .store(0, std::sync::atomic::Ordering::Release);
    }

    pub fn host_descriptor_baseline(&self) -> Vec<godray_model::vulkan::HostDescriptorWrite> {
        self.host_descriptors
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .baseline_writes()
    }

    pub fn border_color_baseline(&self) -> Vec<godray_model::vulkan::CustomBorderColorEvent> {
        let colors = self
            .border_colors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        colors
            .iter()
            .enumerate()
            .map(|(sequence, (&(device, index), &color))| {
                godray_model::vulkan::CustomBorderColorEvent {
                    sequence: sequence as u64,
                    frame_index: 0,
                    device,
                    op: godray_model::vulkan::CustomBorderColorOp::Register { index, color },
                }
            })
            .collect()
    }

    pub fn activate_capture(&self) {
        self.capture_phase
            .store(CAPTURE_ACTIVE, std::sync::atomic::Ordering::Release);
    }

    pub fn push_warning(&self, message: String) {
        let mut guard = self
            .warnings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.0.insert(message.clone()) {
            eprintln!("w {message}");
            guard.1.push(message);
        }
    }

    pub fn push_blocker(&self, message: String) {
        if !self.capturing() {
            return;
        }
        {
            let mut guard = self
                .blockers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if guard.0.insert(message.clone()) {
                eprintln!("w {message}");
                guard.1.push(message);
            }
        }
    }

    pub fn warnings_since(&self, mark: usize) -> Vec<String> {
        let guard = self
            .warnings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.1.get(mark..).unwrap_or(&[]).to_vec()
    }

    pub fn warning_count(&self) -> usize {
        let guard = self
            .warnings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.1.len()
    }

    pub fn blockers_since(&self, mark: usize) -> Vec<String> {
        let guard = self
            .blockers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.1.get(mark..).unwrap_or(&[]).to_vec()
    }

    pub fn blocker_count(&self) -> usize {
        let guard = self
            .blockers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.1.len()
    }

    pub fn push_diagnostic(&self, message: godray_model::DiagnosticMessage) {
        self.pending_diagnostics
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(message);
    }

    pub fn take_diagnostics(&self) -> Vec<godray_model::DiagnosticMessage> {
        std::mem::take(
            &mut *self
                .pending_diagnostics
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    pub fn set_diagnostic_frame(&self, frame: u32) {
        self.diagnostic_frame
            .store(frame, std::sync::atomic::Ordering::Release);
    }

    pub fn diagnostic_frame(&self) -> Option<u32> {
        match self
            .diagnostic_frame
            .load(std::sync::atomic::Ordering::Acquire)
        {
            0 => None,
            frame => Some(frame),
        }
    }

    pub fn capturing(&self) -> bool {
        self.capture_phase
            .load(std::sync::atomic::Ordering::Acquire)
            == CAPTURE_ACTIVE
    }

    pub fn finish_capture(&self) {
        let _ = self.capture_phase.compare_exchange(
            CAPTURE_ACTIVE,
            CAPTURE_FINISHED,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        );
    }

    pub fn capture_faulted(&self) -> bool {
        self.capture_phase
            .load(std::sync::atomic::Ordering::Acquire)
            == CAPTURE_FAULTED
    }

    pub fn fault(&self, message: String) {
        if self
            .capture_phase
            .load(std::sync::atomic::Ordering::Acquire)
            != CAPTURE_ACTIVE
        {
            return;
        }
        self.push_blocker(format!(
            "{message}, so the capture is aborted and no capture file is written"
        ));
        let first = self
            .capture_phase
            .compare_exchange(
                CAPTURE_ACTIVE,
                CAPTURE_FAULTED,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            )
            .is_ok();
        if let Some(control) = godray_control::global() {
            control.fail(message.clone());
        }
        let path = self.request_path();
        if first
            && let Some(path) = path.as_ref()
            && let Err(error) = crate::layer::host::publish_failure(path, &message)
        {
            eprintln!(
                "w capture failure journal {}: {error}",
                crate::layer::host::failure_path(path).display()
            );
        }
    }

    pub fn pending_read(
        &self,
    ) -> std::sync::RwLockReadGuard<'_, BTreeMap<ObjectId, PendingObject>> {
        self.pending
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn pending_write(
        &self,
    ) -> std::sync::RwLockWriteGuard<'_, BTreeMap<ObjectId, PendingObject>> {
        self.pending
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn resources_read(
        &self,
    ) -> std::sync::RwLockReadGuard<'_, HashMap<ObjectId, ResourceEntry>> {
        self.resources
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn resources_write(
        &self,
    ) -> std::sync::RwLockWriteGuard<'_, HashMap<ObjectId, ResourceEntry>> {
        self.resources
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn handles(&self) -> &HandleTable {
        &self.handles
    }

    pub fn command_buffers_read(
        &self,
    ) -> std::sync::RwLockReadGuard<'_, HashMap<usize, CommandBufferData>> {
        self.command_buffers
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn command_buffers_write(
        &self,
    ) -> std::sync::RwLockWriteGuard<'_, HashMap<usize, CommandBufferData>> {
        self.command_buffers
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn recordings_read(
        &self,
    ) -> std::sync::RwLockReadGuard<'_, BTreeMap<u32, Arc<Mutex<RecordingBuffer>>>> {
        self.recordings
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn recordings_write(
        &self,
    ) -> std::sync::RwLockWriteGuard<'_, BTreeMap<u32, Arc<Mutex<RecordingBuffer>>>> {
        self.recordings
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn addresses_read(&self) -> std::sync::RwLockReadGuard<'_, AddressTable> {
        self.addresses
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn addresses_write(&self) -> std::sync::RwLockWriteGuard<'_, AddressTable> {
        self.addresses
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn memory_maps_read(&self) -> std::sync::RwLockReadGuard<'_, MemoryMapTable> {
        self.memory_maps
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn memory_maps_write(&self) -> std::sync::RwLockWriteGuard<'_, MemoryMapTable> {
        self.memory_maps
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn host_write_ranges_read(&self) -> std::sync::RwLockReadGuard<'_, HostWriteRanges> {
        self.host_write_ranges
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn host_write_ranges_write(&self) -> std::sync::RwLockWriteGuard<'_, HostWriteRanges> {
        self.host_write_ranges
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn memory_owners_read(
        &self,
    ) -> std::sync::RwLockReadGuard<'_, HashMap<ObjectId, Vec<MemoryOwner>>> {
        self.memory_owners
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn memory_owners_write(
        &self,
    ) -> std::sync::RwLockWriteGuard<'_, HashMap<ObjectId, Vec<MemoryOwner>>> {
        self.memory_owners
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn acceleration_builds_read(
        &self,
    ) -> std::sync::RwLockReadGuard<'_, BTreeMap<ObjectId, Vec<AccelerationStructureBuild>>> {
        self.acceleration_builds
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn acceleration_builds_write(
        &self,
    ) -> std::sync::RwLockWriteGuard<'_, BTreeMap<ObjectId, Vec<AccelerationStructureBuild>>> {
        self.acceleration_builds
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn micromap_builds_read(
        &self,
    ) -> std::sync::RwLockReadGuard<'_, BTreeMap<ObjectId, Vec<godray_model::vulkan::MicromapBuild>>>
    {
        self.micromap_builds
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn micromap_builds_write(
        &self,
    ) -> std::sync::RwLockWriteGuard<'_, BTreeMap<ObjectId, Vec<godray_model::vulkan::MicromapBuild>>>
    {
        self.micromap_builds
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn serialized_host_spans_read(&self) -> std::sync::RwLockReadGuard<'_, Vec<(usize, u64)>> {
        self.serialized_host_spans
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn serialized_host_spans_write(
        &self,
    ) -> std::sync::RwLockWriteGuard<'_, Vec<(usize, u64)>> {
        self.serialized_host_spans
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn update_templates_read(
        &self,
    ) -> std::sync::RwLockReadGuard<'_, HashMap<usize, UpdateTemplateData>> {
        self.update_templates
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn update_templates_write(
        &self,
    ) -> std::sync::RwLockWriteGuard<'_, HashMap<usize, UpdateTemplateData>> {
        self.update_templates
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

pub fn lock_recording(entry: &Arc<Mutex<RecordingBuffer>>) -> MutexGuard<'_, RecordingBuffer> {
    entry
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn supersede_recording(recording: u32) {
    if recording == 0 {
        return;
    }
    let Some(entry) = tables().recordings_read().get(&recording).cloned() else {
        return;
    };
    lock_recording(&entry).superseded = true;
}

pub fn reference_recordings(recordings: impl IntoIterator<Item = u32>) {
    for recording in recordings {
        if recording == 0 {
            continue;
        }
        let Some(entry) = tables().recordings_read().get(&recording).cloned() else {
            continue;
        };
        lock_recording(&entry).referenced = true;
    }
}

static TABLES: OnceLock<Tables> = OnceLock::new();

pub fn tables() -> &'static Tables {
    TABLES.get_or_init(|| {
        let control = godray_control::global().is_some();
        let request = CaptureRequest::from_environment().ok().flatten();
        let live = request.is_none() && control;
        let spool = match request.as_ref() {
            Some(request) => SpoolTarget::beside_limited(&request.path, request.max_bytes),
            None => SpoolTarget::temporary(),
        };
        if live {
            Tables::armed(spool)
        } else {
            Tables::new(spool, request)
        }
    })
}

fn record_is_setup(record: &Record) -> bool {
    matches!(
        record,
        Record::CaptureInfo(_)
            | Record::CaptureEnvironment(_)
            | Record::Instance(_)
            | Record::PhysicalDevice(_)
            | Record::DriverState(_)
    )
}

fn record_is_persistent(record: &Record) -> bool {
    matches!(
        record,
        Record::CaptureInfo(_)
            | Record::CaptureEnvironment(_)
            | Record::Instance(_)
            | Record::PhysicalDevice(_)
            | Record::DriverState(_)
            | Record::Device(_)
            | Record::Queue(_)
            | Record::ObjectCreated { .. }
            | Record::ObjectDestroyed(_)
            | Record::ObjectNamed { .. }
            | Record::ObjectMemory { .. }
            | Record::BufferAddress { .. }
            | Record::ImageViewHandle(_)
            | Record::ImageViewAddress(_)
            | Record::CombinedImageSamplerIndex(_)
            | Record::InternalHandle(_)
            | Record::DescriptorSetSnapshot { .. }
            | Record::DescriptorBufferSet { .. }
            | Record::ImageLayout(_)
            | Record::LinearImageMemory(_)
            | Record::SparseImageMemory(_)
            | Record::SparseBufferMemory(_)
            | Record::SemaphoreExternal(_)
            | Record::ShaderGroupHandles { .. }
            | Record::AccelerationStructureBuilds { .. }
            | Record::MicromapBuilds { .. }
            | Record::Indirect2Layout { .. }
            | Record::IndirectAccelerationLayout { .. }
            | Record::CallStack { .. }
            | Record::ResourceStack { .. }
            | Record::CommandStacks { .. }
    )
}

fn keep_object_record(
    id: godray_format::ChunkId,
    payload: &[u8],
    keep: &HashSet<ObjectId>,
) -> bool {
    let Ok(record) = Record::decode(id, payload) else {
        return true;
    };
    let owner = match &record {
        Record::ObjectCreated { id, .. }
        | Record::ObjectNamed { id, .. }
        | Record::ObjectMemory { id, .. } => Some(*id),
        Record::ObjectDestroyed(id) => Some(*id),
        Record::DescriptorSetSnapshot { set, .. } => Some(*set),
        Record::DescriptorBufferSet { buffer, .. } => Some(*buffer),
        Record::ShaderGroupHandles { pipeline, .. } => Some(*pipeline),
        Record::ImageViewHandle(handle) => Some(handle.key.view),
        Record::ImageViewAddress(address) => Some(address.view),
        Record::BufferAddress { buffer, .. } => Some(*buffer),
        Record::ImageLayout(layout) => Some(layout.image),
        Record::LinearImageMemory(memory) => Some(memory.image),
        Record::SparseImageMemory(memory) => Some(memory.image),
        Record::SparseBufferMemory(memory) => Some(memory.buffer),
        Record::AccelerationStructureBuilds { structure, .. } => Some(*structure),
        Record::MicromapBuilds { micromap, .. } => Some(*micromap),
        Record::ResourceStack { resource, .. } => Some(*resource),
        _ => None,
    };
    match owner {
        Some(owner) => keep.contains(&owner),
        None => true,
    }
}

fn record_object_key(record: &Record) -> Option<ObjectId> {
    match record {
        Record::ObjectCreated { id, .. }
        | Record::ObjectNamed { id, .. }
        | Record::ObjectMemory { id, .. } => Some(*id),
        Record::ObjectDestroyed(id) => Some(*id),
        Record::DescriptorSetSnapshot { set, .. } => Some(*set),
        Record::DescriptorBufferSet { buffer, .. } => Some(*buffer),
        Record::ShaderGroupHandles { pipeline, .. } => Some(*pipeline),
        Record::ImageViewHandle(handle) => Some(handle.key.view),
        Record::ImageViewAddress(address) => Some(address.view),
        Record::AccelerationStructureBuilds { structure, .. } => Some(*structure),
        Record::LinearImageMemory(memory) => Some(memory.image),
        Record::ImageLayout(layout) => Some(layout.image),
        _ => None,
    }
}

pub fn write_object_shared(id: ObjectId) {
    if !tables().capturing() || !tables().request_active() {
        return;
    }
    let snapshot = {
        let mut pending = tables().pending_write();
        let Some(entry) = pending.get_mut(&id) else {
            return;
        };
        if entry.written {
            return;
        }
        entry.written = true;
        (
            entry.device,
            entry.name.clone(),
            entry.object.clone(),
            entry.stack,
        )
    };
    tables().push_object_record_for(
        id,
        Record::ObjectCreated {
            id,
            device: snapshot.0,
            name: snapshot.1,
            object: Box::new(snapshot.2),
        },
    );
    if snapshot.3 != 0 {
        tables().push_object_record_for(
            id,
            Record::ResourceStack {
                resource: id,
                stack: snapshot.3,
            },
        );
    }
}

pub fn device_index_of_handle(device: usize) -> Option<u32> {
    tables()
        .registry_read()
        .devices
        .get(&device)
        .map(|data| data.index)
}

pub fn register_object_shared(
    device: vk::Device,
    kind: ObjectKind,
    handle: usize,
    object: Object,
    entry: ResourceEntry,
) -> ObjectId {
    let id = allocate_object_id(kind, handle);
    register_allocated_object_shared(id, device, handle, object, entry);
    id
}

pub fn register_inline_shader_shared(
    device: vk::Device,
    shader: godray_model::vulkan::Shader,
) -> ObjectId {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
    let handle =
        (1usize << (usize::BITS - 1)) | NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let id = allocate_object_id(ObjectKind::Shader, handle);
    register_allocated_object_shared(
        id,
        device,
        handle,
        Object::Shader(shader),
        ResourceEntry::Other,
    );
    id
}

pub fn register_allocated_object_shared(
    id: ObjectId,
    device: vk::Device,
    handle: usize,
    object: Object,
    entry: ResourceEntry,
) {
    let owner = device_index_of_handle(device.as_raw() as usize);
    if owner.is_none() {
        warning_now(format!(
            "vk object 0x{handle:x} was registered for a device the capture does not know, so its device ownership was not recorded"
        ));
    }
    let mut references = Vec::new();
    object.references(&mut references);
    store_object_references(id, references);
    let stack = tables().capture_stack();
    tables().pending_write().insert(
        id,
        PendingObject {
            device: owner,
            name: String::new(),
            object,
            written: false,
            stack,
        },
    );
    tables().resources_write().insert(id, entry);
    write_object_shared(id);
}

pub fn update_object_shared(id: ObjectId, update: impl FnOnce(&mut Object)) {
    let references = {
        let mut pending = tables().pending_write();
        let Some(entry) = pending.get_mut(&id) else {
            return;
        };
        update(&mut entry.object);
        entry.written = false;
        let mut references = Vec::new();
        entry.object.references(&mut references);
        references
    };
    store_object_references(id, references);
    write_object_shared(id);
}

fn add_referrer(graph: &mut ObjectGraph, child: ObjectId) {
    if child.is_none() {
        return;
    }
    *graph.referrers.entry(child).or_default() += 1;
}

fn release_referrer(graph: &mut ObjectGraph, child: ObjectId) {
    if child.is_none() {
        return;
    }
    let remove = match graph.referrers.get_mut(&child) {
        Some(count) => {
            *count -= 1;
            *count == 0
        }
        None => return,
    };
    if !remove {
        return;
    }
    graph.referrers.remove(&child);
    graph.retired.remove(&child);
    if let Some(children) = graph.references.remove(&child) {
        for grandchild in children {
            release_referrer(graph, grandchild);
        }
    }
}

fn store_object_references(id: ObjectId, references: Vec<ObjectId>) {
    let mut graph = tables()
        .object_graph
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !references.is_empty() {
        graph.history.insert(id, references.clone());
    }
    let old = if references.is_empty() {
        graph.references.remove(&id).unwrap_or_default()
    } else {
        graph
            .references
            .insert(id, references.clone())
            .unwrap_or_default()
    };
    for child in &old {
        if !references.contains(child) {
            release_referrer(&mut graph, *child);
        }
    }
    for child in &references {
        if !old.contains(child) {
            add_referrer(&mut graph, *child);
        }
    }
}

pub fn object_closure(keep: &mut HashSet<ObjectId>) {
    let graph = tables()
        .object_graph
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut pending: Vec<ObjectId> = keep.iter().copied().collect();
    while let Some(id) = pending.pop() {
        if let Some(children) = graph.references.get(&id).or_else(|| graph.history.get(&id)) {
            for &child in children {
                if keep.insert(child) {
                    pending.push(child);
                }
            }
        }
    }
}

pub fn clear_object_graph() {
    *tables()
        .object_graph
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = ObjectGraph::default();
}

pub fn prune_object_history() {
    let live: std::collections::HashSet<ObjectId> =
        tables().pending_write().keys().copied().collect();
    let mut graph = tables()
        .object_graph
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    graph.history.retain(|id, _| live.contains(id));
}

fn exported_memory_handles() -> &'static Mutex<BTreeMap<(u8, u64), ObjectId>> {
    static HANDLES: OnceLock<Mutex<BTreeMap<(u8, u64), ObjectId>>> = OnceLock::new();
    HANDLES.get_or_init(|| Mutex::new(BTreeMap::new()))
}

pub fn note_memory_export(id: ObjectId, handle: godray_model::vulkan::ExternalHandle) {
    exported_memory_handles()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert((handle.kind.code(), handle.value), id);
    update_object_shared(id, |object| {
        if let Object::Memory(memory) = object {
            memory
                .external
                .get_or_insert_with(godray_model::vulkan::ExternalMemory::default)
                .export = Some(handle);
        }
    });
}

pub fn memory_external_origin(handle: &godray_model::vulkan::ExternalHandle) -> Option<ObjectId> {
    exported_memory_handles()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&(handle.kind.code(), handle.value))
        .copied()
}

pub fn reset_external_memory_handles() {
    exported_memory_handles()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
}

pub fn destroy_object_shared(kind: ObjectKind, handle: usize) {
    let Some(id) = tables().handles().unregister(kind, handle) else {
        return;
    };
    crate::layer::dirty::forget_resource(id);
    if kind == ObjectKind::Buffer {
        let mut addresses = tables().addresses_write();
        if let Some(address) = addresses.buffer_address_of_handle.remove(&handle) {
            addresses.buffer_addresses.remove(&address);
        }
    }
    if kind == ObjectKind::AccelerationStructure {
        tables().acceleration_builds_write().remove(&id);
    }
    if kind == ObjectKind::Micromap {
        tables().micromap_builds_write().remove(&id);
    }
    if kind == ObjectKind::OpticalFlowSession {
        tables()
            .optical_flow_sessions
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&id);
    }
    let recording = tables().capturing() && tables().request_active();
    if recording {
        write_object_shared(id);
    }
    tables().resources_write().remove(&id);
    tables()
        .descriptor_sets
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&id);
    {
        let mut owners = tables().memory_owners_write();
        if kind == ObjectKind::Memory {
            owners.remove(&id);
            tables().host_write_ranges_write().remove(id);
        }
        if matches!(kind, ObjectKind::Buffer | ObjectKind::Image) {
            for list in owners.values_mut() {
                list.retain(|owner| owner.resource != id);
            }
            owners.retain(|_, list| !list.is_empty());
        }
    }
    let removed = tables().pending_write().remove(&id);
    {
        let mut graph = tables()
            .object_graph
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let referenced = graph.referrers.get(&id).copied().unwrap_or(0) > 0;
        if referenced {
            if !recording
                && let Some(entry) = removed
                && !entry.written
            {
                graph.retired.insert(id, entry);
            }
        } else if let Some(children) = graph.references.remove(&id) {
            for child in children {
                release_referrer(&mut graph, child);
            }
        }
    }
    tables().referenced.remove(id);
    if kind == ObjectKind::Semaphore {
        forget_binary_semaphore(id);
    }
    if kind == ObjectKind::DescriptorSet {
        tables()
            .descriptor_sequences
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|(candidate, _), _| *candidate != id);
    }
    if recording {
        tables().push_object_record_for(id, Record::ObjectDestroyed(id));
    }
}

pub fn object_known_shared(kind: ObjectKind, handle: usize) -> bool {
    tables().handles().contains(kind, handle)
}

pub fn apply_descriptor_write_shared(set: ObjectId, bindings: &[DescriptorBindingContent]) {
    let references = {
        let mut sets = tables()
            .descriptor_sets
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = sets.entry(set).or_default();
        let entries = Arc::make_mut(&mut state.bindings);
        for binding in bindings {
            match entries.iter_mut().find(|existing| {
                existing.binding == binding.binding && existing.array_index == binding.array_index
            }) {
                Some(existing) => existing.content = binding.content.clone(),
                None => entries.push(binding.clone()),
            }
        }
        state.generation = state.generation.saturating_add(1);
        binding_references(entries)
    };
    store_object_references(set, references);
}

fn binding_references(bindings: &[DescriptorBindingContent]) -> Vec<ObjectId> {
    let mut references = std::collections::BTreeSet::new();
    for binding in bindings {
        match &binding.content {
            DescriptorContent::Buffer { buffer, .. }
            | DescriptorContent::TexelBufferRange { buffer, .. }
            | DescriptorContent::DeviceAddress { buffer, .. } => {
                references.insert(*buffer);
            }
            DescriptorContent::Image { view, sampler, .. } => {
                references.insert(*view);
                if let Some(sampler) = sampler {
                    references.insert(*sampler);
                }
            }
            DescriptorContent::TexelBuffer { view } | DescriptorContent::Tensor { view } => {
                references.insert(*view);
            }
            DescriptorContent::AccelerationStructure {
                acceleration_structure,
            } => {
                references.insert(*acceleration_structure);
            }
            DescriptorContent::Unused | DescriptorContent::InlineUniform { .. } => {}
        }
    }
    references.into_iter().filter(|id| !id.is_none()).collect()
}

pub fn descriptor_bindings_shared(set: ObjectId) -> Option<Arc<Vec<DescriptorBindingContent>>> {
    tables()
        .descriptor_sets
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&set)
        .map(|state| Arc::clone(&state.bindings))
}

pub fn record_descriptor_write_shared(
    pointer: usize,
    size: u64,
    kind: DescriptorKind,
    content: DescriptorContent,
) {
    let Some((memory, offset)) = memory_at_pointer(pointer, size) else {
        return;
    };
    let bytes = crate::layer::watch::read_shadow(memory, offset, size).unwrap_or_default();
    crate::layer::descblob::observe_write(kind, &content, &bytes);
    let mut table = tables()
        .descriptor_writes
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    table.opaque_clip(memory, offset, offset.saturating_add(size));
    table.heal(memory, offset, offset.saturating_add(size));
    table.descriptor_memories.insert(memory);
    table.writes.insert(
        (memory, offset),
        DescriptorWrite {
            size,
            kind,
            content,
            bytes,
        },
    );
    table.generation = table.generation.saturating_add(1);
}

pub fn sweep_descriptor_writes_shared(memory: ObjectId, segments: &[(u64, u64)]) {
    let mut table = tables()
        .descriptor_writes
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    crate::layer::descblob::apply_sweep(&mut table, memory, segments);
}

pub fn destroy_command_pool_shared(pool: usize) {
    let command_buffers: Vec<usize> = tables()
        .command_buffers_read()
        .iter()
        .filter(|(_, data)| data.pool == pool)
        .map(|(handle, _)| *handle)
        .collect();
    let victims: Vec<u32> = {
        let mut write = tables().command_buffers_write();
        let mut victims = Vec::new();
        for handle in &command_buffers {
            if let Some(data) = write.get(handle) {
                victims.push(data.recording);
                data.epoch.invalidate();
            }
            write.remove(handle);
        }
        victims
    };
    for victim in victims {
        supersede_recording(victim);
    }
    for handle in command_buffers {
        destroy_object_shared(ObjectKind::CommandBuffer, handle);
    }
    destroy_object_shared(ObjectKind::CommandPool, pool);
}

pub fn register_queue_shared(
    queue: vk::Queue,
    family: u32,
    index: u32,
    next: Arc<DeviceNext>,
    device: usize,
) -> QueueInfo {
    let mut registry = tables().registry_write();
    if let Some(data) = registry.queues.get(&(queue.as_raw() as usize)) {
        return data.info;
    }
    let id = tables()
        .queue_sequence
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let owner = registry
        .devices
        .get(&device)
        .expect("godray capture only registers queues of registered devices")
        .index;
    let info = QueueInfo {
        id,
        device: owner,
        family,
        index,
    };
    let sync = registry.devices.get(&device).and_then(|device_data| {
        device_data
            .sync
            .timeline()
            .then(|| crate::layer::timelines::attach(vk::Device::null(), &device_data.ash))
            .flatten()
    });
    registry.queues.insert(
        queue.as_raw() as usize,
        QueueData {
            next,
            info,
            device,
            sync,
        },
    );
    drop(registry);
    if tables().capturing() {
        tables().push_meta_record(Record::Queue(info));
    }
    info
}

pub fn surface_supported_usage_shared(
    physical: vk::PhysicalDevice,
    surface: vk::SurfaceKHR,
) -> Option<vk::ImageUsageFlags> {
    if surface.as_raw() == 0 {
        return None;
    }
    let instance = {
        let registry = tables().registry_read();
        if let Some(instance) = registry
            .physical_device_instances
            .get(&(physical.as_raw() as usize))
        {
            *instance
        } else if registry.instances.len() == 1 {
            vk::Instance::from_raw(*registry.instances.keys().next()? as u64)
        } else {
            return None;
        }
    };
    let next = instance_next(instance)?;
    let query = next.get_physical_device_surface_capabilities?;
    let mut capabilities = vk::SurfaceCapabilitiesKHR::default();
    let result = unsafe { query(physical, surface, &mut capabilities) };
    (result == vk::Result::SUCCESS).then_some(capabilities.supported_usage_flags)
}

pub fn name_object_shared(kind: ObjectKind, handle: usize, name: String) {
    if let Some(id) = tables().handles().id(kind, handle) {
        write_object_shared(id);
        if let Some(entry) = tables().pending_write().get_mut(&id) {
            entry.name = name.clone();
        }
        if tables().capturing() && tables().request_active() {
            tables().push_object_record_for(id, Record::ObjectNamed { id, name });
        }
    }
}

pub fn bind_memory_shared(id: ObjectId, memory: ObjectId, offset: u64, size: u64) {
    let previously_bound = tables()
        .pending_read()
        .get(&id)
        .map(|entry| &entry.object)
        .and_then(|object| match object {
            Object::Buffer(buffer) => buffer.memory.memory,
            Object::Image(image) => image.memory.memory,
            Object::Tensor(tensor) => tensor.memory.memory,
            Object::AccelerationStructure(structure) => {
                structure.nv.as_ref().and_then(|nv| nv.memory.memory)
            }
            _ => None,
        })
        .is_some_and(|memory| !memory.is_none());
    if tables().capturing() && previously_bound {
        crate::layer::dirty::break_proof(id);
    }
    let binding = MemoryBinding {
        memory: Some(memory),
        offset,
        size,
    };
    update_object_shared(id, |object| object.set_memory(binding));
    write_object_shared(id);
    register_memory_owner(id, memory, offset);
    if tables().capturing() && tables().request_active() {
        tables().push_object_record_for(id, Record::ObjectMemory { id, binding });
    }
}

pub fn set_memory_group_shared(
    id: ObjectId,
    group: Option<godray_model::vulkan::MemoryDeviceGroup>,
) {
    let changed = tables()
        .pending_read()
        .get(&id)
        .is_some_and(|entry| entry.object.memory_group() != group.as_ref());
    if changed {
        update_object_shared(id, |object| object.set_memory_group(group));
    }
}

fn register_memory_owner(id: ObjectId, memory: ObjectId, offset: u64) {
    let _ = offset;
    if !matches!(
        tables().resources_read().get(&id),
        Some(ResourceEntry::Buffer { .. } | ResourceEntry::Image { .. })
    ) {
        return;
    }
    let mut owners = tables().memory_owners_write();
    let list = owners.entry(memory).or_default();
    if !list.iter().any(|owner| owner.resource == id) {
        list.push(MemoryOwner { resource: id });
    }
}

pub fn probe_buffer_address_shared(device: vk::Device, buffer: vk::Buffer) {
    let Some(next) = device_next(device) else {
        return;
    };
    let Some(address_of) = next.get_buffer_device_address else {
        return;
    };
    let handle = buffer.as_raw() as usize;
    let id = object_id_of(ObjectKind::Buffer, handle);
    let Some(Object::Buffer(object)) = object_clone_of(id) else {
        return;
    };
    let flags = vk::BufferCreateFlags::from_raw(object.flags);
    if !object.contains_usage(u64::from(
        vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS.as_raw(),
    )) || flags.contains(vk::BufferCreateFlags::SPARSE_BINDING)
    {
        return;
    }
    let query = vk::BufferDeviceAddressInfo::default().buffer(buffer);
    let address = unsafe { address_of(device, &query) };
    register_buffer_address_shared(handle, address);
}

pub fn register_buffer_address_shared(handle: usize, address: u64) {
    if address == 0 {
        return;
    }
    {
        let mut addresses = tables().addresses_write();
        if let Some(previous) = addresses.buffer_address_of_handle.insert(handle, address) {
            if previous == address {
                return;
            }
            addresses.buffer_addresses.remove(&previous);
        }
        addresses.buffer_addresses.insert(address, handle);
    }
    if !tables().capturing() {
        return;
    }
    let Some(id) = tables().handles().id(ObjectKind::Buffer, handle) else {
        return;
    };
    tables().push_object_record_for(
        id,
        godray_model::record::Record::BufferAddress {
            buffer: id,
            address,
        },
    );
}

pub fn register_descriptor_set_shared(set: ObjectId, pool: usize) {
    tables()
        .descriptor_sets
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            set,
            DescriptorSetState {
                bindings: Arc::new(Vec::new()),
                generation: 0,
                pool,
            },
        );
}

pub fn forget_memory_writes_shared(memory: ObjectId) {
    tables()
        .host_descriptors
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove_memory(memory);
    let mut table = tables()
        .descriptor_writes
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let stale: Vec<(ObjectId, u64)> = table
        .writes
        .range((memory, 0)..=(memory, u64::MAX))
        .map(|(key, _)| *key)
        .collect();
    for key in stale {
        table.writes.remove(&key);
    }
    table.opaque.remove(&memory);
    table.molested.remove(&memory);
    table.descriptor_memories.remove(&memory);
}

pub fn object_id_of(kind: ObjectKind, handle: usize) -> ObjectId {
    if handle == 0 {
        return ObjectId::NONE;
    }
    match tables().handles().id(kind, handle) {
        Some(id) => {
            tables().referenced.insert(id);
            id
        }
        None => {
            unknown_object(kind.name(), handle);
            ObjectId::NONE
        }
    }
}

fn unknown_object(kind: &str, handle: usize) {
    blocker_now(format!(
        "the capture used {kind} handle vk:0x{handle:x} that the layer never saw created, so replay cannot resolve it"
    ));
}

pub fn allocate_object_id(kind: ObjectKind, handle: usize) -> ObjectId {
    tables().handles().register(kind, handle)
}

pub fn remember_data_graph_identifier(
    identifier: &[u8],
    source: &godray_model::vulkan::DataGraphPipelineSource,
    resources: &[godray_model::vulkan::DataGraphResource],
) {
    tables()
        .data_graph_identifiers
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(identifier.to_vec())
        .or_insert_with(|| (source.clone(), resources.to_vec()));
}

pub fn data_graph_pipeline_with_identifier(identifier: &[u8]) -> Option<DataGraphIdentifierOrigin> {
    tables()
        .data_graph_identifiers
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(identifier)
        .cloned()
}

pub fn object_clone_of(id: ObjectId) -> Option<Object> {
    tables()
        .pending_read()
        .get(&id)
        .map(|entry| entry.object.clone())
}

pub fn pixel_format_of_view(view: ObjectId) -> Option<PixelFormat> {
    match tables()
        .resources_read()
        .get(&crate::layer::frame::image_of_view_shared(view)?)
    {
        Some(ResourceEntry::Image { pixel_format, .. }) => *pixel_format,
        _ => None,
    }
}

pub fn pipeline_layout_sets(layout: ObjectId) -> Vec<ObjectId> {
    match tables()
        .pending_read()
        .get(&layout)
        .map(|entry| entry.object.clone())
    {
        Some(Object::PipelineLayout(layout)) => layout.set_layouts.clone(),
        _ => Vec::new(),
    }
}

pub fn render_pass_of(id: ObjectId) -> Option<godray_model::vulkan::RenderPass> {
    match tables()
        .pending_read()
        .get(&id)
        .map(|entry| entry.object.clone())
    {
        Some(Object::RenderPass(render_pass)) => Some(render_pass),
        _ => None,
    }
}

pub fn render_pass_clear(render_pass: ObjectId, index: u32, value: &vk::ClearValue) -> ClearValue {
    let pass = render_pass_of(render_pass);
    let depth_stencil = match pass.as_ref() {
        Some(pass) => match pass.attachments.get(index as usize) {
            Some(attachment) => depth_stencil_format(attachment.format),
            None => false,
        },
        None => false,
    };
    if depth_stencil {
        unsafe {
            ClearValue::DepthStencil {
                depth: value.depth_stencil.depth,
                stencil: value.depth_stencil.stencil,
            }
        }
    } else {
        let format = pass.and_then(|pass| {
            pass.attachments
                .get(index as usize)
                .and_then(|attachment| PixelFormat::from_vulkan_raw(attachment.format))
        });
        match format.and_then(PixelFormat::numeric_class) {
            Some(godray_image::NumericClass::Uint) => {
                ClearValue::Uint(unsafe { value.color.uint32 })
            }
            Some(godray_image::NumericClass::Sint) => {
                ClearValue::Sint(unsafe { value.color.int32 })
            }
            Some(godray_image::NumericClass::Float) | None => {
                ClearValue::Float(unsafe { value.color.float32 })
            }
        }
    }
}

pub fn buffer_at_address(address: u64) -> Option<(ObjectId, u64)> {
    let (&base, &handle) = tables()
        .addresses_read()
        .buffer_addresses
        .range(..=address)
        .next_back()?;
    let offset = address.saturating_sub(base);
    let id = tables().handles().id(ObjectKind::Buffer, handle)?;
    let size = match tables().resources_read().get(&id) {
        Some(ResourceEntry::Buffer { size, .. }) => *size,
        _ => 0,
    };
    if offset >= size && size != 0 {
        return None;
    }
    tables().referenced.insert(id);
    Some((id, offset))
}

pub fn buffer_span_at_address(address: u64, size: u64) -> Option<(ObjectId, u64)> {
    let (id, offset) = buffer_at_address(address)?;
    let bound = match tables().resources_read().get(&id) {
        Some(ResourceEntry::Buffer { size: total, .. }) => *total,
        _ => 0,
    };
    if offset.saturating_add(size) > bound {
        return None;
    }
    Some((id, offset))
}

pub fn buffer_size(buffer: ObjectId) -> Option<u64> {
    match tables().resources_read().get(&buffer) {
        Some(ResourceEntry::Buffer { size, .. }) => Some(*size),
        _ => None,
    }
}

pub fn buffer_of_view(view: ObjectId) -> Option<ObjectId> {
    match tables()
        .pending_read()
        .get(&view)
        .map(|entry| &entry.object)
    {
        Some(Object::BufferView(object)) => Some(object.buffer),
        _ => None,
    }
}

pub fn acceleration_structure_at_address(address: u64) -> Option<ObjectId> {
    let id = tables()
        .addresses_read()
        .acceleration_structures
        .get(&address)
        .copied()?;
    tables().referenced.insert(id);
    Some(id)
}

pub fn nv_acceleration_structure_at_handle(handle: u64) -> Option<ObjectId> {
    let id = {
        let objects = tables().pending_read();
        objects.iter().find_map(|(id, entry)| match &entry.object {
            Object::AccelerationStructure(structure)
                if structure.nv.as_ref().is_some_and(|nv| nv.handle == handle) =>
            {
                Some(*id)
            }
            _ => None,
        })?
    };
    tables().referenced.insert(id);
    Some(id)
}

pub fn note_serialized_host_span(pointer: usize, size: u64) {
    let mut spans = tables().serialized_host_spans_write();
    if let Some(existing) = spans.iter_mut().find(|(start, _)| *start == pointer) {
        existing.1 = size;
        return;
    }
    spans.push((pointer, size));
}

pub fn serialized_host_span(pointer: usize) -> Option<u64> {
    tables()
        .serialized_host_spans_read()
        .iter()
        .rev()
        .find_map(|(start, size)| {
            (pointer >= *start)
                .then(|| size.checked_sub((pointer - start) as u64))
                .flatten()
        })
}

pub fn note_acceleration_build(build: &AccelerationStructureBuild) {
    let update = build.mode == vk::BuildAccelerationStructureModeKHR::UPDATE.as_raw() as u32;
    let mut builds = tables().acceleration_builds_write();
    let chain = builds.entry(build.destination).or_default();
    if !update {
        chain.clear();
    }
    chain.push(build.clone());
}

pub fn note_acceleration_clone(source: ObjectId, destination: ObjectId, compact: bool) {
    let mut builds = tables().acceleration_builds_write();
    if compact {
        builds.remove(&destination);
        return;
    }
    let Some(chain) = builds.get(&source).cloned() else {
        builds.remove(&destination);
        return;
    };
    let chain = chain
        .into_iter()
        .map(|mut build| {
            build.destination = destination;
            build
        })
        .collect();
    builds.insert(destination, chain);
}

pub fn acceleration_backing(structure: ObjectId) -> Option<(ObjectId, u64)> {
    let entry = tables().pending_read();
    let object = entry.get(&structure)?;
    let Object::AccelerationStructure(structure) = &object.object else {
        return None;
    };
    structure
        .backing
        .filter(|backing| !backing.is_none())
        .map(|backing| (backing, structure.backing_offset))
}

pub fn note_micromap_build(build: &godray_model::vulkan::MicromapBuild) {
    let update = build.mode != vk::BuildMicromapModeEXT::BUILD.as_raw() as u32;
    let mut builds = tables().micromap_builds_write();
    let chain = builds.entry(build.destination).or_default();
    if !update {
        chain.clear();
    }
    chain.push(build.clone());
}

pub fn note_micromap_clone(source: ObjectId, destination: ObjectId) {
    let mut builds = tables().micromap_builds_write();
    let Some(chain) = builds.get(&source).cloned() else {
        builds.remove(&destination);
        return;
    };
    let chain = chain
        .into_iter()
        .map(|mut build| {
            build.destination = destination;
            build
        })
        .collect();
    builds.insert(destination, chain);
}

pub fn micromap_backing(micromap: ObjectId) -> Option<(ObjectId, u64)> {
    let entry = tables().pending_read();
    let object = entry.get(&micromap)?;
    let Object::Micromap(micromap) = &object.object else {
        return None;
    };
    micromap
        .backing
        .filter(|backing| !backing.is_none())
        .map(|backing| (backing, micromap.backing_offset))
}

pub fn micromap_inputs(targets: &mut BTreeSet<ObjectId>) {
    let chains: Vec<(ObjectId, Vec<godray_model::vulkan::MicromapBuild>)> = tables()
        .micromap_builds_read()
        .iter()
        .map(|(micromap, chain)| (*micromap, chain.clone()))
        .collect();
    let mut collected = Vec::new();
    for (micromap, chain) in chains {
        if !tables().pending_read().contains_key(&micromap) {
            continue;
        }
        for build in &chain {
            for slice in [build.data, build.triangle_array] {
                if !slice.buffer.is_none() {
                    collected.push(slice.buffer);
                }
            }
        }
    }
    targets.extend(collected);
}

pub fn acceleration_inputs(targets: &mut BTreeSet<ObjectId>) {
    let chains: Vec<(ObjectId, Vec<AccelerationStructureBuild>)> = tables()
        .acceleration_builds_read()
        .iter()
        .map(|(structure, chain)| (*structure, chain.clone()))
        .collect();
    let mut collected = Vec::new();
    for (structure, chain) in chains {
        if !tables().pending_read().contains_key(&structure) {
            continue;
        }
        for build in &chain {
            for geometry in &build.geometries {
                crate::layer::frame::collect_geometry_resources(geometry, &mut collected);
            }
        }
    }
    targets.extend(collected);
    let live: Vec<ObjectId> = tables()
        .pending_read()
        .values()
        .filter_map(|entry| match &entry.object {
            godray_model::vulkan::Object::AccelerationStructure(structure) => {
                structure.backing.filter(|backing| !backing.is_none())
            }
            _ => None,
        })
        .collect();
    targets.extend(live);
}

pub fn mapped_bytes_from_pointer(pointer: usize) -> Option<u64> {
    let table = tables().memory_maps_read();
    let (start, memory) = table.mapping_starts.range(..=pointer).next_back()?;
    let mapping = table.memory_maps.get(memory)?;
    let offset = u64::try_from(pointer.checked_sub(*start)?).ok()?;
    mapping.size.checked_sub(offset)
}

pub fn memory_at_pointer(pointer: usize, len: u64) -> Option<(ObjectId, u64)> {
    let resolved = {
        let table = tables().memory_maps_read();
        let (start, memory) = table.mapping_starts.range(..=pointer).next_back()?;
        let mapping = table.memory_maps.get(memory)?;
        let offset = pointer - start;
        if u64::try_from(offset).ok()? + len > mapping.size {
            return None;
        }
        (*memory, mapping.offset + offset as u64)
    };
    let id = tables().handles().id(ObjectKind::Memory, resolved.0)?;
    Some((id, resolved.1))
}

pub fn record_host_descriptor(mut write: HostDescriptorWrite) {
    let mut layer = layer();
    if !layer.capturing() {
        return;
    }
    write.sequence = layer.next_sequence();
    write.frame_index = layer.frame_index;
    tables()
        .host_descriptors
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .apply(&write);
    tables().push_meta_record(Record::HostDescriptor(write));
}

pub fn host_descriptor_spans(memory: ObjectId) -> Vec<(u64, u64)> {
    tables()
        .host_descriptors
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .spans_of(memory)
}

pub fn record_custom_border_color(mut event: CustomBorderColorEvent) {
    let mut layer = layer();
    if !layer.capturing() {
        return;
    }
    event.sequence = layer.next_sequence();
    event.frame_index = layer.frame_index;
    {
        let mut colors = tables()
            .border_colors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match event.op {
            CustomBorderColorOp::Register { index, color } => {
                colors.insert((event.device, index), color);
            }
            CustomBorderColorOp::Unregister { index } => {
                colors.remove(&(event.device, index));
            }
        }
    }
    tables().push_meta_record(Record::HostBorderColor(event));
}

pub fn memory_buffer_owners(memory: ObjectId) -> Vec<ObjectId> {
    let owners = tables()
        .memory_owners_read()
        .get(&memory)
        .cloned()
        .unwrap_or_default();
    owners
        .into_iter()
        .filter_map(|owner| {
            matches!(
                tables().resources_read().get(&owner.resource),
                Some(ResourceEntry::Buffer { .. })
            )
            .then_some(owner.resource)
        })
        .collect()
}

pub fn reference_resource(resource: ObjectId) {
    tables().referenced.insert(resource);
}

fn allocation_size(memory: vk::DeviceMemory) -> Option<u64> {
    let id = tables()
        .handles()
        .id(ObjectKind::Memory, memory.as_raw() as usize)?;
    match tables()
        .pending_read()
        .get(&id)
        .map(|entry| &entry.object)?
    {
        Object::Memory(allocation) => Some(allocation.allocation_size),
        _ => None,
    }
}

pub fn record_memory_map(
    memory: vk::DeviceMemory,
    offset: u64,
    size: u64,
    pointer: *mut std::ffi::c_void,
) -> *mut std::ffi::c_void {
    if pointer.is_null() {
        return pointer;
    }
    let imported_host = tables()
        .handles()
        .id(ObjectKind::Memory, memory.as_raw() as usize)
        .is_some_and(crate::layer::hostpointer::contains);
    if imported_host {
        return pointer;
    }
    let clamped = allocation_size(vk::DeviceMemory::from_raw(memory.as_raw()))
        .map(|total| size.min(total.saturating_sub(offset)))
        .unwrap_or(size);
    let shadow = (|| {
        let id = tables()
            .handles()
            .id(ObjectKind::Memory, memory.as_raw() as usize)?;
        let allocation = allocation_size(memory)?;
        crate::layer::watch::map(id, allocation, offset, clamped, pointer as usize)
    })();
    if shadow.is_none() {
        warning_now(format!(
            "memory object 0x{:x} could not be shadowed, so host writes to it are untracked",
            memory.as_raw()
        ));
    }
    let effective = shadow
        .map(|address| address as *mut std::ffi::c_void)
        .unwrap_or(pointer);
    let mut table = tables().memory_maps_write();
    if let Some(count) = table.memory_map_counts.get_mut(&(memory.as_raw() as usize)) {
        *count = count.saturating_add(1);
        return effective;
    }
    table.memory_maps.insert(
        memory.as_raw() as usize,
        crate::layer::memory::Mapping {
            memory,
            offset,
            size: clamped,
            pointer: effective as usize,
            real: pointer as usize,
        },
    );
    table
        .mapping_starts
        .insert(effective as usize, memory.as_raw() as usize);
    table.memory_map_counts.insert(memory.as_raw() as usize, 1);
    effective
}

fn forget_memory_map_in(table: &mut MemoryMapTable, key: usize) {
    let Some(count) = table.memory_map_counts.get_mut(&key) else {
        if let Some(mapping) = table.memory_maps.remove(&key) {
            table.mapping_starts.remove(&mapping.pointer);
        }
        return;
    };
    if *count > 1 {
        *count -= 1;
        return;
    }
    table.memory_map_counts.remove(&key);
    if let Some(mapping) = table.memory_maps.remove(&key) {
        table.mapping_starts.remove(&mapping.pointer);
    }
}

pub fn forget_memory_map_locked(table: &mut MemoryMapTable, memory: vk::DeviceMemory) {
    let imported_host = tables()
        .handles()
        .id(ObjectKind::Memory, memory.as_raw() as usize)
        .is_some_and(crate::layer::hostpointer::contains);
    if imported_host {
        return;
    }
    forget_memory_map_in(table, memory.as_raw() as usize);
}

pub fn record_host_pointer_mapping(memory: vk::DeviceMemory, pointer: usize, size: u64) {
    if pointer == 0 || memory.as_raw() == 0 {
        return;
    }
    let mut table = tables().memory_maps_write();
    let key = memory.as_raw() as usize;
    if table.memory_maps.contains_key(&key) {
        return;
    }
    table.memory_maps.insert(
        key,
        crate::layer::memory::Mapping {
            memory,
            offset: 0,
            size,
            pointer,
            real: pointer,
        },
    );
    table.mapping_starts.insert(pointer, key);
}

pub fn update_template_of(template: usize) -> Option<UpdateTemplateData> {
    tables().update_templates_read().get(&template).cloned()
}

pub fn layout_binding_counts(layout: ObjectId, variable: Option<u32>) -> Option<DescriptorCounts> {
    let object = tables().pending_read().get(&layout)?.object.clone();
    let Object::DescriptorSetLayout(layout) = object else {
        return None;
    };
    let mut entries = Vec::with_capacity(layout.bindings.len());
    for binding in &layout.bindings {
        let is_variable =
            binding.flags & vk::DescriptorBindingFlags::VARIABLE_DESCRIPTOR_COUNT.as_raw() != 0;
        let count = if is_variable {
            variable.unwrap_or(0)
        } else {
            binding.count
        };
        entries.push(godray_model::vulkan::DescriptorCount {
            binding: binding.binding,
            count,
        });
    }
    Some(DescriptorCounts::new(entries))
}

pub fn layout_binding_capacities(
    layout: ObjectId,
    counts: Option<&DescriptorCounts>,
) -> Option<Vec<BindingCapacity>> {
    let object = tables().pending_read().get(&layout)?.object.clone();
    let Object::DescriptorSetLayout(layout) = object else {
        return None;
    };
    const INLINE_UNIFORM: u32 = 1_000_138_000;
    let mut capacity: Vec<BindingCapacity> = layout
        .bindings
        .iter()
        .filter(|binding| binding.count > 0)
        .map(|binding| BindingCapacity {
            binding: binding.binding,
            count: counts
                .and_then(|counts| counts.get(binding.binding))
                .unwrap_or(binding.count),
            inline: binding.descriptor_type == INLINE_UNIFORM,
        })
        .collect();
    capacity.sort_by_key(|entry| entry.binding);
    Some(capacity)
}

pub fn descriptor_write_targets(
    set: ObjectId,
    binding: u32,
    array_element: u32,
    count: usize,
) -> Option<Vec<(u32, u32)>> {
    let object = tables().pending_read().get(&set)?.object.clone();
    let Object::DescriptorSet(descriptor_set) = object else {
        return None;
    };
    let capacity = layout_binding_capacities(descriptor_set.layout, Some(&descriptor_set.counts))?;
    Some(consecutive_targets(
        &capacity,
        binding,
        array_element,
        count,
    ))
}

pub fn push_descriptor_targets(
    layout: ObjectId,
    set: u32,
    binding: u32,
    array_element: u32,
    count: usize,
) -> Option<Vec<(u32, u32)>> {
    let object = tables().pending_read().get(&layout)?.object.clone();
    let Object::PipelineLayout(pipeline_layout) = object else {
        return None;
    };
    let set_layout = pipeline_layout.set_layouts.get(set as usize).copied()?;
    let capacity = layout_binding_capacities(set_layout, None)?;
    Some(consecutive_targets(
        &capacity,
        binding,
        array_element,
        count,
    ))
}

fn descriptor_slot_index(relative: u64, stride: u64) -> u32 {
    u32::try_from(relative / stride.max(1)).unwrap_or(u32::MAX)
}

fn descriptor_span_stride(
    writes: &[((ObjectId, u64), DescriptorWrite)],
    lower: u64,
    upper: u64,
    kind: DescriptorKind,
) -> u64 {
    writes
        .iter()
        .filter(|(key, write)| key.1 >= lower && key.1 < upper && write.kind == kind)
        .map(|(_, write)| write.size)
        .max()
        .unwrap_or(0)
}

pub fn resolve_descriptor_buffer_set_shared(
    buffer: ObjectId,
    offset: u64,
    layout: ObjectId,
) -> Result<DescriptorBufferSetResolve, String> {
    let buffer_object = tables()
        .pending_read()
        .get(&buffer)
        .map(|entry| entry.object.clone());
    let Some(Object::Buffer(buffer_object)) = buffer_object else {
        return Err(format!("buffer #{buffer} is not part of the capture"));
    };
    let Some(memory) = buffer_object.memory.memory else {
        return Err(format!("buffer #{buffer} has no memory binding"));
    };
    let layout_object = tables()
        .pending_read()
        .get(&layout)
        .map(|entry| entry.object.clone());
    let Some(Object::DescriptorSetLayout(layout_object)) = layout_object else {
        return Err(format!("set layout #{layout} is not part of the capture"));
    };
    let Some(descriptor_buffer) = layout_object.descriptor_buffer.as_ref() else {
        return Err(format!(
            "set layout #{layout} carries no descriptor buffer layout, so its content cannot be read back"
        ));
    };
    if descriptor_buffer.binding_offsets.len() != layout_object.bindings.len() {
        return Err(format!(
            "set layout #{layout} records {} binding offsets for {} bindings",
            descriptor_buffer.binding_offsets.len(),
            layout_object.bindings.len()
        ));
    }
    let base = buffer_object.memory.offset.saturating_add(offset);
    {
        let mut table = tables()
            .descriptor_writes
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        crate::layer::descblob::probe_region(
            &mut table,
            memory,
            base,
            base.saturating_add(descriptor_buffer.size),
        );
    }
    let (writes, molested) = {
        let table = tables()
            .descriptor_writes
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let writes: Vec<WriteEntry> = table
            .writes
            .range((memory, 0)..=(memory, u64::MAX))
            .map(|(key, write)| (*key, write.clone()))
            .collect();
        let molested = table.molested.get(&memory).cloned().unwrap_or_default();
        (writes, molested)
    };
    let span_stride = |lower: u64, upper: u64, kind: DescriptorKind| {
        descriptor_span_stride(&writes, lower, upper, kind)
    };
    let mut slots: Vec<(u64, usize)> = descriptor_buffer
        .binding_offsets
        .iter()
        .enumerate()
        .map(|(index, binding_offset)| (*binding_offset, index))
        .collect();
    slots.sort_unstable();
    let mut bindings = Vec::new();
    let mut counts = Vec::with_capacity(layout_object.bindings.len());
    let mut missing = 0usize;
    let mut unsupported = None;
    for (position, (start, index)) in slots.iter().enumerate() {
        let binding = &layout_object.bindings[*index];
        let end = slots
            .get(position + 1)
            .map(|(next, _)| *next)
            .unwrap_or(descriptor_buffer.size);
        let Some(declared) = DescriptorKind::from_vulkan(binding.descriptor_type) else {
            unsupported = Some(binding.descriptor_type);
            continue;
        };
        if declared == DescriptorKind::Mutable {
            unsupported = Some(binding.descriptor_type);
            continue;
        }
        let lower = base.saturating_add(*start);
        let upper = base.saturating_add(end).max(lower);
        let stride = span_stride(lower, upper, declared);
        let variable =
            binding.flags & vk::DescriptorBindingFlags::VARIABLE_DESCRIPTOR_COUNT.as_raw() != 0;
        let count = if variable {
            let span = end.saturating_sub(*start);
            match span.checked_div(stride) {
                None => binding.count,
                Some(0) => {
                    return Err(format!(
                        "set layout #{layout} variable binding {} spans {span} bytes, less than one {stride} byte descriptor",
                        binding.binding
                    ));
                }
                Some(quotient) => u32::try_from(quotient).unwrap_or(u32::MAX),
            }
        } else {
            binding.count
        };
        counts.push(godray_model::vulkan::DescriptorCount {
            binding: binding.binding,
            count,
        });
        let corrupted = molested.iter().any(|&(span_start, span_end)| {
            if span_end <= lower || span_start >= upper {
                return false;
            }
            !writes.iter().any(|(key, write)| {
                key.1 <= span_start && key.1.saturating_add(write.size) >= span_end
            })
        });
        if corrupted {
            return Err(format!(
                "host memory writes overwrote descriptor bytes of binding {} in set layout #{layout} outside the descriptor write API, so the descriptors there cannot be reconstructed",
                binding.binding
            ));
        }
        let mut slot_contents: BTreeMap<u32, &DescriptorWrite> = BTreeMap::new();
        for (key, write) in writes
            .iter()
            .filter(|(key, _)| key.1 >= lower && key.1 < upper)
        {
            if write.kind != declared {
                continue;
            }
            let relative = key.1.saturating_sub(lower);
            let array_index = descriptor_slot_index(relative, stride.max(write.size));
            if array_index >= count {
                continue;
            }
            slot_contents.entry(array_index).or_insert(write);
        }
        let written = u32::try_from(slot_contents.len()).unwrap_or(u32::MAX);
        for (array_index, write) in slot_contents {
            bindings.push(DescriptorBindingContent {
                binding: binding.binding,
                array_index,
                descriptor_type: declared,
                content: write.content.clone(),
            });
        }
        missing += count.saturating_sub(written) as usize;
    }
    if let Some(code) = unsupported {
        return Err(format!(
            "set layout #{layout} declares descriptor type {code}, which a descriptor buffer capture cannot express"
        ));
    }
    bindings.sort_by_key(|binding| (binding.binding, binding.array_index));
    bindings.dedup_by_key(|binding| (binding.binding, binding.array_index));
    Ok(DescriptorBufferSetResolve {
        bindings,
        counts: DescriptorCounts::new(counts),
        missing,
    })
}

pub struct Layer {
    pub request: Option<CaptureRequest>,
    pub capture_id: Option<u64>,
    pub frame_submitted: bool,
    pub spool: SpoolTarget,
    pub frames: ChunkSpool,
    pub last_frames: ChunkSpool,
    pub frame_open: bool,
    pub frame_index: u32,
    pub present_count: u32,
    pub presented_image: Option<ObjectId>,
    pub sequence: u64,
    pub boundary_taken: bool,
    pub warning_mark: usize,
    pub blocker_mark: usize,
    pub frame_recordings: BTreeSet<u32>,
    pub last_frame_recordings: BTreeSet<u32>,
    pub submitted_recordings: BTreeSet<u32>,
    pub last_submitted_recordings: BTreeSet<u32>,
    pub descriptor_sequence: u64,
    pub descriptor_buffer_sequences: HashMap<(ObjectId, u64, ObjectId), (u64, u64)>,
    pub last_referenced: HashSet<ObjectId>,
    pub frame: FrameResources,
    pub frame_queries: BTreeMap<ObjectId, BTreeSet<u32>>,
    pub clock_devices: HashSet<usize>,
    pub session_start: std::time::Instant,
    pub overhead: godray_model::vulkan::CaptureOverhead,
    pub gate: Arc<crate::layer::gate::Gate>,
    pub sparse_seed_done: bool,
    pub indirect2_declared: BTreeSet<(u32, u32)>,
    pub acceleration_declared: BTreeSet<(u32, u32)>,
    pub indirect_blocked: BTreeSet<u32>,
    pub host_written: BTreeSet<ObjectId>,
    pub acquired_semaphores: HashMap<ObjectId, AcquiredSemaphore>,
    pub frame_used_resources: BTreeSet<ObjectId>,
    pub frame_waited_semaphores: BTreeMap<usize, BTreeSet<ObjectId>>,
    pub content_stats: BTreeMap<u32, godray_model::ContentCaptureStats>,
    pub content_resources: BTreeSet<ObjectId>,
    pub baseline_objects: HashSet<ObjectId>,
}

#[derive(Clone, Copy)]
pub struct AcquiredSemaphore {
    pub canonical: ObjectId,
    pub semaphore: vk::Semaphore,
}

fn decode_query_results(
    layout: godray_model::vulkan::QueryResultLayout,
    count: u32,
    stride: u64,
    statuses: bool,
    data: *const std::ffi::c_void,
) -> (Vec<u64>, Option<Vec<bool>>) {
    let base = data.cast::<u8>();
    let read = |offset: u64| -> u64 {
        unsafe {
            if layout.width == 8 {
                std::ptr::read_unaligned(base.add(offset as usize).cast::<u64>())
            } else {
                u64::from(std::ptr::read_unaligned(
                    base.add(offset as usize).cast::<u32>(),
                ))
            }
        }
    };
    let mut values = Vec::with_capacity(count as usize * layout.counters as usize);
    let mut available = layout
        .availability
        .then(|| Vec::with_capacity(count as usize));
    for position in 0..count {
        let offset = u64::from(position) * stride;
        for value in 0..layout.counters {
            values.push(read(
                offset + layout.width * u64::from(layout.raw_value_index(value)),
            ));
        }
        if let Some(entries) = available.as_mut() {
            let raw = read(offset + layout.width * u64::from(layout.primary));
            let signed = if layout.width == 8 {
                raw as i64
            } else {
                i64::from((raw as u32) as i32)
            };
            entries.push(if statuses { signed > 0 } else { raw != 0 });
        }
    }
    (values, available)
}

impl Layer {
    fn new() -> Self {
        let request = match CaptureRequest::from_environment() {
            Ok(request) => request,
            Err(error) => {
                eprintln!("w layer configuration: {error}");
                None
            }
        };
        let spool = tables().spool.clone();
        Self {
            request,
            capture_id: None,
            frame_submitted: false,
            frames: ChunkSpool::new(&spool),
            last_frames: ChunkSpool::new(&spool),
            spool,
            frame_open: false,
            frame_index: 1,
            present_count: 0,
            presented_image: None,
            sequence: 0,
            boundary_taken: false,
            warning_mark: 0,
            blocker_mark: 0,
            frame_recordings: BTreeSet::new(),
            last_frame_recordings: BTreeSet::new(),
            submitted_recordings: BTreeSet::new(),
            last_submitted_recordings: BTreeSet::new(),
            descriptor_sequence: 0,
            descriptor_buffer_sequences: HashMap::new(),
            last_referenced: HashSet::new(),
            frame: FrameResources::default(),
            frame_queries: BTreeMap::new(),
            clock_devices: HashSet::new(),
            session_start: std::time::Instant::now(),
            overhead: godray_model::vulkan::CaptureOverhead::default(),
            gate: Arc::new(crate::layer::gate::Gate::default()),
            sparse_seed_done: false,
            indirect2_declared: BTreeSet::new(),
            acceleration_declared: BTreeSet::new(),
            host_written: BTreeSet::new(),
            indirect_blocked: BTreeSet::new(),
            acquired_semaphores: HashMap::new(),
            frame_used_resources: BTreeSet::new(),
            frame_waited_semaphores: BTreeMap::new(),
            content_stats: BTreeMap::new(),
            content_resources: BTreeSet::new(),
            baseline_objects: HashSet::new(),
        }
    }

    pub fn capturing(&self) -> bool {
        tables().capturing()
    }

    pub fn begin_submission(&mut self) -> Option<crate::layer::gate::Ticket> {
        if !self.capturing() {
            return None;
        }
        self.gate.enter()
    }

    pub fn session_nanos(&self) -> u64 {
        self.session_start
            .elapsed()
            .as_nanos()
            .min(u128::from(u64::MAX)) as u64
    }

    pub fn instance_next(&self, instance: vk::Instance) -> Option<InstanceNext> {
        instance_next(instance)
    }

    pub fn instance_for_physical_device(
        &self,
        physical_device: vk::PhysicalDevice,
    ) -> Option<vk::Instance> {
        let registry = tables().registry_read();
        if let Some(instance) = registry
            .physical_device_instances
            .get(&(physical_device.as_raw() as usize))
        {
            return Some(*instance);
        }
        if registry.instances.len() != 1 {
            return None;
        }
        registry
            .instances
            .keys()
            .next()
            .map(|key| vk::Instance::from_raw(*key as u64))
    }

    pub fn physical_device_index(&mut self, physical_device: vk::PhysicalDevice) -> u32 {
        let key = physical_device.as_raw() as usize;
        let mut registry = tables().registry_write();
        if let Some(data) = registry.physical_devices.get(&key) {
            return data.index;
        }
        let index = registry.physical_devices.len() as u32;
        registry
            .physical_devices
            .insert(key, PhysicalDeviceData::new(index));
        index
    }

    pub fn swapchain_image(
        &self,
        swapchain: vk::SwapchainKHR,
        image_index: u32,
    ) -> Option<ObjectId> {
        tables()
            .swapchains
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&(swapchain.as_raw() as usize))
            .and_then(|entry| entry.1.get(image_index as usize).copied())
    }

    pub fn record_acquire(
        &mut self,
        swapchain: vk::SwapchainKHR,
        image_index: u32,
        semaphore: Option<ObjectId>,
        device_mask: u32,
        queue: Option<vk::Queue>,
    ) {
        if !self.capturing() {
            return;
        }
        let image = self.swapchain_image(swapchain, image_index);
        if image.is_none() {
            self.warning(format!(
                "swapchain 0x{:x} acquired image {image_index} before its images were enumerated",
                swapchain.as_raw()
            ));
        }
        let sequence = self.reserve_sequence();
        if let Some(semaphore) = semaphore {
            note_binary_acquire(semaphore);
        }
        let swapchain_id = self.object_id(ObjectKind::Swapchain, swapchain.as_raw() as usize);
        if let Some(image) = image {
            self.set_image_layouts(
                image,
                &present_range(),
                vk::ImageLayout::PRESENT_SRC_KHR.as_raw() as u32,
            );
            self.frame.insert_host(image);
            match semaphore {
                Some(semaphore) if !semaphore.is_none() => {
                    let canonical = resolve_semaphore_alias(semaphore);
                    if let Some(handle) = tables().handles().handle(semaphore) {
                        self.acquired_semaphores.insert(
                            image,
                            AcquiredSemaphore {
                                canonical,
                                semaphore: vk::Semaphore::from_raw(handle as u64),
                            },
                        );
                    } else {
                        self.acquired_semaphores.remove(&image);
                    }
                }
                _ => {
                    self.acquired_semaphores.remove(&image);
                }
            }
        }
        self.extend_frame_stream(Record::Acquire(Acquire {
            sequence,
            queue: queue.map(|queue| self.queue_id_or_none(queue)).unwrap_or(0),
            swapchain: swapchain_id,
            image: image.unwrap_or(ObjectId::NONE),
            image_index,
            semaphore,
            device_mask,
            frame_index: self.present_count + 1,
        }));
    }

    pub fn queue_info(&self, queue: vk::Queue) -> Option<QueueInfo> {
        tables()
            .registry_read()
            .queues
            .get(&(queue.as_raw() as usize))
            .map(|data| data.info)
    }

    pub fn queue_id_or_none(&self, queue: vk::Queue) -> u32 {
        match self.queue_info(queue) {
            Some(info) => info.id,
            None => {
                warning_now(format!(
                    "queue 0x{:x} was never retrieved through vkGetDeviceQueue, so its activity is attributed to the host queue",
                    queue.as_raw()
                ));
                0
            }
        }
    }

    pub fn record(&mut self, record: Record) {
        if !self.capturing() {
            return;
        }
        self.push(record);
    }

    pub fn warning(&mut self, message: String) {
        warning_now(message);
    }

    pub fn object_id(&mut self, kind: ObjectKind, handle: usize) -> ObjectId {
        object_id_of(kind, handle)
    }

    pub fn blocker(&mut self, message: String) {
        if !self.capturing() {
            return;
        }
        blocker_now(message);
    }

    pub fn register_object(
        &mut self,
        device: vk::Device,
        kind: ObjectKind,
        handle: usize,
        object: Object,
        entry: ResourceEntry,
    ) -> ObjectId {
        register_object_shared(device, kind, handle, object, entry)
    }

    pub fn update_object(&mut self, id: ObjectId, update: impl FnOnce(&mut Object)) {
        update_object_shared(id, update);
    }

    pub fn refresh_object(&mut self, id: ObjectId) {
        if let Some(entry) = tables().pending_write().get_mut(&id) {
            entry.written = false;
        }
        write_object_shared(id);
    }

    fn write_object(&mut self, id: ObjectId) {
        write_object_shared(id);
    }

    pub fn destroy_object(&mut self, kind: ObjectKind, handle: usize) {
        destroy_object_shared(kind, handle);
    }

    pub fn reset_command_pool(&mut self, pool: usize) {
        let victims: Vec<u32> = {
            let mut write = tables().command_buffers_write();
            let mut victims = Vec::new();
            for data in write.values_mut() {
                if data.pool == pool {
                    victims.push(data.recording);
                    data.recording = 0;
                    data.entry = None;
                    data.epoch.invalidate();
                }
            }
            victims
        };
        for victim in victims {
            supersede_recording(victim);
        }
        self.retain_recordings();
    }

    pub fn references_recording(&self, recording: u32) -> bool {
        recording != 0
            && (self.frame_recordings.contains(&recording)
                || self.last_frame_recordings.contains(&recording)
                || self.submitted_recordings.contains(&recording)
                || self.last_submitted_recordings.contains(&recording))
    }

    pub fn retain_recordings(&mut self) {
        tables().recordings_write().retain(|id, entry| {
            let buffer = crate::layer::state::lock_recording(entry);
            !(buffer.superseded && !buffer.referenced && !self.references_recording(*id))
        });
    }

    pub fn destroy_command_pool(&mut self, pool: usize) {
        let command_buffers: Vec<usize> = tables()
            .command_buffers_read()
            .iter()
            .filter(|(_, data)| data.pool == pool)
            .map(|(handle, _)| *handle)
            .collect();
        let victims: Vec<u32> = {
            let mut write = tables().command_buffers_write();
            let mut victims = Vec::new();
            for handle in &command_buffers {
                if let Some(data) = write.get(handle) {
                    victims.push(data.recording);
                    data.epoch.invalidate();
                }
                write.remove(handle);
            }
            victims
        };
        for victim in victims {
            supersede_recording(victim);
        }
        for handle in command_buffers {
            self.destroy_object(ObjectKind::CommandBuffer, handle);
        }
        self.destroy_object(ObjectKind::CommandPool, pool);
    }

    pub fn record_query_results(
        &mut self,
        pool: ObjectId,
        device: usize,
        first: u32,
        count: u32,
        data_size: usize,
        data: *const std::ffi::c_void,
        stride: u64,
        flags: vk::QueryResultFlags,
    ) {
        if !self.capturing() || count == 0 {
            return;
        }
        let snapshot = tables()
            .pending_read()
            .get(&pool)
            .map(|entry| entry.object.clone());
        let Some(Object::QueryPool(query_pool)) = snapshot else {
            self.warning(format!(
                "query results of pool #{} were not recorded because capture holds no query pool object for it",
                pool.raw()
            ));
            return;
        };
        let primary = query_pool.counters();
        if primary == 0 {
            self.warning(format!(
                "query results of pool #{} were not recorded because the pool stores no counters",
                pool.raw()
            ));
            return;
        }
        let index = {
            let registry = tables().registry_read();
            registry
                .devices
                .get(&device)
                .and_then(|data| {
                    registry
                        .physical_devices
                        .get(&(data.physical_device.as_raw() as usize))
                })
                .map(|data| data.index)
                .unwrap_or(0)
        };
        let statuses = flags.contains(vk::QueryResultFlags::WITH_STATUS_KHR);
        let availability = statuses || flags.contains(vk::QueryResultFlags::WITH_AVAILABILITY);
        let layout =
            query_pool.result_layout(flags.contains(vk::QueryResultFlags::TYPE_64), availability);
        let slot = layout.slot();
        let extent = layout.extent(count, stride);
        if stride < slot && count > 1 {
            self.warning(format!(
                "query results of pool #{} for {count} queries were not recorded because a stride of {stride} bytes cannot hold a {slot} byte slot",
                pool.raw()
            ));
            return;
        }
        if u64::try_from(data_size).unwrap_or(0) < extent {
            self.warning(format!(
                "query results of pool #{} were not recorded because {data_size} bytes cannot hold the {extent} bytes of {count} queries",
                pool.raw()
            ));
            return;
        }
        let (values, available) = decode_query_results(layout, count, stride, statuses, data);
        let origin = QueryOrigin::Application;
        let sequence = self.reserve_sequence();
        let result = match QueryResult::new(
            pool,
            index,
            self.frame_index,
            first,
            count,
            layout.counters,
            self.query_period(index),
            self.query_valid_bits(index),
            origin,
            values,
            available,
            sequence,
        ) {
            Ok(result) => result,
            Err(error) => {
                self.warning(format!(
                    "query pool #{} result of {count} queries could not be recorded: {error}",
                    pool.raw()
                ));
                return;
            }
        };
        self.record(Record::QueryResult(result));
    }

    fn query_period(&self, device: u32) -> f32 {
        tables()
            .registry_read()
            .physical_devices
            .values()
            .find(|data| data.index == device)
            .map(|data| data.query_period)
            .unwrap_or(0.0)
    }

    pub fn record_query_clock(&mut self, device: vk::Device) {
        if !self.capturing() {
            return;
        }
        let handle = device.as_raw() as usize;
        let (calibrate, physical_device, index) = {
            let registry = tables().registry_read();
            let Some(device_data) = registry.devices.get(&handle) else {
                return;
            };
            let physical_device = device_data.physical_device;
            (
                device_data.next.get_calibrated_timestamps,
                physical_device,
                registry
                    .physical_devices
                    .get(&(physical_device.as_raw() as usize))
                    .map(|data| data.index),
            )
        };
        let instance = self.instance_for_physical_device(physical_device);
        let period = index.map(|index| self.query_period(index)).unwrap_or(0.0);
        let valid_bits = index
            .map(|index| self.query_valid_bits(index))
            .unwrap_or(64);
        let Some(calibrate) = calibrate else {
            return;
        };
        let Some(index) = index else {
            return;
        };
        let Some(instance) = instance else {
            return;
        };
        let Some(enumerator) = self
            .instance_next(instance)
            .and_then(|next| next.get_physical_device_calibrateable_time_domains)
        else {
            return;
        };
        let mut count = 0u32;
        if unsafe { enumerator(physical_device, &mut count, std::ptr::null_mut()) }
            != vk::Result::SUCCESS
            || count == 0
        {
            return;
        }
        let mut domains = vec![0i32; count as usize];
        if unsafe { enumerator(physical_device, &mut count, domains.as_mut_ptr()) }
            != vk::Result::SUCCESS
        {
            return;
        }
        domains.truncate(count as usize);
        let wanted: Vec<godray_model::vulkan::TimeDomain> = domains
            .iter()
            .filter_map(|code| godray_model::vulkan::TimeDomain::from_vulkan(*code))
            .collect();
        if wanted.is_empty() {
            return;
        }
        let infos: Vec<vk::CalibratedTimestampInfoKHR<'_>> = wanted
            .iter()
            .map(|domain| {
                vk::CalibratedTimestampInfoKHR::default()
                    .time_domain(vk::TimeDomainKHR::from_raw(domain.vulkan_code()))
            })
            .collect();
        let mut readings = vec![0u64; infos.len()];
        let mut deviation = 0u64;
        if unsafe {
            calibrate(
                device,
                infos.len() as u32,
                infos.as_ptr(),
                readings.as_mut_ptr(),
                &mut deviation,
            )
        } != vk::Result::SUCCESS
        {
            return;
        }
        let clock = QueryClock {
            device: index,
            period,
            valid_bits,
            max_deviation: deviation,
            calibrations: wanted
                .into_iter()
                .zip(readings)
                .map(|(domain, reading)| QueryCalibration { domain, reading })
                .collect(),
        };
        self.record(Record::QueryClock(clock));
    }

    fn query_valid_bits(&self, device: u32) -> u32 {
        tables()
            .registry_read()
            .physical_devices
            .values()
            .find(|data| data.index == device)
            .map(|data| data.query_valid_bits)
            .unwrap_or(64)
    }

    pub fn set_image_layouts(&mut self, image: ObjectId, range: &SubresourceRange, layout: u32) {
        set_image_layouts_shared(image, range, layout);
    }

    pub fn record_host_image(&mut self, mut event: godray_model::vulkan::HostImageEvent) {
        if !self.capturing() || self.boundary_taken {
            return;
        }
        self.ensure_frame_open();
        for image in event.images() {
            self.frame.insert_host(image);
        }
        event.sequence = self.next_frame_sequence();
        event.frame_index = self.frame_index;
        self.extend_frame_stream(Record::HostImage(event));
    }

    fn next_frame_sequence(&mut self) -> u64 {
        self.sequence = self.sequence.saturating_add(1);
        self.sequence
    }

    pub fn reserve_sequence(&mut self) -> u64 {
        self.sequence = self.sequence.saturating_add(1);
        self.sequence
    }

    pub fn physical_device_of(&self, device: vk::Device) -> Option<vk::PhysicalDevice> {
        tables()
            .registry_read()
            .devices
            .get(&(device.as_raw() as usize))
            .map(|data| data.physical_device)
    }

    pub fn format_supports_transfer(
        &mut self,
        device: vk::Device,
        format: vk::Format,
        tiling: vk::ImageTiling,
    ) -> bool {
        let Some(properties) = self.format_properties(device, format) else {
            return false;
        };
        let features = match tiling {
            vk::ImageTiling::LINEAR => properties.linear_tiling_features,
            _ => properties.optimal_tiling_features,
        };
        features.contains(vk::FormatFeatureFlags::TRANSFER_SRC)
    }

    fn format_properties(
        &mut self,
        device: vk::Device,
        format: vk::Format,
    ) -> Option<vk::FormatProperties> {
        let physical = self.physical_device_of(device)?;
        let key = (physical.as_raw() as usize, format.as_raw());
        {
            let caches = tables()
                .format_caches
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(properties) = caches.format_properties.get(&key) {
                return Some(*properties);
            }
        }
        let instance = self.instance_for_physical_device(physical)?;
        let next = self.instance_next(instance)?;
        let mut properties = vk::FormatProperties::default();
        unsafe { (next.get_physical_device_format_properties)(physical, format, &mut properties) };
        tables()
            .format_caches
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .format_properties
            .insert(key, properties);
        Some(properties)
    }

    pub fn host_memory_of_image(&self, id: ObjectId) -> Option<crate::layer::memory::HostMemory> {
        let pending = tables().pending_read();
        let device = match tables().resources_read().get(&id) {
            Some(ResourceEntry::Image {
                device,
                linear: true,
                ..
            }) => *device,
            _ => return None,
        };
        let Object::Image(image) = &pending.get(&id)?.object else {
            return None;
        };
        let memory_id = image.memory.memory?;
        let memory_offset = image.memory.offset;
        let Object::Memory(allocation) = &pending.get(&memory_id)?.object else {
            return None;
        };
        let allocation_size = allocation.allocation_size;
        let memory_type_index = allocation.memory_type_index;
        drop(pending);
        let registry = tables().registry_read();
        let physical = registry.devices.get(&device)?.physical_device;
        let type_index = usize::try_from(memory_type_index).ok()?;
        let type_flags = registry
            .physical_devices
            .get(&(physical.as_raw() as usize))?
            .memory_types
            .get(type_index)?
            .flags;
        drop(registry);
        let flags = vk::MemoryPropertyFlags::from_raw(type_flags);
        if !flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE) {
            return None;
        }
        let handle = tables().handles().handle(memory_id)?;
        Some(crate::layer::memory::HostMemory {
            memory: vk::DeviceMemory::from_raw(handle as u64),
            offset: memory_offset,
            size: allocation_size,
        })
    }

    pub fn forget_descriptor_set(&mut self, set: ObjectId) {
        tables()
            .descriptor_sets
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&set);
        tables()
            .descriptor_sequences
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|(candidate, _), _| *candidate != set);
        if let Some(handle) = tables().handles().handle(set) {
            self.destroy_object(ObjectKind::DescriptorSet, handle);
        }
    }

    pub fn forget_descriptor_sets(&mut self, sets: &[ObjectId]) {
        for set in sets {
            self.forget_descriptor_set(*set);
        }
    }

    pub fn flush_objects(&mut self) {
        if !tables().capturing() || !tables().request_active() {
            return;
        }
        let ids: Vec<ObjectId> = tables().pending_read().keys().copied().collect();
        for id in ids {
            self.write_object(id);
        }
        let retired: Vec<(ObjectId, Option<u32>, String, Object, u32)> = {
            let mut graph = tables()
                .object_graph
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut items = Vec::new();
            for (&id, entry) in graph.retired.iter_mut() {
                if entry.written {
                    continue;
                }
                entry.written = true;
                items.push((
                    id,
                    entry.device,
                    entry.name.clone(),
                    entry.object.clone(),
                    entry.stack,
                ));
            }
            items
        };
        for (id, device, name, object, stack) in retired {
            tables().push_object_record_for(
                id,
                Record::ObjectCreated {
                    id,
                    device,
                    name,
                    object: Box::new(object),
                },
            );
            if stack != 0 {
                tables().push_object_record_for(
                    id,
                    Record::ResourceStack {
                        resource: id,
                        stack,
                    },
                );
            }
        }
    }

    fn push(&mut self, record: Record) {
        match record_object_key(&record) {
            Some(id) => tables().push_object_record_for(id, record),
            None => tables().push_meta_record(record),
        }
    }
}

fn depth_stencil_format(format: u32) -> bool {
    PixelFormat::from_vulkan_raw(format)
        .is_some_and(|format| format.is_depth() || matches!(format, PixelFormat::S8Uint))
}

pub fn present_range() -> SubresourceRange {
    SubresourceRange {
        aspect: 1,
        base_mip_level: 0,
        level_count: godray_model::vulkan::layout::REMAINING_MIP_LEVELS,
        base_array_layer: 0,
        layer_count: godray_model::vulkan::layout::REMAINING_ARRAY_LAYERS,
    }
}

static LAYER: OnceLock<Mutex<Layer>> = OnceLock::new();

pub fn layer() -> MutexGuard<'static, Layer> {
    LAYER
        .get_or_init(|| Mutex::new(Layer::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn object_of(kind: ObjectKind, handle: usize) -> Option<ObjectId> {
    tables().handles().id(kind, handle)
}

pub fn descriptor_bindings(set: ObjectId) -> Option<Arc<Vec<DescriptorBindingContent>>> {
    tables()
        .descriptor_sets
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&set)
        .map(|state| Arc::clone(&state.bindings))
}

pub fn descriptor_write_generation() -> u64 {
    tables()
        .descriptor_writes
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .generation
}

pub fn render_pass_attachments(handle: vk::RenderPass) -> Vec<(u32, u32)> {
    let id = object_of(ObjectKind::RenderPass, handle.as_raw() as usize);
    let Some(id) = id else {
        return Vec::new();
    };
    render_pass_of(id)
        .map(|pass| {
            pass.attachments
                .iter()
                .map(|attachment| (attachment.format, attachment.samples))
                .collect()
        })
        .unwrap_or_default()
}

pub fn buffer_transfer_readable_shared(buffer: ObjectId) -> bool {
    matches!(
        tables().resources_read().get(&buffer),
        Some(ResourceEntry::Buffer { readable: true, .. })
    )
}

pub fn image_transfer_readable_shared(image: ObjectId) -> bool {
    matches!(
        tables().resources_read().get(&image),
        Some(ResourceEntry::Image { readable: true, .. })
    )
}

pub fn set_image_android_shared(
    image: ObjectId,
    android: Option<crate::layer::android::AndroidImport>,
) {
    let mut resources = tables().resources_write();
    if let Some(ResourceEntry::Image { android: slot, .. }) = resources.get_mut(&image) {
        *slot = android;
    }
}

pub fn set_image_layouts_shared(image: ObjectId, range: &SubresourceRange, layout: u32) {
    let touched = {
        let mut resources = tables().resources_write();
        match resources.get_mut(&image) {
            Some(ResourceEntry::Image { layouts, .. }) => {
                layouts.set(range, layout);
                true
            }
            _ => false,
        }
    };
    if touched {
        tables().referenced.insert(image);
    }
}

pub fn record_host_image(event: godray_model::vulkan::HostImageEvent) {
    layer().record_host_image(event);
}

type DeviceDispatch = RwLock<HashMap<usize, Arc<DeviceNext>>>;

fn device_dispatch() -> &'static DeviceDispatch {
    static TABLE: OnceLock<DeviceDispatch> = OnceLock::new();
    TABLE.get_or_init(|| RwLock::new(HashMap::new()))
}

pub fn attach_device(device: vk::Device, next: Arc<DeviceNext>) {
    device_dispatch()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(device.as_raw() as usize, next);
}

pub fn detach_device(device: vk::Device) {
    device_dispatch()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&(device.as_raw() as usize));
}

pub fn next_function<F>(function: Option<F>, name: &'static str) -> Option<F> {
    if function.is_none() {
        blocker_now(format!(
            "the capture called {name} but the driver below the layer exposes no such entry point, so the call could be neither forwarded nor recorded and the frame it belongs to is incomplete"
        ));
    }
    function
}

pub fn warning_now(message: String) {
    tables().push_warning(message);
}

pub fn blocker_now(message: String) {
    tables().push_blocker(message);
}

pub fn capture_fault(message: String) {
    tables().fault(message);
}

pub fn record_error(error: godray_model::Error) -> godray_format::Error {
    godray_format::Error::RecordEncoding(error.to_string())
}

pub fn instance_next(instance: vk::Instance) -> Option<InstanceNext> {
    tables()
        .registry_read()
        .instances
        .get(&(instance.as_raw() as usize))
        .map(|data| data.next)
}

pub fn instance_api_version_shared(instance: vk::Instance) -> Option<u32> {
    tables()
        .registry_read()
        .instances
        .get(&(instance.as_raw() as usize))
        .map(|data| data.api_version)
}

pub fn device_next(device: vk::Device) -> Option<Arc<DeviceNext>> {
    tables()
        .registry_read()
        .devices
        .get(&(device.as_raw() as usize))
        .map(|data| Arc::clone(&data.next))
}

pub fn physical_device_data(physical_device: vk::PhysicalDevice) -> Option<PhysicalDeviceData> {
    tables()
        .registry_read()
        .physical_devices
        .get(&(physical_device.as_raw() as usize))
        .cloned()
}

pub fn physical_device_of_shared(device: vk::Device) -> Option<vk::PhysicalDevice> {
    tables()
        .registry_read()
        .devices
        .get(&(device.as_raw() as usize))
        .map(|data| data.physical_device)
}

pub fn register_swapchain_shared(swapchain: vk::SwapchainKHR, template: SwapchainTemplate) {
    tables()
        .swapchains
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(swapchain.as_raw() as usize, (template, Vec::new()));
}

pub fn swapchain_template_shared(swapchain: vk::SwapchainKHR) -> Option<SwapchainTemplate> {
    tables()
        .swapchains
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&(swapchain.as_raw() as usize))
        .map(|entry| entry.0.clone())
}

pub fn unregister_swapchain_shared(swapchain: vk::SwapchainKHR) -> Vec<ObjectId> {
    tables()
        .swapchains
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&(swapchain.as_raw() as usize))
        .map(|entry| entry.1)
        .unwrap_or_default()
}

pub fn swapchain_has_image_shared(swapchain: vk::SwapchainKHR, image: ObjectId) -> bool {
    tables()
        .swapchains
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&(swapchain.as_raw() as usize))
        .is_some_and(|entry| entry.1.contains(&image))
}

pub fn replace_resource_entry_shared(id: ObjectId, entry: ResourceEntry) {
    tables().resources_write().insert(id, entry);
}

pub fn register_swapchain_image_shared(swapchain: vk::SwapchainKHR, image: ObjectId) {
    if image.raw() == 0 && !tables().resources_read().contains_key(&image) {
        return;
    }
    let key = swapchain.as_raw() as usize;
    let mut table = tables()
        .swapchains
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for (other, entry) in table.iter_mut() {
        if *other != key {
            entry.1.retain(|existing| *existing != image);
        }
    }
    if let Some(entry) = table.get_mut(&key)
        && !entry.1.contains(&image)
    {
        entry.1.push(image);
    }
}

pub fn set_acceleration_structure_size_shared(id: ObjectId, size: u64) {
    update_object_shared(id, |object| {
        if let Object::AccelerationStructure(structure) = object
            && structure.nv.is_some()
        {
            structure.size = size;
        }
    });
}

pub fn set_acceleration_structure_nv_handle_shared(id: ObjectId, handle: u64) {
    update_object_shared(id, |object| {
        if let Object::AccelerationStructure(structure) = object
            && let Some(nv) = structure.nv.as_mut()
        {
            nv.handle = handle;
        }
    });
}

pub fn set_acceleration_structure_address_shared(id: ObjectId, address: u64) {
    let mut previous = 0;
    update_object_shared(id, |object| {
        if let Object::AccelerationStructure(structure) = object {
            previous = structure.device_address;
            structure.device_address = address;
        }
    });
    if previous == address {
        return;
    }
    {
        let mut addresses = tables().addresses_write();
        if previous != 0 {
            addresses.acceleration_structures.remove(&previous);
        }
        if address != 0 {
            addresses.acceleration_structures.insert(address, id);
        }
    }
}

pub fn forget_descriptor_sets_shared(sets: &[ObjectId]) {
    for set in sets {
        tables()
            .descriptor_sets
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(set);
        tables()
            .descriptor_sequences
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|(candidate, _), _| candidate != set);
        if let Some(handle) = tables().handles().handle(*set) {
            destroy_object_shared(ObjectKind::DescriptorSet, handle);
        }
    }
}

pub fn forget_descriptor_pool_shared(pool: usize) {
    let sets: Vec<ObjectId> = tables()
        .descriptor_sets
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .filter(|(_, state)| state.pool == pool)
        .map(|(set, _)| *set)
        .collect();
    forget_descriptor_sets_shared(&sets);
}

pub fn device_features_shared(device: vk::Device) -> Option<DeviceFeatures> {
    tables()
        .registry_read()
        .devices
        .get(&(device.as_raw() as usize))
        .map(|data| data.features)
}

pub fn image_format_supports_shared(
    device: vk::Device,
    info: &vk::ImageCreateInfo<'_>,
    usage: vk::ImageUsageFlags,
) -> bool {
    let Some(physical) = physical_device_of_shared(device) else {
        return false;
    };
    let Some(instance) = instance_for_physical_device(physical) else {
        return false;
    };
    let Some(next) = instance_next(instance) else {
        return false;
    };
    let key = FormatQuery {
        physical: physical.as_raw() as usize,
        format: info.format.as_raw(),
        image_type: info.image_type.as_raw(),
        tiling: info.tiling.as_raw(),
        usage: usage.as_raw(),
        flags: info.flags.as_raw(),
    };
    {
        let caches = tables()
            .format_caches
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(answer) = caches.image_format.get(&key) {
            return *answer;
        }
    }
    let answer = match next.get_physical_device_image_format_properties2 {
        Some(query) => {
            let mut properties = vk::ImageFormatProperties2::default();
            let query_info = vk::PhysicalDeviceImageFormatInfo2::default()
                .format(info.format)
                .ty(info.image_type)
                .tiling(info.tiling)
                .usage(usage)
                .flags(info.flags);
            let result = unsafe {
                query(
                    physical,
                    (&raw const query_info).cast(),
                    (&raw mut properties).cast(),
                )
            };
            result == vk::Result::SUCCESS
        }
        None => {
            let mut properties = vk::ImageFormatProperties::default();
            let result = unsafe {
                (next.get_physical_device_image_format_properties)(
                    physical,
                    info.format,
                    info.image_type,
                    info.tiling,
                    usage,
                    info.flags,
                    &mut properties,
                )
            };
            result == vk::Result::SUCCESS
        }
    };
    tables()
        .format_caches
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .image_format
        .insert(key, answer);
    answer
}

static DISCOVERED_TARGETS: std::sync::Mutex<BTreeSet<godray_core::ObjectId>> =
    std::sync::Mutex::new(BTreeSet::new());

pub fn note_discovered_target(target: godray_core::ObjectId) {
    DISCOVERED_TARGETS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(target);
}

pub fn discovered_targets() -> BTreeSet<ObjectId> {
    DISCOVERED_TARGETS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

pub fn clear_discovered_targets() {
    DISCOVERED_TARGETS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
}

static HOST_DESCRIPTOR_RESOURCES: std::sync::Mutex<BTreeSet<ObjectId>> =
    std::sync::Mutex::new(BTreeSet::new());

pub fn note_host_descriptor_resource(resource: ObjectId) {
    HOST_DESCRIPTOR_RESOURCES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(resource);
}

pub fn host_descriptor_resources() -> BTreeSet<ObjectId> {
    HOST_DESCRIPTOR_RESOURCES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

pub fn clear_host_descriptor_resources() {
    HOST_DESCRIPTOR_RESOURCES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
    let mut descriptors = tables()
        .host_descriptors
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    descriptors.records.clear();
    descriptors.samplers.clear();
    descriptors.spans.clear();
}

static OPTICAL_FLOW_RESOURCES: std::sync::Mutex<BTreeSet<ObjectId>> =
    std::sync::Mutex::new(BTreeSet::new());

pub fn note_optical_flow_resource(resource: ObjectId) {
    OPTICAL_FLOW_RESOURCES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(resource);
}

pub fn optical_flow_resources() -> BTreeSet<ObjectId> {
    OPTICAL_FLOW_RESOURCES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

pub fn clear_optical_flow_resources() {
    OPTICAL_FLOW_RESOURCES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
}

pub fn optical_flow_bindings(session: ObjectId) -> OpticalFlowBindings {
    tables()
        .optical_flow_sessions
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&session)
        .copied()
        .unwrap_or([None; 9])
}

pub fn set_optical_flow_binding(session: ObjectId, binding: u32, view: ObjectId, layout: u32) {
    let mut table = tables()
        .optical_flow_sessions
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let slots: &mut OpticalFlowBindings = table.entry(session).or_insert([None; 9]);
    if binding == 0 || binding >= 9 {
        return;
    }
    slots[binding as usize] = (!view.is_none()).then_some((view, layout));
}

pub fn record_shader_group_handles_shared(
    pipeline: ObjectId,
    first: u32,
    groups: u32,
    data: Vec<u8>,
) {
    if !tables().capturing() {
        return;
    }
    tables().push_object_record_for(
        pipeline,
        Record::ShaderGroupHandles {
            pipeline,
            first,
            groups,
            data,
        },
    );
}

pub fn destroy_resource_shared(kind: ObjectKind, id: ObjectId) {
    if let Some(handle) = tables().handles().handle(id) {
        destroy_object_shared(kind, handle);
    }
}

pub fn register_instance_shared(instance: vk::Instance, next: InstanceNext, api_version: u32) {
    tables().registry_write().instances.insert(
        instance.as_raw() as usize,
        InstanceData {
            next,
            api_version,
            debug_messenger: None,
        },
    );
}

pub fn set_instance_debug_messenger(instance: vk::Instance, messenger: vk::DebugUtilsMessengerEXT) {
    if let Some(data) = tables()
        .registry_write()
        .instances
        .get_mut(&(instance.as_raw() as usize))
    {
        data.debug_messenger = Some(messenger);
    }
}

pub fn take_instance_debug_messenger(instance: vk::Instance) -> Option<vk::DebugUtilsMessengerEXT> {
    tables()
        .registry_write()
        .instances
        .get_mut(&(instance.as_raw() as usize))
        .and_then(|data| data.debug_messenger.take())
}

pub fn unregister_instance_shared(instance: vk::Instance) {
    tables()
        .registry_write()
        .instances
        .remove(&(instance.as_raw() as usize));
}

pub fn physical_device_index_shared(physical_device: vk::PhysicalDevice) -> u32 {
    let key = physical_device.as_raw() as usize;
    let mut registry = tables().registry_write();
    if let Some(data) = registry.physical_devices.get(&key) {
        return data.index;
    }
    let index = registry.physical_devices.len() as u32;
    registry
        .physical_devices
        .insert(key, PhysicalDeviceData::new(index));
    index
}

pub fn claim_driver_state_shared(physical_device: vk::PhysicalDevice) -> Option<u32> {
    let key = physical_device.as_raw() as usize;
    let index = physical_device_index_shared(physical_device);
    let mut registry = tables().registry_write();
    let data = registry
        .physical_devices
        .entry(key)
        .or_insert_with(|| PhysicalDeviceData::new(index));
    if data.driver_state_captured {
        return None;
    }
    data.driver_state_captured = true;
    Some(data.index)
}

pub fn register_physical_devices_shared(
    instance: vk::Instance,
    devices: impl Iterator<Item = vk::PhysicalDevice>,
) {
    for device in devices {
        tables()
            .registry_write()
            .physical_device_instances
            .insert(device.as_raw() as usize, instance);
        physical_device_index_shared(device);
    }
}

pub fn update_physical_device_shared(
    physical_device: vk::PhysicalDevice,
    update: impl FnOnce(&mut PhysicalDeviceData) -> bool,
) {
    let key = physical_device.as_raw() as usize;
    let index = physical_device_index_shared(physical_device);
    let mut registry = tables().registry_write();
    let data = registry
        .physical_devices
        .entry(key)
        .or_insert_with(|| PhysicalDeviceData::new(index));
    let changed = update(data);
    let snapshot = changed.then(|| data.snapshot());
    drop(registry);
    if let Some(snapshot) = snapshot {
        tables().push_meta_record(Record::PhysicalDevice(snapshot));
    }
}

pub fn mark_presenting_device(device: vk::Device) {
    let mut registry = tables().registry_write();
    if let Some(data) = registry.devices.get_mut(&(device.as_raw() as usize)) {
        data.has_swapchain = true;
    }
}

pub fn device_destroy_flushes_capture(device: vk::Device) -> bool {
    let registry = tables().registry_read();
    let handle = device.as_raw() as usize;
    let Some(data) = registry.devices.get(&handle) else {
        return false;
    };
    data.has_swapchain
        && registry
            .devices
            .iter()
            .filter(|(raw, other)| **raw != handle && other.has_swapchain)
            .count()
            == 0
}

pub fn begin_capture_session() {
    let tables = tables();
    let (device_records, queue_records, device_remap) = {
        let mut registry = tables.registry_write();
        let mut devices: Vec<(u32, usize)> = registry
            .devices
            .iter()
            .map(|(handle, data)| (data.index, *handle))
            .collect();
        devices.sort_unstable();
        let mut device_remap = BTreeMap::new();
        let mut device_records = Vec::with_capacity(devices.len());
        for (position, (old, handle)) in devices.iter().enumerate() {
            let index = position as u32;
            device_remap.insert(*old, index);
            let data = registry
                .devices
                .get_mut(handle)
                .expect("registered device handle is present");
            data.index = index;
            device_records.push(data.info.clone());
        }
        registry.device_sequence = devices.len() as u32;
        let mut queues: Vec<(u32, usize)> = registry
            .queues
            .iter()
            .map(|(handle, data)| (data.info.id, *handle))
            .collect();
        queues.sort_unstable();
        let mut queue_records = Vec::with_capacity(queues.len());
        for (position, (_, handle)) in queues.iter().enumerate() {
            let data = registry
                .queues
                .get_mut(handle)
                .expect("registered queue handle is present");
            data.info.id = position as u32;
            data.info.device = device_remap[&data.info.device];
            queue_records.push(data.info);
        }
        tables
            .queue_sequence
            .store(queues.len() as u32, std::sync::atomic::Ordering::Relaxed);
        (device_records, queue_records, device_remap)
    };
    {
        let mut pending = tables.pending_write();
        for entry in pending.values_mut() {
            if let Some(device) = entry.device.as_mut()
                && let Some(remapped) = device_remap.get(device)
            {
                *device = *remapped;
            }
        }
    }
    {
        let mut graph = tables
            .object_graph
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for entry in graph.retired.values_mut() {
            if let Some(device) = entry.device.as_mut()
                && let Some(remapped) = device_remap.get(device)
            {
                *device = *remapped;
            }
        }
    }
    let drop_device_and_queue = |spool: &mut ChunkSpool| {
        if spool.is_empty() {
            return;
        }
        let Ok(filtered) = spool.filter(|id, payload| {
            let Ok(record) = Record::decode(id, payload) else {
                return true;
            };
            !matches!(record, Record::Device(_) | Record::Queue(_))
        }) else {
            return;
        };
        *spool = filtered;
    };
    for shard in &tables.object_spools {
        let mut spool = shard
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        drop_device_and_queue(&mut spool);
    }
    for shard in &tables.event_spools {
        let mut spool = shard
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        drop_device_and_queue(&mut spool);
    }
    for info in device_records {
        tables.push_meta_record(Record::Device(info));
    }
    for info in queue_records {
        tables.push_meta_record(Record::Queue(info));
    }
}

pub fn register_device_shared(device: vk::Device, data: DeviceData, info: DeviceInfo) {
    {
        let mut registry = tables().registry_write();
        let index = registry.device_sequence;
        registry.device_sequence = registry.device_sequence.saturating_add(1);
        let mut data = data;
        data.index = index;
        registry.devices.insert(device.as_raw() as usize, data);
        tables().push_meta_record(Record::Device(info));
    }
}

pub fn unregister_device_shared(device: vk::Device) {
    let handle = device.as_raw() as usize;
    let mut registry = tables().registry_write();
    let device_data = registry.devices.remove(&handle);
    let queues: Vec<Option<Arc<crate::layer::timelines::QueueSync>>> = registry
        .queues
        .values()
        .filter(|data| data.device == handle)
        .map(|data| data.sync.clone())
        .collect();
    registry.queues.retain(|_, data| data.device != handle);
    drop(registry);
    if let Some(data) = device_data {
        for sync in queues.into_iter().flatten() {
            crate::layer::timelines::detach(&data.ash, &sync);
        }
    }
}

pub fn device_queue_syncs(device: usize) -> Vec<(usize, Arc<crate::layer::timelines::QueueSync>)> {
    tables()
        .registry_read()
        .queues
        .iter()
        .filter(|(_, data)| data.device == device)
        .filter_map(|(queue, data)| data.sync.as_ref().map(|sync| (*queue, Arc::clone(sync))))
        .collect()
}

pub fn instance_for_physical_device_shared(
    physical_device: vk::PhysicalDevice,
) -> Option<vk::Instance> {
    let registry = tables().registry_read();
    if let Some(instance) = registry
        .physical_device_instances
        .get(&(physical_device.as_raw() as usize))
    {
        return Some(*instance);
    }
    if registry.instances.len() != 1 {
        return None;
    }
    registry
        .instances
        .keys()
        .next()
        .map(|key| vk::Instance::from_raw(*key as u64))
}

pub fn pipeline_kind_shared(handle: usize) -> Option<ObjectKind> {
    let handles = tables().handles();
    if handles.contains(ObjectKind::GraphicsPipeline, handle) {
        return Some(ObjectKind::GraphicsPipeline);
    }
    if handles.contains(ObjectKind::ComputePipeline, handle) {
        return Some(ObjectKind::ComputePipeline);
    }
    if handles.contains(ObjectKind::ExecutionGraphPipeline, handle) {
        return Some(ObjectKind::ExecutionGraphPipeline);
    }
    if handles.contains(ObjectKind::RayTracingPipeline, handle) {
        return Some(ObjectKind::RayTracingPipeline);
    }
    if handles.contains(ObjectKind::DataGraphPipeline, handle) {
        return Some(ObjectKind::DataGraphPipeline);
    }
    None
}

pub fn probe_linear_image_shared(device: vk::Device, id: ObjectId) {
    let (linear, mip_levels, array_layers) = {
        let resources = tables().resources_read();
        match resources.get(&id) {
            Some(ResourceEntry::Image {
                linear,
                mip_levels,
                array_layers,
                ..
            }) => (*linear, *mip_levels, *array_layers),
            _ => return,
        }
    };
    if !linear {
        return;
    }
    let Some(handle) = tables().handles().handle(id) else {
        return;
    };
    probe_image_subresource_layout_shared(
        device,
        vk::Image::from_raw(handle as u64),
        mip_levels,
        array_layers,
    );
}

pub fn probe_image_subresource_layout_shared(
    device: vk::Device,
    image: vk::Image,
    mip_levels: u32,
    array_layers: u32,
) {
    let Some(id) = tables()
        .handles()
        .id(ObjectKind::Image, image.as_raw() as usize)
    else {
        return;
    };
    let Some(next) = device_next(device) else {
        return;
    };
    let Some(query) = next_function(
        next.get_image_subresource_layout,
        "vkGetImageSubresourceLayout",
    ) else {
        return;
    };
    let format = match tables().resources_read().get(&id) {
        Some(ResourceEntry::Image { pixel_format, .. }) => *pixel_format,
        _ => None,
    };
    let Some(format) = format else {
        return;
    };
    let aspects = ImageAspectSet::of(format);
    let mut entries = Vec::new();
    let mut record = |aspect: u32, mip_level: u32, array_layer: u32| {
        let subresource = vk::ImageSubresource::default()
            .aspect_mask(vk::ImageAspectFlags::from_raw(aspect))
            .mip_level(mip_level)
            .array_layer(array_layer);
        let mut layout = vk::SubresourceLayout::default();
        unsafe { query(device, image, &subresource, &mut layout) };
        entries.push(SubresourceMemory {
            aspect,
            mip_level,
            array_layer,
            offset: layout.offset,
            size: layout.size,
            row_pitch: layout.row_pitch,
            array_pitch: layout.array_pitch,
            depth_pitch: layout.depth_pitch,
        });
    };
    let aspect_flags = [
        (
            godray_model::vulkan::layout::aspect_flag(godray_image::ImageAspect::Color),
            aspects.color,
        ),
        (
            godray_model::vulkan::layout::aspect_flag(godray_image::ImageAspect::Depth),
            aspects.depth,
        ),
        (
            godray_model::vulkan::layout::aspect_flag(godray_image::ImageAspect::Stencil),
            aspects.stencil,
        ),
        (
            godray_model::vulkan::layout::aspect_flag(godray_image::ImageAspect::Plane0),
            aspects.planes[0],
        ),
        (
            godray_model::vulkan::layout::aspect_flag(godray_image::ImageAspect::Plane1),
            aspects.planes[1],
        ),
        (
            godray_model::vulkan::layout::aspect_flag(godray_image::ImageAspect::Plane2),
            aspects.planes[2],
        ),
    ];
    for (aspect, present) in aspect_flags {
        if !present {
            continue;
        }
        for mip_level in 0..mip_levels {
            for array_layer in 0..array_layers {
                record(aspect, mip_level, array_layer);
            }
        }
    }
    if entries.is_empty() {
        return;
    }
    let memory = LinearImageMemory {
        image: id,
        subresources: entries,
    };
    tables()
        .linear_memory
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(id, Arc::new(memory.clone()));
    if tables().capturing() {
        tables().push_object_record_for(id, Record::LinearImageMemory(memory));
    }
}

pub fn probe_sparse_image_shared(device: vk::Device, image: vk::Image) {
    let Some(id) = tables()
        .handles()
        .id(ObjectKind::Image, image.as_raw() as usize)
    else {
        return;
    };
    let Some(next) = device_next(device) else {
        return;
    };
    let (Some(requirements_of), Some(sparse_of)) = (
        next.get_image_memory_requirements,
        next.get_image_sparse_memory_requirements,
    ) else {
        warning_now(format!(
            "vk image #{id} is sparse but the driver below the layer exposes no sparse memory requirement entry point, so the capture cannot describe its blocks"
        ));
        return;
    };
    let mut requirements = vk::MemoryRequirements::default();
    unsafe { requirements_of(device, image, &mut requirements) };
    let mut count = 0u32;
    unsafe { sparse_of(device, image, &mut count, std::ptr::null_mut()) };
    if count == 0 {
        return;
    }
    let mut sparse = vec![vk::SparseImageMemoryRequirements::default(); count as usize];
    unsafe { sparse_of(device, image, &mut count, sparse.as_mut_ptr()) };
    sparse.truncate(count as usize);
    let mut aspects = Vec::with_capacity(sparse.len());
    for requirement in &sparse {
        let granularity = [
            requirement.format_properties.image_granularity.width,
            requirement.format_properties.image_granularity.height,
            requirement.format_properties.image_granularity.depth,
        ];
        if granularity.contains(&0) {
            warning_now(format!(
                "vk image #{id} reports a sparse granularity of {granularity:?}, which cannot describe a block grid"
            ));
            return;
        }
        aspects.push(godray_model::vulkan::SparseImageAspect {
            aspect: requirement.format_properties.aspect_mask.as_raw(),
            granularity,
            flags: requirement.format_properties.flags.as_raw(),
            mip_tail_first_lod: requirement.image_mip_tail_first_lod,
            mip_tail_size: requirement.image_mip_tail_size,
            mip_tail_offset: requirement.image_mip_tail_offset,
            mip_tail_stride: requirement.image_mip_tail_stride,
        });
    }
    let block_bytes = requirements.alignment;
    if block_bytes == 0
        || aspects
            .iter()
            .any(|aspect| aspect.mip_tail_size % block_bytes != 0)
    {
        warning_now(format!(
            "vk image #{id} reports a sparse block of {block_bytes} bytes, which disagrees with its mip tail sizes"
        ));
        return;
    }
    let memory = godray_model::vulkan::SparseImageMemory {
        image: id,
        block_bytes,
        aspects,
    };
    tables()
        .sparse_images
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(id, memory.clone());
    if tables().capturing() {
        tables().push_object_record_for(id, Record::SparseImageMemory(memory));
    }
}

pub fn probe_sparse_buffer_shared(device: vk::Device, buffer: vk::Buffer) {
    let Some(id) = tables()
        .handles()
        .id(ObjectKind::Buffer, buffer.as_raw() as usize)
    else {
        return;
    };
    let Some(next) = device_next(device) else {
        return;
    };
    let Some(query) = next.get_buffer_memory_requirements else {
        warning_now(format!(
            "vk buffer #{id} is sparse but the driver below the layer exposes no memory requirement entry point, so the capture cannot describe its pages"
        ));
        return;
    };
    let mut requirements = vk::MemoryRequirements::default();
    unsafe { query(device, buffer, &mut requirements) };
    let memory = godray_model::vulkan::SparseBufferMemory {
        buffer: id,
        block_bytes: requirements.alignment,
    };
    tables()
        .sparse_buffers
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(id, memory);
    if tables().capturing() {
        tables().push_object_record_for(id, Record::SparseBufferMemory(memory));
    }
}

pub fn queue_data_of(queue: vk::Queue) -> Option<QueueData> {
    tables()
        .registry_read()
        .queues
        .get(&(queue.as_raw() as usize))
        .map(|data| QueueData {
            next: Arc::clone(&data.next),
            info: data.info,
            device: data.device,
            sync: data.sync.clone(),
        })
}

pub struct CommandBufferEpoch(std::sync::atomic::AtomicU64);

impl CommandBufferEpoch {
    pub fn new() -> Self {
        Self(std::sync::atomic::AtomicU64::new(0))
    }

    fn load(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn invalidate(&self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Release);
    }
}

struct CommandBufferCacheSlot {
    handle: usize,
    epoch: u64,
    cell: Option<Arc<CommandBufferEpoch>>,
    next: Option<Arc<DeviceNext>>,
    entry: Option<Option<Arc<Mutex<RecordingBuffer>>>>,
}

impl CommandBufferCacheSlot {
    const EMPTY: Self = Self {
        handle: usize::MAX,
        epoch: 0,
        cell: None,
        next: None,
        entry: None,
    };

    fn valid(&self, handle: usize) -> bool {
        self.handle == handle
            && self
                .cell
                .as_ref()
                .is_some_and(|cell| cell.load() == self.epoch)
    }
}

const COMMAND_BUFFER_CACHE_SLOTS: usize = 4;

thread_local! {
    static COMMAND_BUFFER_CACHE: std::cell::RefCell<
        [CommandBufferCacheSlot; COMMAND_BUFFER_CACHE_SLOTS],
    > = const {
        std::cell::RefCell::new([
            CommandBufferCacheSlot::EMPTY,
            CommandBufferCacheSlot::EMPTY,
            CommandBufferCacheSlot::EMPTY,
            CommandBufferCacheSlot::EMPTY,
        ])
    };
    static COMMAND_BUFFER_CACHE_CURSOR: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

type CommandBufferTableValue = (
    Arc<CommandBufferEpoch>,
    Arc<DeviceNext>,
    Option<Arc<Mutex<RecordingBuffer>>>,
);

fn command_buffer_table_value(handle: usize) -> Option<CommandBufferTableValue> {
    tables().command_buffers_read().get(&handle).map(|data| {
        (
            Arc::clone(&data.epoch),
            Arc::clone(&data.next),
            data.entry.clone(),
        )
    })
}

pub type RecordingEntry = Option<Arc<Mutex<RecordingBuffer>>>;

pub fn with_command_buffer<R>(
    command_buffer: vk::CommandBuffer,
    present: impl FnOnce(&Arc<DeviceNext>, &RecordingEntry) -> R,
    missing: impl FnOnce() -> R,
) -> R {
    enum Outcome<R> {
        Value(R),
        Missing,
    }
    let handle = command_buffer.as_raw() as usize;
    let outcome = COMMAND_BUFFER_CACHE.with(|cache| {
        let mut slots = cache.borrow_mut();
        for index in 0..COMMAND_BUFFER_CACHE_SLOTS {
            if slots[index].valid(handle) {
                let slot = &slots[index];
                if let (Some(next), Some(entry)) = (slot.next.as_ref(), slot.entry.as_ref()) {
                    return Outcome::Value(present(next, entry));
                }
            }
        }
        let Some((cell, next, entry)) = command_buffer_table_value(handle) else {
            return Outcome::Missing;
        };
        let index = match slots.iter().position(|slot| slot.handle == handle) {
            Some(index) => index,
            None => COMMAND_BUFFER_CACHE_CURSOR.with(|cursor| {
                let index = cursor.get();
                cursor.set((index + 1) % COMMAND_BUFFER_CACHE_SLOTS);
                index
            }),
        };
        {
            let slot = &mut slots[index];
            slot.handle = handle;
            slot.epoch = cell.load();
            slot.cell = Some(cell);
            slot.next = Some(next);
            slot.entry = Some(entry);
        }
        let slot = &slots[index];
        let (Some(next), Some(entry)) = (slot.next.as_ref(), slot.entry.as_ref()) else {
            return Outcome::Missing;
        };
        Outcome::Value(present(next, entry))
    });
    match outcome {
        Outcome::Value(value) => value,
        Outcome::Missing => missing(),
    }
}

pub fn command_buffer_next(command_buffer: vk::CommandBuffer) -> Option<Arc<DeviceNext>> {
    command_buffer_table_value(command_buffer.as_raw() as usize).map(|(_, next, _)| next)
}

pub fn queue_next(queue: vk::Queue) -> Option<Arc<DeviceNext>> {
    queue_data_of(queue).map(|data| data.next)
}

pub fn instance_for_physical_device(physical_device: vk::PhysicalDevice) -> Option<vk::Instance> {
    let layer = layer();
    let instance = layer.instance_for_physical_device(physical_device);
    drop(layer);
    instance
}

pub fn queue_timeline_sync(
    queue: vk::Queue,
) -> Option<(usize, Arc<crate::layer::timelines::QueueSync>)> {
    let registry = tables().registry_read();
    let data = registry.queues.get(&(queue.as_raw() as usize))?;
    let sync = data.sync.as_ref().map(Arc::clone)?;
    let device = registry.devices.get(&data.device)?;
    device.sync.timeline().then_some((data.device, sync))
}

pub fn queue_timeline_active(queue: vk::Queue) -> bool {
    queue_timeline_sync(queue).is_some()
}

pub fn downgrade_device_sync(device: usize) {
    let registry = tables().registry_read();
    if let Some(data) = registry.devices.get(&device) {
        data.sync.downgrade();
    }
    warning_now(
        "content capture could not rewrite a submission for timeline ordering, so that device fell back to host-side drain synchronization".to_owned(),
    );
}

pub fn drain_activation(triggers: &BTreeSet<usize>) -> Vec<String> {
    let mut warnings = Vec::new();
    let devices: BTreeSet<usize> = {
        let registry = tables().registry_read();
        triggers
            .iter()
            .filter_map(|handle| registry.queues.get(handle).map(|data| data.device))
            .collect()
    };
    for device in devices {
        let entry = {
            let registry = tables().registry_read();
            let queue = registry
                .queues
                .iter()
                .find(|(_, data)| data.device == device)
                .map(|(handle, _)| vk::Queue::from_raw(*handle as u64));
            registry.devices.get(&device).and_then(|data| {
                queue.map(|queue| (Arc::clone(&data.ash), Arc::clone(&data.sync), queue))
            })
        };
        let Some((ash, sync, queue)) = entry else {
            continue;
        };
        if !sync.needs_drain() {
            continue;
        }
        let result = unsafe {
            let _call = crate::layer::gate::driver().enter(queue);
            ash.device_wait_idle()
        };
        if result.is_err() {
            warnings.push(format!(
                "content capture could not drain vk device 0x{device:x} before its first snapshot: {result:?}"
            ));
        }
        sync.mark_drained();
    }
    warnings
}

pub fn note_dirty_queue(queue: vk::Queue) {
    dirty_queues()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(queue.as_raw() as usize);
}

fn dirty_queues() -> &'static Mutex<BTreeSet<usize>> {
    static DIRTY: OnceLock<Mutex<BTreeSet<usize>>> = OnceLock::new();
    DIRTY.get_or_init(|| Mutex::new(BTreeSet::new()))
}

pub fn clear_dirty_queues() {
    dirty_queues()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
}

pub fn take_drain_waits(
    triggers: &BTreeSet<usize>,
) -> Vec<(vk::Queue, crate::layer::ffi::FnQueueWaitIdle)> {
    let mut pending = Vec::new();
    let registry = tables().registry_read();
    let mut dirty = dirty_queues()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for handle in std::mem::take(&mut *dirty) {
        if triggers.contains(&handle) {
            dirty.insert(handle);
            continue;
        }
        let Some(data) = registry.queues.get(&handle) else {
            continue;
        };
        if let Some(wait) = data.next.queue_wait_idle {
            pending.push((vk::Queue::from_raw(handle as u64), wait));
        }
    }
    drop(dirty);
    if let Some(device) = triggers
        .iter()
        .filter_map(|handle| registry.queues.get(handle))
        .map(|data| data.device)
        .next()
    {
        for (handle, data) in registry.queues.iter() {
            if data.device != device || triggers.contains(handle) {
                continue;
            }
            let Some(wait) = data.next.queue_wait_idle else {
                continue;
            };
            pending.push((vk::Queue::from_raw(*handle as u64), wait));
        }
    }
    pending
}

pub fn settle_resources(ids: impl IntoIterator<Item = ObjectId>) {
    let targets: BTreeSet<ObjectId> = ids.into_iter().collect();
    if targets.is_empty() {
        return;
    }
    let controls = {
        let domain = crate::layer::readback::readback();
        domain.read_controls(|flight| {
            flight
                .device_resources
                .iter()
                .any(|id| targets.contains(id))
        })
    };
    if controls.is_empty() {
        return;
    }
    for id in &targets {
        warning_now(format!(
            "object #{id} was destroyed while a content snapshot still referenced it, so the capture waited for those copies before releasing it"
        ));
    }
    let started = std::time::Instant::now();
    for control in controls {
        control.wait_signaled();
    }
    account_join(started.elapsed());
}

pub fn settle_handle(kind: ObjectKind, handle: usize) {
    if let Some(id) = object_of(kind, handle) {
        settle_resources([id]);
    }
}

fn bound_memory(id: ObjectId) -> Option<ObjectId> {
    match tables()
        .pending_read()
        .get(&id)
        .map(|entry| &entry.object)?
    {
        Object::Buffer(buffer) => buffer.memory.memory,
        Object::Image(image) => image.memory.memory,
        _ => None,
    }
}

pub fn binding_of(id: ObjectId) -> Option<(ObjectId, u64, u64)> {
    match tables()
        .pending_read()
        .get(&id)
        .map(|entry| &entry.object)?
    {
        Object::Buffer(buffer) => Some((
            buffer.memory.memory?,
            buffer.memory.offset,
            buffer.memory.size,
        )),
        Object::Image(image) => {
            Some((image.memory.memory?, image.memory.offset, image.memory.size))
        }
        _ => None,
    }
}

pub fn memory_flags(memory: ObjectId) -> Option<u32> {
    let object = {
        tables()
            .memory_objects
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&memory)
            .copied()?
    };
    let registry = tables().registry_read();
    let device = registry.devices.get(&object.device)?;
    let physical = registry
        .physical_devices
        .get(&(device.physical_device.as_raw() as usize))?;
    physical
        .memory_types
        .get(object.memory_type_index as usize)
        .map(|memory_type| memory_type.flags)
}

pub fn memory_cached(memory: ObjectId) -> Option<bool> {
    memory_flags(memory).map(|flags| {
        let properties = vk::MemoryPropertyFlags::from_raw(flags);
        properties.contains(vk::MemoryPropertyFlags::HOST_CACHED)
    })
}

pub fn reads_referencing_memory(memory: ObjectId) -> Vec<Arc<crate::layer::executor::ReadControl>> {
    let domain = crate::layer::readback::readback();
    domain.read_controls(|flight| {
        flight.memories.contains(&memory)
            || flight
                .device_resources
                .iter()
                .any(|id| bound_memory(*id) == Some(memory))
    })
}

pub fn settle_memory(handle: usize) {
    let memory = tables()
        .handles()
        .id(ObjectKind::Memory, handle)
        .or_else(|| {
            tables()
                .memory_objects
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .iter()
                .find(|(_, object)| object.handle == handle)
                .map(|(id, _)| *id)
        });
    let Some(memory) = memory else {
        return;
    };
    let controls = reads_referencing_memory(memory);
    if controls.is_empty() {
        return;
    }
    warning_now(format!(
        "memory 0x{handle:x} was freed while a content snapshot still referenced resources it backs, so the capture waited for those copies before releasing it"
    ));
    let started = std::time::Instant::now();
    for control in controls {
        control.wait_signaled();
    }
    account_join(started.elapsed());
}

pub fn object_id_or_none(kind: ObjectKind, handle: usize) -> ObjectId {
    object_id_of(kind, handle)
}

pub fn note_semaphore_export(kind: u8, handle: usize, id: ObjectId) -> bool {
    if id.is_none() || handle == 0 {
        return false;
    }
    let mut external = tables()
        .external_semaphores
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    external.handles.insert((kind, handle), id);
    external.unpaired.insert(id);
    note_binary_unknown(id);
    true
}

pub fn note_semaphore_import(kind: u8, handle: usize, imported: ObjectId) -> bool {
    if imported.is_none() || handle == 0 {
        return false;
    }
    let mut external = tables()
        .external_semaphores
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(exported) = external.handles.get(&(kind, handle)).copied() else {
        return false;
    };
    let exported = external.aliases.get(&exported).copied().unwrap_or(exported);
    external.aliases.insert(imported, exported);
    external.unpaired.remove(&exported);
    note_binary_unknown(imported);
    note_binary_unknown(exported);
    true
}

pub fn note_binary_semaphores(
    waits: &[godray_model::vulkan::SemaphoreSignal],
    signals: &[godray_model::vulkan::SemaphoreSignal],
) {
    tables()
        .binary_semaphores
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .observe(waits, signals);
}

pub fn note_binary_acquire(semaphore: ObjectId) {
    tables()
        .binary_semaphores
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .acquire(semaphore);
}

pub fn note_binary_unknown(semaphore: ObjectId) {
    tables()
        .binary_semaphores
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .unknown(semaphore);
}

pub fn forget_binary_semaphore(semaphore: ObjectId) {
    tables()
        .binary_semaphores
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .forget(semaphore);
}

pub fn binary_semaphore_snapshot() -> Vec<ObjectId> {
    tables()
        .binary_semaphores
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .snapshot()
}

pub fn timeline_semaphore_snapshot() -> Vec<(ObjectId, u64)> {
    let candidates: Vec<(ObjectId, vk::Device, vk::Semaphore, Arc<DeviceNext>)> = {
        let pending = tables().pending_read();
        let registry = tables().registry_read();
        let devices: HashMap<u32, (usize, Arc<DeviceNext>)> = registry
            .devices
            .iter()
            .map(|(raw, data)| (data.index, (*raw, Arc::clone(&data.next))))
            .collect();
        pending
            .iter()
            .filter_map(|(id, entry)| {
                let Object::Semaphore(semaphore) = &entry.object else {
                    return None;
                };
                if !semaphore.timeline {
                    return None;
                }
                let (raw, next) = devices.get(&entry.device?)?;
                let handle = tables().handles().handle(*id)?;
                Some((
                    *id,
                    vk::Device::from_raw(*raw as u64),
                    vk::Semaphore::from_raw(handle as u64),
                    Arc::clone(next),
                ))
            })
            .collect()
    };
    let mut values = BTreeMap::new();
    for (id, device, semaphore, next) in candidates {
        let Some(get) = next.get_semaphore_counter_value else {
            continue;
        };
        let mut value = 0u64;
        let result = unsafe { get(device, semaphore, &mut value) };
        if result != vk::Result::SUCCESS {
            continue;
        }
        let canonical = resolve_semaphore_alias(id);
        values
            .entry(canonical)
            .and_modify(|existing: &mut u64| *existing = (*existing).max(value))
            .or_insert(value);
    }
    values.into_iter().collect()
}

pub fn record_semaphore_external(external: godray_model::vulkan::SemaphoreExternal) {
    if !tables().capturing() {
        return;
    }
    layer().record(godray_model::Record::SemaphoreExternal(external));
}

pub fn resolve_semaphore_alias(id: ObjectId) -> ObjectId {
    let external = tables()
        .external_semaphores
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut resolved = id;
    let mut visited = BTreeSet::new();
    while let Some(next) = external.aliases.get(&resolved).copied() {
        if !visited.insert(resolved) {
            break;
        }
        resolved = next;
    }
    resolved
}

pub fn canonical_semaphore(semaphore: vk::Semaphore) -> Option<ObjectId> {
    let id = tables()
        .handles()
        .id(ObjectKind::Semaphore, semaphore.as_raw() as usize)?;
    Some(resolve_semaphore_alias(id))
}

pub fn audit_external_semaphores() {
    let unpaired = {
        let external = tables()
            .external_semaphores
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        external.unpaired.clone()
    };
    if unpaired.is_empty() {
        return;
    }
    blocker_now(format!(
        "the captured program exported semaphore(s) {} without importing them back inside the capture, so replay cannot reproduce the external signal and the capture is marked unsupported",
        unpaired
            .iter()
            .map(|id| format!("#{}", id.raw()))
            .collect::<Vec<_>>()
            .join(" ")
    ));
}

pub fn reset_external_semaphores() {
    *tables()
        .external_semaphores
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = ExternalSemaphores::default();
    *tables()
        .binary_semaphores
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = BinarySemaphores::default();
}

pub fn swapchain_image_of(swapchain: vk::SwapchainKHR, image_index: u32) -> Option<ObjectId> {
    tables()
        .swapchains
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&(swapchain.as_raw() as usize))
        .and_then(|entry| entry.1.get(image_index as usize).copied())
}

pub fn begin_submission() -> Option<crate::layer::gate::Ticket> {
    let layer = layer();
    let gate = Arc::clone(&layer.gate);
    drop(layer);
    if !tables().capturing() {
        return None;
    }
    gate.enter()
}

pub fn complete_capture() {
    let gate = Arc::clone(&layer().gate);
    gate.close();
    gate.wait_idle();
    let counters = {
        let started = std::time::Instant::now();
        let mut domain = crate::layer::readback::readback();
        domain.join_content();
        account_join(started.elapsed());
        let counters = domain.counters();
        domain.release();
        counters
    };
    let pending = layer().complete(counters);
    if std::env::var_os("GODRAY_WRITER_STATS").is_some() {
        for memory in crate::layer::writerproof::memories() {
            eprintln!("{}", crate::layer::writerproof::memory_summary(memory));
        }
        eprintln!("{}", crate::layer::writerproof::report());
    }
    crate::layer::dirty::reset();
    crate::layer::dedup::reset();
    crate::layer::writerproof::reset();
    for data in tables().registry_read().devices.values() {
        data.sync.reset();
    }
    tables().reset_capture_counters();
    if pending.is_some() {
        layer().activate_capture();
    }
    if let Some((id, outcome)) = pending
        && let Some(control) = godray_control::global()
    {
        match outcome {
            Ok(path) => control.finish(id, Ok(path)),
            Err(message) => control.finish(id, Err(message)),
        }
    }
}

fn relay_semaphores() -> &'static Mutex<Vec<(usize, usize)>> {
    static RELAY: std::sync::OnceLock<Mutex<Vec<(usize, usize)>>> = std::sync::OnceLock::new();
    RELAY.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn retain_relay_semaphore(device: usize, semaphore: usize) {
    relay_semaphores()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push((device, semaphore));
}

pub fn take_relay_semaphores(device: usize) -> Vec<usize> {
    let mut guard = relay_semaphores()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut taken = Vec::new();
    guard.retain(|&(owner, semaphore)| {
        if owner == device {
            taken.push(semaphore);
            false
        } else {
            true
        }
    });
    taken
}

impl Layer {
    pub fn snapshot_recordings(&self) -> Result<ChunkSpool, godray_format::Error> {
        crate::layer::state::reference_recordings(
            self.frame_recordings
                .iter()
                .chain(self.last_frame_recordings.iter())
                .chain(self.submitted_recordings.iter())
                .chain(self.last_submitted_recordings.iter())
                .copied(),
        );
        let target = tables().spool.clone();
        let mut spool = ChunkSpool::new(&target);
        let mut runs = Vec::new();
        {
            let recordings = tables().recordings_read();
            let mut ordered: Vec<(u32, Arc<Mutex<RecordingBuffer>>)> = recordings
                .iter()
                .map(|(id, entry)| (*id, Arc::clone(entry)))
                .collect();
            ordered.sort_by_key(|(id, _)| *id);
            for (id, entry) in ordered {
                let mut buffer = lock_recording(&entry);
                if !buffer.referenced {
                    continue;
                }
                buffer.seal();
                buffer.flush_blocks();
                for (command, stacks) in buffer.stack_batches.drain(..) {
                    tables().push_final_meta_record(Record::CommandStacks {
                        recording: id,
                        command,
                        stacks,
                    });
                }
                let offset = spool.len();
                let copy = buffer.stream.duplicate()?;
                spool.merge(copy)?;
                runs.push(godray_model::CommandRun {
                    recording: id,
                    offset,
                    commands: buffer.commands,
                });
            }
        }
        tables().push_call_stacks();
        let payload = Record::CommandIndex { runs }
            .encode()
            .map_err(record_error)?;
        spool.push(
            godray_format::ids::COMMAND_INDEX,
            godray_format::Category::Command,
            &payload,
        )?;
        Ok(spool)
    }
}

pub fn detach_capture(
    layer: &mut Layer,
) -> Result<Option<crate::layer::io::CapturePayload>, godray_format::Error> {
    let Some(path) = layer.request.as_ref().map(|request| request.path.clone()) else {
        layer.rearm_session();
        return Ok(None);
    };
    let recordings = match layer.snapshot_recordings() {
        Ok(spool) => spool,
        Err(error) => {
            tables().abort_content();
            layer.rearm_session();
            return Err(error);
        }
    };
    let keep = layer.object_keep_set();
    let objects = match tables().snapshot_object_spools(&keep) {
        Ok(objects) => objects,
        Err(error) => {
            tables().abort_content();
            layer.rearm_session();
            return Err(error);
        }
    };
    let Some(content) = tables().take_content() else {
        layer.rearm_session();
        return Ok(None);
    };
    let frames = std::mem::replace(&mut layer.frames, ChunkSpool::new(&layer.spool));
    let payload = crate::layer::io::CapturePayload {
        path,
        content,
        objects,
        recordings,
        frames,
    };
    layer.rearm_session();
    Ok(Some(payload))
}

pub fn account_copy(bytes: u64, full: u64) {
    tables()
        .copy_bytes
        .fetch_add(bytes, std::sync::atomic::Ordering::Relaxed);
    tables()
        .copy_bytes_full
        .fetch_add(full, std::sync::atomic::Ordering::Relaxed);
}

pub fn account_copy_detail(buffers: (u64, u64), memories: (u64, u64), images: (u64, u64)) {
    let table = tables();
    table
        .copy_buffer_bytes
        .fetch_add(buffers.0, std::sync::atomic::Ordering::Relaxed);
    table
        .copy_buffer_full
        .fetch_add(buffers.1, std::sync::atomic::Ordering::Relaxed);
    table
        .copy_memory_bytes
        .fetch_add(memories.0, std::sync::atomic::Ordering::Relaxed);
    table
        .copy_memory_full
        .fetch_add(memories.1, std::sync::atomic::Ordering::Relaxed);
    table
        .copy_image_bytes
        .fetch_add(images.0, std::sync::atomic::Ordering::Relaxed);
    table
        .copy_image_full
        .fetch_add(images.1, std::sync::atomic::Ordering::Relaxed);
    account_copy(
        buffers.0 + memories.0 + images.0,
        buffers.1 + memories.1 + images.1,
    );
}

pub fn account_stitch(bytes: u64) {
    tables()
        .stitch_bytes
        .fetch_add(bytes, std::sync::atomic::Ordering::Relaxed);
}

pub fn copy_metering() -> (u64, u64) {
    let table = tables();
    (
        table.copy_bytes.load(std::sync::atomic::Ordering::Relaxed),
        table
            .copy_bytes_full
            .load(std::sync::atomic::Ordering::Relaxed),
    )
}

pub fn copy_detail() -> [(u64, u64); 3] {
    let table = tables();
    [
        (
            table
                .copy_buffer_bytes
                .load(std::sync::atomic::Ordering::Relaxed),
            table
                .copy_buffer_full
                .load(std::sync::atomic::Ordering::Relaxed),
        ),
        (
            table
                .copy_memory_bytes
                .load(std::sync::atomic::Ordering::Relaxed),
            table
                .copy_memory_full
                .load(std::sync::atomic::Ordering::Relaxed),
        ),
        (
            table
                .copy_image_bytes
                .load(std::sync::atomic::Ordering::Relaxed),
            table
                .copy_image_full
                .load(std::sync::atomic::Ordering::Relaxed),
        ),
    ]
}

pub fn stitch_metering() -> u64 {
    tables()
        .stitch_bytes
        .load(std::sync::atomic::Ordering::Relaxed)
}

pub fn account_drain(elapsed: std::time::Duration) {
    tables().overhead_drain_nanos.fetch_add(
        elapsed.as_nanos().min(u128::from(u64::MAX)) as u64,
        std::sync::atomic::Ordering::Relaxed,
    );
}

pub fn account_gate(elapsed: std::time::Duration) {
    tables().overhead_gate_nanos.fetch_add(
        elapsed.as_nanos().min(u128::from(u64::MAX)) as u64,
        std::sync::atomic::Ordering::Relaxed,
    );
}

pub fn account_join(elapsed: std::time::Duration) {
    tables().overhead_join_nanos.fetch_add(
        elapsed.as_nanos().min(u128::from(u64::MAX)) as u64,
        std::sync::atomic::Ordering::Relaxed,
    );
}

pub fn account_finalize(elapsed: std::time::Duration) {
    tables().overhead_finalize_nanos.fetch_add(
        elapsed.as_nanos().min(u128::from(u64::MAX)) as u64,
        std::sync::atomic::Ordering::Relaxed,
    );
}

pub fn overhead_segments() -> (u64, u64, u64, u64) {
    use std::sync::atomic::Ordering;
    let table = tables();
    (
        table.overhead_drain_nanos.load(Ordering::Relaxed),
        table.overhead_gate_nanos.load(Ordering::Relaxed),
        table.overhead_join_nanos.load(Ordering::Relaxed),
        table.overhead_finalize_nanos.load(Ordering::Relaxed),
    )
}
