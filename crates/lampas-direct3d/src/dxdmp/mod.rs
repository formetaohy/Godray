mod parse;

#[cfg(test)]
mod tests;

pub use parse::{is_dump_file, matches_signature, parse, parse_file};

use std::collections::BTreeMap;
use std::fmt;

use thiserror::Error;

pub const HEADER_SIZE: usize = 256;
pub const SIGNATURE: u32 = FourCc::new(*b"mDpG").0;
pub const HEADER_VERSION: u32 = 1;

#[derive(Debug, Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("file is not a DirectX dump file: signature 0x{0:08x}")]
    InvalidSignature(u32),
    #[error("dump header is {0} byte(s), shorter than {HEADER_SIZE} bytes")]
    ShortHeader(usize),
    #[error("unsupported dump header version {0}")]
    UnsupportedVersion(u32),
    #[error(
        "dump section at offset {offset} is truncated: {available} byte(s) left, 16 needed for its header"
    )]
    TruncatedSectionHeader { offset: usize, available: usize },
    #[error(
        "dump section {kind} at offset {offset} declares {size} payload byte(s), only {available} available"
    )]
    TruncatedSectionPayload {
        kind: FourCc,
        offset: usize,
        size: u64,
        available: usize,
    },
    #[error("dump section {kind} at offset {offset} is malformed: {reason}")]
    InvalidSection {
        kind: FourCc,
        offset: usize,
        reason: String,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct FourCc(pub u32);

impl FourCc {
    pub const fn new(bytes: [u8; 4]) -> Self {
        Self(u32::from_le_bytes(bytes))
    }

    pub const fn bytes(self) -> [u8; 4] {
        self.0.to_le_bytes()
    }
}

impl fmt::Display for FourCc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bytes = self.bytes();
        if bytes.iter().all(u8::is_ascii_graphic) {
            write!(f, "{}", String::from_utf8_lossy(&bytes))
        } else {
            write!(f, "0x{:08x}", self.0)
        }
    }
}

impl fmt::Debug for FourCc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Guid(pub [u8; 16]);

impl fmt::Display for Guid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let b = self.0;
        let data1 = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let data2 = u16::from_le_bytes([b[4], b[5]]);
        let data3 = u16::from_le_bytes([b[6], b[7]]);
        write!(
            f,
            "{data1:08x}-{data2:04x}-{data3:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
        )
    }
}

impl fmt::Debug for Guid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Version {
    pub major: u16,
    pub minor: u16,
    pub build: u16,
    pub revision: u16,
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}.{}.{}.{}",
            self.major, self.minor, self.build, self.revision
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub kind: FourCc,
    pub offset: u64,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemorySection {
    pub mem_type: FourCc,
    pub key: u64,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlobKind {
    Application,
    KernelMode,
    UserMode,
}

impl BlobKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Application => "application",
            Self::KernelMode => "kernel-mode",
            Self::UserMode => "user-mode",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blob {
    pub kind: BlobKind,
    pub key: u64,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub version: u32,
    pub guid: Guid,
    pub device_error_code: u32,
    pub creation_time: u64,
    pub uploaded_to_watson: bool,
    pub live_debugging_end_status: u32,
    pub process_id: u32,
    pub kernel_mode_device_handle: u32,
    pub wnf_change_stamp: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplicationDescription {
    pub exe_filename: Option<String>,
    pub name: Option<String>,
    pub version: Version,
    pub engine_name: Option<String>,
    pub engine_version: Version,
    pub app_id: Guid,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapsAndConfig {
    pub supported_by_os: bool,
    pub driver_tier: u32,
    pub driver_options_mask: u32,
    pub driver_options: u32,
    pub supported_by_kmd: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceConfiguration {
    pub flags: u32,
    pub gpu_based_validation_flags: u32,
    pub sdk_version: u32,
    pub num_enabled_experimental_features: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterInfo {
    pub name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub subsys_id: u32,
    pub revision: u32,
    pub dedicated_video_memory: u64,
    pub dedicated_system_memory: u64,
    pub shared_system_memory: u64,
    pub luid: u64,
    pub flags: u32,
    pub graphics_preemption: u32,
    pub compute_preemption: u32,
    pub driver_version: u64,
    pub dedicated_used: u64,
    pub dedicated_budget: u64,
    pub system_used: u64,
    pub system_budget: u64,
    pub minimum_feature_level: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OsInfo {
    pub major_version: u32,
    pub minor_version: u32,
    pub build_number: u32,
    pub platform_id: u32,
    pub service_pack_major: u16,
    pub service_pack_minor: u16,
    pub suite_mask: u16,
    pub product_type: u8,
    pub product_edition: u32,
    pub developer_mode_enabled: bool,
    pub description: Option<String>,
    pub update_build_revision: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemMemoryInfo {
    pub total_physical_memory: u64,
    pub available_physical_memory: u64,
    pub total_page_file: u64,
    pub available_page_file: u64,
    pub total_virtual_memory: u64,
    pub available_virtual_memory: u64,
    pub memory_load: u32,
    pub memory_type: u16,
    pub memory_speed_mts: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CpuPackageInfo {
    pub processor_index: u32,
    pub physical_core_count: u32,
    pub logical_core_count: u32,
    pub max_clock_mhz: u32,
    pub processor_name: Option<String>,
    pub vendor_string: Option<String>,
    pub device_string: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CpuInfo {
    pub processor_package_count: u32,
    pub processor_architecture: u32,
    pub total_logical_processors: u32,
    pub page_size: u32,
    pub virtualization_enabled: bool,
    pub timestamp_clock_frequency_hz: u64,
    pub packages: Vec<CpuPackageInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DredInfo {
    pub version: u32,
    pub device_state: u32,
    pub device_removed_reason: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BreadcrumbContext {
    pub index: u32,
    pub context: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Breadcrumb {
    pub command_list: Option<String>,
    pub command_queue: Option<String>,
    pub graphics_command_list_address: u64,
    pub command_queue_address: u64,
    pub breadcrumb_count: u32,
    pub last_breadcrumb: Option<u32>,
    pub operations: Vec<u32>,
    pub contexts: Vec<BreadcrumbContext>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageFaultInfo {
    pub address: u64,
    pub flags: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllocationNode {
    pub name: Option<String>,
    pub allocation_type: i32,
    pub object_address: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalEntry {
    pub code: u32,
    pub thread_id: u32,
    pub tick_count: u32,
    pub stack_capture_address: [u64; 3],
    pub entry_point_address: u64,
    pub caller_address: u64,
    pub message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceSnapshot {
    pub minimum_feature_level: u32,
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceSnapshot {
    pub address: u64,
    pub name: Option<String>,
    pub ddi_handle: u64,
    pub gpu_virtual_address: u64,
    pub heap_address: u64,
    pub heap_type: u32,
    pub dimension: u32,
    pub width: u64,
    pub height: u32,
    pub depth_or_array_size: u16,
    pub mip_levels: u16,
    pub format: u32,
    pub sample_count: u32,
    pub sample_quality: u32,
    pub layout: u32,
    pub flags: u32,
    pub layout_guid: Guid,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootSignatureSnapshot {
    pub address: u64,
    pub name: Option<String>,
    pub ddi_handle: u64,
    pub offset: u64,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DescriptorHeapSnapshot {
    pub address: u64,
    pub name: Option<String>,
    pub ddi_handle: u64,
    pub heap_type: u32,
    pub num_descriptors: u32,
    pub flags: u32,
    pub node_mask: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeapSnapshot {
    pub address: u64,
    pub name: Option<String>,
    pub ddi_handle: u64,
    pub size_in_bytes: u64,
    pub heap_type: u32,
    pub cpu_page_property: u32,
    pub memory_pool: u32,
    pub creation_node_mask: u32,
    pub visible_node_mask: u32,
    pub alignment: u64,
    pub flags: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FenceSnapshot {
    pub address: u64,
    pub name: Option<String>,
    pub ddi_handle: u64,
    pub flags: u32,
    pub completed_value: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandQueueSnapshot {
    pub address: u64,
    pub name: Option<String>,
    pub ddi_handle: u64,
    pub queue_type: u32,
    pub priority: i32,
    pub flags: u32,
    pub node_mask: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandListSnapshot {
    pub address: u64,
    pub name: Option<String>,
    pub ddi_handle: u64,
    pub list_type: u32,
    pub node_mask: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandAllocatorSnapshot {
    pub address: u64,
    pub name: Option<String>,
    pub ddi_handle: u64,
    pub list_type: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GenericObjectSnapshot {
    pub address: u64,
    pub name: Option<String>,
    pub object_type: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PipelineSnapshot {
    pub address: u64,
    pub name: Option<String>,
    pub ddi_handle: u64,
    pub object_type: u32,
    pub subobject_count: u32,
    pub subobject_offset: u64,
    pub subobject_size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Annotation {
    pub id: u64,
    pub metadata: u32,
    pub annotation_type: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnnotationBlob {
    pub id: u64,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnotationMapKind {
    CommandQueue,
    CommandAllocator,
}

impl AnnotationMapKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::CommandQueue => "command-queue",
            Self::CommandAllocator => "command-allocator",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnnotationMap {
    pub kind: AnnotationMapKind,
    pub ddi_handle: u64,
    pub annotation_ids: Vec<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ObjectSnapshots {
    pub devices: Vec<DeviceSnapshot>,
    pub resources: Vec<ResourceSnapshot>,
    pub root_signatures: Vec<RootSignatureSnapshot>,
    pub descriptor_heaps: Vec<DescriptorHeapSnapshot>,
    pub heaps: Vec<HeapSnapshot>,
    pub fences: Vec<FenceSnapshot>,
    pub command_queues: Vec<CommandQueueSnapshot>,
    pub command_lists: Vec<CommandListSnapshot>,
    pub command_allocators: Vec<CommandAllocatorSnapshot>,
    pub generics: Vec<GenericObjectSnapshot>,
    pub legacy_pipelines: Vec<PipelineSnapshot>,
    pub state_objects: Vec<PipelineSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DxDump {
    pub header: Header,
    pub sections: Vec<Section>,
    pub strings: BTreeMap<u64, String>,
    pub application: Option<ApplicationDescription>,
    pub caps: Option<CapsAndConfig>,
    pub device_configuration: Option<DeviceConfiguration>,
    pub adapter: Option<AdapterInfo>,
    pub os: Option<OsInfo>,
    pub system_memory: Option<SystemMemoryInfo>,
    pub cpu: Option<CpuInfo>,
    pub dred: Option<DredInfo>,
    pub breadcrumbs: Vec<Breadcrumb>,
    pub page_fault: Option<PageFaultInfo>,
    pub existing_allocations: Vec<AllocationNode>,
    pub freed_allocations: Vec<AllocationNode>,
    pub journal: Vec<JournalEntry>,
    pub objects: ObjectSnapshots,
    pub annotations: Vec<Annotation>,
    pub annotation_data: Vec<AnnotationBlob>,
    pub annotation_maps: Vec<AnnotationMap>,
    pub blobs: Vec<Blob>,
    pub unknown_memory: Vec<MemorySection>,
}
