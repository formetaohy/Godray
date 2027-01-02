mod database;
mod descriptor;
mod dxgi;
mod query;
mod references;
mod video;

pub(super) use crate::engine::com::{
    raw_add_ref, raw_query_interface, raw_query_interface_object, raw_release,
};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::{OsStr, c_void};
use std::fs;
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use godray_core::{CallStack, ObjectId};
use godray_model::ContentStage;
use godray_model::d3d12 as md;

use crate::standard_swizzle::StandardSwizzle;
use crate::video_journal::VideoPrestateJournal;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{GUID, HRESULT, Interface};

use crate::engine::agility::{self, ClearData};
use crate::engine::barrier as barrier_state;
use crate::engine::multisample::{self, ExtractSrvSet, MsaaPlan, Multisampler, layout_sync_access};
use crate::engine::root_signature;
use crate::engine::texture::{
    TextureTileLayout, canonical_subresource_bytes, compact_layouts, pack_canonical,
    query_texture_tile_layout_raw, texture_layouts,
};
use crate::engine::translate::{pipeline, raytracing, resource, signature, state_object, view};
use crate::engine::write;

const CAPTURE_ACTIVE_ENV: &str = "GODRAY_CAPTURE";
const ALL_SUBRESOURCES: u32 = u32::MAX;
type GpuAddressScore = (u64, bool, std::cmp::Reverse<u64>);

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static FAILURE_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
pub(super) static ORIGINAL_CREATE_FACTORY_0: AtomicUsize = AtomicUsize::new(0);
pub(super) static ORIGINAL_CREATE_FACTORY_1: AtomicUsize = AtomicUsize::new(0);
pub(super) static ORIGINAL_CREATE_FACTORY_2: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_CREATE_DEVICE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_GET_INTERFACE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_GET_DEBUG_INTERFACE: AtomicUsize = AtomicUsize::new(0);
static RECORDING: AtomicBool = AtomicBool::new(false);
static RECORDING_SESSION: AtomicU64 = AtomicU64::new(0);
static FINISHED: AtomicBool = AtomicBool::new(false);
static BUNDLE_SEQUENCE: AtomicU32 = AtomicU32::new(1);
type WrapperEntry = (usize, Kind, u32);
#[derive(Default)]
struct WrapperRegistry {
    entries: BTreeMap<usize, WrapperEntry>,
    objects: BTreeMap<u32, u32>,
}
impl WrapperRegistry {
    fn insert(&mut self, pointer: usize, entry: WrapperEntry) {
        if let Some(previous) = self.entries.insert(pointer, entry)
            && previous.2 != 0
        {
            self.decrement(previous.2);
        }
        if entry.2 != 0 {
            *self.objects.entry(entry.2).or_insert(0) += 1;
        }
    }
    fn remove(&mut self, pointer: usize) -> Option<WrapperEntry> {
        let entry = self.entries.remove(&pointer)?;
        if entry.2 != 0 {
            self.decrement(entry.2);
        }
        Some(entry)
    }
    fn decrement(&mut self, object_id: u32) {
        if let Some(count) = self.objects.get_mut(&object_id) {
            *count -= 1;
            if *count == 0 {
                self.objects.remove(&object_id);
            }
        }
    }
    fn find_inner(&self, inner: usize, kind: Kind) -> Option<usize> {
        self.entries
            .iter()
            .find(|(_, entry)| entry.0 == inner && entry.1 == kind)
            .map(|(pointer, _)| *pointer)
    }
    fn get(&self, pointer: &usize) -> Option<&WrapperEntry> {
        self.entries.get(pointer)
    }
    fn values(&self) -> impl Iterator<Item = &WrapperEntry> {
        self.entries.values()
    }
    fn iter(&self) -> impl Iterator<Item = (&usize, &WrapperEntry)> {
        self.entries.iter()
    }
}
static WRAPPERS: OnceLock<Mutex<WrapperRegistry>> = OnceLock::new();

fn wrapper_registry() -> MutexGuard<'static, WrapperRegistry> {
    WRAPPERS
        .get_or_init(|| Mutex::new(WrapperRegistry::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn is_dxgi_device_iid(iid: &GUID) -> bool {
    dxgi::is_device_iid(iid)
}

pub(crate) unsafe fn wrap_dxgi_device_raw(raw: *mut c_void) -> *mut c_void {
    unsafe { dxgi::wrap_dxgi_device(raw) }
}

unsafe fn interface_entry(pointer: *mut c_void) -> Option<WrapperEntry> {
    if pointer.is_null() {
        return None;
    }
    let vtable = unsafe { *(pointer as *const *const usize) };
    if vtable.is_null() {
        return None;
    }
    let query = unsafe { *vtable };
    if query == wrapper_query_interface as *const () as usize {
        let wrapper = unsafe { &*(pointer as *const Wrapper) };
        Some((wrapper.inner as usize, wrapper.kind, wrapper.object_id))
    } else if query == proxy_query_interface as *const () as usize {
        let proxy = unsafe { &*(pointer as *const InterfaceProxy) };
        let owner = unsafe { &*proxy.owner };
        Some((owner.inner as usize, owner.kind, owner.object_id))
    } else {
        None
    }
}

pub(crate) fn unwrap_capture_pointer(pointer: *mut c_void) -> *mut c_void {
    if pointer.is_null() {
        return pointer;
    }
    if let Some(entry) = unsafe { interface_entry(pointer) } {
        return entry.0 as *mut c_void;
    }
    crate::engine::d3d11::unwrap_pointer(pointer).unwrap_or(pointer)
}

fn unwrap_object_pointer(pointer: *mut c_void) -> *mut c_void {
    unwrap_capture_pointer(pointer)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Device,
    Queue,
    CommandList,
    Resource,
    DescriptorHeap,
    RootSignature,
    PipelineState,
    PipelineLibrary,
    Fence,
    QueryHeap,
    CommandSignature,
    Heap,
    Factory,
    Swapchain,
    DxgiDevice,
    DxgiAdapter,
    StateObject,
    StateObjectProperties,
    MetaCommand,
    ProtectedSession,
    ShaderCacheSession,
    ApplicationIdentity,
    SdkConfiguration,
    DeviceFactory,
    StateObjectDatabaseFactory,
    StateObjectDatabase,
    StateObjectDatabaseCapture,
    DeviceTools,
    DeviceDumpFile,
    Debug,
    VideoDecoder,
    VideoDecoderHeap,
    VideoProcessor,
    VideoMotionEstimator,
    VideoMotionVectorHeap,
    VideoEncoder,
    VideoEncoderHeap,
    VideoExtensionCommand,
    VideoDecodeCommandList,
    VideoProcessCommandList,
    VideoEncodeCommandList,
}

impl Kind {
    const fn has_object_name(self) -> bool {
        !matches!(
            self,
            Self::Factory
                | Self::Swapchain
                | Self::DxgiDevice
                | Self::DxgiAdapter
                | Self::StateObjectProperties
                | Self::Debug
                | Self::ApplicationIdentity
                | Self::SdkConfiguration
                | Self::DeviceFactory
                | Self::StateObjectDatabaseFactory
                | Self::StateObjectDatabase
                | Self::StateObjectDatabaseCapture
                | Self::DeviceTools
                | Self::DeviceDumpFile
        )
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Device => "device",
            Self::Queue => "queue",
            Self::CommandList => "command list",
            Self::Resource => "resource",
            Self::DescriptorHeap => "descriptor heap",
            Self::RootSignature => "root signature",
            Self::PipelineState => "pipeline state",
            Self::PipelineLibrary => "pipeline library",
            Self::Fence => "fence",
            Self::QueryHeap => "query heap",
            Self::CommandSignature => "command signature",
            Self::Heap => "heap",
            Self::Factory => "dxgi factory",
            Self::Swapchain => "swap chain",
            Self::DxgiDevice => "dxgi device",
            Self::DxgiAdapter => "dxgi adapter",
            Self::StateObject => "state object",
            Self::StateObjectProperties => "state object properties",
            Self::MetaCommand => "meta command",
            Self::ProtectedSession => "protected resource session",
            Self::ShaderCacheSession => "shader cache session",
            Self::ApplicationIdentity => "application identity",
            Self::SdkConfiguration => "SDK configuration",
            Self::DeviceFactory => "device factory",
            Self::StateObjectDatabaseFactory => "state object database factory",
            Self::StateObjectDatabase => "state object database",
            Self::StateObjectDatabaseCapture => "state object database capture",
            Self::DeviceTools => "device tools",
            Self::DeviceDumpFile => "device dump file",
            Self::Debug => "debug",
            Self::VideoDecoder => "video decoder",
            Self::VideoDecoderHeap => "video decoder heap",
            Self::VideoProcessor => "video processor",
            Self::VideoMotionEstimator => "video motion estimator",
            Self::VideoMotionVectorHeap => "video motion vector heap",
            Self::VideoEncoder => "video encoder",
            Self::VideoEncoderHeap => "video encoder heap",
            Self::VideoExtensionCommand => "video extension command",
            Self::VideoDecodeCommandList => "video decode command list",
            Self::VideoProcessCommandList => "video process command list",
            Self::VideoEncodeCommandList => "video encode command list",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FrameMode {
    Legacy,
    Present,
}

#[repr(C)]
struct Wrapper {
    vtable: *const usize,
    kind: Kind,
    inner: *mut c_void,
    refs: AtomicU32,
    object_id: u32,
    interfaces: Vec<GUID>,
    commands: Mutex<Vec<md::Command>>,
    command_stacks: Mutex<Vec<u32>>,
    state_ops: Mutex<Vec<md::Command>>,
    diagnostics: Mutex<Vec<PendingDiagnostic>>,
    full_commands: AtomicBool,
    recording_session: AtomicU64,
    always_record: bool,
    bundle_id: u32,
    self_pointer: AtomicUsize,
    proxies: Mutex<Vec<usize>>,
    _storage: Box<[usize]>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ProxyKind {
    DeviceRaytracing2,
    CommandListRaytracing2,
    CommandListGpuCopyDescriptors,
    VideoDevice,
    CompatibilityDevice,
    CompatibilityQueue,
}

const IID_COMPATIBILITY_DEVICE: GUID = GUID::from_u128(0x8f1c0e3c_fae3_4a82_b098_bfe1708207ff);
const IID_COMPATIBILITY_QUEUE: GUID = GUID::from_u128(0x7974c836_9520_4cda_8d43_d996622e8926);
const IID_DEVICE_DRIVER_DETAILS_RS5: GUID = GUID::from_u128(0xde18ef3a_2089_4936_a3f3_ec787ac6a40d);

impl ProxyKind {
    const fn iid(self) -> GUID {
        match self {
            Self::DeviceRaytracing2 => agility::IID_DEVICE_RAYTRACING2,
            Self::CommandListRaytracing2 => agility::IID_COMMAND_LIST_RAYTRACING2,
            Self::CommandListGpuCopyDescriptors => agility::IID_COMMAND_LIST_GPU_COPY_DESCRIPTORS,
            Self::VideoDevice => ID3D12VideoDevice::IID,
            Self::CompatibilityDevice => IID_COMPATIBILITY_DEVICE,
            Self::CompatibilityQueue => IID_COMPATIBILITY_QUEUE,
        }
    }

    fn table(self) -> Vec<usize> {
        if self == Self::VideoDevice {
            return video::video_device_table();
        }
        if self == Self::CompatibilityDevice {
            return vec![
                proxy_query_interface as *const () as usize,
                proxy_add_ref as *const () as usize,
                proxy_release as *const () as usize,
                proxy_compatibility_create_shared_resource as *const () as usize,
                proxy_compatibility_create_shared_heap as *const () as usize,
                proxy_compatibility_reflect_shared_properties as *const () as usize,
            ];
        }
        if self == Self::CompatibilityQueue {
            return vec![
                proxy_query_interface as *const () as usize,
                proxy_add_ref as *const () as usize,
                proxy_release as *const () as usize,
                proxy_compatibility_queue_acquire_keyed_mutex as *const () as usize,
                proxy_compatibility_queue_release_keyed_mutex as *const () as usize,
            ];
        }
        let method = match self {
            Self::DeviceRaytracing2 => proxy_device_raytracing2_prebuild_info as *const () as usize,
            Self::CommandListRaytracing2 => {
                proxy_command_list_raytracing2_execute as *const () as usize
            }
            Self::CommandListGpuCopyDescriptors => {
                proxy_command_list_gpu_copy_descriptors_copy as *const () as usize
            }
            Self::VideoDevice | Self::CompatibilityDevice | Self::CompatibilityQueue => {
                unreachable!()
            }
        };
        vec![
            proxy_query_interface as *const () as usize,
            proxy_add_ref as *const () as usize,
            proxy_release as *const () as usize,
            method,
        ]
    }
}

#[repr(C)]
struct InterfaceProxy {
    vtable: *const usize,
    owner: *mut Wrapper,
    native: *mut c_void,
    kind: ProxyKind,
    _storage: Box<[usize]>,
}

struct MappedSubresource {
    pointer: usize,
    shadow: Option<Vec<u8>>,
    maps: u32,
    standard_swizzle: Option<StandardSwizzle>,
}

const BUFFER_TILE_BYTES: u64 = 64 * 1024;

#[derive(Clone, Debug)]
struct TileMapping {
    tiles: usize,
    mapped: Vec<u64>,
}

impl TileMapping {
    fn new(tiles: usize) -> Self {
        Self {
            tiles,
            mapped: vec![0; tiles.div_ceil(64)],
        }
    }

    fn set(&mut self, tile: usize, mapped: bool) {
        if tile >= self.tiles {
            return;
        }
        let word = tile / 64;
        let bit = 1u64 << (tile % 64);
        if mapped {
            self.mapped[word] |= bit;
        } else {
            self.mapped[word] &= !bit;
        }
    }

    fn get(&self, tile: usize) -> bool {
        tile < self.tiles && (self.mapped[tile / 64] & (1u64 << (tile % 64))) != 0
    }

    fn byte_ranges(&self, size: u64) -> Vec<(u64, u64)> {
        let mut ranges = Vec::new();
        let mut tile = 0usize;
        while tile < self.tiles {
            if !self.get(tile) {
                tile += 1;
                continue;
            }
            let start = tile;
            while tile < self.tiles && self.get(tile) {
                tile += 1;
            }
            let start_bytes = (start as u64).saturating_mul(BUFFER_TILE_BYTES);
            let end_bytes = (tile as u64).saturating_mul(BUFFER_TILE_BYTES).min(size);
            if start_bytes < end_bytes {
                ranges.push((start_bytes, end_bytes));
            }
        }
        ranges
    }
}

struct LiveResource {
    id: ObjectId,
    desc: md::ResourceDesc,
    inner: usize,
    device_inner: usize,
    gpu_base: u64,
    states: Vec<u32>,
    layouts: Vec<Option<u32>>,
    resident: bool,
    protected: bool,
    mapped: BTreeMap<u32, MappedSubresource>,
    tile_mapping: Option<TileMapping>,
    texture_tiling: Option<TextureTileLayout>,
    _owned: ID3D12Resource,
}

struct LiveHeap {
    inner: usize,
    desc: md::HeapDesc,
    protected_session: Option<ObjectId>,
}

struct LiveQueue {
    queue: ID3D12CommandQueue,
    device_inner: usize,
    queue_type: u32,
    wait_fence: ID3D12Fence,
    wait_value: u64,
}

struct LiveFence {
    id: ObjectId,
    fence: ID3D12Fence,
}

struct LiveQueryHeap {
    id: ObjectId,
    desc: md::QueryHeapDesc,
    heap: ID3D12QueryHeap,
    device_inner: usize,
}

struct LiveMetaCommand {
    model: md::MetaCommand,
}

#[derive(Clone, Copy)]
struct SharedHandleTarget {
    kind: Kind,
    object_id: u32,
}

#[derive(Clone)]
struct ContentBaseline {
    source: godray_model::ContentSource,
    generation: u64,
    bytes: u64,
    data: Arc<Vec<u8>>,
}

struct PendingDiagnostic {
    local_command: u32,
    message: godray_model::DiagnosticMessage,
}

enum PendingReadback {
    Buffer {
        id: u32,
        readback: ID3D12Resource,
        size: u64,
    },
    Texture {
        id: u32,
        readback: ID3D12Resource,
        layouts: Vec<crate::engine::texture::TextureLayout>,
        total: u64,
    },
    Msaa {
        id: u32,
        readback: ID3D12Resource,
        output: ID3D12Resource,
        temp: Option<ID3D12Resource>,
        srvs: ExtractSrvSet,
        plan: MsaaPlan,
    },
}

struct StartReadbackBatch {
    _allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    items: Vec<PendingReadback>,
    residency: Vec<(usize, usize)>,
}

impl Drop for StartReadbackBatch {
    fn drop(&mut self) {
        evict_pageables(&self.residency);
    }
}

fn res_pageable(guard: &State, request: &ReadRequest) -> Option<usize> {
    match request.desc.placement {
        md::ResourcePlacement::Committed => Some(request.inner),
        md::ResourcePlacement::Placed { heap, .. } => {
            guard.heaps.get(&heap.raw()).map(|entry| entry.inner)
        }
        md::ResourcePlacement::Reserved => None,
    }
}

fn make_resident_pageable(device_inner: usize, pageable: usize) -> windows::core::HRESULT {
    let device = device_inner as *mut c_void;
    let pointer = pageable as *mut c_void;
    unsafe {
        let vtable = device_vtable(device);
        (vtable.MakeResident)(device, 1, &pointer)
    }
}

fn evict_pageables(entries: &[(usize, usize)]) {
    for &(device_inner, pageable) in entries {
        let device = device_inner as *mut c_void;
        let pointer = pageable as *mut c_void;
        unsafe {
            let vtable = device_vtable(device);
            let _ = (vtable.Evict)(device, 1, &pointer);
        }
    }
}

fn boost_readback_residency(
    guard: &mut State,
    request: &ReadRequest,
    description: String,
    residency: &mut Vec<(usize, usize)>,
) -> bool {
    if matches!(request.desc.placement, md::ResourcePlacement::Reserved) {
        return true;
    }
    let Some(pageable) = res_pageable(guard, request) else {
        guard.records.push(md::Record::Warning(format!(
            "resource #{} ({description}) was captured without content: placement has no resident pageable",
            request.id
        )));
        return false;
    };
    let result = make_resident_pageable(request.device_inner, pageable);
    if result.0 < 0 {
        guard.records.push(md::Record::Warning(format!(
            "resource #{} ({description}) was captured without content: MakeResident failed: {:#x}",
            request.id, result.0
        )));
        return false;
    }
    residency.push((request.device_inner, pageable));
    true
}

const MAX_RESOURCE_CONTENT_BYTES: u64 = 1 << 30;
const MAX_FRAME_CONTENT_BYTES: u64 = 8 << 30;
const MAX_SMALL_RESOURCE_BYTES: u64 = 1 << 20;
const MAX_SMALL_FRAME_CONTENT_BYTES: u64 = 256 << 20;

fn snapshot_budget(total_used: u64, small_used: u64, size: u64) -> bool {
    if size > MAX_RESOURCE_CONTENT_BYTES {
        return false;
    }
    if size <= MAX_SMALL_RESOURCE_BYTES {
        small_used.saturating_add(size) <= MAX_SMALL_FRAME_CONTENT_BYTES
    } else {
        let large_used = total_used.saturating_sub(small_used);
        large_used.saturating_add(size)
            <= MAX_FRAME_CONTENT_BYTES.saturating_sub(MAX_SMALL_FRAME_CONTENT_BYTES)
    }
}

fn snapshot_charge(total_used: &mut u64, small_used: &mut u64, size: u64) {
    *total_used = total_used.saturating_add(size);
    if size <= MAX_SMALL_RESOURCE_BYTES {
        *small_used = small_used.saturating_add(size);
    }
}

struct ActiveFrame {
    frame: u32,
    record_start: usize,
    live: Vec<LiveSnapshot>,
    created: BTreeSet<u32>,
    start: BTreeMap<u32, Vec<u8>>,
    start_sparse: BTreeMap<u32, Vec<md::SparseContentChunk>>,
    start_sparse_missing: BTreeMap<u32, u64>,
    start_sparse_texture: BTreeMap<u32, md::SparseTextureContent>,
    start_reused: BTreeMap<u32, ContentBaseline>,
    start_pending: BTreeSet<u32>,
    mapped_synced: BTreeSet<u32>,
    pending_readbacks: Vec<StartReadbackBatch>,
    writes: BTreeSet<u32>,
    reads: BTreeSet<u32>,
    content_skipped: BTreeSet<u32>,
    snapshot_bytes: u64,
    small_snapshot_bytes: u64,
    states: BTreeMap<u32, Vec<u32>>,
    layouts: BTreeMap<u32, Vec<Option<u32>>>,
    queries: query::QueryCapture,
}

struct PendingWrite {
    path: PathBuf,
    records: Vec<md::Record>,
    capture_id: Option<u64>,
    max_bytes: Option<u64>,
}

struct SubmittedList {
    full: bool,
    commands: Vec<md::Command>,
    stacks: Vec<u32>,
    state_ops: Vec<md::Command>,
    diagnostics: Vec<PendingDiagnostic>,
}

impl SubmittedList {
    fn apply_tracking(&self, guard: &mut State) {
        let ops = if self.full {
            &self.commands
        } else {
            &self.state_ops
        };
        apply_descriptor_copies(&mut guard.descriptor_heaps, ops);
        apply_states(guard, ops);
    }
}

struct SplitSubmission {
    commands: Vec<md::Command>,
    stacks: Vec<u32>,
    lengths: Vec<usize>,
    diagnostics: Vec<(u32, godray_model::DiagnosticMessage)>,
}

fn split_submitted(submitted: Vec<SubmittedList>) -> SplitSubmission {
    let mut commands = Vec::new();
    let mut stacks = Vec::new();
    let mut lengths = Vec::with_capacity(submitted.len());
    let mut diagnostics = Vec::new();
    for entry in submitted {
        let offset = commands.len() as u32;
        for diagnostic in entry.diagnostics {
            diagnostics.push((
                offset.saturating_add(diagnostic.local_command),
                diagnostic.message,
            ));
        }
        let count = entry.commands.len();
        commands.extend(entry.commands);
        let mut list_stacks = entry.stacks;
        list_stacks.resize(count, 0);
        list_stacks.truncate(count);
        stacks.extend(list_stacks);
        lengths.push(count);
    }
    SplitSubmission {
        commands,
        stacks,
        lengths,
        diagnostics,
    }
}

struct LiveDescriptorHeap {
    id: ObjectId,
    desc: md::DescriptorHeapDesc,
    cpu_start: usize,
    gpu_start: u64,
    increment: u32,
    descriptors: descriptor::Slots,
}

#[derive(Clone, Copy)]
struct GpuBufferEntry {
    id: u32,
    size: u64,
}

#[derive(Clone, Copy)]
struct CpuHeapCache {
    slot: usize,
    id: u32,
    start: usize,
    increment: u32,
    num_descriptors: u32,
}

#[derive(Clone, Copy)]
struct GpuBufferCache {
    generation: u64,
    base: u64,
    size: u64,
    id: u32,
}

const CPU_HEAP_CACHE_SLOTS: usize = 8;
const GPU_BUFFER_CACHE_SLOTS: usize = 8;
const STACK_COPY_DESCRIPTORS: usize = 8;

#[derive(Default)]
struct DescriptorHeaps {
    slots: Vec<Option<LiveDescriptorHeap>>,
    by_id: BTreeMap<u32, usize>,
    free: Vec<usize>,
}

impl DescriptorHeaps {
    fn insert(&mut self, id: u32, heap: LiveDescriptorHeap) -> usize {
        let slot = match self.free.pop() {
            Some(slot) => slot,
            None => {
                self.slots.push(None);
                self.slots.len() - 1
            }
        };
        self.slots[slot] = Some(heap);
        self.by_id.insert(id, slot);
        slot
    }

    fn remove(&mut self, id: u32) -> Option<LiveDescriptorHeap> {
        let slot = self.by_id.remove(&id)?;
        let heap = self.slots[slot].take();
        if heap.is_some() {
            self.free.push(slot);
        }
        heap
    }

    fn get(&self, id: u32) -> Option<&LiveDescriptorHeap> {
        self.slots.get(*self.by_id.get(&id)?)?.as_ref()
    }

    fn get_mut(&mut self, id: u32) -> Option<&mut LiveDescriptorHeap> {
        let slot = *self.by_id.get(&id)?;
        self.slots.get_mut(slot)?.as_mut()
    }

    fn get_slot(&self, slot: usize) -> Option<&LiveDescriptorHeap> {
        self.slots.get(slot)?.as_ref()
    }

    fn get_slot_mut(&mut self, slot: usize) -> Option<&mut LiveDescriptorHeap> {
        self.slots.get_mut(slot)?.as_mut()
    }

    fn iter(&self) -> impl Iterator<Item = &LiveDescriptorHeap> {
        self.slots.iter().filter_map(Option::as_ref)
    }

    fn values_sorted(&self) -> impl Iterator<Item = &LiveDescriptorHeap> {
        self.by_id
            .values()
            .filter_map(|slot| self.slots[*slot].as_ref())
    }

    fn ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.by_id.keys().copied()
    }

    fn clear(&mut self) {
        self.slots.clear();
        self.by_id.clear();
        self.free.clear();
    }
}

struct Internal {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    queue: ID3D12CommandQueue,
    fence: ID3D12Fence,
    event: Event,
    value: u64,
    sync_fence: ID3D12Fence,
    sync_value: u64,
    multisampler: Multisampler,
}

struct Event(usize);

impl Event {
    fn new() -> Result<Self, String> {
        let handle = unsafe { CreateEventW(None, false, false, None) }
            .map_err(|error| format!("CreateEventW failed: {error}"))?;
        Ok(Self(handle.0 as usize))
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(HANDLE(self.0 as *mut c_void)) };
    }
}

struct Settings {
    path: Option<PathBuf>,
    first: u32,
    last: u32,
    frames: u32,
    incomplete: u32,
    capture_id: Option<u64>,
    max_bytes: Option<u64>,
}

struct State {
    settings: Settings,
    device_inner: usize,
    devices: BTreeMap<usize, u64>,
    device_refs: BTreeMap<usize, ID3D12Device>,
    device_record_index: Option<usize>,
    device_record_luid: u64,
    presenting_device_inner: usize,
    next_id: u32,
    frames: u32,
    frame_submissions: u32,
    next_execute_batch: u32,
    finished: bool,
    mode: FrameMode,
    records: Vec<md::Record>,
    video_prestate_journal: VideoPrestateJournal,
    acceleration_prestate: Vec<md::Command>,
    resources: BTreeMap<u32, LiveResource>,
    gpu_buffers: BTreeMap<u64, Vec<GpuBufferEntry>>,
    gpu_interval_overlap: bool,
    gpu_buffer_generation: u64,
    gpu_buffer_cache: [Cell<Option<GpuBufferCache>>; GPU_BUFFER_CACHE_SLOTS],
    gpu_buffer_cache_next: Cell<usize>,
    alias_clock: u64,
    alias_activations: BTreeMap<u32, u64>,
    root_signatures: BTreeMap<u32, usize>,
    root_signature_blobs: BTreeMap<u32, Vec<u8>>,
    command_signatures: BTreeMap<u32, md::CommandSignature>,
    pipeline_access: BTreeMap<u32, Option<godray_shader::access::AccessSet>>,
    state_objects: BTreeMap<u32, usize>,
    recorded_identifiers: BTreeSet<(u32, u8, String)>,
    descriptor_heaps: DescriptorHeaps,
    cpu_heap_cache: [Cell<Option<CpuHeapCache>>; CPU_HEAP_CACHE_SLOTS],
    cpu_heap_cache_next: Cell<usize>,
    heaps: BTreeMap<u32, LiveHeap>,
    queues: BTreeMap<u32, LiveQueue>,
    fences: BTreeMap<u32, LiveFence>,
    query_heaps: BTreeMap<u32, LiveQueryHeap>,
    query_types: BTreeMap<u32, u32>,
    descriptor_writes: Vec<md::DescriptorWrite>,
    meta_commands: BTreeMap<u32, LiveMetaCommand>,
    shader_cache_sessions: BTreeMap<u32, usize>,
    default_psdb: Option<md::PsdbBinding>,
    psdb_default_used: bool,
    dump_file: md::DumpFileConfig,
    shared_handles: BTreeMap<usize, SharedHandleTarget>,
    shared_names: BTreeMap<Vec<u16>, SharedHandleTarget>,
    internal: BTreeMap<usize, Internal>,
    active: Option<ActiveFrame>,
    active_events: u32,
    stacks: BTreeMap<CallStack, u32>,
    raw_stacks: HashMap<godray_core::StackAddresses, u32>,
    fault_keys: BTreeSet<(String, i32)>,
    info_queue_next: u64,
    info_queue_available: Option<bool>,
    content_generations: BTreeMap<u32, u64>,
    content_baselines: BTreeMap<u32, ContentBaseline>,
    render_work: bool,
    deferred_trigger: u32,
    dxgi: dxgi::DxgiState,
}

impl State {
    fn capture_stack_if_needed(&mut self) -> u32 {
        if self.active.is_some() || self.settings.first != u32::MAX {
            self.capture_stack()
        } else {
            0
        }
    }

    fn capture_stack(&mut self) -> u32 {
        let addresses = godray_core::capture_addresses(0);
        if addresses.is_empty() {
            return 0;
        }
        if let Some(id) = self.raw_stacks.get(&addresses) {
            return *id;
        }
        let stack = godray_core::resolve_addresses(&addresses);
        if stack.is_empty() {
            self.raw_stacks.insert(addresses, 0);
            return 0;
        }
        let id = if let Some(id) = self.stacks.get(&stack) {
            *id
        } else {
            let id = self.stacks.len() as u32 + 1;
            self.stacks.insert(stack.clone(), id);
            self.records.push(md::Record::CallStack { id, stack });
            id
        };
        self.raw_stacks.insert(addresses, id);
        id
    }

    fn invalidate_descriptor_caches(&self) {
        for slot in &self.cpu_heap_cache {
            slot.set(None);
        }
    }

    fn cache_cpu_heap(&self, entry: CpuHeapCache) {
        let index = self.cpu_heap_cache_next.get() % CPU_HEAP_CACHE_SLOTS;
        self.cpu_heap_cache[index].set(Some(entry));
        self.cpu_heap_cache_next
            .set((index + 1) % CPU_HEAP_CACHE_SLOTS);
    }

    fn resolve_cpu_slot(
        &self,
        handle: D3D12_CPU_DESCRIPTOR_HANDLE,
    ) -> Result<(usize, u32, u32), String> {
        let pointer = handle.ptr;
        for entry in self.cpu_heap_cache.iter().filter_map(|slot| slot.get()) {
            if pointer < entry.start || entry.increment == 0 {
                continue;
            }
            let offset = pointer - entry.start;
            if !offset.is_multiple_of(entry.increment as usize) {
                continue;
            }
            let index = offset / entry.increment as usize;
            if index < entry.num_descriptors as usize {
                return Ok((entry.slot, entry.id, index as u32));
            }
        }
        for (slot, heap) in self.descriptor_heaps.slots.iter().enumerate() {
            let Some(heap) = heap.as_ref() else {
                continue;
            };
            if heap.increment == 0 || pointer < heap.cpu_start {
                continue;
            }
            let offset = pointer - heap.cpu_start;
            if !offset.is_multiple_of(heap.increment as usize) {
                continue;
            }
            let index = offset / heap.increment as usize;
            if index < heap.desc.num_descriptors as usize {
                let id = heap.id.raw();
                self.cache_cpu_heap(CpuHeapCache {
                    slot,
                    id,
                    start: heap.cpu_start,
                    increment: heap.increment,
                    num_descriptors: heap.desc.num_descriptors,
                });
                return Ok((slot, id, index as u32));
            }
        }
        foreign_mark();
        Err(format!(
            "Direct3D 12 descriptor handle 0x{:x} does not belong to a tracked heap",
            handle.ptr
        ))
    }

    fn resolve_cpu_handle(
        &self,
        handle: D3D12_CPU_DESCRIPTOR_HANDLE,
    ) -> Result<(u32, u32), String> {
        let (_, id, index) = self.resolve_cpu_slot(handle)?;
        Ok((id, index))
    }

    fn resolve_gpu_handle(
        &self,
        handle: D3D12_GPU_DESCRIPTOR_HANDLE,
    ) -> Result<md::DescriptorRef, String> {
        let address = handle.ptr;
        for heap in self.descriptor_heaps.iter() {
            if heap.increment == 0 || address < heap.gpu_start {
                continue;
            }
            let offset = address - heap.gpu_start;
            if !offset.is_multiple_of(u64::from(heap.increment)) {
                continue;
            }
            let index = offset / u64::from(heap.increment);
            if index < u64::from(heap.desc.num_descriptors) {
                return Ok(md::DescriptorRef {
                    heap: heap.id,
                    index: index as u32,
                });
            }
        }
        foreign_mark();
        Err(format!(
            "Direct3D 12 GPU descriptor handle 0x{address:x} does not belong to a tracked heap"
        ))
    }

    fn cache_gpu_buffer(&self, entry: GpuBufferCache) {
        let index = self.gpu_buffer_cache_next.get() % GPU_BUFFER_CACHE_SLOTS;
        self.gpu_buffer_cache[index].set(Some(entry));
        self.gpu_buffer_cache_next
            .set((index + 1) % GPU_BUFFER_CACHE_SLOTS);
    }

    fn resolve_gpu_address(&self, address: u64) -> Result<(ObjectId, u64), String> {
        if !self.gpu_interval_overlap {
            for entry in self.gpu_buffer_cache.iter().filter_map(|slot| slot.get()) {
                if entry.generation != self.gpu_buffer_generation {
                    continue;
                }
                let in_range = if entry.size == 0 {
                    address == entry.base
                } else {
                    address >= entry.base && address - entry.base < entry.size
                };
                if in_range {
                    return Ok((ObjectId::from_raw(entry.id), address - entry.base));
                }
            }
            if let Some((&base, entries)) = self.gpu_buffers.range(..=address).next_back() {
                let offset = address - base;
                let mut matched = None;
                for entry in entries {
                    let in_range = if entry.size == 0 {
                        offset == 0
                    } else {
                        offset < entry.size
                    };
                    if in_range && matched.is_none_or(|id| entry.id < id) {
                        matched = Some(entry.id);
                    }
                }
                if let Some(id) = matched {
                    if entries.len() == 1 {
                        self.cache_gpu_buffer(GpuBufferCache {
                            generation: self.gpu_buffer_generation,
                            base,
                            size: entries[0].size,
                            id,
                        });
                    }
                    return Ok((ObjectId::from_raw(id), offset));
                }
            }
        }
        let mut best: Option<(GpuAddressScore, ObjectId, u64)> = None;
        for resource in self.resources.values() {
            let md::ResourceKind::Buffer { size } = &resource.desc.kind else {
                continue;
            };
            if resource.gpu_base == 0 || address < resource.gpu_base {
                continue;
            }
            let offset = address - resource.gpu_base;
            let in_range = if *size == 0 {
                offset == 0
            } else {
                offset < *size
            };
            if !in_range {
                continue;
            }
            let activation = self
                .alias_activations
                .get(&resource.id.raw())
                .copied()
                .unwrap_or(0);
            let score = (activation, offset == 0, std::cmp::Reverse(offset));
            if best.is_none_or(|(best_score, _, _)| score > best_score) {
                best = Some((score, resource.id, offset));
            }
        }
        if let Some((_, id, offset)) = best {
            return Ok((id, offset));
        }
        foreign_mark();
        Err(format!(
            "Direct3D 12 GPU virtual address 0x{address:x} does not belong to a captured buffer"
        ))
    }

    fn insert_gpu_buffer(&mut self, id: u32, base: u64, size: u64) {
        if base == 0 {
            return;
        }
        if !self.gpu_interval_overlap {
            if let Some((&previous_base, entries)) = self.gpu_buffers.range(..base).next_back()
                && entries
                    .iter()
                    .any(|entry| entry.size != 0 && base < previous_base.saturating_add(entry.size))
            {
                self.gpu_interval_overlap = true;
            }
            if !self.gpu_interval_overlap
                && size != 0
                && let Some((&next_base, _)) = self
                    .gpu_buffers
                    .range((std::ops::Bound::Excluded(base), std::ops::Bound::Unbounded))
                    .next()
                && next_base < base.saturating_add(size)
            {
                self.gpu_interval_overlap = true;
            }
        }
        self.gpu_buffers
            .entry(base)
            .or_default()
            .push(GpuBufferEntry { id, size });
        self.gpu_buffer_generation = self.gpu_buffer_generation.wrapping_add(1);
    }

    fn remove_gpu_buffer(&mut self, base: u64, id: u32) {
        if base == 0 {
            return;
        }
        let Some(entries) = self.gpu_buffers.get_mut(&base) else {
            return;
        };
        if let Some(position) = entries.iter().position(|entry| entry.id == id) {
            entries.swap_remove(position);
        }
        if entries.is_empty() {
            self.gpu_buffers.remove(&base);
        }
        self.gpu_buffer_generation = self.gpu_buffer_generation.wrapping_add(1);
    }

    fn remove_live_resource(&mut self, object_id: u32) -> Option<LiveResource> {
        let resource = self.resources.remove(&object_id)?;
        self.remove_gpu_buffer(resource.gpu_base, object_id);
        Some(resource)
    }
}

fn state() -> MutexGuard<'static, State> {
    STATE
        .get()
        .expect("direct3d capture state exists")
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn note_presenting_device(guard: &mut State, device_inner: usize) {
    if device_inner == 0 {
        return;
    }
    guard.presenting_device_inner = device_inner;
    let Some(&luid) = guard.devices.get(&device_inner) else {
        return;
    };
    if luid == guard.device_record_luid {
        return;
    }
    let Some(index) = guard.device_record_index else {
        return;
    };
    if let Some(md::Record::Device(info)) = guard.records.get_mut(index) {
        info.adapter_luid = luid;
        guard.device_record_luid = luid;
    }
}

fn failure_message(message: &str) {
    eprintln!("w {message}");
    let path = FAILURE_PATH
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let Some(path) = path else {
        return;
    };
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".part");
    let temporary = PathBuf::from(temporary);
    let _ = fs::write(&temporary, message);
    let _ = fs::remove_file(&path);
    let _ = fs::rename(&temporary, &path);
}

fn set_failure_path(path: PathBuf) {
    *FAILURE_PATH
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(path);
}

fn abort_capture(message: &str) -> ! {
    failure_message(message);
    if let Some(control) = godray_control::global() {
        control.fail(message);
    }
    std::process::abort()
}

fn settings_from_environment() -> Option<Settings> {
    if std::env::var_os(CAPTURE_ACTIVE_ENV).as_deref() != Some(OsStr::new("1")) {
        return None;
    }
    let _ = godray_control::control_directory()?;
    let _ = godray_control::global();
    Some(Settings {
        path: None,
        first: u32::MAX,
        last: 0,
        frames: 0,
        incomplete: 0,
        capture_id: None,
        max_bytes: None,
    })
}

pub fn attach() -> Result<(), String> {
    let Some(settings) = settings_from_environment() else {
        return Ok(());
    };
    if let Some(path) = settings.path.as_ref() {
        let mut failure = path.as_os_str().to_owned();
        failure.push(".failure");
        set_failure_path(PathBuf::from(failure));
    }
    let initial = State {
        settings,
        device_inner: 0,
        devices: BTreeMap::new(),
        device_refs: BTreeMap::new(),
        device_record_index: None,
        device_record_luid: 0,
        presenting_device_inner: 0,
        next_id: 1,
        frames: 0,
        frame_submissions: 0,
        next_execute_batch: 0,
        finished: false,
        mode: FrameMode::Legacy,
        records: Vec::new(),
        video_prestate_journal: VideoPrestateJournal::new(
            MAX_VIDEO_PRESTATE_ENTRIES,
            MAX_VIDEO_PRESTATE_BYTES,
        ),
        acceleration_prestate: Vec::new(),
        resources: BTreeMap::new(),
        gpu_buffers: BTreeMap::new(),
        gpu_interval_overlap: false,
        gpu_buffer_generation: 0,
        gpu_buffer_cache: std::array::from_fn(|_| Cell::new(None)),
        gpu_buffer_cache_next: Cell::new(0),
        alias_clock: 0,
        alias_activations: BTreeMap::new(),
        root_signatures: BTreeMap::new(),
        root_signature_blobs: BTreeMap::new(),
        command_signatures: BTreeMap::new(),
        pipeline_access: BTreeMap::new(),
        state_objects: BTreeMap::new(),
        recorded_identifiers: BTreeSet::new(),
        descriptor_heaps: DescriptorHeaps::default(),
        cpu_heap_cache: std::array::from_fn(|_| Cell::new(None)),
        cpu_heap_cache_next: Cell::new(0),
        heaps: BTreeMap::new(),
        queues: BTreeMap::new(),
        fences: BTreeMap::new(),
        query_heaps: BTreeMap::new(),
        query_types: BTreeMap::new(),
        descriptor_writes: Vec::new(),
        meta_commands: BTreeMap::new(),
        shader_cache_sessions: BTreeMap::new(),
        default_psdb: None,
        psdb_default_used: false,
        dump_file: md::DumpFileConfig {
            options: None,
            retain: None,
        },
        shared_handles: BTreeMap::new(),
        shared_names: BTreeMap::new(),
        internal: BTreeMap::new(),
        active: None,
        active_events: 0,
        stacks: BTreeMap::new(),
        raw_stacks: HashMap::new(),
        fault_keys: BTreeSet::new(),
        info_queue_next: 0,
        info_queue_available: None,
        content_generations: BTreeMap::new(),
        content_baselines: BTreeMap::new(),
        render_work: false,
        deferred_trigger: 0,
        dxgi: dxgi::DxgiState::default(),
    };
    if STATE.set(Mutex::new(initial)).is_err() {
        return Ok(());
    }
    if let Err(message) = crate::engine::d3d11::attach() {
        failure_message(&message);
        return Err(message);
    }
    register_export_hooks()
}

fn register_export_hooks() -> Result<(), String> {
    use godray_core::hook::ExportHook;
    let hooks = [
        ExportHook {
            library: "d3d12.dll",
            name: b"D3D12CreateDevice",
            replacement: create_device_hook as *const () as usize,
            original: &ORIGINAL_CREATE_DEVICE,
        },
        ExportHook {
            library: "d3d12.dll",
            name: b"D3D12GetInterface",
            replacement: get_interface_hook as *const () as usize,
            original: &ORIGINAL_GET_INTERFACE,
        },
        ExportHook {
            library: "d3d12.dll",
            name: b"D3D12GetDebugInterface",
            replacement: get_debug_interface_hook as *const () as usize,
            original: &ORIGINAL_GET_DEBUG_INTERFACE,
        },
        ExportHook {
            library: "d3d11.dll",
            name: b"D3D11CreateDevice",
            replacement: crate::engine::d3d11::create_device_hook as *const () as usize,
            original: &crate::engine::d3d11::ORIGINAL_CREATE_DEVICE,
        },
        ExportHook {
            library: "d3d11.dll",
            name: b"D3D11CreateDeviceAndSwapChain",
            replacement: crate::engine::d3d11::create_device_and_swap_chain_hook as *const ()
                as usize,
            original: &crate::engine::d3d11::ORIGINAL_CREATE_DEVICE_AND_SWAP_CHAIN,
        },
        ExportHook {
            library: "dxgi.dll",
            name: b"CreateDXGIFactory",
            replacement: dxgi::create_factory_hook as *const () as usize,
            original: &ORIGINAL_CREATE_FACTORY_0,
        },
        ExportHook {
            library: "dxgi.dll",
            name: b"CreateDXGIFactory1",
            replacement: dxgi::create_factory1_hook as *const () as usize,
            original: &ORIGINAL_CREATE_FACTORY_1,
        },
        ExportHook {
            library: "dxgi.dll",
            name: b"CreateDXGIFactory2",
            replacement: dxgi::create_factory2_hook as *const () as usize,
            original: &ORIGINAL_CREATE_FACTORY_2,
        },
    ];
    for hook in hooks {
        godray_core::hook::register(hook);
    }
    Ok(())
}

unsafe fn load_import_module(
    module_name: &[u8],
) -> Result<windows::Win32::Foundation::HMODULE, String> {
    let wide_module: Vec<u16> = module_name
        .iter()
        .map(|byte| u16::from(*byte))
        .chain(std::iter::once(0))
        .collect();
    unsafe { LoadLibraryW(windows::core::PCWSTR(wide_module.as_ptr())) }
        .map_err(|error| format!("LoadLibraryW failed: {error}"))
}

unsafe fn resolve_named_export(module_name: &[u8], name: &[u8]) -> Result<usize, String> {
    let module = unsafe { load_import_module(module_name)? };
    let mut terminated = name.to_vec();
    terminated.push(0);
    let proc = unsafe { GetProcAddress(module, windows::core::PCSTR(terminated.as_ptr())) }
        .ok_or_else(|| "imported module exports no target".to_owned())?;
    Ok(proc as usize)
}

unsafe extern "system" fn create_device_hook(
    adapter: *mut c_void,
    level: D3D_FEATURE_LEVEL,
    riid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    let original = ORIGINAL_CREATE_DEVICE.load(Ordering::Acquire);
    if original == 0 {
        abort_capture("D3D12CreateDevice was called without a captured entry point");
    }
    let original: unsafe extern "system" fn(
        *mut c_void,
        D3D_FEATURE_LEVEL,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe { std::mem::transmute(original) };
    if validation_requested() {
        unsafe { enable_debug_layer() };
    }
    unsafe { force_dred_settings() };
    let adapter = unwrap_capture_pointer(adapter);
    let result = unsafe { original(adapter, level, riid, out) };
    if result.0 < 0 || out.is_null() {
        return result;
    }
    let raw = unsafe { *out };
    if raw.is_null() || riid.is_null() {
        return result;
    }
    unsafe { wrap_created_device(raw, riid, level, out) };
    result
}

unsafe extern "system" fn sdk_configuration_create_device_factory(
    this: *mut c_void,
    sdk_version: u32,
    sdk_path: *const std::ffi::c_char,
    riid: *const GUID,
    factory: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let function: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const std::ffi::c_char,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe { std::mem::transmute(*original.add(4)) };
    let result = unsafe { function(wrapper.inner, sdk_version, sdk_path, riid, factory) };
    if result.0 < 0 || riid.is_null() || factory.is_null() {
        return result;
    }
    let raw = unsafe { *factory };
    if raw.is_null() || unsafe { *riid } != agility::IID_DEVICE_FACTORY {
        return result;
    }
    let mut table = (0..10).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    table[9] = device_factory_create_device as *const () as usize;
    let wrapped = unsafe { wrap_object(raw, Kind::DeviceFactory, 0, table) };
    unsafe { *factory = wrapped };
    result
}

unsafe extern "system" fn device_factory_create_device(
    this: *mut c_void,
    adapter: *mut c_void,
    level: D3D_FEATURE_LEVEL,
    riid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let function: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        D3D_FEATURE_LEVEL,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe { std::mem::transmute(*original.add(9)) };
    if validation_requested() {
        unsafe { enable_debug_layer() };
    }
    unsafe { force_dred_settings() };
    let adapter = unwrap_capture_pointer(adapter);
    let result = unsafe { function(wrapper.inner, adapter, level, riid, out) };
    if result.0 < 0 || out.is_null() {
        return result;
    }
    let raw = unsafe { *out };
    if raw.is_null() || riid.is_null() {
        return result;
    }
    unsafe { wrap_created_device(raw, riid, level, out) };
    result
}

unsafe fn wrap_created_device(
    raw: *mut c_void,
    riid: *const GUID,
    level: D3D_FEATURE_LEVEL,
    out: *mut *mut c_void,
) {
    let _ = riid;
    if let Some(wrapper) = unsafe { wrap_device(raw, level) } {
        unsafe { *out = wrapper };
    }
}

fn application_identity_table() -> Vec<usize> {
    let mut table = (0..4).map(forwarder).collect::<Vec<_>>();
    table[3] = application_identity_set as *const () as usize;
    set_common(&mut table);
    table
}

unsafe extern "system" fn application_identity_set(
    this: *mut c_void,
    desc: *const agility::ApplicationDesc,
    app_id: *const GUID,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    if desc.is_null() || app_id.is_null() {
        abort_capture("Direct3D 12 SetApplicationIdentity received a null descriptor");
    }
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let function: unsafe extern "system" fn(
        *mut c_void,
        *const agility::ApplicationDesc,
        *const GUID,
    ) -> HRESULT = unsafe { std::mem::transmute(*original.add(3)) };
    let result = unsafe { function(wrapper.inner, desc, app_id) };
    if result.0 < 0 {
        return result;
    }
    let parsed = match unsafe { agility::application_desc_from_windows(desc, app_id) } {
        Ok(identity) => identity,
        Err(message) => abort_capture(&message),
    };
    let mut guard = state();
    if guard.finished {
        return result;
    }
    guard.records.push(md::Record::ApplicationIdentity(parsed));
    result
}

unsafe extern "system" fn get_interface_hook(
    clsid: *const GUID,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let original = ORIGINAL_GET_INTERFACE.load(Ordering::Acquire);
    if original == 0 {
        abort_capture("D3D12GetInterface was called without a captured entry point");
    }
    let original: unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT =
        unsafe { std::mem::transmute(original) };
    let result = unsafe { original(clsid, riid, output) };
    if result.0 < 0 || clsid.is_null() || riid.is_null() || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let clsid_value = unsafe { *clsid };
    let riid_value = unsafe { *riid };
    if clsid_value == agility::CLSID_APPLICATION_IDENTITY
        && riid_value == agility::IID_APPLICATION_IDENTITY
    {
        let table = application_identity_table();
        let wrapped = unsafe { wrap_object(raw, Kind::ApplicationIdentity, 0, table) };
        unsafe { *output = wrapped };
        return result;
    }
    if clsid_value == agility::CLSID_SDK_CONFIGURATION
        && riid_value == agility::IID_SDK_CONFIGURATION1
    {
        let mut table = (0..6).map(forwarder).collect::<Vec<_>>();
        set_common(&mut table);
        table[4] = sdk_configuration_create_device_factory as *const () as usize;
        let wrapped = unsafe { wrap_object(raw, Kind::SdkConfiguration, 0, table) };
        unsafe { *output = wrapped };
        return result;
    }
    if clsid_value == agility::CLSID_DEVICE_FACTORY && riid_value == agility::IID_DEVICE_FACTORY {
        let mut table = (0..10).map(forwarder).collect::<Vec<_>>();
        set_common(&mut table);
        table[9] = device_factory_create_device as *const () as usize;
        let wrapped = unsafe { wrap_object(raw, Kind::DeviceFactory, 0, table) };
        unsafe { *output = wrapped };
        return result;
    }
    if clsid_value == agility::CLSID_STATE_OBJECT_FACTORY
        && (riid_value == agility::IID_STATE_OBJECT_DATABASE_FACTORY
            || riid_value == agility::IID_STATE_OBJECT_DATABASE_FACTORY1)
    {
        let wrapped = unsafe { database::wrap_factory(raw) };
        unsafe { *output = wrapped };
        return result;
    }
    if clsid_value == agility::CLSID_STATE_OBJECT_DATABASE_CAPTURE
        && riid_value == agility::IID_STATE_OBJECT_DATABASE_CAPTURE
    {
        let wrapped = unsafe { database::wrap_capture(raw) };
        unsafe { *output = wrapped };
        return result;
    }
    if clsid_value == CLSID_D3D12DeviceRemovedExtendedData
        && riid_value == ID3D12DeviceRemovedExtendedDataSettings::IID
    {
        let settings = unsafe { ID3D12DeviceRemovedExtendedDataSettings::from_raw(raw) };
        force_dred_settings_for(&settings);
        unsafe { raw_add_ref(raw) };
        unsafe { *output = raw };
        return result;
    }
    if clsid_value == agility::CLSID_DEBUG && agility::DEBUG_INTERFACES.contains(&riid_value) {
        let wrapped = unsafe { wrap_debug(raw) };
        unsafe { *output = wrapped };
    }
    result
}

unsafe extern "system" fn get_debug_interface_hook(
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let original = ORIGINAL_GET_DEBUG_INTERFACE.load(Ordering::Acquire);
    if original == 0 {
        abort_capture("D3D12GetDebugInterface was called without a captured entry point");
    }
    let original: unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> HRESULT =
        unsafe { std::mem::transmute(original) };
    let result = unsafe { original(riid, output) };
    if result.0 < 0 || riid.is_null() || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let iid = unsafe { *riid };
    if iid == ID3D12DeviceRemovedExtendedDataSettings::IID {
        let settings = unsafe { ID3D12DeviceRemovedExtendedDataSettings::from_raw(raw) };
        force_dred_settings_for(&settings);
        unsafe { raw_add_ref(raw) };
        unsafe { *output = raw };
    } else if agility::DEBUG_INTERFACES.contains(&iid) {
        let wrapped = unsafe { wrap_debug(raw) };
        unsafe { *output = wrapped };
    }
    result
}

unsafe fn wrap_device(inner: *mut c_void, level: D3D_FEATURE_LEVEL) -> Option<*mut c_void> {
    let mut luid = windows::Win32::Foundation::LUID::default();
    let vtable = unsafe { device_vtable(inner) };
    unsafe { (vtable.GetAdapterLuid)(inner, &mut luid) };
    let adapter_luid = (u64::from(luid.HighPart as u32) << 32) | u64::from(luid.LowPart);
    let mut guard = state();
    if guard.finished {
        return None;
    }
    let device_key = inner as usize;
    guard
        .device_refs
        .entry(device_key)
        .or_insert_with(|| unsafe {
            raw_add_ref(inner);
            ID3D12Device::from_raw(inner)
        });
    if guard.device_inner == 0 {
        guard.device_inner = inner as usize;
        guard.device_record_luid = adapter_luid;
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        guard.records.push(md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: godray_core::VERSION.to_owned(),
            feature_level: level.0 as u32,
            executable: std::env::current_exe()
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
            started_unix_seconds: started,
            process_id: std::process::id(),
        }));
        guard.records.push(md::Record::CaptureEnvironment(
            godray_core::CaptureEnvironment::current(),
        ));
        guard.device_record_index = Some(guard.records.len());
        guard.records.push(md::Record::Device(md::DeviceInfo {
            name: "Direct3D 12 adapter".to_owned(),
            adapter_luid,
        }));
        guard
            .records
            .push(md::Record::DepthUavSupport(depth_uav_support(inner)));
        guard
            .records
            .push(md::Record::DebugBreakSupport(debug_break_support(inner)));
        guard.records.push(md::Record::ByteOffsetViewsSupport(
            byte_offset_views_support(inner),
        ));
        guard.records.push(md::Record::VariableGroupSharedLimits(
            variable_group_shared_limits(inner),
        ));
        guard
            .records
            .push(md::Record::Raytracing2Support(raytracing2_support(inner)));
        if let Some(runtime) = crate::engine::runtime::current_runtime() {
            guard.records.push(md::Record::Runtime(runtime));
        }
    }
    guard.devices.insert(inner as usize, adapter_luid);
    drop(guard);
    let slots = agility::DEVICE_SLOTS;
    let mut table = (0..slots).map(blocker).collect::<Vec<_>>();
    forward_base(&mut table, 6);
    for method in [
        Id::GetNodeCount,
        Id::CreateCommandAllocator,
        Id::CheckFeatureSupport,
        Id::GetDescriptorHandleIncrementSize,
        Id::GetResourceAllocationInfo,
        Id::GetCustomHeapProperties,
        Id::GetCopyableFootprints,
        Id::CreateFence,
        Id::MakeResident,
        Id::Evict,
        Id::GetAdapterLuid,
    ] {
        let slot = method.slot();
        table[slot] = forwarder(slot);
    }
    let mut forward_slot_number = |slot: usize| {
        table[slot] = forwarder(slot);
    };
    for slot in [
        std::mem::offset_of!(ID3D12Device4_Vtbl, GetResourceAllocationInfo1) / 8,
        std::mem::offset_of!(ID3D12Device5_Vtbl, CreateLifetimeTracker) / 8,
        std::mem::offset_of!(ID3D12Device5_Vtbl, EnumerateMetaCommands) / 8,
        std::mem::offset_of!(ID3D12Device5_Vtbl, EnumerateMetaCommandParameters) / 8,
        std::mem::offset_of!(
            ID3D12Device5_Vtbl,
            GetRaytracingAccelerationStructurePrebuildInfo
        ) / 8,
        std::mem::offset_of!(ID3D12Device5_Vtbl, CheckDriverMatchingIdentifier) / 8,
        std::mem::offset_of!(ID3D12Device6_Vtbl, SetBackgroundProcessingMode) / 8,
        std::mem::offset_of!(ID3D12Device8_Vtbl, GetResourceAllocationInfo2) / 8,
        std::mem::offset_of!(ID3D12Device8_Vtbl, GetCopyableFootprints1) / 8,
        std::mem::offset_of!(ID3D12Device9_Vtbl, CreateShaderCacheSession) / 8,
        std::mem::offset_of!(ID3D12Device9_Vtbl, ShaderCacheControl) / 8,
        std::mem::offset_of!(ID3D12Device12_Vtbl, GetResourceAllocationInfo3) / 8,
        agility::DEVICE15_BASE + agility::DEVICE15_REGISTER_TRIM_NOTIFICATION_CALLBACK,
        agility::DEVICE15_BASE + agility::DEVICE15_UNREGISTER_TRIM_NOTIFICATION_CALLBACK,
        agility::DEVICE16_BASE + agility::DEVICE16_GET_TEXTURE_LAYOUT_COUNT,
        agility::DEVICE16_BASE + agility::DEVICE16_GET_TEXTURE_LAYOUTS,
        agility::DEVICE16_BASE + agility::DEVICE16_GET_RESOURCE_ALLOCATION_INFO4,
        agility::DEVICE16_BASE + agility::DEVICE16_GET_COPYABLE_FOOTPRINTS2,
        agility::DEVICE16_BASE + agility::DEVICE16_GET_ROW_MAJOR_TEXTURE_LAYOUT_INFO,
        agility::DEVICE16_BASE + agility::DEVICE16_DELETE_SHADER_CACHE,
        agility::DEVICE16_BASE + agility::DEVICE16_CHECK_FEATURE_SUPPORT1,
        agility::DEVICE17_BASE
            + agility::DEVICE17_GET_LINEAR_ALGEBRA_MATRIX_CONVERSION_DESTINATION_INFO,
    ] {
        forward_slot_number(slot);
    }
    table[agility::DEVICE16_BASE + agility::DEVICE16_CREATE_COMMITTED_RESOURCE4] =
        device_create_committed_resource4 as *const () as usize;
    table[agility::DEVICE16_BASE + agility::DEVICE16_CREATE_PLACED_RESOURCE3] =
        device_create_placed_resource3 as *const () as usize;
    table[agility::DEVICE16_BASE + agility::DEVICE16_CREATE_SHADER_CACHE_SESSION1] =
        device_create_shader_cache_session1 as *const () as usize;
    table
        [agility::DEVICE17_BASE + agility::DEVICE17_SET_DEFAULT_PRECOMPILED_SHADER_CACHE_SESSION] =
        device_set_default_precompiled_shader_cache_session as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device1_Vtbl, CreatePipelineLibrary) / 8] =
        device_create_pipeline_library as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device1_Vtbl, SetEventOnMultipleFenceCompletion) / 8] =
        device_set_event_on_multiple_fence_completion as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device1_Vtbl, SetResidencyPriority) / 8] =
        device_set_residency_priority as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device4_Vtbl, CreateProtectedResourceSession) / 8] =
        device_create_protected_resource_session as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device7_Vtbl, CreateProtectedResourceSession1) / 8] =
        device_create_protected_resource_session1 as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device3_Vtbl, EnqueueMakeResident) / 8] =
        device_enqueue_make_resident as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device4_Vtbl, CreateCommandList1) / 8] =
        device_create_command_list1 as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device4_Vtbl, CreateCommittedResource1) / 8] =
        device_create_committed_resource1 as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device4_Vtbl, CreateHeap1) / 8] =
        device_create_heap1 as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device4_Vtbl, CreateReservedResource1) / 8] =
        device_create_reserved_resource1 as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device8_Vtbl, CreateCommittedResource2) / 8] =
        device_create_committed_resource2 as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device8_Vtbl, CreatePlacedResource1) / 8] =
        device_create_placed_resource1 as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device9_Vtbl, CreateCommandQueue1) / 8] =
        device_create_command_queue1 as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device2_Vtbl, CreatePipelineState) / 8] =
        device_create_pipeline_state as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device3_Vtbl, OpenExistingHeapFromAddress) / 8] =
        device_open_existing_heap_from_address as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device3_Vtbl, OpenExistingHeapFromFileMapping) / 8] =
        device_open_existing_heap_from_file_mapping as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device13_Vtbl, OpenExistingHeapFromAddress1) / 8] =
        device_open_existing_heap_from_address1 as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device5_Vtbl, CreateStateObject) / 8] =
        device_create_state_object as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device5_Vtbl, CreateMetaCommand) / 8] =
        device_create_meta_command as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device7_Vtbl, AddToStateObject) / 8] =
        device_add_to_state_object as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device8_Vtbl, CreateSamplerFeedbackUnorderedAccessView) / 8] =
        device_create_sampler_feedback_unordered_access_view as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device10_Vtbl, CreateCommittedResource3) / 8] =
        device_create_committed_resource3 as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device10_Vtbl, CreatePlacedResource2) / 8] =
        device_create_placed_resource2 as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device10_Vtbl, CreateReservedResource2) / 8] =
        device_create_reserved_resource2 as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device11_Vtbl, CreateSampler2) / 8] =
        device_create_sampler2 as *const () as usize;
    table[agility::DEVICE15_BASE + agility::DEVICE15_TRY_CREATE_SHADER_RESOURCE_VIEW] =
        device15_try_create_shader_resource_view as *const () as usize;
    table[agility::DEVICE15_BASE + agility::DEVICE15_TRY_CREATE_UNORDERED_ACCESS_VIEW] =
        device15_try_create_unordered_access_view as *const () as usize;
    table[agility::DEVICE15_BASE + agility::DEVICE15_TRY_CREATE_CONSTANT_BUFFER_VIEW] =
        device15_try_create_constant_buffer_view as *const () as usize;
    table[agility::DEVICE15_BASE + agility::DEVICE15_TRY_CREATE_SAMPLER2] =
        device15_try_create_sampler2 as *const () as usize;
    table[agility::DEVICE15_BASE + agility::DEVICE15_TRY_CREATE_RENDER_TARGET_VIEW] =
        device15_try_create_render_target_view as *const () as usize;
    table[agility::DEVICE15_BASE + agility::DEVICE15_TRY_CREATE_DEPTH_STENCIL_VIEW] =
        device15_try_create_depth_stencil_view as *const () as usize;
    table[agility::DEVICE15_BASE
        + agility::DEVICE15_TRY_CREATE_SAMPLER_FEEDBACK_UNORDERED_ACCESS_VIEW] =
        device15_try_create_sampler_feedback_unordered_access_view as *const () as usize;
    table[agility::DEVICE15_BASE + agility::DEVICE15_CREATE_QUERY_HEAP1] =
        device15_create_query_heap1 as *const () as usize;
    table[agility::DEVICE15_BASE + agility::DEVICE15_RESOLVE_QUERY_DATA] =
        device15_resolve_query_data as *const () as usize;
    table[std::mem::offset_of!(
        ID3D12Device14_Vtbl,
        CreateRootSignatureFromSubobjectInLibrary
    ) / 8] = device_create_root_signature_from_subobject_in_library as *const () as usize;
    table[Id::CreateSharedHandle.slot()] = device_create_shared_handle as *const () as usize;
    table[Id::OpenSharedHandle.slot()] = device_open_shared_handle as *const () as usize;
    table[Id::OpenSharedHandleByName.slot()] =
        device_open_shared_handle_by_name as *const () as usize;
    table[Id::SetStablePowerState.slot()] = device_set_stable_power_state as *const () as usize;
    table[Id::GetResourceTiling.slot()] = device_get_resource_tiling as *const () as usize;
    table[Id::GetDeviceRemovedReason.slot()] =
        device_get_device_removed_reason as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device5_Vtbl, RemoveDevice) / 8] =
        device_remove_device as *const () as usize;
    table[Id::CreateCommandQueue.slot()] = device_create_command_queue as *const () as usize;
    table[Id::CreateGraphicsPipelineState.slot()] =
        device_create_graphics_pipeline_state as *const () as usize;
    table[Id::CreateComputePipelineState.slot()] =
        device_create_compute_pipeline_state as *const () as usize;
    table[Id::CreateCommandList.slot()] = device_create_command_list as *const () as usize;
    table[Id::CreateDescriptorHeap.slot()] = device_create_descriptor_heap as *const () as usize;
    table[Id::CreateRootSignature.slot()] = device_create_root_signature as *const () as usize;
    table[Id::CreateConstantBufferView.slot()] =
        device_create_constant_buffer_view as *const () as usize;
    table[Id::CreateShaderResourceView.slot()] =
        device_create_shader_resource_view as *const () as usize;
    table[Id::CreateUnorderedAccessView.slot()] =
        device_create_unordered_access_view as *const () as usize;
    table[Id::CreateRenderTargetView.slot()] =
        device_create_render_target_view as *const () as usize;
    table[Id::CreateDepthStencilView.slot()] =
        device_create_depth_stencil_view as *const () as usize;
    table[Id::CreateSampler.slot()] = device_create_sampler as *const () as usize;
    table[Id::CopyDescriptors.slot()] = device_copy_descriptors as *const () as usize;
    table[Id::CopyDescriptorsSimple.slot()] = device_copy_descriptors_simple as *const () as usize;
    table[Id::CreateCommittedResource.slot()] =
        device_create_committed_resource as *const () as usize;
    table[Id::CreateHeap.slot()] = device_create_heap as *const () as usize;
    table[Id::CreatePlacedResource.slot()] = device_create_placed_resource as *const () as usize;
    table[Id::CreateReservedResource.slot()] =
        device_create_reserved_resource as *const () as usize;
    table[Id::CreateQueryHeap.slot()] = device_create_query_heap as *const () as usize;
    table[Id::CreateCommandSignature.slot()] =
        device_create_command_signature as *const () as usize;
    table[Id::CreateFence.slot()] = device_create_fence as *const () as usize;
    table[Id::MakeResident.slot()] = device_make_resident as *const () as usize;
    table[Id::Evict.slot()] = device_evict as *const () as usize;
    set_common(&mut table);
    Some(unsafe { wrap_object(inner, Kind::Device, 0, table) })
}

macro_rules! device_slots {
    ($($name:ident),* $(,)?) => {
        enum Id { $($name),* }
        impl Id {
            fn slot(self) -> usize {
                match self {
                    $(Self::$name => std::mem::offset_of!(ID3D12Device_Vtbl, $name) / 8,)*
                }
            }
        }
    };
}

device_slots!(
    GetNodeCount,
    CreateCommandQueue,
    CreateCommandAllocator,
    CreateGraphicsPipelineState,
    CreateComputePipelineState,
    CreateCommandList,
    CheckFeatureSupport,
    CreateDescriptorHeap,
    GetDescriptorHandleIncrementSize,
    CreateRootSignature,
    CreateConstantBufferView,
    CreateShaderResourceView,
    CreateUnorderedAccessView,
    CreateRenderTargetView,
    CreateDepthStencilView,
    CreateSampler,
    CopyDescriptors,
    CopyDescriptorsSimple,
    GetResourceAllocationInfo,
    GetCustomHeapProperties,
    CreateCommittedResource,
    MakeResident,
    Evict,
    CreateFence,
    GetDeviceRemovedReason,
    GetCopyableFootprints,
    GetAdapterLuid,
    CreateHeap,
    CreatePlacedResource,
    CreateReservedResource,
    CreateQueryHeap,
    CreateCommandSignature,
    CreateSharedHandle,
    OpenSharedHandle,
    OpenSharedHandleByName,
    SetStablePowerState,
    GetResourceTiling,
);

const D3D12_FEATURE_DEBUG_BREAK: D3D12_FEATURE = D3D12_FEATURE(74);
const D3D12_FEATURE_UAV_OF_DEPTH_STENCIL: D3D12_FEATURE = D3D12_FEATURE(81);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DebugBreakFeatureData {
    halt_supported: i32,
    live_debugging_supported: i32,
    cpu_supported: i32,
}

pub(crate) fn debug_break_support(device: *mut c_void) -> md::DebugBreakSupport {
    let mut data = DebugBreakFeatureData::default();
    let result = unsafe {
        (device_vtable(device).CheckFeatureSupport)(
            device,
            D3D12_FEATURE_DEBUG_BREAK,
            (&mut data as *mut DebugBreakFeatureData).cast(),
            std::mem::size_of::<DebugBreakFeatureData>() as u32,
        )
    };
    if result.0 < 0 {
        return md::DebugBreakSupport::default();
    }
    md::DebugBreakSupport {
        halt_supported: data.halt_supported != 0,
        live_debugging_supported: data.live_debugging_supported != 0,
        cpu_supported: data.cpu_supported != 0,
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DepthUavFeatureData {
    supported: i32,
    d32s8_interleaved: i32,
}

pub(crate) fn depth_uav_support(device: *mut c_void) -> md::DepthUavSupport {
    let mut data = DepthUavFeatureData::default();
    let result = unsafe {
        (device_vtable(device).CheckFeatureSupport)(
            device,
            D3D12_FEATURE_UAV_OF_DEPTH_STENCIL,
            (&mut data as *mut DepthUavFeatureData).cast(),
            std::mem::size_of::<DepthUavFeatureData>() as u32,
        )
    };
    if result.0 < 0 {
        return md::DepthUavSupport::default();
    }
    md::DepthUavSupport {
        supported: data.supported != 0,
        d32s8_interleaved: data.d32s8_interleaved != 0,
    }
}

const D3D12_FEATURE_OPTIONS22: D3D12_FEATURE = D3D12_FEATURE(65);

pub(crate) fn byte_offset_views_support(device: *mut c_void) -> md::ByteOffsetViewsSupport {
    let mut data = agility::Options22FeatureData::default();
    let result = unsafe {
        (device_vtable(device).CheckFeatureSupport)(
            device,
            D3D12_FEATURE_OPTIONS22,
            (&mut data as *mut agility::Options22FeatureData).cast(),
            std::mem::size_of::<agility::Options22FeatureData>() as u32,
        )
    };
    if result.0 < 0 {
        return md::ByteOffsetViewsSupport::default();
    }
    md::ByteOffsetViewsSupport {
        supported: data.create_byte_offset_views_supported != 0,
    }
}

const D3D12_FEATURE_VARIABLE_GROUPSHARED_LIMITS: D3D12_FEATURE = D3D12_FEATURE(72);
const D3D12_FEATURE_D3D12_OPTIONS_RAYTRACING2: D3D12_FEATURE = D3D12_FEATURE(75);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VariableGroupSharedFeatureData {
    compute: u32,
    amplification: u32,
    mesh: u32,
}

pub(crate) fn variable_group_shared_limits(device: *mut c_void) -> md::VariableGroupSharedLimits {
    let mut data = VariableGroupSharedFeatureData::default();
    let size = std::mem::size_of::<VariableGroupSharedFeatureData>() as u32;
    let result = unsafe {
        (device_vtable(device).CheckFeatureSupport)(
            device,
            D3D12_FEATURE_VARIABLE_GROUPSHARED_LIMITS,
            (&mut data as *mut VariableGroupSharedFeatureData).cast(),
            size,
        )
    };
    if result.0 >= 0 {
        return md::VariableGroupSharedLimits {
            compute: data.compute,
            amplification: data.amplification,
            mesh: data.mesh,
        };
    }
    let mut preview = [0u32; 5];
    let result = unsafe {
        (device_vtable(device).CheckFeatureSupport)(
            device,
            D3D12_FEATURE_VARIABLE_GROUPSHARED_LIMITS,
            preview.as_mut_ptr().cast(),
            std::mem::size_of_val(&preview) as u32,
        )
    };
    if result.0 >= 0 {
        return md::VariableGroupSharedLimits {
            compute: preview[0],
            amplification: preview[1],
            mesh: preview[2],
        };
    }
    md::VariableGroupSharedLimits::legacy()
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Raytracing2FeatureData {
    clusters_and_ptlas_supported: i32,
    template_instance_prefers_compressed1: i32,
}

pub(crate) fn raytracing2_support(device: *mut c_void) -> md::Raytracing2Support {
    let mut data = Raytracing2FeatureData::default();
    let result = unsafe {
        (device_vtable(device).CheckFeatureSupport)(
            device,
            D3D12_FEATURE_D3D12_OPTIONS_RAYTRACING2,
            (&mut data as *mut Raytracing2FeatureData).cast(),
            std::mem::size_of::<Raytracing2FeatureData>() as u32,
        )
    };
    if result.0 < 0 {
        return md::Raytracing2Support::default();
    }
    md::Raytracing2Support {
        clusters_and_ptlas_supported: data.clusters_and_ptlas_supported != 0,
        template_instance_prefers_compressed1: data.template_instance_prefers_compressed1 != 0,
    }
}

unsafe fn device_vtable(inner: *mut c_void) -> &'static ID3D12Device_Vtbl {
    unsafe { &**(inner as *const *const ID3D12Device_Vtbl) }
}

unsafe fn list_vtable(inner: *mut c_void) -> &'static ID3D12GraphicsCommandList_Vtbl {
    unsafe { &**(inner as *const *const ID3D12GraphicsCommandList_Vtbl) }
}

unsafe fn queue_vtable(inner: *mut c_void) -> &'static ID3D12CommandQueue_Vtbl {
    unsafe { &**(inner as *const *const ID3D12CommandQueue_Vtbl) }
}

unsafe fn resource_option(raw: *mut c_void) -> ManuallyDrop<Option<ID3D12Resource>> {
    ManuallyDrop::new(if raw.is_null() {
        None
    } else {
        Some(unsafe { ID3D12Resource::from_raw(raw) })
    })
}

unsafe fn root_signature_option(raw: *mut c_void) -> ManuallyDrop<Option<ID3D12RootSignature>> {
    ManuallyDrop::new(if raw.is_null() {
        None
    } else {
        Some(unsafe { ID3D12RootSignature::from_raw(raw) })
    })
}

fn option_raw(option: &ManuallyDrop<Option<ID3D12Resource>>) -> *mut c_void {
    let value: &Option<ID3D12Resource> = option;
    value
        .as_ref()
        .map_or(std::ptr::null_mut(), Interface::as_raw)
}

fn root_option_raw(option: &ManuallyDrop<Option<ID3D12RootSignature>>) -> *mut c_void {
    let value: &Option<ID3D12RootSignature> = option;
    value
        .as_ref()
        .map_or(std::ptr::null_mut(), Interface::as_raw)
}

fn force_dred_settings_for(settings: &ID3D12DeviceRemovedExtendedDataSettings) {
    unsafe {
        settings.SetPageFaultEnablement(D3D12_DRED_ENABLEMENT_FORCED_ON);
        if validation_requested() {
            settings.SetAutoBreadcrumbsEnablement(D3D12_DRED_ENABLEMENT_FORCED_ON);
        }
    }
}

unsafe fn force_dred_settings() {
    let original = ORIGINAL_GET_DEBUG_INTERFACE.load(Ordering::Acquire);
    let entry = if original != 0 {
        original
    } else {
        let Ok(entry) = (unsafe { resolve_named_export(b"d3d12.dll", b"D3D12GetDebugInterface") })
        else {
            return;
        };
        entry
    };
    let get_debug: unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> HRESULT =
        unsafe { std::mem::transmute(entry) };
    let mut raw: *mut c_void = std::ptr::null_mut();
    let result = unsafe { get_debug(&ID3D12DeviceRemovedExtendedDataSettings::IID, &mut raw) };
    if result.0 < 0 || raw.is_null() {
        return;
    }
    let settings = unsafe { ID3D12DeviceRemovedExtendedDataSettings::from_raw(raw) };
    force_dred_settings_for(&settings);
}

unsafe fn width_text(pointer: *const u16) -> String {
    if pointer.is_null() {
        return String::new();
    }
    let mut length = 0usize;
    while length < 4096 {
        if unsafe { *pointer.add(length) } == 0 {
            break;
        }
        length += 1;
    }
    if length == 0 {
        return String::new();
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(pointer, length) })
}

unsafe fn ansi_text(pointer: *const u8) -> String {
    if pointer.is_null() {
        return String::new();
    }
    let mut length = 0usize;
    while length < 4096 {
        if unsafe { *pointer.add(length) } == 0 {
            break;
        }
        length += 1;
    }
    if length == 0 {
        return String::new();
    }
    String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(pointer, length) }).into_owned()
}

unsafe fn dred_allocation_nodes(
    mut pointer: *const D3D12_DRED_ALLOCATION_NODE,
) -> Vec<md::D3dDredAllocation> {
    let mut allocations = Vec::new();
    let mut visited = 0usize;
    while !pointer.is_null() && visited < 4096 {
        let node = unsafe { &*pointer };
        let mut name = unsafe { width_text(node.ObjectNameW.0) };
        if name.is_empty() {
            name = unsafe { ansi_text(node.ObjectNameA) };
        }
        allocations.push(md::D3dDredAllocation {
            name,
            allocation_type: node.AllocationType.0,
        });
        pointer = node.pNext;
        visited += 1;
    }
    allocations
}

unsafe fn dred_allocation_nodes1(
    mut pointer: *const D3D12_DRED_ALLOCATION_NODE1,
) -> Vec<md::D3dDredAllocation> {
    let mut allocations = Vec::new();
    let mut visited = 0usize;
    while !pointer.is_null() && visited < 4096 {
        let node = unsafe { &*pointer };
        let mut name = unsafe { width_text(node.ObjectNameW.0) };
        if name.is_empty() {
            name = unsafe { ansi_text(node.ObjectNameA) };
        }
        allocations.push(md::D3dDredAllocation {
            name,
            allocation_type: node.AllocationType.0,
        });
        pointer = node.pNext;
        visited += 1;
    }
    allocations
}

unsafe fn capture_dred_fault(
    inner: *mut c_void,
    operation: &str,
    reason: i32,
    frame: Option<u32>,
) -> md::D3dFaultReport {
    let mut report = md::D3dFaultReport {
        frame,
        operation: operation.to_owned(),
        reason,
        ..Default::default()
    };
    let state_raw =
        unsafe { raw_query_interface_object(inner, &ID3D12DeviceRemovedExtendedData2::IID) };
    let dred2 = state_raw.map(|raw| unsafe { ID3D12DeviceRemovedExtendedData2::from_raw(raw) });
    if let Some(dred2) = &dred2 {
        report.device_state = unsafe { dred2.GetDeviceState() }.0 as u32;
    }
    let Some(dred_raw) =
        (unsafe { raw_query_interface_object(inner, &ID3D12DeviceRemovedExtendedData::IID) })
    else {
        return report;
    };
    let dred = unsafe { ID3D12DeviceRemovedExtendedData::from_raw(dred_raw) };
    if let Ok(output) = unsafe { dred.GetAutoBreadcrumbsOutput() } {
        let mut pointer = output.pHeadAutoBreadcrumbNode;
        let mut visited = 0usize;
        while !pointer.is_null() && visited < 1024 {
            let node = unsafe { &*pointer };
            let mut command_list = unsafe { width_text(node.pCommandListDebugNameW.0) };
            if command_list.is_empty() {
                command_list = unsafe { ansi_text(node.pCommandListDebugNameA) };
            }
            let mut command_queue = unsafe { width_text(node.pCommandQueueDebugNameW.0) };
            if command_queue.is_empty() {
                command_queue = unsafe { ansi_text(node.pCommandQueueDebugNameA) };
            }
            let last_breadcrumb = if node.pLastBreadcrumbValue.is_null() {
                None
            } else {
                Some(unsafe { *node.pLastBreadcrumbValue })
            };
            let operations = if node.pCommandHistory.is_null() || node.BreadcrumbCount == 0 {
                Vec::new()
            } else {
                let count = (node.BreadcrumbCount as usize).min(65536);
                unsafe { std::slice::from_raw_parts(node.pCommandHistory, count) }
                    .iter()
                    .map(|operation| operation.0 as u32)
                    .collect()
            };
            report.breadcrumbs.push(md::D3dAutoBreadcrumb {
                command_list,
                command_queue,
                breadcrumb_count: node.BreadcrumbCount,
                last_breadcrumb,
                operations,
            });
            pointer = node.pNext;
            visited += 1;
        }
    }
    if let Ok(output) = unsafe { dred.GetPageFaultAllocationOutput() } {
        report.page_fault = Some(md::D3dPageFault {
            address: output.PageFaultVA,
            flags: 0,
            existing_allocations: unsafe {
                dred_allocation_nodes(output.pHeadExistingAllocationNode)
            },
            recent_freed_allocations: unsafe {
                dred_allocation_nodes(output.pHeadRecentFreedAllocationNode)
            },
        });
    }
    if let Some(dred2) = &dred2 {
        let mut output = D3D12_DRED_PAGE_FAULT_OUTPUT2::default();
        if unsafe { dred2.GetPageFaultAllocationOutput2(&mut output) }.is_ok() {
            let page_fault = report.page_fault.get_or_insert_with(|| md::D3dPageFault {
                address: output.PageFaultVA,
                flags: 0,
                existing_allocations: unsafe {
                    dred_allocation_nodes1(output.pHeadExistingAllocationNode)
                },
                recent_freed_allocations: unsafe {
                    dred_allocation_nodes1(output.pHeadRecentFreedAllocationNode)
                },
            });
            page_fault.flags = output.PageFaultFlags.0 as u32;
        }
    }
    report
}

fn append_fault_record(path: &Path, record: &md::Record) {
    if !path.is_file() {
        return;
    }
    let id = record.chunk_id();
    let category = record.category();
    let payload = match record.encode() {
        Ok(payload) => payload,
        Err(error) => {
            eprintln!("w capture fault record could not be encoded: {error}");
            return;
        }
    };
    if let Err(error) = godray_format::append_record(
        path,
        godray_format::SectionKind::Objects,
        id,
        category,
        &payload,
    ) {
        eprintln!(
            "w capture fault record could not be appended to {}: {error}",
            path.display()
        );
    }
}

fn failure_journal(destination: &Path) -> PathBuf {
    let mut path = destination.as_os_str().to_owned();
    path.push(".failure");
    PathBuf::from(path)
}

fn accept_live_trigger(guard: &mut State, trigger: godray_control::Trigger, start: u32) -> bool {
    let first = start.checked_add(trigger.skip);
    let last = first.and_then(|first| first.checked_add(trigger.frames.saturating_sub(1)));
    let (Some(first), Some(last)) = (first, last) else {
        if let Some(control) = godray_control::global() {
            control.finish(trigger.id, Err("capture frame range overflowed".to_owned()));
        }
        return false;
    };
    guard.settings.path = Some(trigger.path.clone());
    guard.settings.first = first;
    guard.settings.last = last;
    guard.settings.frames = trigger.frames;
    guard.settings.incomplete = 0;
    guard.settings.capture_id = Some(trigger.id);
    guard.settings.max_bytes = trigger.max_bytes;
    set_failure_path(failure_journal(&trigger.path));
    flush_video_prestate(guard);
    RECORDING_SESSION.fetch_add(1, Ordering::AcqRel);
    RECORDING.store(true, Ordering::Release);
    true
}

fn flush_video_prestate(guard: &mut State) {
    for prestate in guard.video_prestate_journal.drain() {
        guard.records.push(md::Record::VideoPrestate(prestate));
    }
    if let Some(warning) = guard.video_prestate_journal.take_warning() {
        guard.records.push(md::Record::Warning(warning));
    }
}

fn poll_live_trigger(guard: &mut State) {
    if guard.finished || guard.settings.path.is_some() {
        return;
    }
    let Some(control) = godray_control::global() else {
        return;
    };
    if !control.has_pending() {
        return;
    }
    if !guard.render_work
        && control.pending_requested_api() == Some(None)
        && guard.deferred_trigger < 30
    {
        guard.deferred_trigger += 1;
        return;
    }
    guard.deferred_trigger = 0;
    let Some(trigger) = control.try_claim(godray_control::TriggerApi::Direct3d) else {
        return;
    };
    let start = guard.frames.saturating_add(2);
    accept_live_trigger(guard, trigger, start);
}

fn finish_for_fault(guard: &mut State) -> Option<PendingWrite> {
    if guard.finished {
        return None;
    }
    if let Some(active) = guard.active.take() {
        let frame = active.frame;
        for message in drain_d3d12_diagnostics(guard, Some(frame), None) {
            guard.records.push(md::Record::Diagnostic(message));
        }
        let has_submission = guard.records.iter().any(|record| {
            matches!(
                record,
                md::Record::Submission { frame: entry, .. }
                    | md::Record::Present { frame: entry, .. }
                    if *entry == frame
            )
        });
        if !has_submission {
            guard.records.truncate(active.record_start);
        } else {
            for (resource, data) in active.start {
                guard.records.push(md::Record::Content {
                    frame,
                    stage: ContentStage::Start,
                    resource: ObjectId::from_raw(resource),
                    data,
                });
            }
            guard.records.push(md::Record::FrameEnd(frame));
        }
    }
    guard.finished = true;
    RECORDING.store(false, Ordering::Release);
    FINISHED.store(true, Ordering::Release);
    let Some(path) = guard.settings.path.clone() else {
        let message = "Direct3D 12 capture faulted before a frame was captured".to_owned();
        if let Some(control) = godray_control::global() {
            control.fail(message);
        }
        let _ = std::mem::take(&mut guard.records);
        clear_capture_state(guard);
        return None;
    };
    let capture_id = guard.settings.capture_id.take();
    let max_bytes = guard.settings.max_bytes;
    let records = std::mem::take(&mut guard.records);
    clear_capture_state(guard);
    Some(PendingWrite {
        path,
        records,
        capture_id,
        max_bytes,
    })
}

fn persistent_record(record: &md::Record) -> bool {
    matches!(
        record,
        md::Record::CaptureInfo(_)
            | md::Record::CaptureEnvironment(_)
            | md::Record::Device(_)
            | md::Record::Resource { .. }
            | md::Record::RootSignature { .. }
            | md::Record::Pipeline { .. }
            | md::Record::DescriptorHeap { .. }
            | md::Record::Queue { .. }
            | md::Record::Fence { .. }
            | md::Record::Heap { .. }
            | md::Record::QueryHeap { .. }
            | md::Record::CommandSignature { .. }
            | md::Record::Swapchain { .. }
            | md::Record::StateObject { .. }
            | md::Record::StateObjectIdentifier(_)
            | md::Record::BufferAddress { .. }
            | md::Record::MetaCommand { .. }
            | md::Record::ProtectedSession { .. }
            | md::Record::ProtectedObject { .. }
            | md::Record::ShaderCacheSession { .. }
            | md::Record::Video { .. }
            | md::Record::PsdbBinding { .. }
            | md::Record::ApplicationIdentity(_)
            | md::Record::Runtime(_)
            | md::Record::DepthUavSupport(_)
            | md::Record::DebugBreakSupport(_)
            | md::Record::ByteOffsetViewsSupport(_)
            | md::Record::VariableGroupSharedLimits(_)
            | md::Record::Raytracing2Support(_)
            | md::Record::StateObjectDatabase { .. }
            | md::Record::StateObjectDatabaseOperation { .. }
            | md::Record::StateObjectDatabaseCapture(_)
            | md::Record::ObjectNamed { .. }
            | md::Record::AnnotationMode(_)
            | md::Record::DriverReportedMessages(_)
            | md::Record::DumpFile(_)
            | md::Record::CallStack { .. }
            | md::Record::ResourceStack { .. }
    )
}

fn reset_capture_session(guard: &mut State) {
    guard.settings.path = None;
    guard.settings.first = u32::MAX;
    guard.settings.last = 0;
    guard.settings.frames = 0;
    guard.settings.incomplete = 0;
    guard.settings.capture_id = None;
    guard.settings.max_bytes = None;
    guard.frames = 0;
    guard.frame_submissions = 0;
    guard.next_execute_batch = 0;
    guard.video_prestate_journal.clear();
    guard.finished = false;
    guard.mode = if guard.dxgi.swapchains.is_empty() {
        FrameMode::Legacy
    } else {
        FrameMode::Present
    };
    guard.active = None;
    guard.active_events = 0;
    guard.fault_keys.clear();
    guard.content_generations.clear();
    guard.content_baselines.clear();
    guard.descriptor_writes.clear();
}

fn discard_active_frame(guard: &mut State) {
    let Some(active) = guard.active.take() else {
        guard.active_events = 0;
        return;
    };
    for (id, states) in active.states {
        if let Some(resource) = guard.resources.get_mut(&id) {
            resource.states = states;
        }
    }
    for (id, layouts) in active.layouts {
        if let Some(resource) = guard.resources.get_mut(&id) {
            resource.layouts = layouts;
        }
    }
    if active.record_start <= guard.records.len() {
        let tail = guard.records.split_off(active.record_start);
        guard
            .records
            .extend(tail.into_iter().filter(persistent_record));
    }
    guard.active_events = 0;
}

fn reschedule_capture_window(guard: &mut State, next_first: u32) -> Result<(), String> {
    let frames = guard.settings.frames.max(1);
    let last = next_first
        .checked_add(frames.saturating_sub(1))
        .ok_or_else(|| "Direct3D 12 capture frame range overflowed".to_owned())?;
    guard.settings.first = next_first;
    guard.settings.last = last;
    Ok(())
}

const MAX_INCOMPLETE_CAPTURE_FRAMES: u32 = 300;

fn fail_capture_session(guard: &mut State, message: &str) {
    discard_active_frame(guard);
    let capture_id = guard.settings.capture_id.take();
    guard.records.retain(persistent_record);
    reset_capture_session(guard);
    RECORDING.store(false, Ordering::Release);
    FINISHED.store(false, Ordering::Release);
    if let Some(id) = capture_id
        && let Some(control) = godray_control::global()
    {
        control.reject(id, message.to_owned());
    }
}

fn reject_incomplete_frame(guard: &mut State, frame: u32) {
    guard.settings.incomplete = guard.settings.incomplete.saturating_add(1);
    if guard.settings.incomplete > MAX_INCOMPLETE_CAPTURE_FRAMES {
        fail_capture_session(
            guard,
            "Direct3D 12 capture could not find a frame whose command lists were all recorded after the capture trigger",
        );
        return;
    }
    discard_active_frame(guard);
    if let Some(next) = frame.checked_add(1)
        && let Err(message) = reschedule_capture_window(guard, next)
    {
        fail_capture_session(guard, &message);
    } else if frame == u32::MAX {
        fail_capture_session(
            guard,
            "Direct3D 12 capture frame range overflowed while skipping incomplete frames",
        );
    }
}

fn clear_capture_state(guard: &mut State) {
    guard.resources.clear();
    guard.gpu_buffers.clear();
    guard.gpu_interval_overlap = false;
    guard.alias_clock = 0;
    guard.alias_activations.clear();
    guard.root_signature_blobs.clear();
    guard.descriptor_heaps.clear();
    guard.invalidate_descriptor_caches();
    guard.descriptor_writes.clear();
    guard.queues.clear();
    guard.fences.clear();
    guard.query_heaps.clear();
    guard.query_types.clear();
    guard.heaps.clear();
    guard.content_generations.clear();
    guard.content_baselines.clear();
    guard.acceleration_prestate.clear();
    guard.dxgi.swapchains.clear();
    guard.internal.clear();
}

fn record_dred_fault(inner: *mut c_void, operation: &str, reason: i32) {
    let stack = godray_core::capture(0);
    let frame = {
        let guard = state();
        guard
            .active
            .as_ref()
            .map(|active| active.frame)
            .or((guard.frames != 0).then_some(guard.frames))
    };
    let mut report = unsafe { capture_dred_fault(inner, operation, reason, frame) };
    report.call_stack = stack;
    let key = (report.operation.clone(), report.reason);
    let mut guard = state();
    if !guard.fault_keys.insert(key) {
        return;
    }
    let record = md::Record::Fault(report);
    if guard.finished {
        let path = guard.settings.path.clone();
        drop(guard);
        if let Some(path) = path {
            append_fault_record(&path, &record);
        }
        return;
    }
    guard.records.push(record);
    let pending = finish_for_fault(&mut guard);
    drop(guard);
    publish_capture(pending);
}

unsafe extern "system" fn device_get_device_removed_reason(this: *mut c_void) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe { (vtable.GetDeviceRemovedReason)(wrapper.inner) };
    if result.0 < 0 {
        record_dred_fault(wrapper.inner, "GetDeviceRemovedReason", result.0);
    }
    result
}

unsafe extern "system" fn device_remove_device(this: *mut c_void) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device5_Vtbl) };
    unsafe { (vtable.RemoveDevice)(wrapper.inner) };
    let reason = {
        let vtable = unsafe { device_vtable(wrapper.inner) };
        unsafe { (vtable.GetDeviceRemovedReason)(wrapper.inner) }
    };
    let reason = if reason.0 < 0 {
        reason.0
    } else {
        windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED.0
    };
    record_dred_fault(wrapper.inner, "RemoveDevice", reason);
}

pub(super) fn present_failure_record(result: HRESULT, frame: Option<u32>) -> Option<md::Record> {
    let device_removed = [
        windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED.0,
        windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_HUNG.0,
        windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_RESET.0,
        windows::Win32::Graphics::Dxgi::DXGI_ERROR_DRIVER_INTERNAL_ERROR.0,
    ];
    if !device_removed.contains(&result.0) {
        return None;
    }
    let (inner, frame) = {
        let guard = state();
        (
            if guard.presenting_device_inner != 0 {
                guard.presenting_device_inner
            } else {
                guard.device_inner
            } as *mut c_void,
            frame.or_else(|| {
                guard
                    .active
                    .as_ref()
                    .map(|active| active.frame)
                    .or((guard.frames != 0).then_some(guard.frames))
            }),
        )
    };
    if inner.is_null() {
        return None;
    }
    let mut reason = result.0;
    if result.0 == windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED.0 {
        let vtable = unsafe { device_vtable(inner) };
        let removed = unsafe { (vtable.GetDeviceRemovedReason)(inner) };
        if removed.0 != 0 {
            reason = removed.0;
        }
    }
    let mut report = unsafe { capture_dred_fault(inner, "Present", reason, frame) };
    report.call_stack = godray_core::capture(0);
    Some(md::Record::Fault(report))
}

pub(super) fn record_present_failure(result: HRESULT) {
    let Some(record) = present_failure_record(result, None) else {
        return;
    };
    let md::Record::Fault(report) = &record else {
        return;
    };
    let key = (report.operation.clone(), report.reason);
    let mut guard = state();
    if !guard.fault_keys.insert(key) {
        return;
    }
    if guard.finished {
        let path = guard.settings.path.clone();
        drop(guard);
        if let Some(path) = path {
            append_fault_record(&path, &record);
        }
        return;
    }
    guard.records.push(record);
    let pending = finish_for_fault(&mut guard);
    drop(guard);
    publish_capture(pending);
}

fn interface_candidates(kind: Kind) -> Vec<GUID> {
    let mut candidates = vec![
        windows::core::IUnknown::IID,
        ID3D12Object::IID,
        ID3D12DeviceChild::IID,
    ];
    match kind {
        Kind::Device => {
            candidates.truncate(2);
            candidates.push(ID3D12Device::IID);
            candidates.extend([
                ID3D12Device1::IID,
                ID3D12Device2::IID,
                ID3D12Device3::IID,
                ID3D12Device4::IID,
                ID3D12Device5::IID,
                ID3D12Device6::IID,
                ID3D12Device7::IID,
                ID3D12Device8::IID,
                ID3D12Device9::IID,
                ID3D12Device10::IID,
                ID3D12Device11::IID,
                ID3D12Device12::IID,
                ID3D12Device13::IID,
                ID3D12Device14::IID,
                agility::IID_DEVICE15,
                agility::IID_DEVICE16,
                agility::IID_DEVICE17,
            ]);
        }
        Kind::CommandList => {
            candidates.push(ID3D12CommandList::IID);
            candidates.push(ID3D12GraphicsCommandList::IID);
            candidates.extend([
                ID3D12GraphicsCommandList1::IID,
                ID3D12GraphicsCommandList2::IID,
                ID3D12GraphicsCommandList3::IID,
                ID3D12GraphicsCommandList4::IID,
                ID3D12GraphicsCommandList5::IID,
                ID3D12GraphicsCommandList6::IID,
                ID3D12GraphicsCommandList7::IID,
                ID3D12GraphicsCommandList8::IID,
                ID3D12GraphicsCommandList9::IID,
                ID3D12GraphicsCommandList10::IID,
                agility::IID_GRAPHICS_COMMAND_LIST11,
                agility::IID_GRAPHICS_COMMAND_LIST12,
                agility::IID_GRAPHICS_COMMAND_LIST13,
            ]);
        }
        Kind::Queue => {
            candidates.push(ID3D12Pageable::IID);
            candidates.push(ID3D12CommandQueue::IID);
        }
        Kind::Resource => {
            candidates.push(ID3D12Pageable::IID);
            candidates.push(ID3D12Resource::IID);
            candidates.push(ID3D12Resource1::IID);
            candidates.push(ID3D12Resource2::IID);
            candidates.push(agility::IID_RESOURCE3);
        }
        Kind::DescriptorHeap => {
            candidates.push(ID3D12Pageable::IID);
            candidates.push(ID3D12DescriptorHeap::IID);
        }
        Kind::RootSignature => {
            candidates.push(ID3D12RootSignature::IID);
            candidates.push(agility::IID_ROOT_SIGNATURE1);
        }
        Kind::PipelineState => {
            candidates.push(ID3D12Pageable::IID);
            candidates.push(ID3D12PipelineState::IID);
            candidates.push(agility::IID_PIPELINE_STATE1);
        }
        Kind::PipelineLibrary => {
            candidates.push(ID3D12PipelineLibrary::IID);
            candidates.push(ID3D12PipelineLibrary1::IID);
        }
        Kind::Fence => {
            candidates.push(ID3D12Pageable::IID);
            candidates.push(ID3D12Fence::IID);
        }
        Kind::QueryHeap => {
            candidates.push(ID3D12Pageable::IID);
            candidates.push(ID3D12QueryHeap::IID);
        }
        Kind::CommandSignature => {
            candidates.push(ID3D12Pageable::IID);
            candidates.push(ID3D12CommandSignature::IID);
        }
        Kind::Heap => {
            candidates.push(ID3D12Pageable::IID);
            candidates.push(ID3D12Heap::IID);
        }
        Kind::Factory => {
            candidates.truncate(1);
            candidates.extend(dxgi::factory_candidates());
        }
        Kind::Swapchain => {
            candidates.truncate(1);
            candidates.extend(dxgi::swapchain_candidates());
        }
        Kind::DxgiDevice => {
            candidates.truncate(1);
            candidates.extend(dxgi::device_candidates());
        }
        Kind::DxgiAdapter => {
            candidates.truncate(1);
            candidates.extend(dxgi::adapter_candidates());
        }
        Kind::StateObject => {
            candidates.push(ID3D12Pageable::IID);
            candidates.push(ID3D12StateObject::IID);
        }
        Kind::StateObjectProperties => {
            candidates.truncate(1);
            candidates.push(ID3D12StateObjectProperties::IID);
            candidates.push(ID3D12StateObjectProperties1::IID);
            candidates.push(agility::IID_STATE_OBJECT_PROPERTIES2);
        }
        Kind::MetaCommand => {
            candidates.push(ID3D12Pageable::IID);
            candidates.push(ID3D12MetaCommand::IID);
        }
        Kind::ProtectedSession => {
            candidates.push(ID3D12ProtectedSession::IID);
            candidates.push(ID3D12ProtectedResourceSession::IID);
            candidates.push(ID3D12ProtectedResourceSession1::IID);
        }
        Kind::ShaderCacheSession => {
            candidates.push(ID3D12Object::IID);
            candidates.push(ID3D12DeviceChild::IID);
            candidates.push(ID3D12ShaderCacheSession::IID);
            candidates.push(agility::IID_SHADER_CACHE_SESSION1);
        }
        Kind::ApplicationIdentity => {
            candidates.truncate(1);
            candidates.push(agility::IID_APPLICATION_IDENTITY);
        }
        Kind::SdkConfiguration => {
            candidates.truncate(1);
            candidates.push(agility::IID_SDK_CONFIGURATION1);
        }
        Kind::DeviceFactory => {
            candidates.truncate(1);
            candidates.push(agility::IID_DEVICE_FACTORY);
        }
        Kind::StateObjectDatabaseFactory => {
            candidates.truncate(1);
            candidates.push(agility::IID_STATE_OBJECT_DATABASE_FACTORY);
            candidates.push(agility::IID_STATE_OBJECT_DATABASE_FACTORY1);
        }
        Kind::StateObjectDatabase => {
            candidates.truncate(1);
            candidates.push(agility::IID_STATE_OBJECT_DATABASE);
            candidates.push(agility::IID_STATE_OBJECT_DATABASE1);
        }
        Kind::StateObjectDatabaseCapture => {
            candidates.truncate(1);
            candidates.push(agility::IID_STATE_OBJECT_DATABASE_CAPTURE);
        }
        Kind::DeviceTools => {
            candidates.truncate(1);
            candidates.push(agility::IID_DEVICE_TOOLS2);
        }
        Kind::DeviceDumpFile => {
            candidates.truncate(1);
            candidates.push(agility::IID_DEVICE_DUMP_FILE);
        }
        Kind::Debug => {
            candidates.truncate(1);
            candidates.extend(agility::DEBUG_INTERFACES);
        }
        Kind::VideoDecoder => {
            candidates.push(ID3D12Pageable::IID);
            candidates.push(ID3D12VideoDecoder::IID);
            candidates.push(ID3D12VideoDecoder1::IID);
        }
        Kind::VideoDecoderHeap => {
            candidates.push(ID3D12Pageable::IID);
            candidates.push(ID3D12VideoDecoderHeap::IID);
            candidates.push(ID3D12VideoDecoderHeap1::IID);
        }
        Kind::VideoProcessor => {
            candidates.push(ID3D12Pageable::IID);
            candidates.push(ID3D12VideoProcessor::IID);
            candidates.push(ID3D12VideoProcessor1::IID);
            candidates.push(crate::engine::video::IID_VIDEO_PROCESSOR2);
        }
        Kind::VideoMotionEstimator => {
            candidates.push(ID3D12Pageable::IID);
            candidates.push(ID3D12VideoMotionEstimator::IID);
        }
        Kind::VideoMotionVectorHeap => {
            candidates.push(ID3D12Pageable::IID);
            candidates.push(ID3D12VideoMotionVectorHeap::IID);
        }
        Kind::VideoEncoder => {
            candidates.push(ID3D12Pageable::IID);
            candidates.push(ID3D12VideoEncoder::IID);
            candidates.push(crate::engine::video_encode::IID_VIDEO_ENCODER1);
        }
        Kind::VideoEncoderHeap => {
            candidates.push(ID3D12Pageable::IID);
            candidates.push(ID3D12VideoEncoderHeap::IID);
            candidates.push(crate::engine::video_encode::IID_VIDEO_ENCODER_HEAP1);
        }
        Kind::VideoExtensionCommand => {
            candidates.push(ID3D12Pageable::IID);
            candidates.push(ID3D12VideoExtensionCommand::IID);
        }
        Kind::VideoDecodeCommandList => {
            candidates.push(ID3D12CommandList::IID);
            candidates.push(ID3D12VideoDecodeCommandList::IID);
            candidates.push(ID3D12VideoDecodeCommandList1::IID);
            candidates.push(ID3D12VideoDecodeCommandList2::IID);
            candidates.push(ID3D12VideoDecodeCommandList3::IID);
            candidates.push(crate::engine::video::IID_VIDEO_DECODE_COMMAND_LIST4);
        }
        Kind::VideoProcessCommandList => {
            candidates.push(ID3D12CommandList::IID);
            candidates.push(ID3D12VideoProcessCommandList::IID);
            candidates.push(ID3D12VideoProcessCommandList1::IID);
            candidates.push(ID3D12VideoProcessCommandList2::IID);
            candidates.push(ID3D12VideoProcessCommandList3::IID);
            candidates.push(crate::engine::video::IID_VIDEO_PROCESS_COMMAND_LIST4);
            candidates.push(crate::engine::video::IID_VIDEO_PROCESS_COMMAND_LIST5);
        }
        Kind::VideoEncodeCommandList => {
            candidates.push(ID3D12CommandList::IID);
            candidates.push(ID3D12VideoEncodeCommandList::IID);
            candidates.push(ID3D12VideoEncodeCommandList1::IID);
            candidates.push(ID3D12VideoEncodeCommandList2::IID);
            candidates.push(ID3D12VideoEncodeCommandList3::IID);
            candidates.push(crate::engine::video::IID_VIDEO_ENCODE_COMMAND_LIST4);
            candidates.push(crate::engine::video::IID_VIDEO_ENCODE_COMMAND_LIST5);
        }
    }
    candidates
}

unsafe fn wrap_object(
    inner: *mut c_void,
    kind: Kind,
    object_id: u32,
    table: Vec<usize>,
) -> *mut c_void {
    let mut table = table;
    table[0] = wrapper_query_interface as *const () as usize;
    if kind.has_object_name() {
        table[std::mem::offset_of!(ID3D12Object_Vtbl, SetName) / 8] =
            object_set_name as *const () as usize;
    }
    let interfaces = interface_candidates(kind)
        .into_iter()
        .filter(|iid| unsafe { raw_query_interface(inner, iid) })
        .collect();
    let storage = table.into_boxed_slice();
    let vtable = storage.as_ptr();
    let wrapper = Box::new(Wrapper {
        vtable,
        kind,
        inner,
        refs: AtomicU32::new(1),
        object_id,
        interfaces,
        commands: Mutex::new(Vec::new()),
        command_stacks: Mutex::new(Vec::new()),
        state_ops: Mutex::new(Vec::new()),
        diagnostics: Mutex::new(Vec::new()),
        full_commands: AtomicBool::new(false),
        recording_session: AtomicU64::new(0),
        always_record: false,
        bundle_id: 0,
        self_pointer: AtomicUsize::new(0),
        proxies: Mutex::new(Vec::new()),
        _storage: storage,
    });
    let pointer = Box::into_raw(wrapper).cast::<c_void>();
    unsafe {
        (*pointer.cast::<Wrapper>())
            .self_pointer
            .store(pointer as usize, Ordering::Release)
    };
    wrapper_registry().insert(pointer as usize, (inner as usize, kind, object_id));
    pointer
}

fn set_common(table: &mut [usize]) {
    table[0] = wrapper_query_interface as *const () as usize;
    table[1] = wrapper_add_ref as *const () as usize;
    table[2] = wrapper_release as *const () as usize;
}

unsafe fn wrap_passthrough(raw: *mut c_void, kind: Kind, slots: usize) -> *mut c_void {
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    unsafe { wrap_object(raw, kind, 0, table) }
}

fn forward_base(table: &mut [usize], last: usize) {
    for (slot, entry) in table.iter_mut().enumerate().take(last + 1).skip(3) {
        *entry = forwarder(slot);
    }
}

unsafe fn wrapper_from(this: *mut c_void) -> &'static Wrapper {
    unsafe { &*(this as *const Wrapper) }
}

unsafe extern "system" fn wrapper_add_ref(this: *mut c_void) -> u32 {
    let wrapper = unsafe { wrapper_from(this) };
    wrapper.refs.fetch_add(1, Ordering::AcqRel) + 1
}

unsafe extern "system" fn wrapper_release(this: *mut c_void) -> u32 {
    let wrapper = unsafe { wrapper_from(this) };
    let previous = wrapper.refs.fetch_sub(1, Ordering::AcqRel);
    if previous > 1 {
        return previous - 1;
    }
    unsafe { finalize_wrapper(this as *mut Wrapper) }
}

unsafe fn finalize_wrapper(wrapper_ptr: *mut Wrapper) -> u32 {
    let wrapper = unsafe { &*wrapper_ptr };
    let kind = wrapper.kind;
    let inner = wrapper.inner;
    let object_id = wrapper.object_id;
    let self_pointer = wrapper.self_pointer.load(Ordering::Acquire);
    let proxy_pointers = std::mem::take(
        &mut *wrapper
            .proxies
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    );
    let still_shared = {
        let mut registry = wrapper_registry();
        registry.remove(self_pointer);
        for pointer in &proxy_pointers {
            registry.remove(*pointer);
        }
        object_id != 0 && registry.objects.get(&object_id).copied().unwrap_or(0) != 0
    };
    if !still_shared {
        if kind == Kind::Resource {
            let mut guard = state();
            if guard
                .resources
                .get(&object_id)
                .is_some_and(|resource| resource.inner == inner as usize && !resource.resident)
            {
                guard.remove_live_resource(object_id);
            }
        } else if kind == Kind::DescriptorHeap {
            let mut guard = state();
            if guard.descriptor_heaps.remove(object_id).is_some() {
                guard.invalidate_descriptor_caches();
            }
        } else if kind == Kind::Swapchain {
            let mut guard = state();
            if let Some(swapchain) = guard.dxgi.swapchains.remove(&object_id) {
                for resource in swapchain.buffers.values() {
                    guard.remove_live_resource(*resource);
                }
            }
        } else if kind == Kind::StateObject {
            let mut guard = state();
            guard.state_objects.remove(&object_id);
        } else if kind == Kind::MetaCommand {
            let mut guard = state();
            guard.meta_commands.remove(&object_id);
        } else if kind == Kind::ShaderCacheSession {
            let mut guard = state();
            guard.shader_cache_sessions.remove(&object_id);
        }
    }
    for pointer in proxy_pointers {
        let proxy = unsafe { Box::from_raw(pointer as *mut InterfaceProxy) };
        unsafe { raw_release(proxy.native) };
    }
    let original = unsafe { *(inner as *const *const usize) };
    let release: unsafe extern "system" fn(*mut c_void) -> u32 =
        unsafe { std::mem::transmute(*original.add(2)) };
    let remaining = unsafe { release(inner) };
    drop(unsafe { Box::from_raw(wrapper_ptr) });
    remaining
}

unsafe fn ensure_proxy(wrapper: &'static Wrapper, kind: ProxyKind) -> Option<*mut c_void> {
    let mut proxies = wrapper
        .proxies
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for &pointer in proxies.iter() {
        let proxy = unsafe { &*(pointer as *const InterfaceProxy) };
        if proxy.kind == kind {
            return Some(pointer as *mut c_void);
        }
    }
    let native = unsafe { raw_query_interface_object(wrapper.inner, &kind.iid()) }?;
    let mut kind_table = kind.table();
    kind_table[0] = proxy_query_interface as *const () as usize;
    let storage = kind_table.into_boxed_slice();
    let proxy = Box::new(InterfaceProxy {
        vtable: storage.as_ptr(),
        owner: std::ptr::from_ref(wrapper).cast_mut(),
        native,
        kind,
        _storage: storage,
    });
    let pointer = Box::into_raw(proxy).cast::<c_void>();
    wrapper_registry().insert(
        pointer as usize,
        (wrapper.inner as usize, wrapper.kind, wrapper.object_id),
    );
    proxies.push(pointer as usize);
    Some(pointer)
}

unsafe fn proxy_from(this: *mut c_void) -> &'static InterfaceProxy {
    unsafe { &*(this as *const InterfaceProxy) }
}

unsafe extern "system" fn proxy_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let owner = unsafe { &*proxy.owner };
    let owner_pointer = owner.self_pointer.load(Ordering::Acquire) as *mut c_void;
    unsafe { wrapper_query_interface(owner_pointer, riid, output) }
}

unsafe extern "system" fn proxy_add_ref(this: *mut c_void) -> u32 {
    let proxy = unsafe { proxy_from(this) };
    let owner = unsafe { &*proxy.owner };
    owner.refs.fetch_add(1, Ordering::AcqRel) + 1
}

unsafe extern "system" fn proxy_release(this: *mut c_void) -> u32 {
    let proxy = unsafe { proxy_from(this) };
    let owner = proxy.owner;
    let previous = unsafe { (*owner).refs.fetch_sub(1, Ordering::AcqRel) };
    if previous > 1 {
        return previous - 1;
    }
    unsafe { finalize_wrapper(owner) }
}

unsafe extern "system" fn proxy_device_raytracing2_prebuild_info(
    this: *mut c_void,
    desc: *const c_void,
    info: *mut c_void,
) {
    let proxy = unsafe { proxy_from(this) };
    unsafe {
        agility::rtas_operation_prebuild_info(
            proxy.native,
            desc.cast::<agility::RtAsOperationInputs>(),
            info.cast::<agility::RtAsOperationPrebuildInfo>(),
        )
    };
}

unsafe extern "system" fn proxy_command_list_raytracing2_execute(
    this: *mut c_void,
    count: u32,
    descs: *const c_void,
    flags: u32,
) {
    let proxy = unsafe { proxy_from(this) };
    let owner = unsafe { &*proxy.owner };
    unsafe {
        agility::execute_indirect_rtas_operations(
            proxy.native,
            count,
            descs.cast::<agility::RtAsOperationDesc>(),
            flags,
        )
    };
    record_command(owner, |guard| {
        let mut resolve = |address: u64| -> Result<md::BufferAddress, String> {
            let (resource, offset) = guard.resolve_gpu_address(address)?;
            Ok(md::BufferAddress { resource, offset })
        };
        let operations = raytracing::rtas_operations_from_windows(
            descs.cast::<agility::RtAsOperationDesc>(),
            count,
            &mut resolve,
        )?;
        Ok(md::Command::ExecuteIndirectRtasOperations { operations, flags })
    });
}

unsafe extern "system" fn proxy_command_list_gpu_copy_descriptors_copy(
    this: *mut c_void,
    count: u32,
    ranges: *const c_void,
    heap_type: i32,
) {
    let proxy = unsafe { proxy_from(this) };
    let owner = unsafe { &*proxy.owner };
    unsafe {
        agility::command_list_copy_descriptors(
            proxy.native,
            count,
            ranges.cast::<agility::CopyDescriptorsRange>(),
            heap_type,
        )
    };
    record_state_command(owner, |guard| {
        let source = if count == 0 {
            &[][..]
        } else {
            if ranges.is_null() {
                return Err(
                    "Direct3D 12 GPU timeline CopyDescriptors received a null range array"
                        .to_owned(),
                );
            }
            unsafe {
                std::slice::from_raw_parts(
                    ranges.cast::<agility::CopyDescriptorsRange>(),
                    count as usize,
                )
            }
        };
        let mut model = Vec::with_capacity(source.len());
        for range in source {
            let destination = guard.resolve_gpu_handle(D3D12_GPU_DESCRIPTOR_HANDLE {
                ptr: range.dest_range_start,
            })?;
            let source_reference = guard.resolve_gpu_handle(D3D12_GPU_DESCRIPTOR_HANDLE {
                ptr: range.src_range_start,
            })?;
            model.push(md::CopyDescriptorsRange {
                num_descriptors: range.num_descriptors,
                destination,
                source: source_reference,
            });
        }
        Ok(md::Command::CopyDescriptors {
            heap_type: heap_type as u32,
            ranges: model,
        })
    });
}

unsafe extern "system" fn proxy_compatibility_create_shared_resource(
    this: *mut c_void,
    heap_properties: *const D3D12_HEAP_PROPERTIES,
    heap_flags: D3D12_HEAP_FLAGS,
    desc: *const D3D12_RESOURCE_DESC,
    initial_state: D3D12_RESOURCE_STATES,
    clear: *const D3D12_CLEAR_VALUE,
    flags11: *const c_void,
    compatibility_flags: u32,
    lifetime_tracker: *mut c_void,
    owning_swapchain: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let native_vtable = unsafe { *(proxy.native as *const *const usize) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_HEAP_PROPERTIES,
        D3D12_HEAP_FLAGS,
        *const D3D12_RESOURCE_DESC,
        D3D12_RESOURCE_STATES,
        *const D3D12_CLEAR_VALUE,
        *const c_void,
        u32,
        *mut c_void,
        *mut c_void,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe { std::mem::transmute(*native_vtable.add(3)) };
    let lifetime_tracker = unwrap_object_pointer(lifetime_tracker);
    let owning_swapchain = unwrap_object_pointer(owning_swapchain);
    let result = unsafe {
        call(
            proxy.native,
            heap_properties,
            heap_flags,
            desc,
            initial_state,
            clear,
            flags11,
            compatibility_flags,
            lifetime_tracker,
            owning_swapchain,
            riid,
            output,
        )
    };
    if result.0 < 0 || output.is_null() || desc.is_null() || heap_properties.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    let wrapped = if guard.finished {
        unsafe { wrap_resource_handle(raw, 0) }
    } else {
        let clear = if clear.is_null() {
            None
        } else {
            Some(unsafe { &*clear })
        };
        unsafe {
            finish_committed_resource(
                &mut guard,
                raw,
                &*desc,
                &*heap_properties,
                heap_flags,
                initial_state,
                clear,
                None,
            )
        }
    };
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn proxy_compatibility_create_shared_heap(
    this: *mut c_void,
    desc: *const D3D12_HEAP_DESC,
    compatibility_flags: u32,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let native_vtable = unsafe { *(proxy.native as *const *const usize) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *const D3D12_HEAP_DESC,
        u32,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe { std::mem::transmute(*native_vtable.add(4)) };
    let result = unsafe { call(proxy.native, desc, compatibility_flags, riid, output) };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    let wrapped = if guard.finished {
        drop(guard);
        unsafe { wrap_passthrough(raw, Kind::Heap, std::mem::size_of::<ID3D12Heap_Vtbl>() / 8) }
    } else {
        let model_desc = resource::heap_desc_from_windows(unsafe { &*desc });
        let id = guard.next_id;
        guard.next_id += 1;
        guard.records.push(md::Record::Heap {
            id: ObjectId::from_raw(id),
            heap: model_desc,
        });
        guard.heaps.insert(
            id,
            LiveHeap {
                inner: raw as usize,
                desc: model_desc,
                protected_session: None,
            },
        );
        let slots = std::mem::size_of::<ID3D12Heap_Vtbl>() / 8;
        let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
        set_common(&mut table);
        drop(guard);
        unsafe { wrap_object(raw, Kind::Heap, id, table) }
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn proxy_compatibility_reflect_shared_properties(
    this: *mut c_void,
    object: *mut c_void,
    reflect_type: u32,
    data: *mut c_void,
    data_size: u32,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let native_object = unwrap_object_pointer(object);
    let native_vtable = unsafe { *(proxy.native as *const *const usize) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        u32,
        *mut c_void,
        u32,
    ) -> HRESULT = unsafe { std::mem::transmute(*native_vtable.add(5)) };
    unsafe { call(proxy.native, native_object, reflect_type, data, data_size) }
}

unsafe extern "system" fn proxy_compatibility_queue_acquire_keyed_mutex(
    this: *mut c_void,
    object: *mut c_void,
    key: u64,
    timeout: u32,
    reserved: *mut c_void,
    reserved_count: u32,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let native_object = unwrap_object_pointer(object);
    let native_vtable = unsafe { *(proxy.native as *const *const usize) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        u64,
        u32,
        *mut c_void,
        u32,
    ) -> HRESULT = unsafe { std::mem::transmute(*native_vtable.add(3)) };
    unsafe {
        call(
            proxy.native,
            native_object,
            key,
            timeout,
            reserved,
            reserved_count,
        )
    }
}

unsafe extern "system" fn proxy_compatibility_queue_release_keyed_mutex(
    this: *mut c_void,
    object: *mut c_void,
    key: u64,
    reserved: *mut c_void,
    reserved_count: u32,
) -> HRESULT {
    let proxy = unsafe { proxy_from(this) };
    let native_object = unwrap_object_pointer(object);
    let native_vtable = unsafe { *(proxy.native as *const *const usize) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        u64,
        *mut c_void,
        u32,
    ) -> HRESULT = unsafe { std::mem::transmute(*native_vtable.add(4)) };
    unsafe { call(proxy.native, native_object, key, reserved, reserved_count) }
}

unsafe extern "system" fn object_set_name(
    this: *mut c_void,
    name: windows::core::PCWSTR,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let function: unsafe extern "system" fn(*mut c_void, windows::core::PCWSTR) -> HRESULT = unsafe {
        std::mem::transmute(*original.add(std::mem::offset_of!(ID3D12Object_Vtbl, SetName) / 8))
    };
    let result = unsafe { function(wrapper.inner, name) };
    if result.0 < 0 || wrapper.object_id == 0 {
        return result;
    }
    let text = if name.0.is_null() {
        String::new()
    } else {
        unsafe { read_wide_name(name) }
    };
    let mut guard = state();
    if guard.finished {
        return result;
    }
    guard.records.push(md::Record::ObjectNamed {
        id: ObjectId::from_raw(wrapper.object_id),
        name: text,
    });
    result
}

unsafe extern "system" fn wrapper_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    if riid.is_null() || output.is_null() {
        return HRESULT(-2147467261);
    }
    unsafe { *output = std::ptr::null_mut() };
    let wrapper = unsafe { wrapper_from(this) };
    let iid = unsafe { &*riid };
    if wrapper.kind == Kind::Device
        && (*iid == ID3D12VideoDevice::IID
            || *iid == ID3D12VideoDevice1::IID
            || *iid == ID3D12VideoDevice2::IID
            || *iid == ID3D12VideoDevice3::IID
            || *iid == crate::engine::video::IID_VIDEO_DEVICE4
            || *iid == crate::engine::video::IID_VIDEO_DEVICE5)
    {
        if !unsafe { raw_query_interface(wrapper.inner, iid) } {
            return HRESULT(-2147467262);
        }
        if let Some(proxy) = unsafe { ensure_proxy(wrapper, ProxyKind::VideoDevice) } {
            wrapper.refs.fetch_add(1, Ordering::AcqRel);
            unsafe { *output = proxy };
            return HRESULT(0);
        }
        return HRESULT(-2147467262);
    }
    if wrapper.kind == Kind::Device {
        let proxy = if *iid == agility::IID_DEVICE_TOOLS2 || *iid == agility::IID_DEVICE_DUMP_FILE {
            unsafe { raw_query_interface_object(wrapper.inner, iid) }.map(|raw| {
                let (kind, table) = if *iid == agility::IID_DEVICE_TOOLS2 {
                    (Kind::DeviceTools, device_tools_table())
                } else {
                    (Kind::DeviceDumpFile, device_dump_file_table())
                };
                unsafe { wrap_object(raw, kind, 0, table) }
            })
        } else {
            None
        };
        if let Some(proxy) = proxy {
            unsafe { *output = proxy };
            return HRESULT(0);
        }
    }
    if wrapper.kind == Kind::StateObject {
        if *iid == ID3D12StateObjectProperties::IID
            || *iid == ID3D12StateObjectProperties1::IID
            || *iid == agility::IID_STATE_OBJECT_PROPERTIES2
        {
            let Some(raw) = (unsafe { raw_query_interface_object(wrapper.inner, iid) }) else {
                return HRESULT(-2147467262);
            };
            let version = if unsafe {
                raw_query_interface(wrapper.inner, &agility::IID_STATE_OBJECT_PROPERTIES2)
            } {
                2
            } else if unsafe {
                raw_query_interface(wrapper.inner, &ID3D12StateObjectProperties1::IID)
            } {
                1
            } else {
                0
            };
            let table = state_object_properties_table(version);
            let proxy =
                unsafe { wrap_object(raw, Kind::StateObjectProperties, wrapper.object_id, table) };
            unsafe { *output = proxy };
            return HRESULT(0);
        }
        if *iid == ID3D12WorkGraphProperties::IID {
            if let Some(raw) = unsafe { raw_query_interface_object(wrapper.inner, iid) } {
                unsafe { *output = raw };
                return HRESULT(0);
            }
            return HRESULT(-2147467262);
        }
    }
    if wrapper.kind == Kind::Device && *iid == agility::IID_DEVICE_RAYTRACING2 {
        if let Some(proxy) = unsafe { ensure_proxy(wrapper, ProxyKind::DeviceRaytracing2) } {
            wrapper.refs.fetch_add(1, Ordering::AcqRel);
            unsafe { *output = proxy };
            return HRESULT(0);
        }
        return HRESULT(-2147467262);
    }
    if wrapper.kind == Kind::Device && *iid == IID_COMPATIBILITY_DEVICE {
        if let Some(proxy) = unsafe { ensure_proxy(wrapper, ProxyKind::CompatibilityDevice) } {
            wrapper.refs.fetch_add(1, Ordering::AcqRel);
            unsafe { *output = proxy };
            return HRESULT(0);
        }
        return HRESULT(-2147467262);
    }
    if wrapper.kind == Kind::Queue && *iid == IID_COMPATIBILITY_QUEUE {
        if let Some(proxy) = unsafe { ensure_proxy(wrapper, ProxyKind::CompatibilityQueue) } {
            wrapper.refs.fetch_add(1, Ordering::AcqRel);
            unsafe { *output = proxy };
            return HRESULT(0);
        }
        return HRESULT(-2147467262);
    }
    if wrapper.kind == Kind::Device && *iid == IID_DEVICE_DRIVER_DETAILS_RS5 {
        if let Some(raw) = unsafe { raw_query_interface_object(wrapper.inner, iid) } {
            unsafe { *output = raw };
            return HRESULT(0);
        }
        return HRESULT(-2147467262);
    }
    if wrapper.kind == Kind::Device
        && (*iid == agility::IID_DEVICE_CONFIGURATION || *iid == agility::IID_DEVICE_CONFIGURATION1)
    {
        if let Some(raw) = unsafe { raw_query_interface_object(wrapper.inner, iid) } {
            unsafe { *output = raw };
            return HRESULT(0);
        }
        return HRESULT(-2147467262);
    }
    if wrapper.kind == Kind::CommandList {
        let proxy_kind = if *iid == agility::IID_COMMAND_LIST_RAYTRACING2 {
            Some(ProxyKind::CommandListRaytracing2)
        } else if *iid == agility::IID_COMMAND_LIST_GPU_COPY_DESCRIPTORS {
            Some(ProxyKind::CommandListGpuCopyDescriptors)
        } else {
            None
        };
        if let Some(proxy_kind) = proxy_kind {
            if let Some(proxy) = unsafe { ensure_proxy(wrapper, proxy_kind) } {
                wrapper.refs.fetch_add(1, Ordering::AcqRel);
                unsafe { *output = proxy };
                return HRESULT(0);
            }
            return HRESULT(-2147467262);
        }
    }
    if wrapper.interfaces.contains(iid) {
        wrapper.refs.fetch_add(1, Ordering::AcqRel);
        unsafe { *output = this };
        HRESULT(0)
    } else {
        HRESULT(-2147467262)
    }
}

fn state_object_properties_table(version: u8) -> Vec<usize> {
    let slots = match version {
        2 => agility::STATE_OBJECT_PROPERTIES2_SLOTS,
        1 => 8,
        _ => 7,
    };
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    table[3] = property_get_shader_identifier as *const () as usize;
    if version >= 1 {
        table[7] = property_get_program_identifier as *const () as usize;
    }
    if version >= 2 {
        table[8] = property_get_global_root_signature_for_program as *const () as usize;
        table[9] = property_get_global_root_signature_for_shader as *const () as usize;
    }
    set_common(&mut table);
    table
}

fn device_tools_table() -> Vec<usize> {
    let mut table = (0..agility::DEVICE_TOOLS_SLOTS)
        .map(forwarder)
        .collect::<Vec<_>>();
    table[6] = device_tools_set_annotation_mode as *const () as usize;
    set_common(&mut table);
    table
}

fn device_dump_file_table() -> Vec<usize> {
    let mut table = (0..agility::DEVICE_DUMP_FILE_SLOTS)
        .map(forwarder)
        .collect::<Vec<_>>();
    table[3] = device_dump_file_configure as *const () as usize;
    table[6] = device_dump_file_retain as *const () as usize;
    set_common(&mut table);
    table
}

fn debug_table() -> Vec<usize> {
    let mut table = (0..agility::DEBUG7_SLOTS)
        .map(forwarder)
        .collect::<Vec<_>>();
    table[10] = debug_set_enable_driver_reported_messages as *const () as usize;
    set_common(&mut table);
    table
}

unsafe fn wrap_debug(raw: *mut c_void) -> *mut c_void {
    let table = debug_table();
    unsafe { wrap_object(raw, Kind::Debug, 0, table) }
}

unsafe fn read_wide_name(pointer: windows::core::PCWSTR) -> String {
    if pointer.0.is_null() {
        return String::new();
    }
    let mut length = 0usize;
    unsafe {
        while *pointer.0.add(length) != 0 {
            length += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(pointer.0, length))
    }
}

fn identifier_kind_code(kind: md::IdentifierKind) -> u8 {
    match kind {
        md::IdentifierKind::Shader => 0,
        md::IdentifierKind::Program => 1,
    }
}

unsafe fn record_state_identifier(
    state_object: u32,
    kind: md::IdentifierKind,
    name: String,
    data: Vec<u8>,
) {
    let mut guard = state();
    if guard.finished {
        return;
    }
    let key = (state_object, identifier_kind_code(kind), name.clone());
    if guard.recorded_identifiers.insert(key) {
        guard.records.push(md::Record::StateObjectIdentifier(
            md::StateObjectIdentifier {
                state_object: ObjectId::from_raw(state_object),
                kind,
                name,
                data,
            },
        ));
    }
}

unsafe extern "system" fn property_get_shader_identifier(
    this: *mut c_void,
    name: windows::core::PCWSTR,
) -> *mut c_void {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let function: unsafe extern "system" fn(*mut c_void, windows::core::PCWSTR) -> *mut c_void =
        unsafe { std::mem::transmute(*original.add(3)) };
    let result = unsafe { function(wrapper.inner, name) };
    if !result.is_null() && wrapper.object_id != 0 {
        let identifier = raytracing::read_identifier_bytes(result);
        let export = unsafe { read_wide_name(name) };
        unsafe {
            record_state_identifier(
                wrapper.object_id,
                md::IdentifierKind::Shader,
                export,
                identifier,
            )
        };
    }
    result
}

unsafe extern "system" fn property_get_program_identifier(
    this: *mut c_void,
    output: *mut D3D12_PROGRAM_IDENTIFIER,
    name: windows::core::PCWSTR,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let function: unsafe extern "system" fn(
        *mut c_void,
        *mut D3D12_PROGRAM_IDENTIFIER,
        windows::core::PCWSTR,
    ) = unsafe { std::mem::transmute(*original.add(7)) };
    unsafe { function(wrapper.inner, output, name) };
    if !output.is_null() && wrapper.object_id != 0 {
        let value = unsafe { *output };
        let mut data = Vec::with_capacity(32);
        for word in value.OpaqueData {
            data.extend_from_slice(&word.to_le_bytes());
        }
        let program = unsafe { read_wide_name(name) };
        unsafe {
            record_state_identifier(
                wrapper.object_id,
                md::IdentifierKind::Program,
                program,
                data,
            )
        };
    }
}

fn find_pipeline_record(records: &[md::Record], id: u32) -> Option<&md::PipelineDesc> {
    records.iter().rev().find_map(|record| match record {
        md::Record::Pipeline {
            id: current,
            pipeline,
        } if current.raw() == id => Some(pipeline),
        _ => None,
    })
}

fn find_state_object_record(records: &[md::Record], id: ObjectId) -> Option<&md::StateObject> {
    records.iter().rev().find_map(|record| match record {
        md::Record::StateObject {
            id: current,
            state_object,
        } if *current == id => Some(state_object),
        _ => None,
    })
}

fn find_root_signature_record(records: &[md::Record], id: ObjectId) -> Option<&md::RootSignature> {
    records.iter().rev().find_map(|record| match record {
        md::Record::RootSignature {
            id: current,
            root_signature,
        } if *current == id => Some(root_signature),
        _ => None,
    })
}

enum RootBlobSource {
    Captured(ObjectId),
    Blob(Vec<u8>),
}

fn state_object_global_root_source(
    records: &[md::Record],
    id: ObjectId,
    depth: usize,
) -> Option<RootBlobSource> {
    if depth > 16 {
        return None;
    }
    let object = find_state_object_record(records, id)?;
    for subobject in &object.desc.subobjects {
        match subobject {
            md::StateSubobject::GlobalRootSignature {
                root_signature: Some(root_signature),
            } => return Some(RootBlobSource::Captured(*root_signature)),
            md::StateSubobject::GlobalSerializedRootSignature { blob } => {
                return Some(RootBlobSource::Blob(blob.clone()));
            }
            _ => {}
        }
    }
    if let Some(base) = object.base
        && let Some(source) = state_object_global_root_source(records, base, depth + 1)
    {
        return Some(source);
    }
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::ExistingCollection {
            collection: Some(collection),
            ..
        } = subobject
            && let Some(source) = state_object_global_root_source(records, *collection, depth + 1)
        {
            return Some(source);
        }
    }
    None
}

fn state_object_node_mask(records: &[md::Record], id: ObjectId, depth: usize) -> u32 {
    if depth > 16 {
        return 0;
    }
    let Some(object) = find_state_object_record(records, id) else {
        return 0;
    };
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::NodeMask { node_mask } = subobject {
            return *node_mask;
        }
    }
    if let Some(base) = object.base {
        let mask = state_object_node_mask(records, base, depth + 1);
        if mask != 0 {
            return mask;
        }
    }
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::ExistingCollection {
            collection: Some(collection),
            ..
        } = subobject
        {
            let mask = state_object_node_mask(records, *collection, depth + 1);
            if mask != 0 {
                return mask;
            }
        }
    }
    0
}

fn find_partial_program_exports(
    records: &[md::Record],
    id: ObjectId,
    name: &str,
    depth: usize,
) -> Option<Vec<String>> {
    if depth > 16 {
        return None;
    }
    let object = find_state_object_record(records, id)?;
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::PartialGraphicsProgram {
            program_name,
            exports,
            ..
        } = subobject
            && program_name == name
        {
            return Some(exports.clone());
        }
    }
    if let Some(base) = object.base
        && let Some(exports) = find_partial_program_exports(records, base, name, depth + 1)
    {
        return Some(exports);
    }
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::ExistingCollection {
            collection: Some(collection),
            ..
        } = subobject
            && let Some(exports) =
                find_partial_program_exports(records, *collection, name, depth + 1)
        {
            return Some(exports);
        }
    }
    None
}

fn expand_partial_program_exports(
    records: &[md::Record],
    id: ObjectId,
    name: &str,
    depth: usize,
    output: &mut Vec<String>,
) {
    if depth > 16 {
        output.push(name.to_owned());
        return;
    }
    let Some(exports) = find_partial_program_exports(records, id, name, 0) else {
        output.push(name.to_owned());
        return;
    };
    for export in exports {
        expand_partial_program_exports(records, id, &export, depth + 1, output);
    }
}

fn find_generic_program_exports(
    records: &[md::Record],
    id: ObjectId,
    program_name: &str,
    depth: usize,
) -> Option<Vec<String>> {
    if depth > 16 {
        return None;
    }
    let object = find_state_object_record(records, id)?;
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::GenericProgram {
            program_name: name,
            exports,
            ..
        } = subobject
            && name == program_name
        {
            return Some(exports.clone());
        }
    }
    if let Some(base) = object.base
        && let Some(exports) = find_generic_program_exports(records, base, program_name, depth + 1)
    {
        return Some(exports);
    }
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::ExistingCollection {
            collection: Some(collection),
            ..
        } = subobject
            && let Some(exports) =
                find_generic_program_exports(records, *collection, program_name, depth + 1)
        {
            return Some(exports);
        }
    }
    None
}

fn find_work_graph_exports(
    records: &[md::Record],
    id: ObjectId,
    program_name: &str,
    depth: usize,
) -> Option<Vec<String>> {
    if depth > 16 {
        return None;
    }
    let object = find_state_object_record(records, id)?;
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::WorkGraph {
            program_name: name,
            nodes,
            ..
        } = subobject
            && name == program_name
        {
            return Some(nodes.iter().map(|node| node.shader.clone()).collect());
        }
    }
    if let Some(base) = object.base
        && let Some(exports) = find_work_graph_exports(records, base, program_name, depth + 1)
    {
        return Some(exports);
    }
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::ExistingCollection {
            collection: Some(collection),
            ..
        } = subobject
            && let Some(exports) =
                find_work_graph_exports(records, *collection, program_name, depth + 1)
        {
            return Some(exports);
        }
    }
    None
}

fn collect_dxil_libraries<'a>(
    records: &'a [md::Record],
    id: ObjectId,
    depth: usize,
    output: &mut Vec<(&'a [u8], &'a [md::ShaderExport])>,
) {
    if depth > 16 {
        return;
    }
    let Some(object) = find_state_object_record(records, id) else {
        return;
    };
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::DxilLibrary { library, exports } = subobject {
            output.push((library.as_slice(), exports.as_slice()));
        }
    }
    if let Some(base) = object.base {
        collect_dxil_libraries(records, base, depth + 1, output);
    }
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::ExistingCollection {
            collection: Some(collection),
            ..
        } = subobject
        {
            collect_dxil_libraries(records, *collection, depth + 1, output);
        }
    }
}

fn select_embedded_root_container(
    libraries: &[(&[u8], &[md::ShaderExport])],
    names: Option<&[String]>,
) -> Option<Vec<u8>> {
    let mut fallback = None;
    for (library, exports) in libraries {
        if !root_signature::contains_root_signature(library) {
            continue;
        }
        if let Some(names) = names
            && names.iter().any(|name| {
                exports
                    .iter()
                    .any(|export| export.name == *name || export.rename.as_deref() == Some(name))
            })
        {
            return Some(library.to_vec());
        }
        if fallback.is_none() {
            fallback = Some(library.to_vec());
        }
    }
    fallback
}

#[derive(Clone, Copy)]
enum StateRootTarget<'a> {
    Program(&'a str),
    Shader(&'a str),
}

fn state_object_root_source(
    records: &[md::Record],
    state_object: ObjectId,
    target: StateRootTarget<'_>,
) -> Option<(Vec<u8>, u32)> {
    if let Some(source) = state_object_global_root_source(records, state_object, 0) {
        return match source {
            RootBlobSource::Captured(id) => find_root_signature_record(records, id)
                .map(|root| (root.blob.clone(), root.node_mask)),
            RootBlobSource::Blob(blob) => {
                Some((blob, state_object_node_mask(records, state_object, 0)))
            }
        };
    }
    state_object_embedded_root_source(records, state_object, target)
}

fn state_object_embedded_root_source(
    records: &[md::Record],
    state_object: ObjectId,
    target: StateRootTarget<'_>,
) -> Option<(Vec<u8>, u32)> {
    let node_mask = state_object_node_mask(records, state_object, 0);
    let names = match &target {
        StateRootTarget::Shader(name) => Some(vec![(*name).to_owned()]),
        StateRootTarget::Program(name) => {
            if let Some(exports) = find_generic_program_exports(records, state_object, name, 0) {
                let mut expanded = Vec::new();
                for export in exports {
                    expand_partial_program_exports(
                        records,
                        state_object,
                        &export,
                        0,
                        &mut expanded,
                    );
                }
                Some(expanded)
            } else {
                find_work_graph_exports(records, state_object, name, 0)
            }
        }
    };
    let mut libraries = Vec::new();
    collect_dxil_libraries(records, state_object, 0, &mut libraries);
    let blob = select_embedded_root_container(&libraries, names.as_deref())?;
    Some((blob, node_mask))
}

fn pipeline_node_mask(pipeline: &md::PipelineDesc) -> u32 {
    match pipeline {
        md::PipelineDesc::Graphics(graphics) => graphics.node_mask,
        md::PipelineDesc::Compute(compute) => compute.node_mask,
        md::PipelineDesc::Stream(stream) => stream
            .subobjects
            .iter()
            .find_map(|subobject| match subobject {
                md::PipelineSubobject::NodeMask(mask) => Some(*mask),
                _ => None,
            })
            .unwrap_or(0),
    }
}

fn pipeline_root_source(records: &[md::Record], id: ObjectId) -> Option<(Vec<u8>, u32)> {
    let pipeline = find_pipeline_record(records, id.raw())?;
    if let Some(root) = pipeline.root_signature()
        && let Some(record) = find_root_signature_record(records, root)
    {
        return Some((record.blob.clone(), record.node_mask));
    }
    match pipeline {
        md::PipelineDesc::Graphics(graphics) => {
            for bytecode in [
                &graphics.vs,
                &graphics.ps,
                &graphics.ds,
                &graphics.hs,
                &graphics.gs,
            ] {
                if let Some(blob) = root_signature::embedded_root_signature_blob(bytecode) {
                    return Some((blob, graphics.node_mask));
                }
            }
        }
        md::PipelineDesc::Compute(compute) => {
            if let Some(blob) = root_signature::embedded_root_signature_blob(&compute.cs) {
                return Some((blob, compute.node_mask));
            }
        }
        md::PipelineDesc::Stream(stream) => {
            for subobject in &stream.subobjects {
                match subobject {
                    md::PipelineSubobject::RootSignature {
                        root_signature: Some(root),
                    } => {
                        if let Some(record) = find_root_signature_record(records, *root) {
                            return Some((record.blob.clone(), pipeline_node_mask(pipeline)));
                        }
                    }
                    md::PipelineSubobject::SerializedRootSignature(blob)
                        if root_signature::contains_root_signature(blob) =>
                    {
                        return Some((blob.clone(), pipeline_node_mask(pipeline)));
                    }
                    _ => {}
                }
            }
            let node_mask = pipeline_node_mask(pipeline);
            for subobject in &stream.subobjects {
                let bytecode = match subobject {
                    md::PipelineSubobject::VertexShader(bytes)
                    | md::PipelineSubobject::PixelShader(bytes)
                    | md::PipelineSubobject::DomainShader(bytes)
                    | md::PipelineSubobject::HullShader(bytes)
                    | md::PipelineSubobject::GeometryShader(bytes)
                    | md::PipelineSubobject::ComputeShader(bytes)
                    | md::PipelineSubobject::AmplificationShader(bytes)
                    | md::PipelineSubobject::MeshShader(bytes) => bytes.as_slice(),
                    _ => continue,
                };
                if let Some(blob) = root_signature::embedded_root_signature_blob(bytecode) {
                    return Some((blob, node_mask));
                }
            }
        }
    }
    None
}

unsafe fn wrap_returned_root_signature(
    raw: *mut c_void,
    context: &str,
    source: impl FnOnce(&State) -> Option<(Vec<u8>, u32)>,
) -> *mut c_void {
    if raw.is_null() {
        return raw;
    }
    let existing = {
        let registry = wrapper_registry();
        registry
            .find_inner(raw as usize, Kind::RootSignature)
            .map(|pointer| pointer as *mut c_void)
    };
    if let Some(existing) = existing {
        unsafe { wrapper_add_ref(existing) };
        unsafe { raw_release(raw) };
        return existing;
    }
    let mut guard = state();
    let Some((blob, node_mask)) = source(&guard) else {
        if guard.finished {
            drop(guard);
            return raw;
        }
        drop(guard);
        abort_capture(&format!(
            "Direct3D 12 {context} returned a root signature with no reconstructible source"
        ));
    };
    let id = guard.next_id;
    guard.next_id += 1;
    guard.root_signatures.insert(id, raw as usize);
    guard.root_signature_blobs.insert(id, blob.clone());
    if !guard.finished {
        guard.records.push(md::Record::RootSignature {
            id: ObjectId::from_raw(id),
            root_signature: md::RootSignature {
                node_mask,
                blob,
                library: None,
            },
        });
    }
    drop(guard);
    let table = root_signature_table();
    unsafe { wrap_object(raw, Kind::RootSignature, id, table) }
}

unsafe extern "system" fn property_get_global_root_signature_for_program(
    this: *mut c_void,
    name: windows::core::PCWSTR,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let result = unsafe {
        agility::state_object_properties2_get_global_root_signature_for_program(
            wrapper.inner,
            name.0,
            riid,
            output,
        )
    };
    if result.0 >= 0 && !output.is_null() {
        let raw = unsafe { *output };
        let program = unsafe { read_wide_name(name) };
        let state_object = ObjectId::from_raw(wrapper.object_id);
        let wrapped = unsafe {
            wrap_returned_root_signature(
                raw,
                "ID3D12StateObjectProperties2::GetGlobalRootSignatureForProgram",
                |guard| {
                    state_object_root_source(
                        &guard.records,
                        state_object,
                        StateRootTarget::Program(&program),
                    )
                },
            )
        };
        unsafe { *output = wrapped };
    }
    result
}

unsafe extern "system" fn property_get_global_root_signature_for_shader(
    this: *mut c_void,
    name: windows::core::PCWSTR,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let result = unsafe {
        agility::state_object_properties2_get_global_root_signature_for_shader(
            wrapper.inner,
            name.0,
            riid,
            output,
        )
    };
    if result.0 >= 0 && !output.is_null() {
        let raw = unsafe { *output };
        let shader = unsafe { read_wide_name(name) };
        let state_object = ObjectId::from_raw(wrapper.object_id);
        let wrapped = unsafe {
            wrap_returned_root_signature(
                raw,
                "ID3D12StateObjectProperties2::GetGlobalRootSignatureForShader",
                |guard| {
                    state_object_root_source(
                        &guard.records,
                        state_object,
                        StateRootTarget::Shader(&shader),
                    )
                },
            )
        };
        unsafe { *output = wrapped };
    }
    result
}

unsafe extern "system" fn device_tools_set_annotation_mode(
    this: *mut c_void,
    mode: i32,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let result =
        unsafe { agility::device_tools2_set_user_defined_annotation_mode(wrapper.inner, mode) };
    if result.0 >= 0 {
        let mut guard = state();
        if !guard.finished {
            guard.records.push(md::Record::AnnotationMode(mode as u32));
        }
    }
    result
}

unsafe extern "system" fn device_dump_file_configure(this: *mut c_void, options: u32) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let result = unsafe { agility::device_dump_file_configure(wrapper.inner, options) };
    if result.0 >= 0 {
        let mut guard = state();
        if !guard.finished {
            guard.dump_file = guard.dump_file.with_options(options);
            let config = guard.dump_file;
            guard.records.push(md::Record::DumpFile(config));
        }
    }
    result
}

unsafe extern "system" fn device_dump_file_retain(this: *mut c_void, retain: windows::core::BOOL) {
    let wrapper = unsafe { wrapper_from(this) };
    unsafe { agility::device_dump_file_retain(wrapper.inner, i32::from(retain.as_bool())) };
    let mut guard = state();
    if !guard.finished {
        guard.dump_file = guard.dump_file.with_retain(retain.as_bool());
        let config = guard.dump_file;
        guard.records.push(md::Record::DumpFile(config));
    }
}

unsafe extern "system" fn debug_set_enable_driver_reported_messages(
    this: *mut c_void,
    enable: windows::core::BOOL,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let enabled = enable.as_bool();
    unsafe { agility::debug7_set_enable_driver_reported_messages(wrapper.inner, enabled as i32) };
    let mut guard = state();
    if !guard.finished {
        guard
            .records
            .push(md::Record::DriverReportedMessages(enabled));
    }
}

thread_local! {
    static FOREIGN_REFERENCE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn foreign_mark() {
    FOREIGN_REFERENCE.with(|cell| cell.set(true));
}

fn foreign_take() -> bool {
    FOREIGN_REFERENCE.with(|cell| cell.replace(false))
}

fn foreign_notice(state: &mut State, operation: &str) {
    let key = (operation.to_owned(), 0);
    if !state.fault_keys.insert(key) {
        return;
    }
    state.records.push(md::Record::Warning(format!(
        "{operation} referenced an object created outside the captured device; the foreign object is passed through unrecorded"
    )));
}

enum Resolution {
    Tracked(ObjectId, *mut c_void),
    Foreign(*mut c_void),
}

impl Resolution {
    fn inner(&self) -> *mut c_void {
        match self {
            Self::Tracked(_, inner) | Self::Foreign(inner) => *inner,
        }
    }

    fn id(&self) -> ObjectId {
        match self {
            Self::Tracked(id, _) => *id,
            Self::Foreign(_) => ObjectId::NONE,
        }
    }

    fn optional_id(&self) -> Option<ObjectId> {
        match self {
            Self::Tracked(id, _) if !id.is_none() => Some(*id),
            _ => None,
        }
    }
}

fn lookup_resolution(pointer: *mut c_void, kind: Kind, operation: &str) -> Resolution {
    let Some((inner, registered, object_id)) = (unsafe { interface_entry(pointer) }) else {
        foreign_mark();
        return Resolution::Foreign(pointer);
    };
    if registered != kind {
        abort_capture(&format!(
            "a Direct3D 12 {operation} referenced a {} where a {} was expected",
            registered.name(),
            kind.name()
        ));
    }
    if object_id == 0 {
        foreign_mark();
        return Resolution::Foreign(inner as *mut c_void);
    }
    Resolution::Tracked(ObjectId::from_raw(object_id), inner as *mut c_void)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ResourceRef {
    Null,
    Tracked(ObjectId, *mut c_void),
    Foreign(*mut c_void),
}

impl ResourceRef {
    fn resolve(pointer: *mut c_void, operation: &str) -> Self {
        if pointer.is_null() {
            return Self::Null;
        }
        let Some((inner, registered, object_id)) = (unsafe { interface_entry(pointer) }) else {
            return Self::Foreign(pointer);
        };
        if registered != Kind::Resource {
            abort_capture(&format!(
                "a Direct3D 12 {operation} referenced a {} where a resource was expected",
                registered.name()
            ));
        }
        if object_id == 0 {
            return Self::Foreign(inner as *mut c_void);
        }
        Self::Tracked(ObjectId::from_raw(object_id), inner as *mut c_void)
    }

    fn foreign(&self) -> bool {
        matches!(self, Self::Foreign(_))
    }

    fn inner(&self) -> *mut c_void {
        match self {
            Self::Null => std::ptr::null_mut(),
            Self::Tracked(_, inner) | Self::Foreign(inner) => *inner,
        }
    }

    fn optional_id(&self) -> Option<ObjectId> {
        match self {
            Self::Tracked(id, _) => Some(*id),
            _ => None,
        }
    }
}

unsafe fn resolve_resource(pointer: *mut c_void) -> (ObjectId, *mut c_void) {
    if pointer.is_null() {
        abort_capture("a Direct3D 12 command referenced a null resource");
    }
    let resolution = lookup_resolution(pointer, Kind::Resource, "command");
    (resolution.id(), resolution.inner())
}

unsafe fn resolve_optional_resource(pointer: *mut c_void) -> Option<ObjectId> {
    if pointer.is_null() {
        return None;
    }
    let resolution = lookup_resolution(pointer, Kind::Resource, "descriptor");
    resolution.optional_id()
}

unsafe fn resolve_pipeline(pointer: *mut c_void) -> (Option<ObjectId>, *mut c_void) {
    if pointer.is_null() {
        return (None, std::ptr::null_mut());
    }
    let resolution = lookup_resolution(pointer, Kind::PipelineState, "command");
    (resolution.optional_id(), resolution.inner())
}

unsafe fn resolve_root_signature(pointer: *mut c_void) -> (Option<ObjectId>, *mut c_void) {
    if pointer.is_null() {
        return (None, std::ptr::null_mut());
    }
    let resolution = lookup_resolution(pointer, Kind::RootSignature, "command");
    (resolution.optional_id(), resolution.inner())
}

unsafe fn resolve_heap(pointer: *mut c_void) -> (ObjectId, *mut c_void) {
    if pointer.is_null() {
        abort_capture("a Direct3D 12 command referenced a null descriptor heap");
    }
    let resolution = lookup_resolution(pointer, Kind::DescriptorHeap, "command");
    (resolution.id(), resolution.inner())
}

unsafe fn resolve_fence(pointer: *mut c_void) -> (ObjectId, *mut c_void) {
    if pointer.is_null() {
        abort_capture("a Direct3D 12 call referenced a null fence");
    }
    let resolution = lookup_resolution(pointer, Kind::Fence, "call");
    (resolution.id(), resolution.inner())
}

unsafe fn resolve_query_heap(pointer: *mut c_void) -> (ObjectId, *mut c_void) {
    if pointer.is_null() {
        abort_capture("a Direct3D 12 command referenced a null query heap");
    }
    let resolution = lookup_resolution(pointer, Kind::QueryHeap, "command");
    (resolution.id(), resolution.inner())
}

unsafe fn resolve_memory_heap(pointer: *mut c_void) -> (Option<ObjectId>, *mut c_void) {
    if pointer.is_null() {
        return (None, std::ptr::null_mut());
    }
    let resolution = lookup_resolution(pointer, Kind::Heap, "call");
    (resolution.optional_id(), resolution.inner())
}

unsafe fn resolve_protected_session(pointer: *mut c_void) -> (Option<ObjectId>, *mut c_void) {
    if pointer.is_null() {
        return (None, std::ptr::null_mut());
    }
    let resolution = lookup_resolution(pointer, Kind::ProtectedSession, "call");
    (resolution.optional_id(), resolution.inner())
}

unsafe fn resolve_command_signature(pointer: *mut c_void) -> (ObjectId, *mut c_void) {
    if pointer.is_null() {
        abort_capture("a Direct3D 12 command referenced a null command signature");
    }
    let resolution = lookup_resolution(pointer, Kind::CommandSignature, "command");
    (resolution.id(), resolution.inner())
}

unsafe fn resolve_state_object(pointer: *mut c_void) -> (Option<ObjectId>, *mut c_void) {
    if pointer.is_null() {
        return (None, std::ptr::null_mut());
    }
    let resolution = lookup_resolution(pointer, Kind::StateObject, "call");
    (resolution.optional_id(), resolution.inner())
}

unsafe fn resolve_shader_cache_session(
    pointer: *mut c_void,
) -> Result<(Option<ObjectId>, *mut c_void), String> {
    if pointer.is_null() {
        return Ok((None, std::ptr::null_mut()));
    }
    let Some((inner, kind, object_id)) = (unsafe { interface_entry(pointer) }) else {
        return Err("Direct3D 12 referenced an untracked shader cache session".to_owned());
    };
    if kind != Kind::ShaderCacheSession {
        return Err(
            "Direct3D 12 referenced an object that is not a shader cache session".to_owned(),
        );
    }
    Ok((Some(ObjectId::from_raw(object_id)), inner as *mut c_void))
}

fn capture_psdb_binding() -> (bool, Option<md::PsdbBinding>) {
    let guard = state();
    (guard.psdb_default_used, guard.default_psdb)
}

unsafe fn resolve_meta_command(pointer: *mut c_void) -> (Option<ObjectId>, *mut c_void) {
    if pointer.is_null() {
        return (None, std::ptr::null_mut());
    }
    let resolution = lookup_resolution(pointer, Kind::MetaCommand, "call");
    (resolution.optional_id(), resolution.inner())
}

fn guid_to_bytes(guid: &GUID) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    unsafe {
        std::ptr::copy_nonoverlapping(
            std::ptr::from_ref(guid).cast::<u8>(),
            bytes.as_mut_ptr(),
            16,
        );
    }
    bytes
}

struct EnumeratedMetaCommand {
    initial_dirty_state: u32,
    execution_dirty_state: u32,
    stages: Vec<md::MetaCommandStage>,
}

unsafe fn enumerate_meta_command(
    device: *mut c_void,
    command_id: &GUID,
) -> Result<EnumeratedMetaCommand, String> {
    let vtable = unsafe { &**(device as *const *const ID3D12Device5_Vtbl) };
    let mut count = 0u32;
    let result =
        unsafe { (vtable.EnumerateMetaCommands)(device, &mut count, std::ptr::null_mut()) };
    if result.0 < 0 {
        return Err(format!(
            "Direct3D 12 EnumerateMetaCommands failed: 0x{:08x}",
            result.0
        ));
    }
    let mut descriptions =
        vec![unsafe { std::mem::zeroed::<D3D12_META_COMMAND_DESC>() }; count as usize];
    let mut filled = count;
    if filled != 0 {
        let result = unsafe {
            (vtable.EnumerateMetaCommands)(device, &mut filled, descriptions.as_mut_ptr())
        };
        if result.0 < 0 {
            return Err(format!(
                "Direct3D 12 EnumerateMetaCommands (descriptions) failed: 0x{:08x}",
                result.0
            ));
        }
        descriptions.truncate(filled as usize);
    }
    let descriptor = descriptions
        .into_iter()
        .find(|description| description.Id == *command_id)
        .ok_or_else(|| {
            "Direct3D 12 EnumerateMetaCommands did not list the created meta command".to_owned()
        })?;
    let mut stages = Vec::with_capacity(3);
    for stage_code in 0..3u32 {
        let stage = D3D12_META_COMMAND_PARAMETER_STAGE(stage_code as i32);
        let mut structure_size = 0u32;
        let mut parameter_count = 0u32;
        let result = unsafe {
            (vtable.EnumerateMetaCommandParameters)(
                device,
                command_id,
                stage,
                &mut structure_size,
                &mut parameter_count,
                std::ptr::null_mut(),
            )
        };
        if result.0 < 0 {
            return Err(format!(
                "Direct3D 12 EnumerateMetaCommandParameters stage {stage_code} failed: 0x{:08x}",
                result.0
            ));
        }
        let mut parameters = vec![
            unsafe { std::mem::zeroed::<D3D12_META_COMMAND_PARAMETER_DESC>() };
            parameter_count as usize
        ];
        if parameter_count != 0 {
            let result = unsafe {
                (vtable.EnumerateMetaCommandParameters)(
                    device,
                    command_id,
                    stage,
                    &mut structure_size,
                    &mut parameter_count,
                    parameters.as_mut_ptr(),
                )
            };
            if result.0 < 0 {
                return Err(format!(
                    "Direct3D 12 EnumerateMetaCommandParameters (parameters) stage {stage_code} failed: 0x{:08x}",
                    result.0
                ));
            }
            parameters.truncate(parameter_count as usize);
        }
        let parameters = parameters
            .into_iter()
            .map(|parameter| md::MetaCommandParameter {
                name: unsafe { read_wide_name(parameter.Name) },
                parameter_type: parameter.Type.0 as u32,
                flags: parameter.Flags.0 as u32,
                required_resource_state: parameter.RequiredResourceState.0 as u32,
                structure_offset: parameter.StructureOffset,
            })
            .collect();
        stages.push(md::MetaCommandStage {
            stage: stage_code,
            structure_size,
            parameters,
        });
    }
    Ok(EnumeratedMetaCommand {
        initial_dirty_state: descriptor.InitializationDirtyState.0 as u32,
        execution_dirty_state: descriptor.ExecutionDirtyState.0 as u32,
        stages,
    })
}

fn parse_meta_command_payload(
    guard: &State,
    data: *const c_void,
    size: usize,
    stage: &md::MetaCommandStage,
) -> Result<md::MetaCommandPayload, String> {
    if size != stage.structure_size as usize {
        return Err(format!(
            "Direct3D 12 meta command stage {} payload has {size} bytes, expected {}",
            stage.stage, stage.structure_size
        ));
    }
    if size == 0 {
        return Ok(md::MetaCommandPayload {
            data: Vec::new(),
            references: Vec::new(),
        });
    }
    if data.is_null() {
        return Err("Direct3D 12 meta command payload pointer is null".to_owned());
    }
    let data = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size) }.to_vec();
    let mut references = Vec::new();
    for parameter in &stage.parameters {
        let offset = parameter.structure_offset as usize;
        let end = offset
            .checked_add(8)
            .ok_or_else(|| "Direct3D 12 meta command parameter offset overflows".to_owned())?;
        match parameter.parameter_type {
            2 => {
                if end > data.len() {
                    return Err(format!(
                        "Direct3D 12 meta command parameter {} at offset {offset} exceeds payload size {}",
                        parameter.name,
                        data.len()
                    ));
                }
                let value = u64::from_le_bytes(data[offset..end].try_into().expect("eight bytes"));
                if value != 0 {
                    let (resource, address_offset) = guard.resolve_gpu_address(value)?;
                    references.push(md::MetaCommandReference::BufferAddress {
                        offset: parameter.structure_offset,
                        address: md::BufferAddress {
                            resource,
                            offset: address_offset,
                        },
                    });
                }
            }
            3 => {
                if end > data.len() {
                    return Err(format!(
                        "Direct3D 12 meta command parameter {} at offset {offset} exceeds payload size {}",
                        parameter.name,
                        data.len()
                    ));
                }
                let value = u64::from_le_bytes(data[offset..end].try_into().expect("eight bytes"));
                if value != 0 {
                    let (heap, index) = guard.resolve_cpu_handle(D3D12_CPU_DESCRIPTOR_HANDLE {
                        ptr: value as usize,
                    })?;
                    references.push(md::MetaCommandReference::CpuDescriptor {
                        offset: parameter.structure_offset,
                        descriptor: md::DescriptorRef {
                            heap: ObjectId::from_raw(heap),
                            index,
                        },
                    });
                }
            }
            4 => {
                if end > data.len() {
                    return Err(format!(
                        "Direct3D 12 meta command parameter {} at offset {offset} exceeds payload size {}",
                        parameter.name,
                        data.len()
                    ));
                }
                let value = u64::from_le_bytes(data[offset..end].try_into().expect("eight bytes"));
                if value != 0 {
                    let descriptor =
                        guard.resolve_gpu_handle(D3D12_GPU_DESCRIPTOR_HANDLE { ptr: value })?;
                    references.push(md::MetaCommandReference::GpuDescriptor {
                        offset: parameter.structure_offset,
                        descriptor,
                    });
                }
            }
            _ => {}
        }
    }
    Ok(md::MetaCommandPayload { data, references })
}

fn read_castable_formats(count: u32, formats: *const DXGI_FORMAT) -> Result<Vec<u32>, String> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if formats.is_null() {
        return Err("Direct3D 12 resource creation passed null castable formats".to_owned());
    }
    Ok(
        unsafe { std::slice::from_raw_parts(formats, count as usize) }
            .iter()
            .map(|format| format.0 as u32)
            .collect(),
    )
}

fn extended_resource_desc(
    mut desc: md::ResourceDesc,
    layout: u32,
    castable_formats: Vec<u32>,
) -> md::ResourceDesc {
    desc.initial_state = barrier_state::layout_to_legacy_state(layout)
        .unwrap_or(D3D12_RESOURCE_STATE_COMMON.0 as u32);
    desc.initial_layout = Some(layout);
    desc.castable_formats = castable_formats;
    desc
}

fn mark_command_list_recording(wrapper: &Wrapper) {
    let recording = RECORDING.load(Ordering::Acquire);
    wrapper
        .full_commands
        .store(recording || wrapper.always_record, Ordering::Release);
    wrapper
        .recording_session
        .store(RECORDING_SESSION.load(Ordering::Acquire), Ordering::Release);
}

fn command_list_full(wrapper: &Wrapper) -> bool {
    wrapper.always_record
        || (wrapper.full_commands.load(Ordering::Acquire)
            && wrapper.recording_session.load(Ordering::Acquire)
                == RECORDING_SESSION.load(Ordering::Acquire))
}

fn reset_command_list_recording(wrapper: &Wrapper, pipeline: Option<ObjectId>) {
    wrapper
        .commands
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
    wrapper
        .command_stacks
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
    wrapper
        .state_ops
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
    let recording = RECORDING.load(Ordering::Acquire);
    mark_command_list_recording(wrapper);
    let full = recording || wrapper.always_record;
    let Some(pipeline) = pipeline else {
        return;
    };
    if !full || FINISHED.load(Ordering::Acquire) {
        return;
    }
    let stack = {
        let mut guard = state();
        if guard.finished {
            return;
        }
        if recording {
            guard.capture_stack_if_needed()
        } else {
            guard.capture_stack()
        }
    };
    wrapper
        .commands
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(md::Command::SetPipelineState {
            pipeline: Some(pipeline),
        });
    wrapper
        .command_stacks
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(stack);
}

fn record_command_disabled(wrapper: &Wrapper) -> bool {
    if FINISHED.load(Ordering::Acquire) {
        foreign_take();
        return true;
    }
    !RECORDING.load(Ordering::Acquire) && !wrapper.always_record
}

fn record_command(
    wrapper: &Wrapper,
    build: impl FnOnce(&mut State) -> Result<md::Command, String>,
) {
    if record_command_disabled(wrapper) {
        return;
    }
    record_full_command(wrapper, build);
}

fn record_state_command(
    wrapper: &Wrapper,
    build: impl FnOnce(&mut State) -> Result<md::Command, String>,
) {
    if FINISHED.load(Ordering::Acquire) {
        foreign_take();
        return;
    }
    if RECORDING.load(Ordering::Acquire) {
        record_full_command_with_state(wrapper, build, true);
        return;
    }
    let command = {
        let mut guard = state();
        if guard.finished {
            drop(guard);
            foreign_take();
            return;
        }
        match build(&mut guard) {
            Ok(command) => {
                if foreign_take() {
                    return;
                }
                command
            }
            Err(message) => {
                if foreign_take() {
                    return;
                }
                fail_capture_session(&mut guard, &message);
                return;
            }
        }
    };
    wrapper
        .state_ops
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(command.clone());
    if wrapper.always_record {
        let stack = {
            let mut guard = state();
            if guard.finished {
                return;
            }
            guard.capture_stack()
        };
        let mut commands = wrapper
            .commands
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut stacks = wrapper
            .command_stacks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        commands.push(command);
        stacks.push(stack);
    }
}

fn record_full_command(
    wrapper: &Wrapper,
    build: impl FnOnce(&mut State) -> Result<md::Command, String>,
) {
    record_full_command_with_state(wrapper, build, false);
}

fn record_full_command_with_state(
    wrapper: &Wrapper,
    build: impl FnOnce(&mut State) -> Result<md::Command, String>,
    state_op: bool,
) {
    let mut guard = state();
    if guard.finished {
        foreign_take();
        return;
    }
    match build(&mut guard) {
        Ok(command) => {
            if foreign_take() {
                return;
            }
            let stack = if RECORDING.load(Ordering::Acquire) {
                guard.capture_stack_if_needed()
            } else {
                guard.capture_stack()
            };
            let diagnostics = drain_d3d12_diagnostics(&mut guard, None, None);
            if state_op {
                wrapper
                    .state_ops
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push(command.clone());
            }
            let mut commands = wrapper
                .commands
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut stacks = wrapper
                .command_stacks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            commands.push(command);
            stacks.push(stack);
            if !diagnostics.is_empty() {
                let local_command = commands.len().saturating_sub(1) as u32;
                let mut pending = wrapper
                    .diagnostics
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                pending.extend(diagnostics.into_iter().map(|message| PendingDiagnostic {
                    local_command,
                    message,
                }));
            }
        }
        Err(message) => {
            if foreign_take() {
                return;
            }
            fail_capture_session(&mut guard, &message);
        }
    }
}

fn validation_requested() -> bool {
    std::env::var_os("GODRAY_VALIDATION").as_deref() == Some(OsStr::new("1"))
}

unsafe fn enable_debug_layer() {
    static ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if ENABLED.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut debug: Option<ID3D12Debug> = None;
    match unsafe { D3D12GetDebugInterface(&mut debug) } {
        Ok(()) => {
            if let Some(debug) = debug {
                unsafe { debug.EnableDebugLayer() };
            }
        }
        Err(error) => {
            eprintln!("w Direct3D 12 debug layer is unavailable: {error}");
        }
    }
}

fn drain_d3d12_diagnostics(
    guard: &mut State,
    frame: Option<u32>,
    event: Option<u32>,
) -> Vec<godray_model::DiagnosticMessage> {
    if guard.info_queue_available == Some(false) {
        return Vec::new();
    }
    let inner = guard.device_inner as *mut c_void;
    if inner.is_null() {
        return Vec::new();
    }
    let Some(raw) = (unsafe { raw_query_interface_object(inner, &ID3D12InfoQueue::IID) }) else {
        guard.info_queue_available = Some(false);
        return Vec::new();
    };
    guard.info_queue_available = Some(true);
    let queue = unsafe { ID3D12InfoQueue::from_raw(raw) };
    let count = unsafe { queue.GetNumStoredMessages() };
    if count < guard.info_queue_next {
        guard.info_queue_next = 0;
    }
    let mut messages = Vec::new();
    for index in guard.info_queue_next..count {
        let mut length = 0usize;
        let _ = unsafe { queue.GetMessage(index, None, &mut length) };
        if length == 0 {
            continue;
        }
        let mut buffer = vec![0u64; length.div_ceil(8)];
        let message_pointer = buffer.as_mut_ptr().cast::<D3D12_MESSAGE>();
        if unsafe { queue.GetMessage(index, Some(message_pointer), &mut length) }.is_err() {
            continue;
        }
        let message = unsafe { &*message_pointer };
        let description = if message.pDescription.is_null() || message.DescriptionByteLength == 0 {
            String::new()
        } else {
            let bytes = unsafe {
                std::slice::from_raw_parts(message.pDescription, message.DescriptionByteLength)
            };
            let end = bytes
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(bytes.len());
            String::from_utf8_lossy(&bytes[..end]).into_owned()
        };
        messages.push(godray_model::DiagnosticMessage {
            frame,
            event,
            recording: None,
            command: None,
            severity: godray_model::DiagnosticSeverity::from_d3d(message.Severity.0 as u32),
            category: godray_model::d3d_category_name(message.Category.0 as u32),
            id: message.ID.0.to_string(),
            message: description,
        });
    }
    guard.info_queue_next = count;
    drop(queue);
    messages
}

fn prepend_descriptor_writes(
    guard: &mut State,
    commands: &mut Vec<md::Command>,
    stacks: &mut Vec<u32>,
    lengths: &mut Vec<usize>,
    pending: &mut [(u32, godray_model::DiagnosticMessage)],
) {
    let writes = std::mem::take(&mut guard.descriptor_writes);
    if writes.is_empty() {
        return;
    }
    commands.insert(0, md::Command::DescriptorWrites { writes });
    stacks.insert(0, 0);
    if let Some(first) = lengths.first_mut() {
        *first = first.saturating_add(1);
    } else {
        lengths.push(1);
    }
    for (index, _) in pending {
        *index = index.saturating_add(1);
    }
}

fn record_pending_diagnostics(
    guard: &mut State,
    frame: u32,
    pending: &[(u32, godray_model::DiagnosticMessage)],
) {
    for (index, message) in pending {
        let mut message = message.clone();
        message.frame = Some(frame);
        message.event = guard
            .active_events
            .checked_add(1)
            .and_then(|base| base.checked_add(*index));
        guard.records.push(md::Record::Diagnostic(message));
    }
}

fn queue_table() -> Vec<usize> {
    let table_slots = std::mem::size_of::<ID3D12CommandQueue_Vtbl>() / 8;
    let mut table = (0..table_slots).map(blocker).collect::<Vec<_>>();
    forward_base(&mut table, 7);
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, UpdateTileMappings) / 8] =
        queue_update_tile_mappings as *const () as usize;
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, CopyTileMappings) / 8] =
        queue_copy_tile_mappings as *const () as usize;
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, ExecuteCommandLists) / 8] =
        queue_execute_command_lists as *const () as usize;
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, Signal) / 8] =
        queue_signal as *const () as usize;
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, Wait) / 8] =
        queue_wait as *const () as usize;
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, SetMarker) / 8] =
        queue_set_marker as *const () as usize;
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, BeginEvent) / 8] =
        queue_begin_event as *const () as usize;
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, EndEvent) / 8] =
        queue_end_event as *const () as usize;
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, GetTimestampFrequency) / 8] =
        forwarder(std::mem::offset_of!(ID3D12CommandQueue_Vtbl, GetTimestampFrequency) / 8);
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, GetClockCalibration) / 8] =
        forwarder(std::mem::offset_of!(ID3D12CommandQueue_Vtbl, GetClockCalibration) / 8);
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, GetDesc) / 8] =
        forwarder(std::mem::offset_of!(ID3D12CommandQueue_Vtbl, GetDesc) / 8);
    set_common(&mut table);
    table
}

unsafe fn finish_command_queue(
    wrapper: &Wrapper,
    raw: *mut c_void,
    desc: *const D3D12_COMMAND_QUEUE_DESC,
    output: *mut *mut c_void,
) -> HRESULT {
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let table = queue_table();
        let wrapped = unsafe { wrap_object(raw, Kind::Queue, 0, table) };
        unsafe { *output = wrapped };
        return HRESULT(0);
    }
    if desc.is_null() {
        drop(guard);
        abort_capture("Direct3D 12 CreateCommandQueue received a null descriptor");
    }
    let desc = unsafe { *desc };
    let model_desc = md::QueueDesc {
        queue_type: desc.Type.0 as u32,
        priority: desc.Priority,
        flags: desc.Flags.0 as u32,
        node_mask: desc.NodeMask,
    };
    let queue_view = unsafe { ManuallyDrop::new(ID3D12CommandQueue::from_raw(raw)) };
    let timestamp_frequency = unsafe { queue_view.GetTimestampFrequency() }.unwrap_or(0);
    let wait_fence: ID3D12Fence = {
        let device = unsafe { ManuallyDrop::new(ID3D12Device::from_raw(wrapper.inner)) };
        match unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) } {
            Ok(fence) => fence,
            Err(error) => {
                drop(guard);
                abort_capture(&format!("CreateFence for queue tracking failed: {error}"));
            }
        }
    };
    let id = guard.next_id;
    guard.next_id += 1;
    let object = ObjectId::from_raw(id);
    guard.records.push(md::Record::Queue {
        id: object,
        queue: model_desc,
        timestamp_frequency,
    });
    unsafe { raw_add_ref(raw) };
    let owned = unsafe { ID3D12CommandQueue::from_raw(raw) };
    guard.queues.insert(
        id,
        LiveQueue {
            queue: owned,
            device_inner: wrapper.inner as usize,
            queue_type: model_desc.queue_type,
            wait_fence,
            wait_value: 0,
        },
    );
    let table = queue_table();
    drop(guard);
    let wrapped = unsafe { wrap_object(raw, Kind::Queue, id, table) };
    unsafe { *output = wrapped };
    HRESULT(0)
}

unsafe extern "system" fn device_create_command_queue(
    this: *mut c_void,
    desc: *const D3D12_COMMAND_QUEUE_DESC,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe { (vtable.CreateCommandQueue)(wrapper.inner, desc, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    if desc.is_null() {
        abort_capture("Direct3D 12 CreateCommandQueue received a null descriptor");
    }
    unsafe { finish_command_queue(wrapper, raw, desc, output) }
}

unsafe extern "system" fn device_create_command_queue1(
    this: *mut c_void,
    desc: *const D3D12_COMMAND_QUEUE_DESC,
    creator_id: *const GUID,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device9_Vtbl) };
    let result =
        unsafe { (vtable.CreateCommandQueue1)(wrapper.inner, desc, creator_id, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    if desc.is_null() {
        abort_capture("Direct3D 12 CreateCommandQueue1 received a null descriptor");
    }
    unsafe { finish_command_queue(wrapper, raw, desc, output) }
}

unsafe extern "system" fn device_create_command_list(
    this: *mut c_void,
    node_mask: u32,
    list_type: windows::Win32::Graphics::Direct3D12::D3D12_COMMAND_LIST_TYPE,
    allocator: *mut c_void,
    initial_state: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (initial_id, initial_inner) = unsafe { resolve_pipeline(initial_state) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe {
        (vtable.CreateCommandList)(
            wrapper.inner,
            node_mask,
            list_type,
            allocator,
            initial_inner,
            riid,
            output,
        )
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let wrapped = unsafe { wrap_command_list_by_type(raw, list_type.0) };
    let wrapper_ref = unsafe { wrapper_from(wrapped) };
    if let Some(pipeline) = initial_id {
        if wrapper_ref.kind != Kind::CommandList {
            abort_capture(
                "Direct3D 12 CreateCommandList created a video command list with an initial pipeline state",
            );
        }
        reset_command_list_recording(wrapper_ref, Some(pipeline));
    } else if wrapper_ref.kind == Kind::CommandList {
        mark_command_list_recording(wrapper_ref);
    }
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_command_list1(
    this: *mut c_void,
    node_mask: u32,
    list_type: D3D12_COMMAND_LIST_TYPE,
    flags: D3D12_COMMAND_LIST_FLAGS,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device4_Vtbl) };
    let result = unsafe {
        (vtable.CreateCommandList1)(wrapper.inner, node_mask, list_type, flags, riid, output)
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let wrapped = unsafe { wrap_command_list_by_type(raw, list_type.0) };
    unsafe { *output = wrapped };
    result
}

unsafe fn wrap_command_list_by_type(raw: *mut c_void, list_type: i32) -> *mut c_void {
    let (kind, table, video) =
        if let Some(kind) = crate::engine::video::command_list_type_for_kind(list_type) {
            let model_kind = match kind {
                crate::engine::video::VideoListKind::Decode => Kind::VideoDecodeCommandList,
                crate::engine::video::VideoListKind::Process => Kind::VideoProcessCommandList,
            };
            (model_kind, video::command_list_table(model_kind), true)
        } else if list_type == D3D12_COMMAND_LIST_TYPE_VIDEO_ENCODE.0 {
            (
                Kind::VideoEncodeCommandList,
                video::command_list_table(Kind::VideoEncodeCommandList),
                true,
            )
        } else {
            (Kind::CommandList, command_list_table(), false)
        };
    let wrapped = unsafe { wrap_object(raw, kind, 0, table) };
    let wrapper = unsafe { &mut *(wrapped as *mut Wrapper) };
    let bundle = list_type == D3D12_COMMAND_LIST_TYPE_BUNDLE.0;
    wrapper.always_record = video || bundle;
    wrapper.bundle_id = if bundle {
        BUNDLE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    } else {
        0
    };
    mark_command_list_recording(wrapper);
    wrapped
}

macro_rules! list_slots {
    ($($name:ident),* $(,)?) => {
        enum ListId { $($name),* }
        impl ListId {
            fn slot(self) -> usize {
                match self {
                    $(Self::$name => std::mem::offset_of!(ID3D12GraphicsCommandList_Vtbl, $name) / 8,)*
                }
            }
        }
    };
}

list_slots!(
    Close,
    Reset,
    ExecuteBundle,
    ClearState,
    DrawInstanced,
    DrawIndexedInstanced,
    Dispatch,
    CopyBufferRegion,
    CopyTextureRegion,
    CopyResource,
    CopyTiles,
    ResolveSubresource,
    IASetPrimitiveTopology,
    RSSetViewports,
    RSSetScissorRects,
    OMSetBlendFactor,
    OMSetStencilRef,
    SetPipelineState,
    ResourceBarrier,
    SetDescriptorHeaps,
    SetComputeRootSignature,
    SetGraphicsRootSignature,
    SetComputeRootDescriptorTable,
    SetGraphicsRootDescriptorTable,
    SetComputeRoot32BitConstant,
    SetGraphicsRoot32BitConstant,
    SetComputeRoot32BitConstants,
    SetGraphicsRoot32BitConstants,
    SetComputeRootConstantBufferView,
    SetGraphicsRootConstantBufferView,
    SetComputeRootShaderResourceView,
    SetGraphicsRootShaderResourceView,
    SetComputeRootUnorderedAccessView,
    SetGraphicsRootUnorderedAccessView,
    IASetIndexBuffer,
    IASetVertexBuffers,
    SOSetTargets,
    OMSetRenderTargets,
    ClearDepthStencilView,
    ClearRenderTargetView,
    ClearUnorderedAccessViewUint,
    ClearUnorderedAccessViewFloat,
    DiscardResource,
    BeginQuery,
    EndQuery,
    ResolveQueryData,
    SetPredication,
    SetMarker,
    BeginEvent,
    EndEvent,
    ExecuteIndirect,
);

fn command_list_table() -> Vec<usize> {
    let slots = agility::COMMAND_LIST_SLOTS;
    let mut table = (0..slots).map(blocker).collect::<Vec<_>>();
    forward_base(&mut table, 8);
    table[ListId::Close.slot()] = forwarder(ListId::Close.slot());
    table[ListId::SetMarker.slot()] = command_list_set_marker as *const () as usize;
    table[ListId::BeginEvent.slot()] = command_list_begin_event as *const () as usize;
    table[ListId::EndEvent.slot()] = command_list_end_event as *const () as usize;
    table[ListId::Reset.slot()] = command_list_reset as *const () as usize;
    table[ListId::ClearState.slot()] = command_list_clear_state as *const () as usize;
    table[ListId::CopyTiles.slot()] = command_list_copy_tiles as *const () as usize;
    table[ListId::ResolveSubresource.slot()] =
        command_list_resolve_subresource as *const () as usize;
    table[ListId::SOSetTargets.slot()] = command_list_so_set_targets as *const () as usize;
    table[ListId::BeginQuery.slot()] = command_list_begin_query as *const () as usize;
    table[ListId::EndQuery.slot()] = command_list_end_query as *const () as usize;
    table[ListId::ResolveQueryData.slot()] = command_list_resolve_query_data as *const () as usize;
    table[ListId::SetPredication.slot()] = command_list_set_predication as *const () as usize;
    table[ListId::ExecuteIndirect.slot()] = command_list_execute_indirect as *const () as usize;
    table[ListId::DrawInstanced.slot()] = command_list_draw_instanced as *const () as usize;
    table[ListId::DrawIndexedInstanced.slot()] =
        command_list_draw_indexed_instanced as *const () as usize;
    table[ListId::Dispatch.slot()] = command_list_dispatch as *const () as usize;
    table[ListId::CopyBufferRegion.slot()] = command_list_copy_buffer_region as *const () as usize;
    table[ListId::CopyTextureRegion.slot()] =
        command_list_copy_texture_region as *const () as usize;
    table[ListId::CopyResource.slot()] = command_list_copy_resource as *const () as usize;
    table[ListId::IASetPrimitiveTopology.slot()] =
        command_list_ia_set_primitive_topology as *const () as usize;
    table[ListId::RSSetViewports.slot()] = command_list_rs_set_viewports as *const () as usize;
    table[ListId::RSSetScissorRects.slot()] =
        command_list_rs_set_scissor_rects as *const () as usize;
    table[ListId::OMSetBlendFactor.slot()] = command_list_om_set_blend_factor as *const () as usize;
    table[ListId::OMSetStencilRef.slot()] = command_list_om_set_stencil_ref as *const () as usize;
    table[ListId::SetPipelineState.slot()] = command_list_set_pipeline_state as *const () as usize;
    table[ListId::ResourceBarrier.slot()] = command_list_resource_barrier as *const () as usize;
    table[ListId::SetDescriptorHeaps.slot()] =
        command_list_set_descriptor_heaps as *const () as usize;
    table[ListId::SetComputeRootSignature.slot()] =
        command_list_set_compute_root_signature as *const () as usize;
    table[ListId::SetGraphicsRootSignature.slot()] =
        command_list_set_graphics_root_signature as *const () as usize;
    table[ListId::SetComputeRootDescriptorTable.slot()] =
        command_list_set_compute_root_descriptor_table as *const () as usize;
    table[ListId::SetGraphicsRootDescriptorTable.slot()] =
        command_list_set_graphics_root_descriptor_table as *const () as usize;
    table[ListId::SetComputeRoot32BitConstant.slot()] =
        command_list_set_compute_root_32bit_constant as *const () as usize;
    table[ListId::SetGraphicsRoot32BitConstant.slot()] =
        command_list_set_graphics_root_32bit_constant as *const () as usize;
    table[ListId::SetComputeRoot32BitConstants.slot()] =
        command_list_set_compute_root_32bit_constants as *const () as usize;
    table[ListId::SetGraphicsRoot32BitConstants.slot()] =
        command_list_set_graphics_root_32bit_constants as *const () as usize;
    table[ListId::SetComputeRootConstantBufferView.slot()] =
        command_list_set_compute_root_constant_buffer_view as *const () as usize;
    table[ListId::SetGraphicsRootConstantBufferView.slot()] =
        command_list_set_graphics_root_constant_buffer_view as *const () as usize;
    table[ListId::SetComputeRootShaderResourceView.slot()] =
        command_list_set_compute_root_shader_resource_view as *const () as usize;
    table[ListId::SetGraphicsRootShaderResourceView.slot()] =
        command_list_set_graphics_root_shader_resource_view as *const () as usize;
    table[ListId::SetComputeRootUnorderedAccessView.slot()] =
        command_list_set_compute_root_unordered_access_view as *const () as usize;
    table[ListId::SetGraphicsRootUnorderedAccessView.slot()] =
        command_list_set_graphics_root_unordered_access_view as *const () as usize;
    table[ListId::IASetIndexBuffer.slot()] = command_list_ia_set_index_buffer as *const () as usize;
    table[ListId::IASetVertexBuffers.slot()] =
        command_list_ia_set_vertex_buffers as *const () as usize;
    table[ListId::OMSetRenderTargets.slot()] =
        command_list_om_set_render_targets as *const () as usize;
    table[ListId::ClearDepthStencilView.slot()] =
        command_list_clear_depth_stencil_view as *const () as usize;
    table[ListId::ClearRenderTargetView.slot()] =
        command_list_clear_render_target_view as *const () as usize;
    table[ListId::ClearUnorderedAccessViewUint.slot()] =
        command_list_clear_unordered_access_view_uint as *const () as usize;
    table[ListId::ClearUnorderedAccessViewFloat.slot()] =
        command_list_clear_unordered_access_view_float as *const () as usize;
    table[ListId::ExecuteBundle.slot()] = command_list_execute_bundle as *const () as usize;
    table[ListId::DiscardResource.slot()] = command_list_discard_resource as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList1_Vtbl, OMSetDepthBounds) / 8] =
        command_list_om_set_depth_bounds as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList1_Vtbl, SetSamplePositions) / 8] =
        command_list_set_sample_positions as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList1_Vtbl, ResolveSubresourceRegion) / 8] =
        command_list_resolve_subresource_region as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList1_Vtbl, SetViewInstanceMask) / 8] =
        command_list_set_view_instance_mask as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList1_Vtbl, AtomicCopyBufferUINT) / 8] =
        command_list_atomic_copy_buffer_uint as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList1_Vtbl, AtomicCopyBufferUINT64) / 8] =
        command_list_atomic_copy_buffer_uint64 as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList2_Vtbl, WriteBufferImmediate) / 8] =
        command_list_write_buffer_immediate as *const () as usize;
    let session_slot =
        std::mem::offset_of!(ID3D12GraphicsCommandList3_Vtbl, SetProtectedResourceSession) / 8;
    table[session_slot] = forwarder(session_slot);
    table[std::mem::offset_of!(ID3D12GraphicsCommandList5_Vtbl, RSSetShadingRate) / 8] =
        command_list_rs_set_shading_rate as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList5_Vtbl, RSSetShadingRateImage) / 8] =
        command_list_rs_set_shading_rate_image as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList6_Vtbl, DispatchMesh) / 8] =
        command_list_dispatch_mesh as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList7_Vtbl, Barrier) / 8] =
        command_list_enhanced_barrier as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList8_Vtbl, OMSetFrontAndBackStencilRef) / 8] =
        command_list_om_set_front_and_back_stencil_ref as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList9_Vtbl, RSSetDepthBias) / 8] =
        command_list_rs_set_depth_bias as *const () as usize;
    table[std::mem::offset_of!(
        ID3D12GraphicsCommandList9_Vtbl,
        IASetIndexBufferStripCutValue
    ) / 8] = command_list_ia_set_index_buffer_strip_cut_value as *const () as usize;
    table[std::mem::offset_of!(
        ID3D12GraphicsCommandList4_Vtbl,
        BuildRaytracingAccelerationStructure
    ) / 8] = command_list_build_raytracing_acceleration_structure as *const () as usize;
    table[std::mem::offset_of!(
        ID3D12GraphicsCommandList4_Vtbl,
        EmitRaytracingAccelerationStructurePostbuildInfo
    ) / 8] = command_list_emit_raytracing_postbuild_info as *const () as usize;
    table[std::mem::offset_of!(
        ID3D12GraphicsCommandList4_Vtbl,
        CopyRaytracingAccelerationStructure
    ) / 8] = command_list_copy_raytracing_acceleration_structure as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList4_Vtbl, SetPipelineState1) / 8] =
        command_list_set_pipeline_state1 as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList4_Vtbl, DispatchRays) / 8] =
        command_list_dispatch_rays as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList4_Vtbl, BeginRenderPass) / 8] =
        command_list_begin_render_pass as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList4_Vtbl, EndRenderPass) / 8] =
        command_list_end_render_pass as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList4_Vtbl, InitializeMetaCommand) / 8] =
        command_list_initialize_meta_command as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList4_Vtbl, ExecuteMetaCommand) / 8] =
        command_list_execute_meta_command as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList10_Vtbl, SetProgram) / 8] =
        command_list_set_program as *const () as usize;
    table[std::mem::offset_of!(ID3D12GraphicsCommandList10_Vtbl, DispatchGraph) / 8] =
        command_list_dispatch_graph as *const () as usize;
    table[agility::COMMAND_LIST11_BASE + agility::COMMAND_LIST11_WAIT_BARRIER] =
        command_list_wait_barrier as *const () as usize;
    table[agility::COMMAND_LIST11_BASE + agility::COMMAND_LIST11_SIGNAL_BARRIER] =
        command_list_signal_barrier as *const () as usize;
    table[agility::COMMAND_LIST12_BASE + agility::COMMAND_LIST12_COPY_BUFFER_REGIONS] =
        command_list_copy_buffer_regions as *const () as usize;
    table[agility::COMMAND_LIST12_BASE + agility::COMMAND_LIST12_COPY_TEXTURE_REGIONS] =
        command_list_copy_texture_regions as *const () as usize;
    table[agility::COMMAND_LIST12_BASE + agility::COMMAND_LIST12_COPY_RESOURCES] =
        command_list_copy_resources as *const () as usize;
    table[agility::COMMAND_LIST12_BASE + agility::COMMAND_LIST12_COPY_TILES_ASYNC] =
        command_list_copy_tiles_async as *const () as usize;
    table
        [agility::COMMAND_LIST12_BASE + agility::COMMAND_LIST12_RESOLVE_SUBRESOURCE_REGION_ASYNC] =
        command_list_resolve_subresource_region_async as *const () as usize;
    table[agility::COMMAND_LIST12_BASE + agility::COMMAND_LIST12_RESOLVE_QUERY_DATA_ASYNC] =
        command_list_resolve_query_data_async as *const () as usize;
    table[agility::COMMAND_LIST12_BASE + agility::COMMAND_LIST12_CLEAR_BOUND_DEPTH_STENCIL_VIEW] =
        command_list_clear_bound_depth_stencil_view as *const () as usize;
    table[agility::COMMAND_LIST12_BASE + agility::COMMAND_LIST12_CLEAR_BOUND_RENDER_TARGET_VIEWS] =
        command_list_clear_bound_render_target_views as *const () as usize;
    table[agility::COMMAND_LIST12_BASE + agility::COMMAND_LIST12_CLEAR_TEXTURE_SUBRESOURCES] =
        command_list_clear_texture_subresources as *const () as usize;
    table[agility::COMMAND_LIST12_BASE + agility::COMMAND_LIST12_FILL_BUFFERS] =
        command_list_fill_buffers as *const () as usize;
    table[agility::COMMAND_LIST13_BASE + agility::COMMAND_LIST13_CONVERT_LINEAR_ALGEBRA_MATRIX] =
        command_list_convert_linear_algebra_matrix as *const () as usize;
    set_common(&mut table);
    table
}

unsafe extern "system" fn device_create_descriptor_heap(
    this: *mut c_void,
    desc: *const D3D12_DESCRIPTOR_HEAP_DESC,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe { (vtable.CreateDescriptorHeap)(wrapper.inner, desc, riid, output) };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let desc = unsafe { &*desc };
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe {
            wrap_passthrough(
                raw,
                Kind::DescriptorHeap,
                std::mem::size_of::<ID3D12DescriptorHeap_Vtbl>() / 8,
            )
        };
        unsafe { *output = wrapped };
        return result;
    }
    let heap = unsafe { ManuallyDrop::new(ID3D12DescriptorHeap::from_raw(raw)) };
    let cpu_start = unsafe { heap.GetCPUDescriptorHandleForHeapStart() }.ptr;
    let gpu_start = if desc
        .Flags
        .contains(windows::Win32::Graphics::Direct3D12::D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE)
    {
        unsafe { heap.GetGPUDescriptorHandleForHeapStart() }.ptr
    } else {
        0
    };
    let device = unsafe { ManuallyDrop::new(ID3D12Device::from_raw(wrapper.inner)) };
    let increment = unsafe { device.GetDescriptorHandleIncrementSize(desc.Type) };
    let id = guard.next_id;
    guard.next_id += 1;
    let object = ObjectId::from_raw(id);
    let model_desc = md::DescriptorHeapDesc {
        heap_type: desc.Type.0 as u32,
        num_descriptors: desc.NumDescriptors,
        flags: desc.Flags.0 as u32,
        node_mask: desc.NodeMask,
        gpu_start,
        increment,
    };
    guard.records.push(md::Record::DescriptorHeap {
        id: object,
        heap: model_desc,
    });
    guard.descriptor_heaps.insert(
        id,
        LiveDescriptorHeap {
            id: object,
            desc: model_desc,
            cpu_start,
            gpu_start,
            increment,
            descriptors: descriptor::Slots::default(),
        },
    );
    guard.invalidate_descriptor_caches();
    let slots = std::mem::size_of::<ID3D12DescriptorHeap_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    drop(guard);
    let wrapped = unsafe { wrap_object(raw, Kind::DescriptorHeap, id, table) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_root_signature(
    this: *mut c_void,
    node_mask: u32,
    blob: *const c_void,
    blob_length: usize,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe {
        (vtable.CreateRootSignature)(wrapper.inner, node_mask, blob, blob_length, riid, output)
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        let id = guard.next_id;
        guard.next_id += 1;
        guard.root_signatures.insert(id, raw as usize);
        let table = root_signature_table();
        drop(guard);
        let wrapped = unsafe { wrap_object(raw, Kind::RootSignature, id, table) };
        unsafe { *output = wrapped };
        return result;
    }
    let bytes = if blob_length == 0 {
        Vec::new()
    } else {
        if blob.is_null() {
            drop(guard);
            abort_capture("Direct3D 12 CreateRootSignature received a null blob pointer");
        }
        unsafe { std::slice::from_raw_parts(blob.cast::<u8>(), blob_length) }.to_vec()
    };
    let id = guard.next_id;
    guard.next_id += 1;
    guard.root_signatures.insert(id, raw as usize);
    guard.root_signature_blobs.insert(id, bytes.clone());
    guard.records.push(md::Record::RootSignature {
        id: ObjectId::from_raw(id),
        root_signature: md::RootSignature {
            node_mask,
            blob: bytes,
            library: None,
        },
    });
    let table = root_signature_table();
    drop(guard);
    let wrapped = unsafe { wrap_object(raw, Kind::RootSignature, id, table) };
    unsafe { *output = wrapped };
    result
}

fn root_signature_table() -> Vec<usize> {
    let mut table = (0..agility::ROOT_SIGNATURE1_SLOTS)
        .map(forwarder)
        .collect::<Vec<_>>();
    set_common(&mut table);
    table
}

fn pipeline_state_table() -> Vec<usize> {
    let mut table = (0..agility::PIPELINE_STATE1_SLOTS)
        .map(forwarder)
        .collect::<Vec<_>>();
    table[agility::PIPELINE_STATE_SLOTS] = pipeline_state1_get_root_signature as *const () as usize;
    set_common(&mut table);
    table
}

unsafe extern "system" fn pipeline_state1_get_root_signature(
    this: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let result =
        unsafe { agility::pipeline_state1_get_root_signature(wrapper.inner, riid, output) };
    if result.0 >= 0 && !output.is_null() {
        let raw = unsafe { *output };
        let pipeline = ObjectId::from_raw(wrapper.object_id);
        let wrapped = unsafe {
            wrap_returned_root_signature(raw, "ID3D12PipelineState1::GetRootSignature", |guard| {
                pipeline_root_source(&guard.records, pipeline)
            })
        };
        unsafe { *output = wrapped };
    }
    result
}

unsafe fn finish_loaded_pipeline(pipeline: md::PipelineDesc, raw: *mut c_void) -> *mut c_void {
    let psdb = capture_psdb_binding();
    let mut guard = state();
    if guard.finished {
        drop(guard);
        return unsafe { wrap_pipeline_state(raw, 0) };
    }
    let id = guard.next_id;
    guard.next_id += 1;
    let object = ObjectId::from_raw(id);
    guard.records.push(md::Record::Pipeline {
        id: object,
        pipeline,
    });
    if psdb.0 {
        guard.records.push(md::Record::PsdbBinding {
            object,
            binding: psdb.1,
        });
    }
    drop(guard);
    unsafe { wrap_pipeline_state(raw, id) }
}

unsafe fn parse_graphics_pipeline_desc(
    desc: *const D3D12_GRAPHICS_PIPELINE_STATE_DESC,
) -> md::PipelineDesc {
    let original = unsafe { &*desc };
    match pipeline::graphics_from_windows(original, &mut |pointer| {
        let (id, _) = unsafe { resolve_root_signature(pointer) };
        Ok(id)
    }) {
        Ok(pipeline) => pipeline,
        Err(message) => abort_capture(&message),
    }
}

unsafe fn parse_compute_pipeline_desc(
    desc: *const D3D12_COMPUTE_PIPELINE_STATE_DESC,
) -> md::PipelineDesc {
    let original = unsafe { &*desc };
    match pipeline::compute_from_windows(original, &mut |pointer| {
        let (id, _) = unsafe { resolve_root_signature(pointer) };
        Ok(id)
    }) {
        Ok(pipeline) => pipeline,
        Err(message) => abort_capture(&message),
    }
}

unsafe fn parse_stream_pipeline_desc(
    desc: *const D3D12_PIPELINE_STATE_STREAM_DESC,
) -> md::PipelineDesc {
    let mut resolve_root = |pointer: *mut c_void| -> Result<Option<ObjectId>, String> {
        let (id, _) = unsafe { resolve_root_signature(pointer) };
        Ok(id)
    };
    let mut resolve_session = |pointer: *mut c_void| -> Result<Option<ObjectId>, String> {
        unsafe { resolve_shader_cache_session(pointer).map(|(id, _)| id) }
    };
    match pipeline::stream_from_windows(unsafe { &*desc }, &mut resolve_root, &mut resolve_session)
    {
        Ok(pipeline) => pipeline,
        Err(message) => abort_capture(&message),
    }
}

fn build_stream_pipeline(parsed: &md::PipelineDesc) -> pipeline::BuiltStreamPipeline {
    let guard = state();
    let mut resolve_root = |id: ObjectId| -> *mut c_void {
        guard
            .root_signatures
            .get(&id.raw())
            .copied()
            .unwrap_or_else(|| {
                abort_capture("Direct3D 12 pipeline referenced a missing root signature")
            }) as *mut c_void
    };
    let mut resolve_session = |id: ObjectId| -> *mut c_void {
        guard
            .shader_cache_sessions
            .get(&id.raw())
            .copied()
            .unwrap_or_else(|| {
                abort_capture("Direct3D 12 pipeline referenced a missing shader cache session")
            }) as *mut c_void
    };
    match pipeline::BuiltStreamPipeline::build(parsed, &mut resolve_root, &mut resolve_session) {
        Ok(built) => built,
        Err(message) => {
            drop(guard);
            abort_capture(&message)
        }
    }
}

fn pipeline_library_table() -> Vec<usize> {
    let slots = std::mem::size_of::<ID3D12PipelineLibrary1_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    table[std::mem::offset_of!(ID3D12PipelineLibrary_Vtbl, StorePipeline) / 8] =
        pipeline_library_store_pipeline as *const () as usize;
    table[std::mem::offset_of!(ID3D12PipelineLibrary_Vtbl, LoadGraphicsPipeline) / 8] =
        pipeline_library_load_graphics_pipeline as *const () as usize;
    table[std::mem::offset_of!(ID3D12PipelineLibrary_Vtbl, LoadComputePipeline) / 8] =
        pipeline_library_load_compute_pipeline as *const () as usize;
    table[std::mem::offset_of!(ID3D12PipelineLibrary1_Vtbl, LoadPipeline) / 8] =
        pipeline_library_load_pipeline as *const () as usize;
    set_common(&mut table);
    table
}

unsafe extern "system" fn device_create_pipeline_library(
    this: *mut c_void,
    blob: *const c_void,
    blob_length: usize,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device1_Vtbl) };
    let result =
        unsafe { (vtable.CreatePipelineLibrary)(wrapper.inner, blob, blob_length, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let wrapped = unsafe { wrap_object(raw, Kind::PipelineLibrary, 0, pipeline_library_table()) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn pipeline_library_store_pipeline(
    this: *mut c_void,
    name: windows::core::PCWSTR,
    pipeline: *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (_, inner_pipeline) = unsafe { resolve_pipeline(pipeline) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12PipelineLibrary_Vtbl) };
    unsafe { (vtable.StorePipeline)(wrapper.inner, name, inner_pipeline) }
}

unsafe extern "system" fn pipeline_library_load_graphics_pipeline(
    this: *mut c_void,
    name: windows::core::PCWSTR,
    desc: *const D3D12_GRAPHICS_PIPELINE_STATE_DESC,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    if desc.is_null() {
        abort_capture("Direct3D 12 LoadGraphicsPipeline received a null descriptor");
    }
    let original_root = root_option_raw(&unsafe { &*desc }.pRootSignature);
    let (_, root_inner) = unsafe { resolve_root_signature(original_root) };
    let mut patched = unsafe { std::ptr::read(desc) };
    patched.pRootSignature = unsafe { root_signature_option(root_inner) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12PipelineLibrary_Vtbl) };
    let result =
        unsafe { (vtable.LoadGraphicsPipeline)(wrapper.inner, name, &patched, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let parsed = unsafe { parse_graphics_pipeline_desc(desc) };
    let wrapped = unsafe { finish_loaded_pipeline(parsed, raw) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn pipeline_library_load_compute_pipeline(
    this: *mut c_void,
    name: windows::core::PCWSTR,
    desc: *const D3D12_COMPUTE_PIPELINE_STATE_DESC,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    if desc.is_null() {
        abort_capture("Direct3D 12 LoadComputePipeline received a null descriptor");
    }
    let original_root = root_option_raw(&unsafe { &*desc }.pRootSignature);
    let (_, root_inner) = unsafe { resolve_root_signature(original_root) };
    let mut patched = unsafe { std::ptr::read(desc) };
    patched.pRootSignature = unsafe { root_signature_option(root_inner) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12PipelineLibrary_Vtbl) };
    let result =
        unsafe { (vtable.LoadComputePipeline)(wrapper.inner, name, &patched, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let parsed = unsafe { parse_compute_pipeline_desc(desc) };
    let wrapped = unsafe { finish_loaded_pipeline(parsed, raw) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn pipeline_library_load_pipeline(
    this: *mut c_void,
    name: windows::core::PCWSTR,
    desc: *const D3D12_PIPELINE_STATE_STREAM_DESC,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    if desc.is_null() {
        abort_capture("Direct3D 12 LoadPipeline received a null descriptor");
    }
    let parsed = unsafe { parse_stream_pipeline_desc(desc) };
    let built = build_stream_pipeline(&parsed);
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12PipelineLibrary1_Vtbl) };
    let result = unsafe { (vtable.LoadPipeline)(wrapper.inner, name, &built.desc, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let wrapped = unsafe { finish_loaded_pipeline(parsed, raw) };
    unsafe { *output = wrapped };
    result
}

unsafe fn wrap_pipeline_state(raw: *mut c_void, id: u32) -> *mut c_void {
    let table = pipeline_state_table();
    unsafe { wrap_object(raw, Kind::PipelineState, id, table) }
}

unsafe fn wrap_shared_target(target: SharedHandleTarget, raw: *mut c_void) -> *mut c_void {
    match target.kind {
        Kind::Resource => unsafe { wrap_resource_handle(raw, target.object_id) },
        Kind::PipelineState => unsafe { wrap_pipeline_state(raw, target.object_id) },
        Kind::Heap => {
            let slots = std::mem::size_of::<ID3D12Heap_Vtbl>() / 8;
            let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
            set_common(&mut table);
            unsafe { wrap_object(raw, Kind::Heap, target.object_id, table) }
        }
        Kind::Fence => {
            let slots = std::mem::size_of::<ID3D12Fence_Vtbl>() / 8;
            let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
            set_common(&mut table);
            unsafe { wrap_object(raw, Kind::Fence, target.object_id, table) }
        }
        Kind::QueryHeap => {
            let slots = std::mem::size_of::<ID3D12QueryHeap_Vtbl>() / 8;
            let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
            set_common(&mut table);
            unsafe { wrap_object(raw, Kind::QueryHeap, target.object_id, table) }
        }
        Kind::CommandSignature => {
            let slots = std::mem::size_of::<ID3D12CommandSignature_Vtbl>() / 8;
            let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
            set_common(&mut table);
            unsafe { wrap_object(raw, Kind::CommandSignature, target.object_id, table) }
        }
        Kind::RootSignature => {
            let table = root_signature_table();
            unsafe { wrap_object(raw, Kind::RootSignature, target.object_id, table) }
        }
        Kind::StateObject => {
            let slots = std::mem::size_of::<ID3D12StateObject_Vtbl>() / 8;
            let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
            set_common(&mut table);
            unsafe { wrap_object(raw, Kind::StateObject, target.object_id, table) }
        }
        Kind::DescriptorHeap => {
            let slots = std::mem::size_of::<ID3D12DescriptorHeap_Vtbl>() / 8;
            let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
            set_common(&mut table);
            unsafe { wrap_object(raw, Kind::DescriptorHeap, target.object_id, table) }
        }
        Kind::MetaCommand => {
            let slots = std::mem::size_of::<ID3D12MetaCommand_Vtbl>() / 8;
            let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
            set_common(&mut table);
            unsafe { wrap_object(raw, Kind::MetaCommand, target.object_id, table) }
        }
        _ => abort_capture("Direct3D 12 shared handle refers to an unsupported object kind"),
    }
}

unsafe fn wrapper_target(pointer: *mut c_void) -> Option<SharedHandleTarget> {
    if pointer.is_null() {
        return None;
    }
    let (_, kind, object_id) = unsafe { interface_entry(pointer) }?;
    Some(SharedHandleTarget { kind, object_id })
}

unsafe fn read_wide_units(pointer: windows::core::PCWSTR) -> Vec<u16> {
    if pointer.0.is_null() {
        return Vec::new();
    }
    let mut length = 0usize;
    unsafe {
        while *pointer.0.add(length) != 0 {
            length += 1;
        }
        std::slice::from_raw_parts(pointer.0, length).to_vec()
    }
}

unsafe extern "system" fn device_create_shared_handle(
    this: *mut c_void,
    object: *mut c_void,
    attributes: *const windows::Win32::Security::SECURITY_ATTRIBUTES,
    access: u32,
    name: windows::core::PCWSTR,
    handle: *mut HANDLE,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let target = unsafe { wrapper_target(object) };
    let inner = unwrap_object_pointer(object);
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe {
        (vtable.CreateSharedHandle)(wrapper.inner, inner, attributes, access, name, handle)
    };
    if result.0 < 0 || handle.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    if let Some(target) = target {
        let value = unsafe { *handle }.0 as usize;
        guard.shared_handles.insert(value, target);
        let units = unsafe { read_wide_units(name) };
        if !units.is_empty() {
            guard.shared_names.insert(units, target);
        }
    }
    result
}

unsafe fn adopt_shared_handle(
    guard: &mut State,
    raw: *mut c_void,
    riid: *const GUID,
    description: &str,
) -> *mut c_void {
    if riid.is_null() {
        abort_capture("Direct3D 12 shared handle open received a null interface id");
    }
    let iid = unsafe { *riid };
    if iid == ID3D12Resource::IID {
        let view = unsafe { ManuallyDrop::new(ID3D12Resource::from_raw(raw)) };
        let windows_desc = unsafe { view.GetDesc() };
        if uncopyable_texture_layout(windows_desc.Layout.0 as u32) {
            return unsafe { foreign_resource_creation(guard, raw, windows_desc.Layout.0 as u32) };
        }
        let mut properties = unsafe { std::mem::zeroed::<D3D12_HEAP_PROPERTIES>() };
        let mut heap_flags = D3D12_HEAP_FLAGS::default();
        if let Err(error) =
            unsafe { view.GetHeapProperties(Some(&mut properties), Some(&mut heap_flags)) }
        {
            abort_capture(&format!(
                "Direct3D 12 {description} could not read external shared resource heap properties: {error}"
            ));
        }
        let model_desc = match resource::resource_from_windows(
            &windows_desc,
            &properties,
            D3D12_HEAP_FLAGS(
                heap_flags.0
                    & !(D3D12_HEAP_FLAG_DENY_BUFFERS.0
                        | D3D12_HEAP_FLAG_DENY_NON_RT_DS_TEXTURES.0
                        | D3D12_HEAP_FLAG_DENY_RT_DS_TEXTURES.0),
            ),
            D3D12_RESOURCE_STATE_COMMON,
            None,
            md::ResourcePlacement::Committed,
        ) {
            Ok(desc) => desc,
            Err(message) => abort_capture(&message),
        };
        let (id, wrapped) =
            unsafe { register_resource(guard, raw, model_desc, false, false, None) };
        guard.records.push(md::Record::Warning(format!(
            "Direct3D 12 {description} opened external shared resource {id}; replay recreates it locally from captured content"
        )));
        return wrapped;
    }
    if iid == ID3D12Fence::IID {
        let view = unsafe { ManuallyDrop::new(ID3D12Fence::from_raw(raw)) };
        let initial_value = unsafe { view.GetCompletedValue() };
        let id = guard.next_id;
        guard.next_id += 1;
        let object = ObjectId::from_raw(id);
        guard.records.push(md::Record::Fence {
            id: object,
            fence: md::FenceDesc {
                initial_value,
                flags: 0,
            },
        });
        unsafe { raw_add_ref(raw) };
        let owned = unsafe { ID3D12Fence::from_raw(raw) };
        guard.fences.insert(
            id,
            LiveFence {
                id: object,
                fence: owned,
            },
        );
        let slots = std::mem::size_of::<ID3D12Fence_Vtbl>() / 8;
        let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
        set_common(&mut table);
        let wrapped = unsafe { wrap_object(raw, Kind::Fence, id, table) };
        guard.records.push(md::Record::Warning(format!(
            "Direct3D 12 {description} opened external shared fence {id}; replay recreates it locally"
        )));
        return wrapped;
    }
    if iid == ID3D12Heap::IID {
        let view = unsafe { ManuallyDrop::new(ID3D12Heap::from_raw(raw)) };
        let windows_desc = unsafe { view.GetDesc() };
        let model_desc = resource::heap_desc_from_windows(&windows_desc);
        let id = guard.next_id;
        guard.next_id += 1;
        let object = ObjectId::from_raw(id);
        guard.records.push(md::Record::Heap {
            id: object,
            heap: model_desc,
        });
        guard.heaps.insert(
            id,
            LiveHeap {
                inner: raw as usize,
                desc: model_desc,
                protected_session: None,
            },
        );
        let slots = std::mem::size_of::<ID3D12Heap_Vtbl>() / 8;
        let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
        set_common(&mut table);
        let wrapped = unsafe { wrap_object(raw, Kind::Heap, id, table) };
        guard.records.push(md::Record::Warning(format!(
            "Direct3D 12 {description} opened external shared heap {id}; replay recreates it locally"
        )));
        return wrapped;
    }
    abort_capture(&format!(
        "Direct3D 12 {description} opened an unsupported external shared object"
    ));
}

unsafe extern "system" fn device_open_shared_handle(
    this: *mut c_void,
    handle: HANDLE,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (finished, target) = {
        let guard = state();
        (
            guard.finished,
            guard.shared_handles.get(&(handle.0 as usize)).copied(),
        )
    };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe { (vtable.OpenSharedHandle)(wrapper.inner, handle, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || finished {
        return result;
    }
    let wrapped = if let Some(target) = target {
        unsafe { wrap_shared_target(target, raw) }
    } else {
        let mut guard = state();
        if guard.finished {
            drop(guard);
            return result;
        }
        let wrapped = unsafe { adopt_shared_handle(&mut guard, raw, riid, "OpenSharedHandle") };
        drop(guard);
        wrapped
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_open_shared_handle_by_name(
    this: *mut c_void,
    name: windows::core::PCWSTR,
    access: u32,
    handle: *mut HANDLE,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let units = unsafe { read_wide_units(name) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe { (vtable.OpenSharedHandleByName)(wrapper.inner, name, access, handle) };
    if result.0 < 0 || handle.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let Some(target) = guard.shared_names.get(&units).copied() else {
        return result;
    };
    let value = unsafe { *handle }.0 as usize;
    guard.shared_handles.insert(value, target);
    result
}

unsafe extern "system" fn device_set_stable_power_state(
    this: *mut c_void,
    enable: windows::core::BOOL,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    unsafe { (vtable.SetStablePowerState)(wrapper.inner, enable) }
}

unsafe extern "system" fn device_get_resource_tiling(
    this: *mut c_void,
    resource: *mut c_void,
    num_tiles: *mut u32,
    packed_mip: *mut D3D12_PACKED_MIP_INFO,
    standard_tile_shape: *mut D3D12_TILE_SHAPE,
    num_subresource_tilings: *mut u32,
    first_subresource: u32,
    subresource_tilings: *mut D3D12_SUBRESOURCE_TILING,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let inner = unwrap_object_pointer(resource);
    let vtable = unsafe { device_vtable(wrapper.inner) };
    unsafe {
        (vtable.GetResourceTiling)(
            wrapper.inner,
            inner,
            num_tiles,
            packed_mip,
            standard_tile_shape,
            num_subresource_tilings,
            first_subresource,
            subresource_tilings,
        )
    }
}

unsafe fn finish_existing_heap(raw: *mut c_void) -> *mut c_void {
    let mut guard = state();
    if guard.finished {
        drop(guard);
        return unsafe {
            wrap_passthrough(raw, Kind::Heap, std::mem::size_of::<ID3D12Heap_Vtbl>() / 8)
        };
    }
    let view = unsafe { ManuallyDrop::new(ID3D12Heap::from_raw(raw)) };
    let windows_desc = unsafe { view.GetDesc() };
    let model_desc = resource::heap_desc_from_windows(&windows_desc);
    let id = guard.next_id;
    guard.next_id += 1;
    guard.records.push(md::Record::Heap {
        id: ObjectId::from_raw(id),
        heap: model_desc,
    });
    guard.heaps.insert(
        id,
        LiveHeap {
            inner: raw as usize,
            desc: model_desc,
            protected_session: None,
        },
    );
    let slots = std::mem::size_of::<ID3D12Heap_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    drop(guard);
    unsafe { wrap_object(raw, Kind::Heap, id, table) }
}

unsafe extern "system" fn device_open_existing_heap_from_address(
    this: *mut c_void,
    address: *const c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device3_Vtbl) };
    let result =
        unsafe { (vtable.OpenExistingHeapFromAddress)(wrapper.inner, address, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let wrapped = unsafe { finish_existing_heap(raw) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_open_existing_heap_from_address1(
    this: *mut c_void,
    address: *const c_void,
    size: usize,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device13_Vtbl) };
    let result = unsafe {
        (vtable.OpenExistingHeapFromAddress1)(wrapper.inner, address, size, riid, output)
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let wrapped = unsafe { finish_existing_heap(raw) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_open_existing_heap_from_file_mapping(
    this: *mut c_void,
    mapping: HANDLE,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device3_Vtbl) };
    let result =
        unsafe { (vtable.OpenExistingHeapFromFileMapping)(wrapper.inner, mapping, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let wrapped = unsafe { finish_existing_heap(raw) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_committed_resource3(
    this: *mut c_void,
    heap_properties: *const D3D12_HEAP_PROPERTIES,
    heap_flags: D3D12_HEAP_FLAGS,
    desc: *const D3D12_RESOURCE_DESC1,
    initial_layout: D3D12_BARRIER_LAYOUT,
    clear: *const D3D12_CLEAR_VALUE,
    protected_session: *mut c_void,
    castable_count: u32,
    castable_formats: *const DXGI_FORMAT,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (protected_session_id, protected_session_inner) =
        unsafe { resolve_protected_session(protected_session) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device10_Vtbl) };
    let result = unsafe {
        (vtable.CreateCommittedResource3)(
            wrapper.inner,
            heap_properties,
            heap_flags,
            desc,
            initial_layout,
            clear,
            protected_session_inner,
            castable_count,
            castable_formats,
            riid,
            output,
        )
    };
    if result.0 < 0 || output.is_null() || heap_properties.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let layout = initial_layout.0 as u32;
    let castable_formats = match read_castable_formats(castable_count, castable_formats) {
        Ok(formats) => formats,
        Err(message) => abort_capture(&message),
    };
    let legacy_state = barrier_state::layout_to_legacy_state(layout)
        .unwrap_or(D3D12_RESOURCE_STATE_COMMON.0 as u32);
    let resource_layout = unsafe { (*desc).Layout.0 as u32 };
    let parsed = if uncopyable_texture_layout(resource_layout) {
        None
    } else {
        match resource::resource_from_windows1(
            unsafe { &*desc },
            unsafe { &*heap_properties },
            heap_flags,
            D3D12_RESOURCE_STATES(legacy_state as i32),
            if clear.is_null() {
                None
            } else {
                Some(unsafe { &*clear })
            },
            md::ResourcePlacement::Committed,
        ) {
            Ok(parsed) => Some(parsed),
            Err(message) => abort_capture(&message),
        }
    };
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe { wrap_resource_handle(raw, 0) };
        unsafe { *output = wrapped };
        return result;
    }
    let Some(parsed) = parsed else {
        let wrapped = unsafe { foreign_resource_creation(&mut guard, raw, resource_layout) };
        drop(guard);
        unsafe { *output = wrapped };
        return result;
    };
    let model_desc = extended_resource_desc(parsed, layout, castable_formats);
    let (_, wrapped) = unsafe {
        register_resource(
            &mut guard,
            raw,
            model_desc,
            false,
            protected_session_id.is_some(),
            protected_session_id,
        )
    };
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_committed_resource4(
    this: *mut c_void,
    heap_properties: *const D3D12_HEAP_PROPERTIES,
    heap_flags: D3D12_HEAP_FLAGS,
    desc: *const agility::ResourceDesc2,
    initial_layout: D3D12_BARRIER_LAYOUT,
    clear: *const D3D12_CLEAR_VALUE,
    protected_session: *mut c_void,
    castable_count: u32,
    castable_formats: *const DXGI_FORMAT,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (protected_session_id, protected_session_inner) =
        unsafe { resolve_protected_session(protected_session) };
    let result = unsafe {
        agility::create_committed_resource4(
            wrapper.inner,
            heap_properties,
            heap_flags,
            desc,
            initial_layout,
            clear,
            protected_session_inner,
            castable_count,
            castable_formats,
            riid,
            output,
        )
    };
    if result.0 < 0 || output.is_null() || heap_properties.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let layout = initial_layout.0 as u32;
    let castable_formats = match read_castable_formats(castable_count, castable_formats) {
        Ok(formats) => formats,
        Err(message) => abort_capture(&message),
    };
    let legacy_state = barrier_state::layout_to_legacy_state(layout)
        .unwrap_or(D3D12_RESOURCE_STATE_COMMON.0 as u32);
    let resource_layout = unsafe { (*desc).layout as u32 };
    let parsed = if uncopyable_texture_layout(resource_layout) {
        None
    } else {
        match resource::resource_from_windows2(
            unsafe { &*desc },
            unsafe { &*heap_properties },
            heap_flags,
            D3D12_RESOURCE_STATES(legacy_state as i32),
            if clear.is_null() {
                None
            } else {
                Some(unsafe { &*clear })
            },
            md::ResourcePlacement::Committed,
        ) {
            Ok(parsed) => Some(parsed),
            Err(message) => abort_capture(&message),
        }
    };
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe { wrap_resource_handle(raw, 0) };
        unsafe { *output = wrapped };
        return result;
    }
    let Some(parsed) = parsed else {
        let wrapped = unsafe { foreign_resource_creation(&mut guard, raw, resource_layout) };
        drop(guard);
        unsafe { *output = wrapped };
        return result;
    };
    let model_desc = extended_resource_desc(parsed, layout, castable_formats);
    let (_, wrapped) = unsafe {
        register_resource(
            &mut guard,
            raw,
            model_desc,
            false,
            protected_session_id.is_some(),
            protected_session_id,
        )
    };
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_placed_resource3(
    this: *mut c_void,
    heap: *mut c_void,
    heap_offset: u64,
    desc: *const agility::ResourceDesc2,
    initial_layout: D3D12_BARRIER_LAYOUT,
    clear: *const D3D12_CLEAR_VALUE,
    castable_count: u32,
    castable_formats: *const DXGI_FORMAT,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    if state().finished {
        let heap_inner = unwrap_object_pointer(heap);
        return unsafe {
            agility::create_placed_resource3(
                wrapper.inner,
                heap_inner,
                heap_offset,
                desc,
                initial_layout,
                clear,
                castable_count,
                castable_formats,
                riid,
                output,
            )
        };
    }
    let (heap_id, heap_inner) = unsafe { resolve_memory_heap(heap) };
    let Some(heap_id) = heap_id else {
        abort_capture("Direct3D 12 CreatePlacedResource3 received a null heap");
    };
    let result = unsafe {
        agility::create_placed_resource3(
            wrapper.inner,
            heap_inner,
            heap_offset,
            desc,
            initial_layout,
            clear,
            castable_count,
            castable_formats,
            riid,
            output,
        )
    };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe { wrap_resource_handle(raw, 0) };
        unsafe { *output = wrapped };
        return result;
    }
    let Some(heap) = guard.heaps.get(&heap_id.raw()) else {
        drop(guard);
        abort_capture("Direct3D 12 CreatePlacedResource3 referenced an unknown heap");
    };
    let heap_desc = heap.desc;
    let protected = heap.protected_session.is_some();
    let layout = initial_layout.0 as u32;
    let castable_formats = match read_castable_formats(castable_count, castable_formats) {
        Ok(formats) => formats,
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    };
    let legacy_state = barrier_state::layout_to_legacy_state(layout)
        .unwrap_or(D3D12_RESOURCE_STATE_COMMON.0 as u32);
    let resource_layout = unsafe { (*desc).layout as u32 };
    if uncopyable_texture_layout(resource_layout) {
        let wrapped = unsafe { foreign_resource_creation(&mut guard, raw, resource_layout) };
        drop(guard);
        unsafe { *output = wrapped };
        return result;
    }
    let parsed = resource::resource_from_heap_placement2(
        unsafe { &*desc },
        &heap_desc,
        D3D12_HEAP_FLAGS(0),
        D3D12_RESOURCE_STATES(legacy_state as i32),
        if clear.is_null() {
            None
        } else {
            Some(unsafe { &*clear })
        },
        md::ResourcePlacement::Placed {
            heap: heap_id,
            offset: heap_offset,
        },
    );
    let parsed = match parsed {
        Ok(parsed) => parsed,
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    };
    let model_desc = extended_resource_desc(parsed, layout, castable_formats);
    let (_, wrapped) =
        unsafe { register_resource(&mut guard, raw, model_desc, false, protected, None) };
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_placed_resource2(
    this: *mut c_void,
    heap: *mut c_void,
    heap_offset: u64,
    desc: *const D3D12_RESOURCE_DESC1,
    initial_layout: D3D12_BARRIER_LAYOUT,
    clear: *const D3D12_CLEAR_VALUE,
    castable_count: u32,
    castable_formats: *const DXGI_FORMAT,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    if state().finished {
        let heap_inner = unwrap_object_pointer(heap);
        let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device10_Vtbl) };
        return unsafe {
            (vtable.CreatePlacedResource2)(
                wrapper.inner,
                heap_inner,
                heap_offset,
                desc,
                initial_layout,
                clear,
                castable_count,
                castable_formats,
                riid,
                output,
            )
        };
    }
    let (heap_id, heap_inner) = unsafe { resolve_memory_heap(heap) };
    let Some(heap_id) = heap_id else {
        abort_capture("Direct3D 12 CreatePlacedResource2 received a null heap");
    };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device10_Vtbl) };
    let result = unsafe {
        (vtable.CreatePlacedResource2)(
            wrapper.inner,
            heap_inner,
            heap_offset,
            desc,
            initial_layout,
            clear,
            castable_count,
            castable_formats,
            riid,
            output,
        )
    };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe { wrap_resource_handle(raw, 0) };
        unsafe { *output = wrapped };
        return result;
    }
    let Some(heap) = guard.heaps.get(&heap_id.raw()) else {
        drop(guard);
        abort_capture("Direct3D 12 CreatePlacedResource2 referenced an unknown heap");
    };
    let heap_desc = heap.desc;
    let protected = heap.protected_session.is_some();
    let layout = initial_layout.0 as u32;
    let castable_formats = match read_castable_formats(castable_count, castable_formats) {
        Ok(formats) => formats,
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    };
    let legacy_state = barrier_state::layout_to_legacy_state(layout)
        .unwrap_or(D3D12_RESOURCE_STATE_COMMON.0 as u32);
    let resource_layout = unsafe { (*desc).Layout.0 as u32 };
    if uncopyable_texture_layout(resource_layout) {
        let wrapped = unsafe { foreign_resource_creation(&mut guard, raw, resource_layout) };
        drop(guard);
        unsafe { *output = wrapped };
        return result;
    }
    let parsed = resource::resource_from_heap_placement1(
        unsafe { &*desc },
        &heap_desc,
        D3D12_HEAP_FLAGS(0),
        D3D12_RESOURCE_STATES(legacy_state as i32),
        if clear.is_null() {
            None
        } else {
            Some(unsafe { &*clear })
        },
        md::ResourcePlacement::Placed {
            heap: heap_id,
            offset: heap_offset,
        },
    );
    let parsed = match parsed {
        Ok(parsed) => parsed,
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    };
    let model_desc = extended_resource_desc(parsed, layout, castable_formats);
    let (_, wrapped) =
        unsafe { register_resource(&mut guard, raw, model_desc, false, protected, None) };
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_reserved_resource2(
    this: *mut c_void,
    desc: *const D3D12_RESOURCE_DESC,
    initial_layout: D3D12_BARRIER_LAYOUT,
    clear: *const D3D12_CLEAR_VALUE,
    protected_session: *mut c_void,
    castable_count: u32,
    castable_formats: *const DXGI_FORMAT,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (protected_session_id, protected_session_inner) =
        unsafe { resolve_protected_session(protected_session) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device10_Vtbl) };
    let result = unsafe {
        (vtable.CreateReservedResource2)(
            wrapper.inner,
            desc,
            initial_layout,
            clear,
            protected_session_inner,
            castable_count,
            castable_formats,
            riid,
            output,
        )
    };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe { wrap_resource_handle(raw, 0) };
        unsafe { *output = wrapped };
        return result;
    }
    let layout = initial_layout.0 as u32;
    let castable_formats = match read_castable_formats(castable_count, castable_formats) {
        Ok(formats) => formats,
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    };
    let heap = md::HeapDesc {
        size: 0,
        heap_type: 1,
        cpu_page_property: D3D12_CPU_PAGE_PROPERTY_UNKNOWN.0 as u32,
        memory_pool: D3D12_MEMORY_POOL_UNKNOWN.0 as u32,
        creation_node_mask: 1,
        visible_node_mask: 1,
        alignment: 0,
        flags: 0,
    };
    let legacy_state = barrier_state::layout_to_legacy_state(layout)
        .unwrap_or(D3D12_RESOURCE_STATE_COMMON.0 as u32);
    let resource_layout = unsafe { (*desc).Layout.0 as u32 };
    if uncopyable_texture_layout(resource_layout) {
        let wrapped = unsafe { foreign_resource_creation(&mut guard, raw, resource_layout) };
        drop(guard);
        unsafe { *output = wrapped };
        return result;
    }
    let parsed = resource::resource_from_heap_placement(
        unsafe { &*desc },
        &heap,
        D3D12_HEAP_FLAGS(0),
        D3D12_RESOURCE_STATES(legacy_state as i32),
        if clear.is_null() {
            None
        } else {
            Some(unsafe { &*clear })
        },
        md::ResourcePlacement::Reserved,
    );
    let parsed = match parsed {
        Ok(parsed) => parsed,
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    };
    let model_desc = extended_resource_desc(parsed, layout, castable_formats);
    let (_, wrapped) = unsafe {
        register_resource(
            &mut guard,
            raw,
            model_desc,
            false,
            protected_session_id.is_some(),
            protected_session_id,
        )
    };
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_sampler2(
    this: *mut c_void,
    desc: *const D3D12_SAMPLER_DESC2,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device11_Vtbl) };
    unsafe { (vtable.CreateSampler2)(wrapper.inner, desc, dest) };
    if desc.is_null() {
        abort_capture("Direct3D 12 CreateSampler2 received a null descriptor");
    }
    let mut guard = state();
    if guard.finished {
        return;
    }
    let descriptor = md::Descriptor::Sampler(view::sampler_from_windows2(unsafe { &*desc }));
    if let Err(message) = store_descriptor(&mut guard, dest, descriptor) {
        drop(guard);
        abort_capture(&message);
    }
}

unsafe extern "system" fn device_create_sampler_feedback_unordered_access_view(
    this: *mut c_void,
    resource: *mut c_void,
    feedback: *mut c_void,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let reference = ResourceRef::resolve(resource, "sampler feedback unordered access view");
    let feedback_reference = ResourceRef::resolve(feedback, "sampler feedback target");
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device8_Vtbl) };
    unsafe {
        (vtable.CreateSamplerFeedbackUnorderedAccessView)(
            wrapper.inner,
            reference.inner(),
            feedback_reference.inner(),
            dest,
        )
    };
    let mut guard = state();
    if guard.finished {
        return;
    }
    if reference.foreign() || feedback_reference.foreign() {
        foreign_notice(
            &mut guard,
            "Direct3D 12 CreateSamplerFeedbackUnorderedAccessView",
        );
        return;
    }
    let descriptor = md::Descriptor::SamplerFeedbackUnorderedAccessView {
        resource: reference.optional_id(),
        feedback: feedback_reference.optional_id(),
    };
    if let Err(message) = store_descriptor(&mut guard, dest, descriptor) {
        drop(guard);
        abort_capture(&message);
    }
}

unsafe extern "system" fn device15_try_create_shader_resource_view(
    this: *mut c_void,
    resource: *mut c_void,
    desc: *const D3D12_SHADER_RESOURCE_VIEW_DESC,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let reference = ResourceRef::resolve(resource, "shader resource view");
    let result = unsafe {
        agility::device15_try_create_shader_resource_view(
            wrapper.inner,
            reference.inner(),
            desc,
            dest,
        )
    };
    if result.0 < 0 {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    if reference.foreign() {
        foreign_notice(&mut guard, "Direct3D 12 TryCreateShaderResourceView");
        return result;
    }
    let parsed = (|| -> Result<(), String> {
        let view_desc = if desc.is_null() {
            None
        } else {
            let desc_ref = unsafe { &*desc };
            let acceleration_structure = if desc_ref.ViewDimension
                == D3D12_SRV_DIMENSION_RAYTRACING_ACCELERATION_STRUCTURE
            {
                let location =
                    unsafe { desc_ref.Anonymous.RaytracingAccelerationStructure.Location };
                if location == 0 {
                    None
                } else {
                    match guard.resolve_gpu_address(location) {
                        Ok((resource, offset)) => {
                            Some(godray_model::d3d12::BufferAddress { resource, offset })
                        }
                        Err(_) => return Err("foreign".to_owned()),
                    }
                }
            } else {
                None
            };
            Some(view::srv_from_raw(desc, acceleration_structure)?)
        };
        store_descriptor(
            &mut guard,
            dest,
            md::Descriptor::ShaderResourceView {
                resource: reference.optional_id(),
                desc: view_desc,
            },
        )
    })();
    match parsed {
        Ok(()) => {}
        Err(message) if message == "foreign" => {
            foreign_notice(&mut guard, "Direct3D 12 TryCreateShaderResourceView");
        }
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    }
    result
}

unsafe extern "system" fn device15_try_create_unordered_access_view(
    this: *mut c_void,
    resource: *mut c_void,
    counter: *mut c_void,
    desc: *const D3D12_UNORDERED_ACCESS_VIEW_DESC,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let reference = ResourceRef::resolve(resource, "unordered access view");
    let counter_reference = ResourceRef::resolve(counter, "unordered access view counter");
    let result = unsafe {
        agility::device15_try_create_unordered_access_view(
            wrapper.inner,
            reference.inner(),
            counter_reference.inner(),
            desc,
            dest,
        )
    };
    if result.0 < 0 {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    if reference.foreign() || counter_reference.foreign() {
        foreign_notice(&mut guard, "Direct3D 12 TryCreateUnorderedAccessView");
        return result;
    }
    let parsed = (|| -> Result<(), String> {
        let view_desc = if desc.is_null() {
            None
        } else {
            Some(view::uav_from_raw(desc)?)
        };
        store_descriptor(
            &mut guard,
            dest,
            md::Descriptor::UnorderedAccessView {
                resource: reference.optional_id(),
                counter_resource: counter_reference.optional_id(),
                desc: view_desc,
            },
        )
    })();
    if let Err(message) = parsed {
        drop(guard);
        abort_capture(&message);
    }
    result
}

unsafe extern "system" fn device15_try_create_constant_buffer_view(
    this: *mut c_void,
    desc: *const D3D12_CONSTANT_BUFFER_VIEW_DESC,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let result =
        unsafe { agility::device15_try_create_constant_buffer_view(wrapper.inner, desc, dest) };
    if result.0 < 0 {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let parsed = (|| -> Result<(), String> {
        let descriptor = if desc.is_null() {
            md::Descriptor::ConstantBufferView {
                buffer: None,
                offset: 0,
                size: 0,
            }
        } else {
            let desc = unsafe { &*desc };
            if desc.BufferLocation == 0 {
                md::Descriptor::ConstantBufferView {
                    buffer: None,
                    offset: 0,
                    size: 0,
                }
            } else {
                let Ok((buffer, offset)) = guard.resolve_gpu_address(desc.BufferLocation) else {
                    return Err("foreign".to_owned());
                };
                md::Descriptor::ConstantBufferView {
                    buffer: Some(buffer),
                    offset,
                    size: desc.SizeInBytes,
                }
            }
        };
        store_descriptor(&mut guard, dest, descriptor)
    })();
    match parsed {
        Ok(()) => {}
        Err(message) if message == "foreign" => {
            foreign_notice(&mut guard, "Direct3D 12 TryCreateConstantBufferView");
        }
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    }
    result
}

unsafe extern "system" fn device15_try_create_sampler2(
    this: *mut c_void,
    desc: *const D3D12_SAMPLER_DESC2,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let result = unsafe { agility::device15_try_create_sampler2(wrapper.inner, desc, dest) };
    if result.0 < 0 {
        return result;
    }
    if desc.is_null() {
        abort_capture("Direct3D 12 TryCreateSampler2 succeeded with a null descriptor");
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let descriptor = md::Descriptor::Sampler(view::sampler_from_windows2(unsafe { &*desc }));
    if let Err(message) = store_descriptor(&mut guard, dest, descriptor) {
        drop(guard);
        abort_capture(&message);
    }
    result
}

unsafe extern "system" fn device15_try_create_render_target_view(
    this: *mut c_void,
    resource: *mut c_void,
    desc: *const D3D12_RENDER_TARGET_VIEW_DESC,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let reference = ResourceRef::resolve(resource, "render target view");
    let result = unsafe {
        agility::device15_try_create_render_target_view(
            wrapper.inner,
            reference.inner(),
            desc,
            dest,
        )
    };
    if result.0 < 0 {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    if reference.foreign() {
        foreign_notice(&mut guard, "Direct3D 12 TryCreateRenderTargetView");
        return result;
    }
    let parsed = (|| -> Result<(), String> {
        let view_desc = if desc.is_null() {
            None
        } else {
            Some(view::rtv_from_windows(unsafe { &*desc })?)
        };
        store_descriptor(
            &mut guard,
            dest,
            md::Descriptor::RenderTargetView {
                resource: reference.optional_id(),
                desc: view_desc,
            },
        )
    })();
    if let Err(message) = parsed {
        drop(guard);
        abort_capture(&message);
    }
    result
}

unsafe extern "system" fn device15_try_create_depth_stencil_view(
    this: *mut c_void,
    resource: *mut c_void,
    desc: *const D3D12_DEPTH_STENCIL_VIEW_DESC,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let reference = ResourceRef::resolve(resource, "depth stencil view");
    let result = unsafe {
        agility::device15_try_create_depth_stencil_view(
            wrapper.inner,
            reference.inner(),
            desc,
            dest,
        )
    };
    if result.0 < 0 {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    if reference.foreign() {
        foreign_notice(&mut guard, "Direct3D 12 TryCreateDepthStencilView");
        return result;
    }
    let parsed = (|| -> Result<(), String> {
        let view_desc = if desc.is_null() {
            None
        } else {
            Some(view::dsv_from_windows(unsafe { &*desc })?)
        };
        store_descriptor(
            &mut guard,
            dest,
            md::Descriptor::DepthStencilView {
                resource: reference.optional_id(),
                desc: view_desc,
            },
        )
    })();
    if let Err(message) = parsed {
        drop(guard);
        abort_capture(&message);
    }
    result
}

unsafe extern "system" fn device15_try_create_sampler_feedback_unordered_access_view(
    this: *mut c_void,
    resource: *mut c_void,
    feedback: *mut c_void,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let reference = ResourceRef::resolve(resource, "sampler feedback unordered access view");
    let feedback_reference = ResourceRef::resolve(feedback, "sampler feedback target");
    let result = unsafe {
        agility::device15_try_create_sampler_feedback_unordered_access_view(
            wrapper.inner,
            reference.inner(),
            feedback_reference.inner(),
            dest,
        )
    };
    if result.0 < 0 {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    if reference.foreign() || feedback_reference.foreign() {
        foreign_notice(
            &mut guard,
            "Direct3D 12 TryCreateSamplerFeedbackUnorderedAccessView",
        );
        return result;
    }
    let descriptor = md::Descriptor::SamplerFeedbackUnorderedAccessView {
        resource: reference.optional_id(),
        feedback: feedback_reference.optional_id(),
    };
    if let Err(message) = store_descriptor(&mut guard, dest, descriptor) {
        drop(guard);
        abort_capture(&message);
    }
    result
}

unsafe extern "system" fn device15_create_query_heap1(
    this: *mut c_void,
    desc: *const D3D12_QUERY_HEAP_DESC,
    flags: i32,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let result =
        unsafe { agility::device15_create_query_heap1(wrapper.inner, desc, flags, riid, output) };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe {
            wrap_passthrough(
                raw,
                Kind::QueryHeap,
                std::mem::size_of::<ID3D12QueryHeap_Vtbl>() / 8,
            )
        };
        unsafe { *output = wrapped };
        return result;
    }
    let source = unsafe { &*desc };
    let model_desc = md::QueryHeapDesc {
        query_type: source.Type.0 as u32,
        count: source.Count,
        node_mask: source.NodeMask,
        flags: flags as u32,
    };
    let id = guard.next_id;
    guard.next_id += 1;
    let object = ObjectId::from_raw(id);
    guard.records.push(md::Record::QueryHeap {
        id: object,
        heap: model_desc,
    });
    unsafe { raw_add_ref(raw) };
    let owned = unsafe { ID3D12QueryHeap::from_raw(raw) };
    guard.query_heaps.insert(
        id,
        LiveQueryHeap {
            id: object,
            desc: model_desc,
            heap: owned,
            device_inner: wrapper.inner as usize,
        },
    );
    let slots = std::mem::size_of::<ID3D12QueryHeap_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    drop(guard);
    let wrapped = unsafe { wrap_object(raw, Kind::QueryHeap, id, table) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device15_resolve_query_data(
    this: *mut c_void,
    heap: *mut c_void,
    query_type: D3D12_QUERY_TYPE,
    start_index: u32,
    query_count: u32,
    data: *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (heap_id, heap_inner) = unsafe { resolve_query_heap(heap) };
    let result = unsafe {
        agility::device15_resolve_query_data(
            wrapper.inner,
            heap_inner,
            query_type,
            start_index,
            query_count,
            data,
        )
    };
    if result.0 >= 0 && !data.is_null() {
        let mut guard = state();
        let fallback_event = guard.active_events;
        if !guard.finished
            && let Some(active) = guard.active.as_mut()
        {
            let query_type = query_type.0 as u32;
            let counters = md::query::counters(query_type);
            let length = usize::try_from(query_count)
                .ok()
                .and_then(|count| count.checked_mul(counters as usize))
                .and_then(|counters| counters.checked_mul(8));
            if let Some(length) = length {
                let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), length) };
                active.queries.capture_device_resolve(
                    heap_id,
                    query_type,
                    start_index,
                    query_count,
                    bytes,
                    fallback_event,
                );
            }
        }
    }
    result
}

unsafe extern "system" fn device_create_meta_command(
    this: *mut c_void,
    command_id: *const GUID,
    node_mask: u32,
    creation_data: *const c_void,
    creation_size: usize,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device5_Vtbl) };
    let result = unsafe {
        (vtable.CreateMetaCommand)(
            wrapper.inner,
            command_id,
            node_mask,
            creation_data,
            creation_size,
            riid,
            output,
        )
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    if command_id.is_null() {
        abort_capture("Direct3D 12 CreateMetaCommand received a null command id");
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let slots = std::mem::size_of::<ID3D12MetaCommand_Vtbl>() / 8;
        let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
        set_common(&mut table);
        let wrapped = unsafe { wrap_object(raw, Kind::MetaCommand, 0, table) };
        unsafe { *output = wrapped };
        return result;
    }
    let enumerated = match unsafe { enumerate_meta_command(wrapper.inner, &*command_id) } {
        Ok(enumerated) => enumerated,
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    };
    let creation_stage = match enumerated.stages.iter().find(|stage| stage.stage == 0) {
        Some(stage) => stage,
        None => {
            drop(guard);
            abort_capture("Direct3D 12 meta command has no creation parameter stage");
        }
    };
    let creation =
        match parse_meta_command_payload(&guard, creation_data, creation_size, creation_stage) {
            Ok(payload) => payload,
            Err(message) => {
                drop(guard);
                abort_capture(&message);
            }
        };
    let model = md::MetaCommand {
        command_id: guid_to_bytes(unsafe { &*command_id }),
        node_mask,
        initial_dirty_state: enumerated.initial_dirty_state,
        execution_dirty_state: enumerated.execution_dirty_state,
        stages: enumerated.stages,
        creation,
    };
    let id = guard.next_id;
    guard.next_id += 1;
    guard.records.push(md::Record::MetaCommand {
        id: ObjectId::from_raw(id),
        meta_command: model.clone(),
    });
    guard.meta_commands.insert(id, LiveMetaCommand { model });
    let slots = std::mem::size_of::<ID3D12MetaCommand_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    drop(guard);
    let wrapped = unsafe { wrap_object(raw, Kind::MetaCommand, id, table) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_root_signature_from_subobject_in_library(
    this: *mut c_void,
    node_mask: u32,
    library_blob: *const c_void,
    library_blob_size: usize,
    subobject_name: windows::core::PCWSTR,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device14_Vtbl) };
    let result = unsafe {
        (vtable.CreateRootSignatureFromSubobjectInLibrary)(
            wrapper.inner,
            node_mask,
            library_blob,
            library_blob_size,
            subobject_name,
            riid,
            output,
        )
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let blob = if library_blob_size == 0 {
        Vec::new()
    } else {
        if library_blob.is_null() {
            abort_capture(
                "Direct3D 12 CreateRootSignatureFromSubobjectInLibrary received a null library blob",
            );
        }
        unsafe { std::slice::from_raw_parts(library_blob.cast::<u8>(), library_blob_size) }.to_vec()
    };
    let name = unsafe { read_wide_name(subobject_name) };
    let resolved = root_signature::library_root_signature_blob(&md::RootSignatureLibrary {
        blob: blob.clone(),
        subobject_name: name.clone(),
    })
    .unwrap_or_default();
    let mut guard = state();
    let id = guard.next_id;
    guard.next_id += 1;
    guard.root_signature_blobs.insert(id, resolved.clone());
    if !guard.finished {
        guard.records.push(md::Record::RootSignature {
            id: ObjectId::from_raw(id),
            root_signature: md::RootSignature {
                node_mask,
                blob: resolved,
                library: Some(md::RootSignatureLibrary {
                    blob,
                    subobject_name: name,
                }),
            },
        });
    }
    guard.root_signatures.insert(id, raw as usize);
    let table = root_signature_table();
    drop(guard);
    let wrapped = unsafe { wrap_object(raw, Kind::RootSignature, id, table) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_graphics_pipeline_state(
    this: *mut c_void,
    desc: *const windows::Win32::Graphics::Direct3D12::D3D12_GRAPHICS_PIPELINE_STATE_DESC,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    if desc.is_null() {
        abort_capture("Direct3D 12 CreateGraphicsPipelineState received a null descriptor");
    }
    let original_root = root_option_raw(&unsafe { &*desc }.pRootSignature);
    let (_, root_inner) = unsafe { resolve_root_signature(original_root) };
    let psdb = capture_psdb_binding();
    let mut patched = unsafe { std::ptr::read(desc) };
    patched.pRootSignature = unsafe { root_signature_option(root_inner) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result =
        unsafe { (vtable.CreateGraphicsPipelineState)(wrapper.inner, &patched, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe { wrap_pipeline_state(raw, 0) };
        unsafe { *output = wrapped };
        return result;
    }
    guard.render_work = true;
    let parsed = {
        let original = unsafe { &*desc };
        pipeline::graphics_from_windows(original, &mut |pointer| {
            let (id, _) = unsafe { resolve_root_signature(pointer) };
            Ok(id)
        })
    };
    let pipeline = match parsed {
        Ok(pipeline) => pipeline,
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    };
    let id = guard.next_id;
    guard.next_id += 1;
    let object = ObjectId::from_raw(id);
    guard.records.push(md::Record::Pipeline {
        id: object,
        pipeline,
    });
    if psdb.0 {
        guard.records.push(md::Record::PsdbBinding {
            object,
            binding: psdb.1,
        });
    }
    drop(guard);
    let wrapped = unsafe { wrap_pipeline_state(raw, id) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_compute_pipeline_state(
    this: *mut c_void,
    desc: *const windows::Win32::Graphics::Direct3D12::D3D12_COMPUTE_PIPELINE_STATE_DESC,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    if desc.is_null() {
        abort_capture("Direct3D 12 CreateComputePipelineState received a null descriptor");
    }
    let original_root = root_option_raw(&unsafe { &*desc }.pRootSignature);
    let (_root_id, root_inner) = unsafe { resolve_root_signature(original_root) };
    let psdb = capture_psdb_binding();
    let mut patched = unsafe { std::ptr::read(desc) };
    patched.pRootSignature = unsafe { root_signature_option(root_inner) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result =
        unsafe { (vtable.CreateComputePipelineState)(wrapper.inner, &patched, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe { wrap_pipeline_state(raw, 0) };
        unsafe { *output = wrapped };
        return result;
    }
    guard.render_work = true;
    let parsed = {
        let original = unsafe { &*desc };
        pipeline::compute_from_windows(original, &mut |pointer| {
            let (id, _) = unsafe { resolve_root_signature(pointer) };
            Ok(id)
        })
    };
    let pipeline = match parsed {
        Ok(pipeline) => pipeline,
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    };
    let id = guard.next_id;
    guard.next_id += 1;
    let object = ObjectId::from_raw(id);
    guard.records.push(md::Record::Pipeline {
        id: object,
        pipeline,
    });
    if psdb.0 {
        guard.records.push(md::Record::PsdbBinding {
            object,
            binding: psdb.1,
        });
    }
    drop(guard);
    let wrapped = unsafe { wrap_pipeline_state(raw, id) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_pipeline_state(
    this: *mut c_void,
    desc: *const windows::Win32::Graphics::Direct3D12::D3D12_PIPELINE_STATE_STREAM_DESC,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    if desc.is_null() {
        abort_capture("Direct3D 12 CreatePipelineState received a null descriptor");
    }
    let parsed = {
        let mut resolve_root = |pointer: *mut c_void| -> Result<Option<ObjectId>, String> {
            let (id, _) = unsafe { resolve_root_signature(pointer) };
            Ok(id)
        };
        let mut resolve_session = |pointer: *mut c_void| -> Result<Option<ObjectId>, String> {
            unsafe { resolve_shader_cache_session(pointer).map(|(id, _)| id) }
        };
        match pipeline::stream_from_windows(
            unsafe { &*desc },
            &mut resolve_root,
            &mut resolve_session,
        ) {
            Ok(pipeline) => pipeline,
            Err(message) => abort_capture(&message),
        }
    };
    let psdb = capture_psdb_binding();
    let built = {
        let guard = state();
        let mut resolve_root = |id: ObjectId| -> *mut c_void {
            guard
                .root_signatures
                .get(&id.raw())
                .copied()
                .unwrap_or_else(|| {
                    abort_capture("Direct3D 12 pipeline referenced a missing root signature")
                }) as *mut c_void
        };
        let mut resolve_session = |id: ObjectId| -> *mut c_void {
            guard
                .shader_cache_sessions
                .get(&id.raw())
                .copied()
                .unwrap_or_else(|| {
                    abort_capture("Direct3D 12 pipeline referenced a missing shader cache session")
                }) as *mut c_void
        };
        match pipeline::BuiltStreamPipeline::build(&parsed, &mut resolve_root, &mut resolve_session)
        {
            Ok(built) => built,
            Err(message) => {
                drop(guard);
                abort_capture(&message)
            }
        }
    };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device2_Vtbl) };
    let result = unsafe { (vtable.CreatePipelineState)(wrapper.inner, &built.desc, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe { wrap_pipeline_state(raw, 0) };
        unsafe { *output = wrapped };
        return result;
    }
    let id = guard.next_id;
    guard.next_id += 1;
    let object = ObjectId::from_raw(id);
    guard.records.push(md::Record::Pipeline {
        id: object,
        pipeline: parsed,
    });
    if psdb.0 {
        guard.records.push(md::Record::PsdbBinding {
            object,
            binding: psdb.1,
        });
    }
    drop(guard);
    let wrapped = unsafe { wrap_pipeline_state(raw, id) };
    unsafe { *output = wrapped };
    result
}

unsafe fn state_object_table() -> Vec<usize> {
    let slots = std::mem::size_of::<ID3D12StateObject_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    table
}

unsafe fn create_state_object_common(
    wrapper: &Wrapper,
    desc: *const D3D12_STATE_OBJECT_DESC,
    base: Option<(ObjectId, *mut c_void)>,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    if desc.is_null() {
        abort_capture("Direct3D 12 CreateStateObject received a null descriptor");
    }
    let parsed = {
        let mut resolve_root = |pointer: *mut c_void| -> Result<Option<ObjectId>, String> {
            let (id, _) = unsafe { resolve_root_signature(pointer) };
            Ok(id)
        };
        let mut resolve_collection = |pointer: *mut c_void| -> Result<Option<ObjectId>, String> {
            let (id, _) = unsafe { resolve_state_object(pointer) };
            Ok(id)
        };
        let mut resolve_session = |pointer: *mut c_void| -> Result<Option<ObjectId>, String> {
            unsafe { resolve_shader_cache_session(pointer).map(|(id, _)| id) }
        };
        match state_object::from_windows(
            unsafe { &*desc },
            &mut resolve_root,
            &mut resolve_collection,
            &mut resolve_session,
        ) {
            Ok(parsed) => parsed,
            Err(message) => abort_capture(&message),
        }
    };
    let psdb = capture_psdb_binding();
    let built = {
        let guard = state();
        let mut resolve_root = |id: ObjectId| -> *mut c_void {
            guard
                .root_signatures
                .get(&id.raw())
                .copied()
                .unwrap_or_else(|| {
                    abort_capture("Direct3D 12 state object referenced a missing root signature")
                }) as *mut c_void
        };
        let mut resolve_collection = |id: ObjectId| -> *mut c_void {
            guard
                .state_objects
                .get(&id.raw())
                .copied()
                .unwrap_or_else(|| {
                    abort_capture("Direct3D 12 state object referenced a missing collection")
                }) as *mut c_void
        };
        let mut resolve_session = |id: ObjectId| -> *mut c_void {
            guard
                .shader_cache_sessions
                .get(&id.raw())
                .copied()
                .unwrap_or_else(|| {
                    abort_capture(
                        "Direct3D 12 state object referenced a missing shader cache session",
                    )
                }) as *mut c_void
        };
        match state_object::BuiltStateObject::build(
            &parsed,
            &mut resolve_root,
            &mut resolve_collection,
            &mut resolve_session,
        ) {
            Ok(built) => built,
            Err(message) => {
                drop(guard);
                abort_capture(&message)
            }
        }
    };
    let result = if let Some((_, base_inner)) = base {
        let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device7_Vtbl) };
        unsafe { (vtable.AddToStateObject)(wrapper.inner, built.desc(), base_inner, riid, output) }
    } else {
        let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device5_Vtbl) };
        unsafe { (vtable.CreateStateObject)(wrapper.inner, built.desc(), riid, output) }
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        let id = guard.next_id;
        guard.next_id += 1;
        guard.state_objects.insert(id, raw as usize);
        let table = unsafe { state_object_table() };
        drop(guard);
        let wrapped = unsafe { wrap_object(raw, Kind::StateObject, id, table) };
        unsafe { *output = wrapped };
        return result;
    }
    let id = guard.next_id;
    guard.next_id += 1;
    let object = ObjectId::from_raw(id);
    guard.state_objects.insert(id, raw as usize);
    guard.records.push(md::Record::StateObject {
        id: object,
        state_object: md::StateObject {
            base: base.map(|(id, _)| id),
            desc: parsed,
        },
    });
    if psdb.0 {
        guard.records.push(md::Record::PsdbBinding {
            object,
            binding: psdb.1,
        });
    }
    drop(guard);
    let table = unsafe { state_object_table() };
    let wrapped = unsafe { wrap_object(raw, Kind::StateObject, id, table) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_state_object(
    this: *mut c_void,
    desc: *const D3D12_STATE_OBJECT_DESC,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    unsafe { create_state_object_common(wrapper, desc, None, riid, output) }
}

unsafe extern "system" fn device_add_to_state_object(
    this: *mut c_void,
    desc: *const D3D12_STATE_OBJECT_DESC,
    base: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (base_id, base_inner) = unsafe { resolve_state_object(base) };
    let Some(base_id) = base_id else {
        abort_capture("Direct3D 12 AddToStateObject received a null state object");
    };
    unsafe { create_state_object_common(wrapper, desc, Some((base_id, base_inner)), riid, output) }
}

unsafe extern "system" fn device_create_committed_resource(
    this: *mut c_void,
    heap_properties: *const D3D12_HEAP_PROPERTIES,
    heap_flags: D3D12_HEAP_FLAGS,
    desc: *const D3D12_RESOURCE_DESC,
    initial_state: D3D12_RESOURCE_STATES,
    clear: *const D3D12_CLEAR_VALUE,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe {
        (vtable.CreateCommittedResource)(
            wrapper.inner,
            heap_properties,
            heap_flags,
            desc,
            initial_state,
            clear,
            riid,
            output,
        )
    };
    if result.0 < 0 || output.is_null() || heap_properties.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe { wrap_resource_handle(raw, 0) };
        unsafe { *output = wrapped };
        return result;
    }
    let resource_layout = unsafe { (*desc).Layout.0 as u32 };
    if uncopyable_texture_layout(resource_layout) {
        let wrapped = unsafe { foreign_resource_creation(&mut guard, raw, resource_layout) };
        drop(guard);
        unsafe { *output = wrapped };
        return result;
    }
    let parsed = resource::resource_from_windows(
        unsafe { &*desc },
        unsafe { &*heap_properties },
        heap_flags,
        initial_state,
        if clear.is_null() {
            None
        } else {
            Some(unsafe { &*clear })
        },
        md::ResourcePlacement::Committed,
    );
    let model_desc = match parsed {
        Ok(desc) => desc,
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    };
    let (_, wrapped) =
        unsafe { register_resource(&mut guard, raw, model_desc, false, false, None) };
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe fn resource_device_inner(guard: &State, raw: *mut c_void) -> usize {
    if let Some(child_raw) = unsafe { raw_query_interface_object(raw, &ID3D12DeviceChild::IID) } {
        let child = unsafe { ID3D12DeviceChild::from_raw(child_raw) };
        let mut parent: Option<ID3D12Device> = None;
        if unsafe { child.GetDevice(&mut parent) }.is_ok()
            && let Some(parent) = parent
        {
            return Interface::as_raw(&parent) as usize;
        }
    }
    guard.device_inner
}

unsafe fn register_resource(
    guard: &mut State,
    raw: *mut c_void,
    model_desc: md::ResourceDesc,
    resident: bool,
    protected: bool,
    binding: Option<ObjectId>,
) -> (u32, *mut c_void) {
    let id = guard.next_id;
    guard.next_id += 1;
    let object = ObjectId::from_raw(id);
    let device_inner = unsafe { resource_device_inner(guard, raw) };
    let gpu_base = if model_desc.is_buffer() {
        let resource = unsafe { ManuallyDrop::new(ID3D12Resource::from_raw(raw)) };
        unsafe { resource.GetGPUVirtualAddress() }
    } else {
        0
    };
    let states = vec![model_desc.initial_state; model_desc.subresource_count() as usize];
    let layouts = vec![model_desc.initial_layout; model_desc.subresource_count() as usize];
    let created = guard
        .active
        .as_ref()
        .map_or(guard.frames + 1, |active| active.frame);
    guard.records.push(md::Record::Resource {
        id: object,
        resource: model_desc.clone(),
        created,
    });
    if let Some(active) = guard.active.as_mut() {
        active.created.insert(id);
    }
    let stack = guard.capture_stack();
    if stack != 0 {
        guard.records.push(md::Record::ResourceStack {
            resource: object,
            stack,
        });
    }
    if let Some(session) = binding {
        guard
            .records
            .push(md::Record::ProtectedObject { object, session });
    }
    if protected {
        guard.records.push(md::Record::Warning(format!(
            "Direct3D 12 protected resource {} content is not captured; replay recreates it without initial contents",
            id
        )));
    }
    if model_desc.flags
        & (D3D12_RESOURCE_FLAG_VIDEO_DECODE_REFERENCE_ONLY.0
            | D3D12_RESOURCE_FLAG_VIDEO_ENCODE_REFERENCE_ONLY.0) as u32
        != 0
    {
        guard.records.push(md::Record::Warning(format!(
            "Direct3D 12 video reference-only resource {} content is not captured; replay recreates it by replaying video commands from earlier captured frames",
            id
        )));
    }
    if model_desc.is_buffer() {
        guard.records.push(md::Record::BufferAddress {
            resource: object,
            address: gpu_base,
        });
    }
    unsafe { raw_add_ref(raw) };
    let owned = unsafe { ID3D12Resource::from_raw(raw) };
    let buffer_range = match &model_desc.kind {
        md::ResourceKind::Buffer { size } => Some((gpu_base, *size)),
        md::ResourceKind::Texture(_) => None,
    };
    let (tile_mapping, texture_tiling) = if model_desc.placement == md::ResourcePlacement::Reserved
    {
        match model_desc.kind {
            md::ResourceKind::Buffer { size } => (
                Some(TileMapping::new(
                    usize::try_from(size.div_ceil(BUFFER_TILE_BYTES)).unwrap_or(0),
                )),
                None,
            ),
            md::ResourceKind::Texture(_) => {
                let tiling = match query_texture_tile_layout_raw(
                    device_inner as *mut c_void,
                    raw,
                    &model_desc,
                ) {
                    Ok(tiling) => tiling,
                    Err(message) => abort_capture(&message),
                };
                (
                    Some(TileMapping::new(tiling.total_tiles as usize)),
                    Some(tiling),
                )
            }
        }
    } else {
        (None, None)
    };
    guard.resources.insert(
        id,
        LiveResource {
            id: object,
            desc: model_desc.clone(),
            inner: raw as usize,
            device_inner,
            gpu_base,
            states: states.clone(),
            layouts: layouts.clone(),
            resident,
            protected,
            mapped: BTreeMap::new(),
            tile_mapping,
            texture_tiling,
            _owned: owned,
        },
    );
    if let Some((base, size)) = buffer_range {
        guard.insert_gpu_buffer(id, base, size);
    }
    if let Some(active) = guard.active.as_mut() {
        active.states.insert(id, states.clone());
        active.layouts.insert(id, layouts.clone());
        unsafe { raw_add_ref(raw) };
        let owned = unsafe { ID3D12Resource::from_raw(raw) };
        active.live.push(LiveSnapshot {
            id,
            inner: raw as usize,
            desc: model_desc,
            device_inner,
            states,
            layouts,
            protected,
            _owned: owned,
        });
    }
    let wrapped = unsafe { wrap_resource_handle(raw, id) };
    (id, wrapped)
}

fn standard_swizzle_layout_of(
    desc: &md::ResourceDesc,
    subresource: u32,
) -> Result<Option<StandardSwizzle>, String> {
    crate::standard_swizzle::resource_layout_12(desc, subresource)
}

fn standard_swizzle_canonical(layout: StandardSwizzle, pointer: usize) -> Result<Vec<u8>, String> {
    if pointer == 0 {
        return Err("standard swizzle mapping has a null pointer".to_owned());
    }
    let swizzled = usize::try_from(layout.swizzled_bytes())
        .map_err(|_| "standard swizzle mapping size exceeds this host".to_owned())?;
    let bytes = unsafe { std::slice::from_raw_parts(pointer as *const u8, swizzled) };
    layout.unswizzle(bytes)
}

unsafe fn capture_write_to_subresource_data(
    desc: &md::ResourceDesc,
    subresource: u32,
    bounds: Option<&md::Box3D>,
    source: *const c_void,
    row_pitch: u32,
    depth_pitch: u32,
) -> Result<Option<crate::subresource::CapturedWrite>, String> {
    crate::subresource::capture_write(desc, subresource, bounds, source, row_pitch, depth_pitch)
}

fn record_mapped_texture_changes(
    state: &mut State,
    resource_id: u32,
    subresource: u32,
    frame: u32,
) {
    let Some((pointer, layout)) = state
        .resources
        .get(&resource_id)
        .and_then(|resource| resource.mapped.get(&subresource))
        .and_then(|mapped| {
            mapped
                .standard_swizzle
                .map(|layout| (mapped.pointer, layout))
        })
    else {
        return;
    };
    if pointer == 0 {
        return;
    }
    let current = match standard_swizzle_canonical(layout, pointer) {
        Ok(current) => current,
        Err(message) => {
            abort_capture(&message);
        }
    };
    let previous = state
        .resources
        .get(&resource_id)
        .and_then(|resource| resource.mapped.get(&subresource))
        .and_then(|mapped| mapped.shadow.clone());
    if previous.as_deref() == Some(current.as_slice()) {
        return;
    }
    if let Some(resource) = state.resources.get_mut(&resource_id)
        && let Some(mapped) = resource.mapped.get_mut(&subresource)
    {
        mapped.shadow = Some(current.clone());
    }
    if previous.is_none() {
        return;
    }
    mark_active_write(state, resource_id);
    state.records.push(md::Record::Submission {
        frame,
        submission: md::Submission::HostTextureWrite {
            resource: ObjectId::from_raw(resource_id),
            subresource,
            destination_box: None,
            row_pitch: layout.row_bytes(),
            depth_pitch: layout.depth_pitch(),
            data: current,
        },
    });
}

fn sync_mapped_changes(
    state: &mut State,
    resource_id: u32,
    subresource: u32,
    begin: usize,
    end: usize,
) -> Vec<(u64, Vec<u8>)> {
    let Some(resource) = state.resources.get_mut(&resource_id) else {
        return Vec::new();
    };
    let Some(mapped) = resource.mapped.get_mut(&subresource) else {
        return Vec::new();
    };
    let Some(shadow) = mapped.shadow.as_mut() else {
        return Vec::new();
    };
    let size = shadow.len();
    let begin = begin.min(size);
    let end = end.min(size);
    if end <= begin || mapped.pointer == 0 {
        return Vec::new();
    }
    let pointer = mapped.pointer as *const u8;
    let current = unsafe { std::slice::from_raw_parts(pointer.add(begin), end - begin) };
    let mut changes = write::collect_changes(&mut shadow[begin..end], current);
    for (offset, _) in &mut changes {
        *offset += begin as u64;
    }
    changes
}

fn sync_mapped_slice_changes(
    state: &mut State,
    resource_id: u32,
    subresource: u32,
    current: &[u8],
) -> Vec<(u64, Vec<u8>)> {
    let Some(resource) = state.resources.get_mut(&resource_id) else {
        return Vec::new();
    };
    let Some(mapped) = resource.mapped.get_mut(&subresource) else {
        return Vec::new();
    };
    let Some(shadow) = mapped.shadow.as_mut() else {
        return Vec::new();
    };
    write::collect_changes(shadow, current)
}

fn record_mapped_changes(
    state: &mut State,
    resource_id: u32,
    subresource: u32,
    begin: usize,
    end: usize,
) {
    let Some(frame) = state.active.as_ref().map(|active| active.frame) else {
        return;
    };
    if state
        .active
        .as_ref()
        .is_some_and(|active| active.content_skipped.contains(&resource_id))
    {
        return;
    }
    if state
        .resources
        .get(&resource_id)
        .and_then(|resource| resource.desc.buffer_size())
        .is_some_and(|size| size > MAX_RESOURCE_CONTENT_BYTES)
    {
        if let Some(active) = state.active.as_mut() {
            active.content_skipped.insert(resource_id);
        }
        return;
    }
    let created_unsynced = state.active.as_ref().is_some_and(|active| {
        active.created.contains(&resource_id) && !active.mapped_synced.contains(&resource_id)
    });
    if created_unsynced {
        let Some((pointer, size)) = state
            .resources
            .get(&resource_id)
            .and_then(|resource| resource.mapped.get(&subresource))
            .and_then(|mapped| {
                let size = mapped.shadow.as_ref().map(Vec::len)?;
                (mapped.pointer != 0).then_some((mapped.pointer, size))
            })
        else {
            return;
        };
        let current = unsafe { std::slice::from_raw_parts(pointer as *const u8, size) }.to_vec();
        if let Some(active) = state.active.as_mut() {
            active.mapped_synced.insert(resource_id);
        }
        if let Some(resource) = state.resources.get_mut(&resource_id)
            && let Some(mapped) = resource.mapped.get_mut(&subresource)
        {
            mapped.shadow = Some(current.clone());
        }
        mark_active_write(state, resource_id);
        state.records.push(md::Record::Submission {
            frame,
            submission: md::Submission::HostWrite {
                resource: ObjectId::from_raw(resource_id),
                offset: 0,
                data: current,
            },
        });
        return;
    }
    let changes = sync_mapped_changes(state, resource_id, subresource, begin, end);
    let resource = ObjectId::from_raw(resource_id);
    if !changes.is_empty() {
        mark_active_write(state, resource_id);
    }
    for (offset, data) in changes {
        state.records.push(md::Record::Submission {
            frame,
            submission: md::Submission::HostWrite {
                resource,
                offset,
                data,
            },
        });
    }
}

fn flush_mapped_buffers(state: &mut State, referenced: Option<&BTreeSet<ObjectId>>) {
    let Some(frame) = state.active.as_ref().map(|active| active.frame) else {
        return;
    };
    let ids: Vec<u32> = state
        .resources
        .iter()
        .filter(|(id, resource)| {
            !resource.mapped.is_empty()
                && referenced.is_none_or(|set| set.contains(&ObjectId::from_raw(**id)))
        })
        .map(|(id, _)| *id)
        .collect();
    let mut accepted = Vec::new();
    let mut skipped_now = Vec::new();
    let mut used = state
        .active
        .as_ref()
        .map_or(0, |active| active.snapshot_bytes);
    let mut small = state
        .active
        .as_ref()
        .map_or(0, |active| active.small_snapshot_bytes);
    for &id in &ids {
        let Some(resource) = state.resources.get(&id) else {
            continue;
        };
        let (skipped, tracked) = state.active.as_ref().map_or((false, false), |active| {
            (
                active.content_skipped.contains(&id),
                active.mapped_synced.contains(&id)
                    || active.start.contains_key(&id)
                    || active.start_reused.contains_key(&id)
                    || active.start_pending.contains(&id),
            )
        });
        if skipped {
            continue;
        }
        if !tracked {
            let size = estimated_resource_size(&resource.desc);
            if !snapshot_budget(used, small, size) {
                skipped_now.push(id);
                continue;
            }
            snapshot_charge(&mut used, &mut small, size);
        }
        accepted.push(id);
    }
    if let Some(active) = state.active.as_mut() {
        active.snapshot_bytes = used;
        active.small_snapshot_bytes = small;
        active.content_skipped.extend(skipped_now);
    }
    for id in accepted {
        let Some(resource) = state.resources.get(&id) else {
            continue;
        };
        if resource.desc.is_buffer() {
            let Some(mapped) = resource.mapped.get(&0) else {
                continue;
            };
            if mapped.pointer == 0 {
                continue;
            }
            let size = usize::try_from(resource.desc.buffer_size().unwrap_or(0))
                .expect("captured Direct3D 12 buffer size fits the host");
            let pointer = mapped.pointer;
            let current =
                unsafe { std::slice::from_raw_parts(pointer as *const u8, size) }.to_vec();
            let synced = state
                .active
                .as_ref()
                .is_some_and(|active| active.mapped_synced.contains(&id));
            if !synced {
                let created = state
                    .active
                    .as_ref()
                    .is_some_and(|active| active.created.contains(&id));
                if created {
                    if let Some(active) = state.active.as_mut() {
                        active.mapped_synced.insert(id);
                    }
                    if let Some(resource) = state.resources.get_mut(&id)
                        && let Some(mapped) = resource.mapped.get_mut(&0)
                    {
                        mapped.shadow = Some(current.clone());
                    }
                    mark_active_write(state, id);
                    state.records.push(md::Record::Submission {
                        frame,
                        submission: md::Submission::HostWrite {
                            resource: ObjectId::from_raw(id),
                            offset: 0,
                            data: current,
                        },
                    });
                    continue;
                }
                let has_start = state
                    .active
                    .as_ref()
                    .is_some_and(|active| active.start.contains_key(&id));
                if !has_start && let Some(active) = state.active.as_mut() {
                    active.start.insert(id, current.clone());
                }
                if let Some(active) = state.active.as_mut() {
                    active.mapped_synced.insert(id);
                }
                if let Some(resource) = state.resources.get_mut(&id)
                    && let Some(mapped) = resource.mapped.get_mut(&0)
                {
                    mapped.shadow = Some(current);
                }
                continue;
            }
            let changes = sync_mapped_slice_changes(state, id, 0, &current);
            if !changes.is_empty() {
                mark_active_write(state, id);
            }
            let resource_id = ObjectId::from_raw(id);
            for (offset, data) in changes {
                state.records.push(md::Record::Submission {
                    frame,
                    submission: md::Submission::HostWrite {
                        resource: resource_id,
                        offset,
                        data,
                    },
                });
            }
            continue;
        }
        let subresources: Vec<u32> = resource.mapped.keys().copied().collect();
        for subresource in subresources {
            let Some((pointer, swizzle, shadow_len)) =
                state.resources.get(&id).and_then(|resource| {
                    resource.mapped.get(&subresource).map(|mapped| {
                        (
                            mapped.pointer,
                            mapped.standard_swizzle,
                            mapped.shadow.as_ref().map(Vec::len),
                        )
                    })
                })
            else {
                continue;
            };
            if pointer == 0 {
                continue;
            }
            if let Some(layout) = swizzle {
                if shadow_len.is_none() {
                    let canonical = match standard_swizzle_canonical(layout, pointer) {
                        Ok(canonical) => canonical,
                        Err(message) => abort_capture(&message),
                    };
                    if let Some(resource) = state.resources.get_mut(&id)
                        && let Some(mapped) = resource.mapped.get_mut(&subresource)
                    {
                        mapped.shadow = Some(canonical);
                    }
                    continue;
                }
                record_mapped_texture_changes(state, id, subresource, frame);
            }
        }
    }
}

unsafe fn wrap_resource_handle(raw: *mut c_void, id: u32) -> *mut c_void {
    let slots = agility::RESOURCE_SLOTS;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    table[std::mem::offset_of!(ID3D12Resource_Vtbl, Map) / 8] = resource_map as *const () as usize;
    table[std::mem::offset_of!(ID3D12Resource_Vtbl, Unmap) / 8] =
        resource_unmap as *const () as usize;
    table[std::mem::offset_of!(ID3D12Resource_Vtbl, WriteToSubresource) / 8] =
        resource_write_to_subresource as *const () as usize;
    set_common(&mut table);
    unsafe { wrap_object(raw, Kind::Resource, id, table) }
}

unsafe extern "system" fn resource_map(
    this: *mut c_void,
    subresource: u32,
    read_range: *const D3D12_RANGE,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Resource_Vtbl) };
    {
        let mut guard = state();
        if !guard.finished {
            let already = guard
                .resources
                .get(&wrapper.object_id)
                .is_some_and(|resource| resource.mapped.contains_key(&subresource));
            if !already
                && let Err(message) = ensure_start_resources(
                    &mut guard,
                    &BTreeSet::from([ObjectId::from_raw(wrapper.object_id)]),
                )
            {
                drop(guard);
                abort_capture(&message);
            }
        }
    }
    let result = unsafe { (vtable.Map)(wrapper.inner, subresource, read_range, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let pointer = unsafe { *output };
    if pointer.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let Some(desc) = guard
        .resources
        .get(&wrapper.object_id)
        .map(|resource| resource.desc.clone())
    else {
        return result;
    };
    let active = guard.active.is_some();
    if desc.is_buffer() {
        if subresource != 0 {
            return result;
        }
        let size = usize::try_from(desc.buffer_size().unwrap_or(0))
            .expect("captured Direct3D 12 buffer size fits the host");
        if active && let Some(active_frame) = guard.active.as_mut() {
            active_frame
                .queries
                .capture_map(wrapper.object_id, pointer as usize, size);
        }
        let Some(resource) = guard.resources.get_mut(&wrapper.object_id) else {
            return result;
        };
        if let Some(mapped) = resource.mapped.get_mut(&0) {
            if mapped.standard_swizzle.is_some() {
                drop(guard);
                abort_capture("Direct3D 12 mapped a buffer after a texture subresource mapping");
            }
            mapped.pointer = pointer as usize;
            mapped.maps += 1;
            if active && mapped.shadow.is_none() {
                mapped.shadow = Some(
                    unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size) }.to_vec(),
                );
            }
            return result;
        }
        let shadow = active
            .then(|| unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size) }.to_vec());
        resource.mapped.insert(
            0,
            MappedSubresource {
                pointer: pointer as usize,
                shadow,
                maps: 1,
                standard_swizzle: None,
            },
        );
        return result;
    }
    let layout = match standard_swizzle_layout_of(&desc, subresource) {
        Ok(Some(layout)) => layout,
        Ok(None) => return result,
        Err(message) => {
            if guard
                .fault_keys
                .insert(("standard swizzle texture mapping".to_owned(), 0))
            {
                guard.records.push(md::Record::Warning(format!(
                    "a Direct3D 12 standard swizzle texture subresource could not be mapped through its CPU layout: {message}; writes made through the mapping between frame boundaries are not recorded"
                )));
            }
            return result;
        }
    };
    let canonical = if active {
        match standard_swizzle_canonical(layout, pointer as usize) {
            Ok(canonical) => Some(canonical),
            Err(message) => {
                drop(guard);
                abort_capture(&message);
            }
        }
    } else {
        None
    };
    let Some(resource) = guard.resources.get_mut(&wrapper.object_id) else {
        return result;
    };
    if let Some(mapped) = resource.mapped.get_mut(&subresource) {
        if mapped.standard_swizzle != Some(layout) {
            drop(guard);
            abort_capture("Direct3D 12 mapped one texture subresource with two layouts");
        }
        mapped.pointer = pointer as usize;
        mapped.maps += 1;
        if canonical.is_some() && mapped.shadow.is_none() {
            mapped.shadow = canonical;
        }
        return result;
    }
    resource.mapped.insert(
        subresource,
        MappedSubresource {
            pointer: pointer as usize,
            shadow: canonical,
            maps: 1,
            standard_swizzle: Some(layout),
        },
    );
    result
}

unsafe extern "system" fn resource_unmap(
    this: *mut c_void,
    subresource: u32,
    written_range: *const D3D12_RANGE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    {
        let mut guard = state();
        if !guard.finished {
            let frame = guard.active.as_ref().map(|active| active.frame);
            let mapped = guard
                .resources
                .get(&wrapper.object_id)
                .filter(|resource| resource.mapped.contains_key(&subresource))
                .and_then(|resource| {
                    resource.mapped.get(&subresource).map(|mapped| {
                        (
                            mapped.standard_swizzle,
                            mapped.shadow.as_ref().map(Vec::len),
                            resource.desc.buffer_size().unwrap_or(0) as usize,
                        )
                    })
                });
            if let Some((swizzle, shadow_len, buffer_size)) = mapped {
                if frame.is_none() {
                    crate::engine::com::bump_content_generation(
                        &mut guard.content_generations,
                        wrapper.object_id,
                    );
                }
                if let Some(frame) = frame {
                    if swizzle.is_some() {
                        record_mapped_texture_changes(
                            &mut guard,
                            wrapper.object_id,
                            subresource,
                            frame,
                        );
                    } else if let Some(size) = shadow_len.or(Some(buffer_size)) {
                        let (begin, end) = if written_range.is_null() {
                            (0, size)
                        } else {
                            let range = unsafe { *written_range };
                            if range.End <= range.Begin {
                                (0, 0)
                            } else {
                                (range.Begin.min(size), range.End.min(size))
                            }
                        };
                        if end > begin {
                            record_mapped_changes(
                                &mut guard,
                                wrapper.object_id,
                                subresource,
                                begin,
                                end,
                            );
                        }
                    }
                }
                if let Some(resource) = guard.resources.get_mut(&wrapper.object_id) {
                    let remove = if let Some(mapped) = resource.mapped.get_mut(&subresource) {
                        mapped.maps = mapped.maps.saturating_sub(1);
                        mapped.maps == 0
                    } else {
                        false
                    };
                    if remove {
                        resource.mapped.remove(&subresource);
                    }
                }
            }
        }
    }
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Resource_Vtbl) };
    unsafe { (vtable.Unmap)(wrapper.inner, subresource, written_range) };
}

unsafe extern "system" fn resource_write_to_subresource(
    this: *mut c_void,
    subresource: u32,
    destination_box: *const D3D12_BOX,
    source_data: *const c_void,
    row_pitch: u32,
    depth_pitch: u32,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Resource_Vtbl) };
    {
        let mut guard = state();
        if !guard.finished
            && let Err(message) = ensure_start_resources(
                &mut guard,
                &BTreeSet::from([ObjectId::from_raw(wrapper.object_id)]),
            )
        {
            drop(guard);
            abort_capture(&message);
        }
    }
    let result = unsafe {
        (vtable.WriteToSubresource)(
            wrapper.inner,
            subresource,
            destination_box,
            source_data,
            row_pitch,
            depth_pitch,
        )
    };
    if result.0 < 0 {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    crate::engine::com::bump_content_generation(&mut guard.content_generations, wrapper.object_id);
    let Some(frame) = guard.active.as_ref().map(|active| active.frame) else {
        return result;
    };
    let Some(desc) = guard
        .resources
        .get(&wrapper.object_id)
        .map(|resource| resource.desc.clone())
    else {
        return result;
    };
    let bounds = if destination_box.is_null() {
        None
    } else {
        let value = unsafe { &*destination_box };
        Some(md::Box3D {
            left: value.left,
            top: value.top,
            front: value.front,
            right: value.right,
            bottom: value.bottom,
            back: value.back,
        })
    };
    let captured = match unsafe {
        capture_write_to_subresource_data(
            &desc,
            subresource,
            bounds.as_ref(),
            source_data,
            row_pitch,
            depth_pitch,
        )
    } {
        Ok(Some(captured)) => captured,
        Ok(None) => return result,
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    };
    let shadow_update = guard
        .resources
        .get_mut(&wrapper.object_id)
        .and_then(|resource| resource.mapped.get_mut(&subresource))
        .and_then(|mapped| mapped.shadow.as_mut())
        .map(|shadow| {
            crate::subresource::mapped_swizzle_region(
                &desc,
                subresource,
                captured.bounds.as_ref(),
                &captured.data,
                shadow,
            )
        });
    if let Some(Err(message)) = shadow_update {
        drop(guard);
        abort_capture(&message);
    }
    guard.records.push(md::Record::Submission {
        frame,
        submission: md::Submission::HostTextureWrite {
            resource: ObjectId::from_raw(wrapper.object_id),
            subresource,
            destination_box: captured.bounds,
            row_pitch: captured.row_pitch,
            depth_pitch: captured.depth_pitch,
            data: captured.data,
        },
    });
    mark_active_write(&mut guard, wrapper.object_id);
    result
}

unsafe extern "system" fn device_create_heap(
    this: *mut c_void,
    desc: *const D3D12_HEAP_DESC,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe { (vtable.CreateHeap)(wrapper.inner, desc, riid, output) };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe {
            wrap_passthrough(raw, Kind::Heap, std::mem::size_of::<ID3D12Heap_Vtbl>() / 8)
        };
        unsafe { *output = wrapped };
        return result;
    }
    let model_desc = resource::heap_desc_from_windows(unsafe { &*desc });
    let id = guard.next_id;
    guard.next_id += 1;
    let object = ObjectId::from_raw(id);
    guard.records.push(md::Record::Heap {
        id: object,
        heap: model_desc,
    });
    guard.heaps.insert(
        id,
        LiveHeap {
            inner: raw as usize,
            desc: model_desc,
            protected_session: None,
        },
    );
    let slots = std::mem::size_of::<ID3D12Heap_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    drop(guard);
    let wrapped = unsafe { wrap_object(raw, Kind::Heap, id, table) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_placed_resource(
    this: *mut c_void,
    heap: *mut c_void,
    offset: u64,
    desc: *const D3D12_RESOURCE_DESC,
    initial_state: D3D12_RESOURCE_STATES,
    clear: *const D3D12_CLEAR_VALUE,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    if state().finished {
        let heap_inner = unwrap_object_pointer(heap);
        let vtable = unsafe { device_vtable(wrapper.inner) };
        return unsafe {
            (vtable.CreatePlacedResource)(
                wrapper.inner,
                heap_inner,
                offset,
                desc,
                initial_state,
                clear,
                riid,
                output,
            )
        };
    }
    let (heap_id, heap_inner) = unsafe { resolve_memory_heap(heap) };
    let Some(heap_id) = heap_id else {
        abort_capture("Direct3D 12 CreatePlacedResource received a null heap");
    };
    let heap_info = {
        let guard = state();
        guard
            .heaps
            .get(&heap_id.raw())
            .map(|entry| (entry.desc, entry.protected_session.is_some()))
            .ok_or_else(|| "Direct3D 12 CreatePlacedResource referenced an unknown heap".to_owned())
    };
    let (heap_desc, protected) = match heap_info {
        Ok(desc) => desc,
        Err(message) => abort_capture(&message),
    };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe {
        (vtable.CreatePlacedResource)(
            wrapper.inner,
            heap_inner,
            offset,
            desc,
            initial_state,
            clear,
            riid,
            output,
        )
    };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe { wrap_resource_handle(raw, 0) };
        unsafe { *output = wrapped };
        return result;
    }
    let resource_layout = unsafe { (*desc).Layout.0 as u32 };
    if uncopyable_texture_layout(resource_layout) {
        let wrapped = unsafe { foreign_resource_creation(&mut guard, raw, resource_layout) };
        drop(guard);
        unsafe { *output = wrapped };
        return result;
    }
    let parsed = resource::resource_from_heap_placement(
        unsafe { &*desc },
        &heap_desc,
        D3D12_HEAP_FLAGS(0),
        initial_state,
        if clear.is_null() {
            None
        } else {
            Some(unsafe { &*clear })
        },
        md::ResourcePlacement::Placed {
            heap: heap_id,
            offset,
        },
    );
    let model_desc = match parsed {
        Ok(desc) => desc,
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    };
    let (_, wrapped) =
        unsafe { register_resource(&mut guard, raw, model_desc, false, protected, None) };
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_reserved_resource(
    this: *mut c_void,
    desc: *const D3D12_RESOURCE_DESC,
    initial_state: D3D12_RESOURCE_STATES,
    clear: *const D3D12_CLEAR_VALUE,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe {
        (vtable.CreateReservedResource)(wrapper.inner, desc, initial_state, clear, riid, output)
    };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe { wrap_resource_handle(raw, 0) };
        unsafe { *output = wrapped };
        return result;
    }
    let resource_layout = unsafe { (*desc).Layout.0 as u32 };
    if uncopyable_texture_layout(resource_layout) {
        let wrapped = unsafe { foreign_resource_creation(&mut guard, raw, resource_layout) };
        drop(guard);
        unsafe { *output = wrapped };
        return result;
    }
    let heap = md::HeapDesc {
        size: 0,
        heap_type: 1,
        cpu_page_property: D3D12_CPU_PAGE_PROPERTY_UNKNOWN.0 as u32,
        memory_pool: D3D12_MEMORY_POOL_UNKNOWN.0 as u32,
        creation_node_mask: 1,
        visible_node_mask: 1,
        alignment: 0,
        flags: 0,
    };
    let parsed = resource::resource_from_heap_placement(
        unsafe { &*desc },
        &heap,
        D3D12_HEAP_FLAGS(0),
        initial_state,
        if clear.is_null() {
            None
        } else {
            Some(unsafe { &*clear })
        },
        md::ResourcePlacement::Reserved,
    );
    let model_desc = match parsed {
        Ok(desc) => desc,
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    };
    let (_, wrapped) =
        unsafe { register_resource(&mut guard, raw, model_desc, false, false, None) };
    drop(guard);
    unsafe { *output = wrapped };
    result
}

fn uncopyable_texture_layout(layout: u32) -> bool {
    !matches!(layout, 0..=4)
}

unsafe fn foreign_resource_creation(
    guard: &mut State,
    raw: *mut c_void,
    layout: u32,
) -> *mut c_void {
    let key = ("texture layout passthrough".to_owned(), layout as i32);
    if guard.fault_keys.insert(key) {
        guard.records.push(md::Record::Warning(format!(
            "a Direct3D 12 texture created with layout {layout} is not registered nor read back; the foreign resource is passed through unrecorded"
        )));
    }
    unsafe { wrap_resource_handle(raw, 0) }
}

unsafe fn finish_committed_resource(
    guard: &mut State,
    raw: *mut c_void,
    desc: &D3D12_RESOURCE_DESC,
    heap_properties: &D3D12_HEAP_PROPERTIES,
    heap_flags: D3D12_HEAP_FLAGS,
    initial_state: D3D12_RESOURCE_STATES,
    clear: Option<&D3D12_CLEAR_VALUE>,
    protected_session: Option<ObjectId>,
) -> *mut c_void {
    if uncopyable_texture_layout(desc.Layout.0 as u32) {
        return unsafe { foreign_resource_creation(guard, raw, desc.Layout.0 as u32) };
    }
    let model_desc = match resource::resource_from_windows(
        desc,
        heap_properties,
        heap_flags,
        initial_state,
        clear,
        md::ResourcePlacement::Committed,
    ) {
        Ok(desc) => desc,
        Err(message) => abort_capture(&message),
    };
    let (_, wrapped) = unsafe {
        register_resource(
            guard,
            raw,
            model_desc,
            false,
            protected_session.is_some(),
            protected_session,
        )
    };
    wrapped
}

unsafe fn finish_committed_resource1(
    guard: &mut State,
    raw: *mut c_void,
    desc: &D3D12_RESOURCE_DESC1,
    heap_properties: &D3D12_HEAP_PROPERTIES,
    heap_flags: D3D12_HEAP_FLAGS,
    initial_state: D3D12_RESOURCE_STATES,
    clear: Option<&D3D12_CLEAR_VALUE>,
    protected_session: Option<ObjectId>,
) -> *mut c_void {
    if uncopyable_texture_layout(desc.Layout.0 as u32) {
        return unsafe { foreign_resource_creation(guard, raw, desc.Layout.0 as u32) };
    }
    let model_desc = match resource::resource_from_windows1(
        desc,
        heap_properties,
        heap_flags,
        initial_state,
        clear,
        md::ResourcePlacement::Committed,
    ) {
        Ok(desc) => desc,
        Err(message) => abort_capture(&message),
    };
    let (_, wrapped) = unsafe {
        register_resource(
            guard,
            raw,
            model_desc,
            false,
            protected_session.is_some(),
            protected_session,
        )
    };
    wrapped
}

unsafe fn finish_placed_resource1(
    guard: &mut State,
    raw: *mut c_void,
    desc: &D3D12_RESOURCE_DESC1,
    heap_id: ObjectId,
    offset: u64,
    initial_state: D3D12_RESOURCE_STATES,
    clear: Option<&D3D12_CLEAR_VALUE>,
) -> *mut c_void {
    let Some(heap_desc) = guard.heaps.get(&heap_id.raw()).map(|entry| entry.desc) else {
        abort_capture("Direct3D 12 CreatePlacedResource1 referenced an unknown heap");
    };
    let protected = guard
        .heaps
        .get(&heap_id.raw())
        .is_some_and(|entry| entry.protected_session.is_some());
    if uncopyable_texture_layout(desc.Layout.0 as u32) {
        return unsafe { foreign_resource_creation(guard, raw, desc.Layout.0 as u32) };
    }
    let model_desc = match resource::resource_from_heap_placement1(
        desc,
        &heap_desc,
        D3D12_HEAP_FLAGS(0),
        initial_state,
        clear,
        md::ResourcePlacement::Placed {
            heap: heap_id,
            offset,
        },
    ) {
        Ok(desc) => desc,
        Err(message) => abort_capture(&message),
    };
    let (_, wrapped) = unsafe { register_resource(guard, raw, model_desc, false, protected, None) };
    wrapped
}

unsafe fn finish_reserved_resource(
    guard: &mut State,
    raw: *mut c_void,
    desc: &D3D12_RESOURCE_DESC,
    initial_state: D3D12_RESOURCE_STATES,
    clear: Option<&D3D12_CLEAR_VALUE>,
    protected_session: Option<ObjectId>,
) -> *mut c_void {
    if uncopyable_texture_layout(desc.Layout.0 as u32) {
        return unsafe { foreign_resource_creation(guard, raw, desc.Layout.0 as u32) };
    }
    let heap = md::HeapDesc {
        size: 0,
        heap_type: 1,
        cpu_page_property: D3D12_CPU_PAGE_PROPERTY_UNKNOWN.0 as u32,
        memory_pool: D3D12_MEMORY_POOL_UNKNOWN.0 as u32,
        creation_node_mask: 1,
        visible_node_mask: 1,
        alignment: 0,
        flags: 0,
    };
    let model_desc = match resource::resource_from_heap_placement(
        desc,
        &heap,
        D3D12_HEAP_FLAGS(0),
        initial_state,
        clear,
        md::ResourcePlacement::Reserved,
    ) {
        Ok(desc) => desc,
        Err(message) => abort_capture(&message),
    };
    let (_, wrapped) = unsafe {
        register_resource(
            guard,
            raw,
            model_desc,
            false,
            protected_session.is_some(),
            protected_session,
        )
    };
    wrapped
}

unsafe fn finish_heap(
    guard: &mut State,
    raw: *mut c_void,
    desc: &D3D12_HEAP_DESC,
    protected_session: Option<ObjectId>,
) -> *mut c_void {
    let model_desc = resource::heap_desc_from_windows(desc);
    let id = guard.next_id;
    guard.next_id += 1;
    let object = ObjectId::from_raw(id);
    guard.records.push(md::Record::Heap {
        id: object,
        heap: model_desc,
    });
    if let Some(session) = protected_session {
        guard
            .records
            .push(md::Record::ProtectedObject { object, session });
        guard.records.push(md::Record::Warning(format!(
            "Direct3D 12 protected heap {} content is not captured; replay recreates it without initial contents",
            id
        )));
    }
    guard.heaps.insert(
        id,
        LiveHeap {
            inner: raw as usize,
            desc: model_desc,
            protected_session,
        },
    );
    let slots = std::mem::size_of::<ID3D12Heap_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    unsafe { wrap_object(raw, Kind::Heap, id, table) }
}

unsafe fn wrap_protected_session(raw: *mut c_void, id: u32) -> *mut c_void {
    let slots = std::mem::size_of::<ID3D12ProtectedResourceSession1_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    unsafe { wrap_object(raw, Kind::ProtectedSession, id, table) }
}

unsafe extern "system" fn device_create_protected_resource_session(
    this: *mut c_void,
    desc: *const D3D12_PROTECTED_RESOURCE_SESSION_DESC,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device4_Vtbl) };
    let result =
        unsafe { (vtable.CreateProtectedResourceSession)(wrapper.inner, desc, riid, output) };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let source = unsafe { &*desc };
    let model_desc = md::ProtectedSessionDesc {
        node_mask: source.NodeMask,
        flags: source.Flags.0 as u32,
        protection_type: None,
    };
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe { wrap_passthrough(raw, Kind::ProtectedSession, 16) };
        unsafe { *output = wrapped };
        return result;
    }
    let id = guard.next_id;
    guard.next_id += 1;
    guard.records.push(md::Record::ProtectedSession {
        id: ObjectId::from_raw(id),
        session: model_desc,
    });
    drop(guard);
    let wrapped = unsafe { wrap_protected_session(raw, id) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_protected_resource_session1(
    this: *mut c_void,
    desc: *const D3D12_PROTECTED_RESOURCE_SESSION_DESC1,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device7_Vtbl) };
    let result =
        unsafe { (vtable.CreateProtectedResourceSession1)(wrapper.inner, desc, riid, output) };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let source = unsafe { &*desc };
    let model_desc = md::ProtectedSessionDesc {
        node_mask: source.NodeMask,
        flags: source.Flags.0 as u32,
        protection_type: Some(source.ProtectionType.to_u128()),
    };
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe { wrap_passthrough(raw, Kind::ProtectedSession, 16) };
        unsafe { *output = wrapped };
        return result;
    }
    let id = guard.next_id;
    guard.next_id += 1;
    guard.records.push(md::Record::ProtectedSession {
        id: ObjectId::from_raw(id),
        session: model_desc,
    });
    drop(guard);
    let wrapped = unsafe { wrap_protected_session(raw, id) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_committed_resource1(
    this: *mut c_void,
    heap_properties: *const D3D12_HEAP_PROPERTIES,
    heap_flags: D3D12_HEAP_FLAGS,
    desc: *const D3D12_RESOURCE_DESC,
    initial_state: D3D12_RESOURCE_STATES,
    clear: *const D3D12_CLEAR_VALUE,
    protected_session: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (protected_session_id, protected_session_inner) =
        unsafe { resolve_protected_session(protected_session) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device4_Vtbl) };
    let result = unsafe {
        (vtable.CreateCommittedResource1)(
            wrapper.inner,
            heap_properties,
            heap_flags,
            desc,
            initial_state,
            clear,
            protected_session_inner,
            riid,
            output,
        )
    };
    if result.0 < 0 || output.is_null() || heap_properties.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe { wrap_resource_handle(raw, 0) };
        unsafe { *output = wrapped };
        return result;
    }
    let wrapped = unsafe {
        finish_committed_resource(
            &mut guard,
            raw,
            &*desc,
            &*heap_properties,
            heap_flags,
            initial_state,
            if clear.is_null() { None } else { Some(&*clear) },
            protected_session_id,
        )
    };
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_committed_resource2(
    this: *mut c_void,
    heap_properties: *const D3D12_HEAP_PROPERTIES,
    heap_flags: D3D12_HEAP_FLAGS,
    desc: *const D3D12_RESOURCE_DESC1,
    initial_state: D3D12_RESOURCE_STATES,
    clear: *const D3D12_CLEAR_VALUE,
    protected_session: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (protected_session_id, protected_session_inner) =
        unsafe { resolve_protected_session(protected_session) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device8_Vtbl) };
    let result = unsafe {
        (vtable.CreateCommittedResource2)(
            wrapper.inner,
            heap_properties,
            heap_flags,
            desc,
            initial_state,
            clear,
            protected_session_inner,
            riid,
            output,
        )
    };
    if result.0 < 0 || output.is_null() || heap_properties.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe { wrap_resource_handle(raw, 0) };
        unsafe { *output = wrapped };
        return result;
    }
    let wrapped = unsafe {
        finish_committed_resource1(
            &mut guard,
            raw,
            &*desc,
            &*heap_properties,
            heap_flags,
            initial_state,
            if clear.is_null() { None } else { Some(&*clear) },
            protected_session_id,
        )
    };
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_placed_resource1(
    this: *mut c_void,
    heap: *mut c_void,
    offset: u64,
    desc: *const D3D12_RESOURCE_DESC1,
    initial_state: D3D12_RESOURCE_STATES,
    clear: *const D3D12_CLEAR_VALUE,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    if state().finished {
        let heap_inner = unwrap_object_pointer(heap);
        let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device8_Vtbl) };
        return unsafe {
            (vtable.CreatePlacedResource1)(
                wrapper.inner,
                heap_inner,
                offset,
                desc,
                initial_state,
                clear,
                riid,
                output,
            )
        };
    }
    let (heap_id, heap_inner) = unsafe { resolve_memory_heap(heap) };
    let Some(heap_id) = heap_id else {
        abort_capture("Direct3D 12 CreatePlacedResource1 received a null heap");
    };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device8_Vtbl) };
    let result = unsafe {
        (vtable.CreatePlacedResource1)(
            wrapper.inner,
            heap_inner,
            offset,
            desc,
            initial_state,
            clear,
            riid,
            output,
        )
    };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe { wrap_resource_handle(raw, 0) };
        unsafe { *output = wrapped };
        return result;
    }
    let wrapped = unsafe {
        finish_placed_resource1(
            &mut guard,
            raw,
            &*desc,
            heap_id,
            offset,
            initial_state,
            if clear.is_null() { None } else { Some(&*clear) },
        )
    };
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_reserved_resource1(
    this: *mut c_void,
    desc: *const D3D12_RESOURCE_DESC,
    initial_state: D3D12_RESOURCE_STATES,
    clear: *const D3D12_CLEAR_VALUE,
    protected_session: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (protected_session_id, protected_session_inner) =
        unsafe { resolve_protected_session(protected_session) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device4_Vtbl) };
    let result = unsafe {
        (vtable.CreateReservedResource1)(
            wrapper.inner,
            desc,
            initial_state,
            clear,
            protected_session_inner,
            riid,
            output,
        )
    };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe { wrap_resource_handle(raw, 0) };
        unsafe { *output = wrapped };
        return result;
    }
    let wrapped = unsafe {
        finish_reserved_resource(
            &mut guard,
            raw,
            &*desc,
            initial_state,
            if clear.is_null() { None } else { Some(&*clear) },
            protected_session_id,
        )
    };
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_heap1(
    this: *mut c_void,
    desc: *const D3D12_HEAP_DESC,
    protected_session: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (protected_session_id, protected_session_inner) =
        unsafe { resolve_protected_session(protected_session) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device4_Vtbl) };
    let result =
        unsafe { (vtable.CreateHeap1)(wrapper.inner, desc, protected_session_inner, riid, output) };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe {
            wrap_passthrough(raw, Kind::Heap, std::mem::size_of::<ID3D12Heap_Vtbl>() / 8)
        };
        unsafe { *output = wrapped };
        return result;
    }
    let wrapped = unsafe { finish_heap(&mut guard, raw, &*desc, protected_session_id) };
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_set_event_on_multiple_fence_completion(
    this: *mut c_void,
    fences: *const *mut c_void,
    values: *const u64,
    count: u32,
    flags: D3D12_MULTIPLE_FENCE_WAIT_FLAGS,
    event: HANDLE,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let mut pointers = Vec::with_capacity(count as usize);
    if count != 0 {
        if fences.is_null() {
            abort_capture("Direct3D 12 SetEventOnMultipleFenceCompletion received null fences");
        }
        let source = unsafe { std::slice::from_raw_parts(fences, count as usize) };
        for pointer in source {
            pointers.push(unwrap_object_pointer(*pointer));
        }
    }
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device1_Vtbl) };
    unsafe {
        (vtable.SetEventOnMultipleFenceCompletion)(
            wrapper.inner,
            pointers.as_ptr(),
            values,
            count,
            flags,
            event,
        )
    }
}

unsafe extern "system" fn device_set_residency_priority(
    this: *mut c_void,
    count: u32,
    objects: *const *mut c_void,
    priorities: *const D3D12_RESIDENCY_PRIORITY,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let pointers = unsafe { unwrap_pageables(count, objects) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device1_Vtbl) };
    unsafe {
        (vtable.SetResidencyPriority)(
            wrapper.inner,
            pointers.len() as u32,
            pointers.as_ptr(),
            priorities,
        )
    }
}

unsafe extern "system" fn device_enqueue_make_resident(
    this: *mut c_void,
    flags: D3D12_RESIDENCY_FLAGS,
    count: u32,
    objects: *const *mut c_void,
    fence: *mut c_void,
    fence_value: u64,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let pointers = unsafe { unwrap_pageables(count, objects) };
    let fence = unwrap_object_pointer(fence);
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12Device3_Vtbl) };
    unsafe {
        (vtable.EnqueueMakeResident)(
            wrapper.inner,
            flags,
            pointers.len() as u32,
            pointers.as_ptr(),
            fence,
            fence_value,
        )
    }
}

unsafe extern "system" fn device_create_query_heap(
    this: *mut c_void,
    desc: *const D3D12_QUERY_HEAP_DESC,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe { (vtable.CreateQueryHeap)(wrapper.inner, desc, riid, output) };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe {
            wrap_passthrough(
                raw,
                Kind::QueryHeap,
                std::mem::size_of::<ID3D12QueryHeap_Vtbl>() / 8,
            )
        };
        unsafe { *output = wrapped };
        return result;
    }
    let source = unsafe { &*desc };
    let model_desc = md::QueryHeapDesc {
        query_type: source.Type.0 as u32,
        count: source.Count,
        node_mask: source.NodeMask,
        flags: 0,
    };
    let id = guard.next_id;
    guard.next_id += 1;
    let object = ObjectId::from_raw(id);
    guard.records.push(md::Record::QueryHeap {
        id: object,
        heap: model_desc,
    });
    unsafe { raw_add_ref(raw) };
    let owned = unsafe { ID3D12QueryHeap::from_raw(raw) };
    guard.query_heaps.insert(
        id,
        LiveQueryHeap {
            id: object,
            desc: model_desc,
            heap: owned,
            device_inner: wrapper.inner as usize,
        },
    );
    let slots = std::mem::size_of::<ID3D12QueryHeap_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    drop(guard);
    let wrapped = unsafe { wrap_object(raw, Kind::QueryHeap, id, table) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_command_signature(
    this: *mut c_void,
    desc: *const D3D12_COMMAND_SIGNATURE_DESC,
    root_signature: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (root_id, root_inner) = unsafe { resolve_root_signature(root_signature) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result =
        unsafe { (vtable.CreateCommandSignature)(wrapper.inner, desc, root_inner, riid, output) };
    if result.0 < 0 || output.is_null() || desc.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe {
            wrap_passthrough(
                raw,
                Kind::CommandSignature,
                std::mem::size_of::<ID3D12CommandSignature_Vtbl>() / 8,
            )
        };
        unsafe { *output = wrapped };
        return result;
    }
    let parsed = signature::from_windows(
        unsafe { &*desc },
        &mut |pointer| {
            let (id, _) = unsafe { resolve_root_signature(pointer) };
            Ok(id)
        },
        root_signature,
    );
    let model = match parsed {
        Ok(model) => model,
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    };
    let _ = root_id;
    let id = guard.next_id;
    guard.next_id += 1;
    guard.command_signatures.insert(id, model.clone());
    guard.records.push(md::Record::CommandSignature {
        id: ObjectId::from_raw(id),
        signature: model,
    });
    let slots = std::mem::size_of::<ID3D12CommandSignature_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    drop(guard);
    let wrapped = unsafe { wrap_object(raw, Kind::CommandSignature, id, table) };
    unsafe { *output = wrapped };
    result
}

fn shader_cache_session_table() -> Vec<usize> {
    let slots = agility::SHADER_CACHE_SESSION1_SLOTS;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    table
}

unsafe extern "system" fn device_create_shader_cache_session1(
    this: *mut c_void,
    desc: *const agility::ShaderCacheSessionDesc1,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    if desc.is_null() {
        abort_capture("Direct3D 12 CreateShaderCacheSession1 received a null descriptor");
    }
    let result =
        unsafe { agility::create_shader_cache_session1(wrapper.inner, desc, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let parsed = match unsafe { agility::session_desc_from_windows(desc) } {
        Ok(desc) => desc,
        Err(message) => abort_capture(&message),
    };
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let table = shader_cache_session_table();
        let wrapped = unsafe { wrap_object(raw, Kind::ShaderCacheSession, 0, table) };
        unsafe { *output = wrapped };
        return result;
    }
    let id = guard.next_id;
    guard.next_id += 1;
    guard.shader_cache_sessions.insert(id, raw as usize);
    guard.records.push(md::Record::ShaderCacheSession {
        id: ObjectId::from_raw(id),
        desc: parsed,
    });
    drop(guard);
    let table = shader_cache_session_table();
    let wrapped = unsafe { wrap_object(raw, Kind::ShaderCacheSession, id, table) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_set_default_precompiled_shader_cache_session(
    this: *mut c_void,
    session: *mut c_void,
    flags: u32,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (session_id, session_inner) = match unsafe { resolve_shader_cache_session(session) } {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let result = unsafe {
        agility::set_default_precompiled_shader_cache_session(wrapper.inner, session_inner, flags)
    };
    if result.0 < 0 {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    match session_id {
        Some(id) => {
            guard.default_psdb = Some(md::PsdbBinding { session: id, flags });
            guard.psdb_default_used = true;
        }
        None => {
            guard.default_psdb = None;
        }
    }
    result
}

unsafe extern "system" fn device_create_fence(
    this: *mut c_void,
    initial_value: u64,
    flags: windows::Win32::Graphics::Direct3D12::D3D12_FENCE_FLAGS,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe { (vtable.CreateFence)(wrapper.inner, initial_value, flags, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        let wrapped = unsafe {
            wrap_passthrough(
                raw,
                Kind::Fence,
                std::mem::size_of::<ID3D12Fence_Vtbl>() / 8,
            )
        };
        unsafe { *output = wrapped };
        return result;
    }
    let id = guard.next_id;
    guard.next_id += 1;
    let object = ObjectId::from_raw(id);
    guard.records.push(md::Record::Fence {
        id: object,
        fence: md::FenceDesc {
            initial_value,
            flags: flags.0 as u32,
        },
    });
    unsafe { raw_add_ref(raw) };
    let owned = unsafe { ID3D12Fence::from_raw(raw) };
    guard.fences.insert(
        id,
        LiveFence {
            id: object,
            fence: owned,
        },
    );
    let slots = std::mem::size_of::<ID3D12Fence_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    drop(guard);
    let wrapped = unsafe { wrap_object(raw, Kind::Fence, id, table) };
    unsafe { *output = wrapped };
    result
}

unsafe fn unwrap_pageables(count: u32, objects: *const *mut c_void) -> Vec<*mut c_void> {
    if count == 0 {
        return Vec::new();
    }
    if objects.is_null() {
        abort_capture("Direct3D 12 residency call received a null object array");
    }
    let source = unsafe { std::slice::from_raw_parts(objects, count as usize) };
    source
        .iter()
        .map(|pointer| unwrap_object_pointer(*pointer))
        .collect()
}

unsafe extern "system" fn device_make_resident(
    this: *mut c_void,
    count: u32,
    objects: *const *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let pointers = unsafe { unwrap_pageables(count, objects) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    unsafe { (vtable.MakeResident)(wrapper.inner, pointers.len() as u32, pointers.as_ptr()) }
}

unsafe extern "system" fn device_evict(
    this: *mut c_void,
    count: u32,
    objects: *const *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let pointers = unsafe { unwrap_pageables(count, objects) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    unsafe { (vtable.Evict)(wrapper.inner, pointers.len() as u32, pointers.as_ptr()) }
}

fn write_descriptor_at(
    state: &mut State,
    heap_slot: usize,
    heap_id: u32,
    index: u32,
    descriptor: Option<md::Descriptor>,
) {
    if RECORDING.load(Ordering::Acquire) {
        state.descriptor_writes.push(md::DescriptorWrite {
            reference: md::DescriptorRef {
                heap: ObjectId::from_raw(heap_id),
                index,
            },
            descriptor: descriptor.clone(),
        });
    }
    if let Some(live) = state.descriptor_heaps.get_slot_mut(heap_slot) {
        live.descriptors.set(index, descriptor);
    }
}

fn store_descriptor(
    state: &mut State,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
    descriptor: md::Descriptor,
) -> Result<(), String> {
    match state.resolve_cpu_slot(dest) {
        Ok((slot, heap_id, index)) => {
            write_descriptor_at(state, slot, heap_id, index, Some(descriptor));
            Ok(())
        }
        Err(_) if foreign_take() => {
            foreign_notice(state, "a Direct3D 12 descriptor write");
            Ok(())
        }
        Err(message) => Err(message),
    }
}

unsafe extern "system" fn device_create_constant_buffer_view(
    this: *mut c_void,
    desc: *const windows::Win32::Graphics::Direct3D12::D3D12_CONSTANT_BUFFER_VIEW_DESC,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    unsafe { (vtable.CreateConstantBufferView)(wrapper.inner, desc, dest) };
    let mut guard = state();
    if guard.finished {
        return;
    }
    let result = (|| -> Result<(), String> {
        let descriptor = if desc.is_null() {
            md::Descriptor::ConstantBufferView {
                buffer: None,
                offset: 0,
                size: 0,
            }
        } else {
            let desc = unsafe { &*desc };
            if desc.BufferLocation == 0 {
                md::Descriptor::ConstantBufferView {
                    buffer: None,
                    offset: 0,
                    size: 0,
                }
            } else {
                let Ok((buffer, offset)) = guard.resolve_gpu_address(desc.BufferLocation) else {
                    return Err("foreign".to_owned());
                };
                md::Descriptor::ConstantBufferView {
                    buffer: Some(buffer),
                    offset,
                    size: desc.SizeInBytes,
                }
            }
        };
        store_descriptor(&mut guard, dest, descriptor)
    })();
    match result {
        Ok(()) => {}
        Err(message) if message == "foreign" => {
            foreign_notice(&mut guard, "Direct3D 12 CreateConstantBufferView");
        }
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    }
}

unsafe extern "system" fn device_create_shader_resource_view(
    this: *mut c_void,
    resource: *mut c_void,
    desc: *const windows::Win32::Graphics::Direct3D12::D3D12_SHADER_RESOURCE_VIEW_DESC,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let reference = ResourceRef::resolve(resource, "shader resource view");
    let inner = reference.inner();
    let vtable = unsafe { device_vtable(wrapper.inner) };
    unsafe { (vtable.CreateShaderResourceView)(wrapper.inner, inner, desc, dest) };
    let mut guard = state();
    if guard.finished {
        return;
    }
    if reference.foreign() {
        foreign_notice(&mut guard, "Direct3D 12 CreateShaderResourceView");
        return;
    }
    let result = (|| -> Result<(), String> {
        let view_desc = if desc.is_null() {
            None
        } else {
            let desc_ref = unsafe { &*desc };
            let acceleration_structure = if desc_ref.ViewDimension
                == windows::Win32::Graphics::Direct3D12::D3D12_SRV_DIMENSION_RAYTRACING_ACCELERATION_STRUCTURE
            {
                let location = unsafe { desc_ref.Anonymous.RaytracingAccelerationStructure.Location };
                if location == 0 {
                    None
                } else {
                    match guard.resolve_gpu_address(location) {
                        Ok((resource, offset)) => {
                            Some(godray_model::d3d12::BufferAddress { resource, offset })
                        }
                        Err(_) => return Err("foreign".to_owned()),
                    }
                }
            } else {
                None
            };
            Some(view::srv_from_raw(desc, acceleration_structure)?)
        };
        store_descriptor(
            &mut guard,
            dest,
            md::Descriptor::ShaderResourceView {
                resource: reference.optional_id(),
                desc: view_desc,
            },
        )
    })();
    match result {
        Ok(()) => {}
        Err(message) if message == "foreign" => {
            foreign_notice(&mut guard, "Direct3D 12 CreateShaderResourceView");
        }
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    }
}

unsafe extern "system" fn device_create_unordered_access_view(
    this: *mut c_void,
    resource: *mut c_void,
    counter: *mut c_void,
    desc: *const windows::Win32::Graphics::Direct3D12::D3D12_UNORDERED_ACCESS_VIEW_DESC,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let reference = ResourceRef::resolve(resource, "unordered access view");
    let counter_reference = ResourceRef::resolve(counter, "unordered access view counter");
    let vtable = unsafe { device_vtable(wrapper.inner) };
    unsafe {
        (vtable.CreateUnorderedAccessView)(
            wrapper.inner,
            reference.inner(),
            counter_reference.inner(),
            desc,
            dest,
        )
    };
    let mut guard = state();
    if guard.finished {
        return;
    }
    if reference.foreign() || counter_reference.foreign() {
        foreign_notice(&mut guard, "Direct3D 12 CreateUnorderedAccessView");
        return;
    }
    let result = (|| -> Result<(), String> {
        let view_desc = if desc.is_null() {
            None
        } else {
            Some(view::uav_from_raw(desc)?)
        };
        store_descriptor(
            &mut guard,
            dest,
            md::Descriptor::UnorderedAccessView {
                resource: reference.optional_id(),
                counter_resource: counter_reference.optional_id(),
                desc: view_desc,
            },
        )
    })();
    if let Err(message) = result {
        drop(guard);
        abort_capture(&message);
    }
}

unsafe extern "system" fn device_create_render_target_view(
    this: *mut c_void,
    resource: *mut c_void,
    desc: *const windows::Win32::Graphics::Direct3D12::D3D12_RENDER_TARGET_VIEW_DESC,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let reference = ResourceRef::resolve(resource, "render target view");
    let vtable = unsafe { device_vtable(wrapper.inner) };
    unsafe { (vtable.CreateRenderTargetView)(wrapper.inner, reference.inner(), desc, dest) };
    let mut guard = state();
    if guard.finished {
        return;
    }
    if reference.foreign() {
        foreign_notice(&mut guard, "Direct3D 12 CreateRenderTargetView");
        return;
    }
    let result = (|| -> Result<(), String> {
        let view_desc = if desc.is_null() {
            None
        } else {
            Some(view::rtv_from_windows(unsafe { &*desc })?)
        };
        store_descriptor(
            &mut guard,
            dest,
            md::Descriptor::RenderTargetView {
                resource: reference.optional_id(),
                desc: view_desc,
            },
        )
    })();
    if let Err(message) = result {
        drop(guard);
        abort_capture(&message);
    }
}

unsafe extern "system" fn device_create_depth_stencil_view(
    this: *mut c_void,
    resource: *mut c_void,
    desc: *const windows::Win32::Graphics::Direct3D12::D3D12_DEPTH_STENCIL_VIEW_DESC,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let reference = ResourceRef::resolve(resource, "depth stencil view");
    let vtable = unsafe { device_vtable(wrapper.inner) };
    unsafe { (vtable.CreateDepthStencilView)(wrapper.inner, reference.inner(), desc, dest) };
    let mut guard = state();
    if guard.finished {
        return;
    }
    if reference.foreign() {
        foreign_notice(&mut guard, "Direct3D 12 CreateDepthStencilView");
        return;
    }
    let result = (|| -> Result<(), String> {
        let view_desc = if desc.is_null() {
            None
        } else {
            Some(view::dsv_from_windows(unsafe { &*desc })?)
        };
        store_descriptor(
            &mut guard,
            dest,
            md::Descriptor::DepthStencilView {
                resource: reference.optional_id(),
                desc: view_desc,
            },
        )
    })();
    if let Err(message) = result {
        drop(guard);
        abort_capture(&message);
    }
}

unsafe extern "system" fn device_create_sampler(
    this: *mut c_void,
    desc: *const windows::Win32::Graphics::Direct3D12::D3D12_SAMPLER_DESC,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    unsafe { (vtable.CreateSampler)(wrapper.inner, desc, dest) };
    if desc.is_null() {
        abort_capture("Direct3D 12 CreateSampler received a null descriptor");
    }
    let mut guard = state();
    if guard.finished {
        return;
    }
    let descriptor = md::Descriptor::Sampler(view::sampler_from_windows(unsafe { &*desc }));
    if let Err(message) = store_descriptor(&mut guard, dest, descriptor) {
        drop(guard);
        abort_capture(&message);
    }
}

fn copy_descriptor_range(
    state: &mut State,
    dest_start: D3D12_CPU_DESCRIPTOR_HANDLE,
    dest_count: u32,
    source: &[Option<md::Descriptor>],
) -> Result<(), String> {
    let (slot, heap_id, index) = state.resolve_cpu_slot(dest_start)?;
    let num_descriptors = state
        .descriptor_heaps
        .get_slot(slot)
        .ok_or_else(|| "Direct3D 12 descriptor target heap is missing".to_owned())?
        .desc
        .num_descriptors;
    if index.saturating_add(dest_count) > num_descriptors {
        return Err("Direct3D 12 descriptor copy exceeds the target heap".to_owned());
    }
    if RECORDING.load(Ordering::Acquire) {
        for (offset, value) in source.iter().enumerate() {
            write_descriptor_at(state, slot, heap_id, index + offset as u32, value.clone());
        }
    } else if let Some(heap) = state.descriptor_heaps.get_slot_mut(slot) {
        for (offset, value) in source.iter().enumerate() {
            heap.descriptors.set(index + offset as u32, value.clone());
        }
    }
    Ok(())
}

unsafe extern "system" fn device_copy_descriptors(
    this: *mut c_void,
    num_dest_ranges: u32,
    dest_starts: *const D3D12_CPU_DESCRIPTOR_HANDLE,
    dest_sizes: *const u32,
    num_src_ranges: u32,
    src_starts: *const D3D12_CPU_DESCRIPTOR_HANDLE,
    src_sizes: *const u32,
    heap_type: windows::Win32::Graphics::Direct3D12::D3D12_DESCRIPTOR_HEAP_TYPE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    unsafe {
        (vtable.CopyDescriptors)(
            wrapper.inner,
            num_dest_ranges,
            dest_starts,
            dest_sizes,
            num_src_ranges,
            src_starts,
            src_sizes,
            heap_type,
        )
    };
    let mut guard = state();
    if guard.finished {
        return;
    }
    let result = (|| -> Result<(), String> {
        if num_src_ranges != 0 && src_starts.is_null() {
            return Err("Direct3D 12 CopyDescriptors has null source ranges".to_owned());
        }
        if num_dest_ranges != 0 && dest_starts.is_null() {
            return Err("Direct3D 12 CopyDescriptors has null destination ranges".to_owned());
        }
        let mut values = Vec::new();
        for range in 0..num_src_ranges as usize {
            let start = unsafe { *src_starts.add(range) };
            let (slot, _, index) = guard.resolve_cpu_slot(start)?;
            let size = if src_sizes.is_null() {
                1
            } else {
                unsafe { *src_sizes.add(range) }
            };
            let heap_info = guard
                .descriptor_heaps
                .get_slot(slot)
                .ok_or_else(|| "Direct3D 12 descriptor source heap is missing".to_owned())?;
            if index.saturating_add(size) > heap_info.desc.num_descriptors {
                return Err("Direct3D 12 descriptor copy exceeds the source heap".to_owned());
            }
            for offset in 0..size {
                values.push(heap_info.descriptors.get(index + offset).cloned());
            }
        }
        let mut cursor = 0usize;
        for range in 0..num_dest_ranges as usize {
            let start = unsafe { *dest_starts.add(range) };
            let size = if dest_sizes.is_null() {
                1
            } else {
                unsafe { *dest_sizes.add(range) }
            };
            let end = cursor + size as usize;
            if end > values.len() {
                return Err(
                    "Direct3D 12 CopyDescriptors source and destination sizes differ".to_owned(),
                );
            }
            copy_descriptor_range(&mut guard, start, size, &values[cursor..end])?;
            cursor = end;
        }
        if cursor != values.len() {
            return Err(
                "Direct3D 12 CopyDescriptors source and destination sizes differ".to_owned(),
            );
        }
        Ok(())
    })();
    match result {
        Ok(()) => {}
        Err(_) if foreign_take() => {
            foreign_notice(&mut guard, "Direct3D 12 CopyDescriptors");
        }
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    }
}

unsafe extern "system" fn device_copy_descriptors_simple(
    this: *mut c_void,
    count: u32,
    dest_start: D3D12_CPU_DESCRIPTOR_HANDLE,
    src_start: D3D12_CPU_DESCRIPTOR_HANDLE,
    heap_type: windows::Win32::Graphics::Direct3D12::D3D12_DESCRIPTOR_HEAP_TYPE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    unsafe {
        (vtable.CopyDescriptorsSimple)(wrapper.inner, count, dest_start, src_start, heap_type)
    };
    let mut guard = state();
    if guard.finished {
        return;
    }
    let result = (|| -> Result<(), String> {
        let (source_slot, _, source_index) = guard.resolve_cpu_slot(src_start)?;
        let mut stack: [Option<md::Descriptor>; STACK_COPY_DESCRIPTORS] =
            std::array::from_fn(|_| None);
        let mut spill = Vec::new();
        let values: &[Option<md::Descriptor>] = if count as usize <= stack.len() {
            let source_info = guard
                .descriptor_heaps
                .get_slot(source_slot)
                .ok_or_else(|| "Direct3D 12 descriptor source heap is missing".to_owned())?;
            if source_index.saturating_add(count) > source_info.desc.num_descriptors {
                return Err("Direct3D 12 descriptor copy exceeds the source heap".to_owned());
            }
            for (offset, slot) in stack.iter_mut().enumerate().take(count as usize) {
                *slot = source_info
                    .descriptors
                    .get(source_index + offset as u32)
                    .cloned();
            }
            &stack[..count as usize]
        } else {
            let source_info = guard
                .descriptor_heaps
                .get_slot(source_slot)
                .ok_or_else(|| "Direct3D 12 descriptor source heap is missing".to_owned())?;
            if source_index.saturating_add(count) > source_info.desc.num_descriptors {
                return Err("Direct3D 12 descriptor copy exceeds the source heap".to_owned());
            }
            spill.reserve(count as usize);
            for offset in 0..count {
                spill.push(source_info.descriptors.get(source_index + offset).cloned());
            }
            &spill
        };
        copy_descriptor_range(&mut guard, dest_start, count, values)
    })();
    match result {
        Ok(()) => {}
        Err(_) if foreign_take() => {
            foreign_notice(&mut guard, "Direct3D 12 CopyDescriptorsSimple");
        }
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    }
}

fn apply_descriptor_copies(heaps: &mut DescriptorHeaps, commands: &[md::Command]) {
    for command in commands {
        let md::Command::CopyDescriptors { ranges, .. } = command else {
            continue;
        };
        for range in ranges {
            let mut values = Vec::with_capacity(range.num_descriptors as usize);
            for offset in 0..range.num_descriptors {
                values.push(
                    heaps
                        .get(range.source.heap.raw())
                        .and_then(|heap| heap.descriptors.get(range.source.index + offset))
                        .cloned(),
                );
            }
            if let Some(destination) = heaps.get_mut(range.destination.heap.raw()) {
                for (offset, value) in values.into_iter().enumerate() {
                    destination
                        .descriptors
                        .set(range.destination.index + offset as u32, value);
                }
            }
        }
    }
}

unsafe extern "system" fn command_list_reset(
    this: *mut c_void,
    allocator: *mut c_void,
    initial_state: *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (initial_id, initial_inner) = unsafe { resolve_pipeline(initial_state) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    let result = unsafe { (vtable.Reset)(wrapper.inner, allocator, initial_inner) };
    if result.0 >= 0 {
        reset_command_list_recording(wrapper, initial_id);
    }
    result
}

unsafe extern "system" fn command_list_draw_instanced(
    this: *mut c_void,
    vertex_count: u32,
    instance_count: u32,
    start_vertex: u32,
    start_instance: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe {
        (vtable.DrawInstanced)(
            wrapper.inner,
            vertex_count,
            instance_count,
            start_vertex,
            start_instance,
        )
    };
    record_command(wrapper, |_| {
        Ok(md::Command::DrawInstanced {
            vertex_count_per_instance: vertex_count,
            instance_count,
            start_vertex_location: start_vertex,
            start_instance_location: start_instance,
        })
    });
}

unsafe extern "system" fn command_list_draw_indexed_instanced(
    this: *mut c_void,
    index_count: u32,
    instance_count: u32,
    start_index: u32,
    base_vertex: i32,
    start_instance: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe {
        (vtable.DrawIndexedInstanced)(
            wrapper.inner,
            index_count,
            instance_count,
            start_index,
            base_vertex,
            start_instance,
        )
    };
    record_command(wrapper, |_| {
        Ok(md::Command::DrawIndexedInstanced {
            index_count_per_instance: index_count,
            instance_count,
            start_index_location: start_index,
            base_vertex_location: base_vertex,
            start_instance_location: start_instance,
        })
    });
}

unsafe extern "system" fn command_list_dispatch(this: *mut c_void, x: u32, y: u32, z: u32) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.Dispatch)(wrapper.inner, x, y, z) };
    record_command(wrapper, |_| Ok(md::Command::Dispatch { x, y, z }));
}

unsafe extern "system" fn command_list_copy_buffer_region(
    this: *mut c_void,
    destination: *mut c_void,
    destination_offset: u64,
    source: *mut c_void,
    source_offset: u64,
    size: u64,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (destination_id, destination_inner) = unsafe { resolve_resource(destination) };
    let (source_id, source_inner) = unsafe { resolve_resource(source) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe {
        (vtable.CopyBufferRegion)(
            wrapper.inner,
            destination_inner,
            destination_offset,
            source_inner,
            source_offset,
            size,
        )
    };
    record_command(wrapper, |_| {
        Ok(md::Command::CopyBufferRegion {
            destination: destination_id,
            destination_offset,
            source: source_id,
            source_offset,
            size,
        })
    });
}

unsafe fn parse_copy_location(
    location: &D3D12_TEXTURE_COPY_LOCATION,
) -> Result<(md::TextureCopyLocation, *mut c_void), String> {
    let resource_raw = option_raw(&location.pResource);
    let (resource_id, resource_inner) = unsafe { resolve_resource(resource_raw) };
    if location.Type == D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT {
        let placed = unsafe { location.Anonymous.PlacedFootprint };
        Ok((
            md::TextureCopyLocation::PlacedFootprint {
                resource: resource_id,
                offset: placed.Offset,
                footprint: md::SubresourceFootprint {
                    format: placed.Footprint.Format.0 as u32,
                    width: placed.Footprint.Width,
                    height: placed.Footprint.Height,
                    depth: placed.Footprint.Depth,
                    row_pitch: placed.Footprint.RowPitch,
                },
            },
            resource_inner,
        ))
    } else {
        let subresource = unsafe { location.Anonymous.SubresourceIndex };
        Ok((
            md::TextureCopyLocation::Resource {
                resource: resource_id,
                subresource,
            },
            resource_inner,
        ))
    }
}

unsafe fn patch_copy_location(
    location: &D3D12_TEXTURE_COPY_LOCATION,
    inner: *mut c_void,
) -> D3D12_TEXTURE_COPY_LOCATION {
    let mut patched = D3D12_TEXTURE_COPY_LOCATION {
        pResource: unsafe { resource_option(inner) },
        Type: location.Type,
        ..Default::default()
    };
    if location.Type == D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT {
        patched.Anonymous.PlacedFootprint = unsafe { location.Anonymous.PlacedFootprint };
    } else {
        patched.Anonymous.SubresourceIndex = unsafe { location.Anonymous.SubresourceIndex };
    }
    patched
}

unsafe extern "system" fn command_list_copy_texture_region(
    this: *mut c_void,
    destination: *const D3D12_TEXTURE_COPY_LOCATION,
    destination_x: u32,
    destination_y: u32,
    destination_z: u32,
    source: *const D3D12_TEXTURE_COPY_LOCATION,
    source_box: *const windows::Win32::Graphics::Direct3D12::D3D12_BOX,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if destination.is_null() || source.is_null() {
        abort_capture("Direct3D 12 CopyTextureRegion received a null copy location");
    }
    let destination_location = unsafe { &*destination };
    let source_location = unsafe { &*source };
    let (model_destination, destination_inner) =
        match unsafe { parse_copy_location(destination_location) } {
            Ok(value) => value,
            Err(message) => abort_capture(&message),
        };
    let (model_source, source_inner) = match unsafe { parse_copy_location(source_location) } {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let patched_destination =
        unsafe { patch_copy_location(destination_location, destination_inner) };
    let patched_source = unsafe { patch_copy_location(source_location, source_inner) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe {
        (vtable.CopyTextureRegion)(
            wrapper.inner,
            &patched_destination,
            destination_x,
            destination_y,
            destination_z,
            &patched_source,
            source_box,
        )
    };
    let model_box = if source_box.is_null() {
        None
    } else {
        let source_box = unsafe { &*source_box };
        Some(md::Box3D {
            left: source_box.left,
            top: source_box.top,
            front: source_box.front,
            right: source_box.right,
            bottom: source_box.bottom,
            back: source_box.back,
        })
    };
    record_command(wrapper, |_| {
        Ok(md::Command::CopyTextureRegion {
            destination: model_destination,
            destination_x,
            destination_y,
            destination_z,
            source: model_source,
            source_box: model_box,
        })
    });
}

unsafe extern "system" fn command_list_copy_resource(
    this: *mut c_void,
    destination: *mut c_void,
    source: *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (destination_id, destination_inner) = unsafe { resolve_resource(destination) };
    let (source_id, source_inner) = unsafe { resolve_resource(source) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.CopyResource)(wrapper.inner, destination_inner, source_inner) };
    record_command(wrapper, |_| {
        Ok(md::Command::CopyResource {
            destination: destination_id,
            source: source_id,
        })
    });
}

unsafe extern "system" fn command_list_set_pipeline_state(
    this: *mut c_void,
    pipeline: *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (pipeline_id, pipeline_inner) = unsafe { resolve_pipeline(pipeline) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.SetPipelineState)(wrapper.inner, pipeline_inner) };
    record_command(wrapper, |_| {
        Ok(md::Command::SetPipelineState {
            pipeline: pipeline_id,
        })
    });
}

fn parse_resource_barriers(
    barriers: *const windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER,
    count: u32,
) -> (
    Vec<windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER>,
    Vec<md::ResourceBarrier>,
) {
    if barriers.is_null() || count == 0 {
        return (Vec::new(), Vec::new());
    }
    let source = unsafe { std::slice::from_raw_parts(barriers, count as usize) };
    let mut patched = Vec::with_capacity(source.len());
    let mut model_barriers = Vec::with_capacity(source.len());
    for barrier in source {
        let mut barrier = unsafe { std::ptr::read(barrier) };
        if barrier.Type
            == windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER_TYPE_TRANSITION
        {
            let original: &windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_TRANSITION_BARRIER =
                unsafe { &barrier.Anonymous.Transition };
            let raw = option_raw(&original.pResource);
            if raw.is_null() {
                abort_capture("Direct3D 12 ResourceBarrier transition referenced a null resource");
            }
            let reference = ResourceRef::resolve(raw, "resource barrier");
            if !reference.foreign() {
                if let ResourceRef::Tracked(resource_id, _) = reference {
                    model_barriers.push(md::ResourceBarrier::Transition {
                        resource: resource_id,
                        subresource: original.Subresource,
                        before: original.StateBefore.0 as u32,
                        after: original.StateAfter.0 as u32,
                        flags: barrier.Flags.0 as u32,
                    });
                }
            } else {
                foreign_mark();
            }
            let inner = reference.inner();
            let replacement =
                windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_TRANSITION_BARRIER {
                    pResource: unsafe { resource_option(inner) },
                    Subresource: original.Subresource,
                    StateBefore: original.StateBefore,
                    StateAfter: original.StateAfter,
                };
            barrier.Anonymous.Transition = ManuallyDrop::new(replacement);
        } else if barrier.Type
            == windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER_TYPE_ALIASING
        {
            let original: &windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_ALIASING_BARRIER =
                unsafe { &barrier.Anonymous.Aliasing };
            let before_raw = option_raw(&original.pResourceBefore);
            let after_raw = option_raw(&original.pResourceAfter);
            let before_reference = ResourceRef::resolve(before_raw, "aliasing barrier");
            let after_reference = ResourceRef::resolve(after_raw, "aliasing barrier");
            if before_reference.foreign() || after_reference.foreign() {
                foreign_mark();
            } else {
                model_barriers.push(md::ResourceBarrier::Aliasing {
                    before: before_reference.optional_id(),
                    after: after_reference.optional_id(),
                });
            }
            let before_inner = before_reference.inner();
            let after_inner = after_reference.inner();
            let replacement =
                windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_ALIASING_BARRIER {
                    pResourceBefore: unsafe { resource_option(before_inner) },
                    pResourceAfter: unsafe { resource_option(after_inner) },
                };
            barrier.Anonymous.Aliasing = ManuallyDrop::new(replacement);
        } else if barrier.Type
            == windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER_TYPE_UAV
        {
            let original: &windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_UAV_BARRIER =
                unsafe { &barrier.Anonymous.UAV };
            let raw = option_raw(&original.pResource);
            let reference = ResourceRef::resolve(raw, "uav barrier");
            if reference.foreign() {
                foreign_mark();
            } else {
                model_barriers.push(md::ResourceBarrier::Uav {
                    resource: reference.optional_id(),
                });
            }
            let inner = reference.inner();
            let replacement = windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_UAV_BARRIER {
                pResource: unsafe { resource_option(inner) },
            };
            barrier.Anonymous.UAV = ManuallyDrop::new(replacement);
        } else {
            abort_capture("Direct3D 12 ResourceBarrier received an unknown barrier type");
        }
        patched.push(barrier);
    }
    (patched, model_barriers)
}

unsafe extern "system" fn command_list_resource_barrier(
    this: *mut c_void,
    count: u32,
    barriers: *const windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if barriers.is_null() || count == 0 {
        return;
    }
    let (patched, model_barriers) = parse_resource_barriers(barriers, count);
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.ResourceBarrier)(wrapper.inner, patched.len() as u32, patched.as_ptr()) };
    if FINISHED.load(Ordering::Acquire) {
        foreign_take();
        return;
    }
    let recording = RECORDING.load(Ordering::Acquire);
    if !recording && !wrapper.always_record {
        if foreign_take() {
            let mut guard = state();
            foreign_notice(&mut guard, "Direct3D 12 ResourceBarrier");
        }
        if !model_barriers.is_empty() {
            let mut state_ops = wrapper
                .state_ops
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for barrier in model_barriers {
                state_ops.push(md::Command::Barrier(barrier));
            }
        }
        return;
    }
    let stack = {
        let mut guard = state();
        if foreign_take() {
            foreign_notice(&mut guard, "Direct3D 12 ResourceBarrier");
        }
        if guard.finished {
            return;
        }
        for barrier in &model_barriers {
            if let md::ResourceBarrier::Aliasing { before, after } = barrier {
                let state_ref = &mut *guard;
                apply_aliasing_barrier(
                    &mut state_ref.alias_clock,
                    &mut state_ref.alias_activations,
                    *before,
                    *after,
                );
            }
        }
        if recording {
            guard.capture_stack_if_needed()
        } else {
            guard.capture_stack()
        }
    };
    let mut commands = wrapper
        .commands
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut stacks = wrapper
        .command_stacks
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut state_ops = wrapper
        .state_ops
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for barrier in model_barriers {
        let command = md::Command::Barrier(barrier);
        state_ops.push(command.clone());
        commands.push(command);
        stacks.push(stack);
    }
}

unsafe extern "system" fn command_list_set_descriptor_heaps(
    this: *mut c_void,
    count: u32,
    heaps: *const *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if count != 0 && heaps.is_null() {
        abort_capture("Direct3D 12 SetDescriptorHeaps received a null heap array");
    }
    let pointers = if count == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(heaps, count as usize) }
    };
    let mut real_heaps = Vec::with_capacity(pointers.len());
    let mut ids = Vec::with_capacity(pointers.len());
    for pointer in pointers {
        let (id, inner) = unsafe { resolve_heap(*pointer) };
        ids.push(id);
        real_heaps.push(inner);
    }
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe {
        (vtable.SetDescriptorHeaps)(wrapper.inner, real_heaps.len() as u32, real_heaps.as_ptr())
    };
    record_command(wrapper, |_| {
        Ok(md::Command::SetDescriptorHeaps { heaps: ids })
    });
}

unsafe extern "system" fn command_list_set_graphics_root_signature(
    this: *mut c_void,
    root_signature: *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (root_id, root_inner) = unsafe { resolve_root_signature(root_signature) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.SetGraphicsRootSignature)(wrapper.inner, root_inner) };
    record_command(wrapper, |_| {
        Ok(md::Command::SetGraphicsRootSignature {
            root_signature: root_id,
        })
    });
}

unsafe extern "system" fn command_list_set_compute_root_signature(
    this: *mut c_void,
    root_signature: *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (root_id, root_inner) = unsafe { resolve_root_signature(root_signature) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.SetComputeRootSignature)(wrapper.inner, root_inner) };
    record_command(wrapper, |_| {
        Ok(md::Command::SetComputeRootSignature {
            root_signature: root_id,
        })
    });
}

unsafe extern "system" fn command_list_set_graphics_root_descriptor_table(
    this: *mut c_void,
    root_parameter: u32,
    base: D3D12_GPU_DESCRIPTOR_HANDLE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.SetGraphicsRootDescriptorTable)(wrapper.inner, root_parameter, base) };
    record_command(wrapper, |guard| {
        Ok(md::Command::SetGraphicsRootDescriptorTable {
            root_parameter,
            base: guard.resolve_gpu_handle(base)?,
        })
    });
}

unsafe extern "system" fn command_list_set_compute_root_descriptor_table(
    this: *mut c_void,
    root_parameter: u32,
    base: D3D12_GPU_DESCRIPTOR_HANDLE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.SetComputeRootDescriptorTable)(wrapper.inner, root_parameter, base) };
    record_command(wrapper, |guard| {
        Ok(md::Command::SetComputeRootDescriptorTable {
            root_parameter,
            base: guard.resolve_gpu_handle(base)?,
        })
    });
}

unsafe extern "system" fn command_list_set_graphics_root_32bit_constant(
    this: *mut c_void,
    root_parameter: u32,
    value: u32,
    offset: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.SetGraphicsRoot32BitConstant)(wrapper.inner, root_parameter, value, offset) };
    record_command(wrapper, |_| {
        Ok(md::Command::SetGraphicsRoot32BitConstant {
            root_parameter,
            value,
            offset,
        })
    });
}

unsafe extern "system" fn command_list_set_compute_root_32bit_constant(
    this: *mut c_void,
    root_parameter: u32,
    value: u32,
    offset: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.SetComputeRoot32BitConstant)(wrapper.inner, root_parameter, value, offset) };
    record_command(wrapper, |_| {
        Ok(md::Command::SetComputeRoot32BitConstant {
            root_parameter,
            value,
            offset,
        })
    });
}

unsafe extern "system" fn command_list_set_graphics_root_32bit_constants(
    this: *mut c_void,
    root_parameter: u32,
    count: u32,
    data: *const c_void,
    offset: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe {
        (vtable.SetGraphicsRoot32BitConstants)(wrapper.inner, root_parameter, count, data, offset)
    };
    record_command(wrapper, |_| {
        let values = if count == 0 {
            Vec::new()
        } else {
            if data.is_null() {
                abort_capture("Direct3D 12 SetGraphicsRoot32BitConstants received null data");
            }
            unsafe { std::slice::from_raw_parts(data.cast::<u32>(), count as usize) }.to_vec()
        };
        Ok(md::Command::SetGraphicsRoot32BitConstants {
            root_parameter,
            values,
            offset,
        })
    });
}

unsafe extern "system" fn command_list_set_compute_root_32bit_constants(
    this: *mut c_void,
    root_parameter: u32,
    count: u32,
    data: *const c_void,
    offset: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe {
        (vtable.SetComputeRoot32BitConstants)(wrapper.inner, root_parameter, count, data, offset)
    };
    record_command(wrapper, |_| {
        let values = if count == 0 {
            Vec::new()
        } else {
            if data.is_null() {
                abort_capture("Direct3D 12 SetComputeRoot32BitConstants received null data");
            }
            unsafe { std::slice::from_raw_parts(data.cast::<u32>(), count as usize) }.to_vec()
        };
        Ok(md::Command::SetComputeRoot32BitConstants {
            root_parameter,
            values,
            offset,
        })
    });
}

unsafe fn record_root_buffer_view(
    wrapper: &Wrapper,
    root_parameter: u32,
    kind: md::RootBufferViewKind,
    address: u64,
    graphics: bool,
) {
    record_command(wrapper, |guard| {
        let (resource, offset) = if address == 0 {
            (ObjectId::NONE, 0)
        } else {
            guard.resolve_gpu_address(address)?
        };
        Ok(if graphics {
            md::Command::SetGraphicsRootBufferView {
                root_parameter,
                kind,
                resource,
                offset,
            }
        } else {
            md::Command::SetComputeRootBufferView {
                root_parameter,
                kind,
                resource,
                offset,
            }
        })
    });
}

unsafe extern "system" fn command_list_set_graphics_root_constant_buffer_view(
    this: *mut c_void,
    root_parameter: u32,
    address: u64,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.SetGraphicsRootConstantBufferView)(wrapper.inner, root_parameter, address) };
    unsafe {
        record_root_buffer_view(
            wrapper,
            root_parameter,
            md::RootBufferViewKind::ConstantBuffer,
            address,
            true,
        )
    };
}

unsafe extern "system" fn command_list_set_compute_root_constant_buffer_view(
    this: *mut c_void,
    root_parameter: u32,
    address: u64,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.SetComputeRootConstantBufferView)(wrapper.inner, root_parameter, address) };
    unsafe {
        record_root_buffer_view(
            wrapper,
            root_parameter,
            md::RootBufferViewKind::ConstantBuffer,
            address,
            false,
        )
    };
}

unsafe extern "system" fn command_list_set_graphics_root_shader_resource_view(
    this: *mut c_void,
    root_parameter: u32,
    address: u64,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.SetGraphicsRootShaderResourceView)(wrapper.inner, root_parameter, address) };
    unsafe {
        record_root_buffer_view(
            wrapper,
            root_parameter,
            md::RootBufferViewKind::ShaderResource,
            address,
            true,
        )
    };
}

unsafe extern "system" fn command_list_set_compute_root_shader_resource_view(
    this: *mut c_void,
    root_parameter: u32,
    address: u64,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.SetComputeRootShaderResourceView)(wrapper.inner, root_parameter, address) };
    unsafe {
        record_root_buffer_view(
            wrapper,
            root_parameter,
            md::RootBufferViewKind::ShaderResource,
            address,
            false,
        )
    };
}

unsafe extern "system" fn command_list_set_graphics_root_unordered_access_view(
    this: *mut c_void,
    root_parameter: u32,
    address: u64,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.SetGraphicsRootUnorderedAccessView)(wrapper.inner, root_parameter, address) };
    unsafe {
        record_root_buffer_view(
            wrapper,
            root_parameter,
            md::RootBufferViewKind::UnorderedAccess,
            address,
            true,
        )
    };
}

unsafe extern "system" fn command_list_set_compute_root_unordered_access_view(
    this: *mut c_void,
    root_parameter: u32,
    address: u64,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.SetComputeRootUnorderedAccessView)(wrapper.inner, root_parameter, address) };
    unsafe {
        record_root_buffer_view(
            wrapper,
            root_parameter,
            md::RootBufferViewKind::UnorderedAccess,
            address,
            false,
        )
    };
}

unsafe extern "system" fn command_list_ia_set_primitive_topology(
    this: *mut c_void,
    topology: windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.IASetPrimitiveTopology)(wrapper.inner, topology) };
    record_command(wrapper, |_| {
        Ok(md::Command::IASetPrimitiveTopology {
            topology: topology.0 as u32,
        })
    });
}

unsafe extern "system" fn command_list_ia_set_vertex_buffers(
    this: *mut c_void,
    start_slot: u32,
    count: u32,
    views: *const windows::Win32::Graphics::Direct3D12::D3D12_VERTEX_BUFFER_VIEW,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.IASetVertexBuffers)(wrapper.inner, start_slot, count, views) };
    let source = if count == 0 {
        &[][..]
    } else {
        if views.is_null() {
            abort_capture("Direct3D 12 IASetVertexBuffers received a null view array");
        }
        unsafe { std::slice::from_raw_parts(views, count as usize) }
    };
    record_command(wrapper, |guard| {
        let mut model = Vec::with_capacity(source.len());
        for view in source {
            let (resource, offset) = guard.resolve_gpu_address(view.BufferLocation)?;
            model.push(md::VertexBufferView {
                resource,
                offset,
                size: view.SizeInBytes,
                stride: view.StrideInBytes,
            });
        }
        Ok(md::Command::IASetVertexBuffers {
            start_slot,
            views: model,
        })
    });
}

unsafe extern "system" fn command_list_ia_set_index_buffer(
    this: *mut c_void,
    view: *const windows::Win32::Graphics::Direct3D12::D3D12_INDEX_BUFFER_VIEW,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.IASetIndexBuffer)(wrapper.inner, view) };
    let source = if view.is_null() {
        None
    } else {
        let view = unsafe { &*view };
        Some((view.BufferLocation, view.SizeInBytes, view.Format.0 as u32))
    };
    record_command(wrapper, |guard| {
        let view = match source {
            Some((buffer_location, size, format)) => {
                let (resource, offset) = guard.resolve_gpu_address(buffer_location)?;
                Some(md::IndexBufferView {
                    resource,
                    offset,
                    size,
                    format,
                })
            }
            None => None,
        };
        Ok(md::Command::IASetIndexBuffer { view })
    });
}

unsafe extern "system" fn command_list_rs_set_viewports(
    this: *mut c_void,
    count: u32,
    viewports: *const windows::Win32::Graphics::Direct3D12::D3D12_VIEWPORT,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.RSSetViewports)(wrapper.inner, count, viewports) };
    record_command(wrapper, |_| {
        let model: Vec<md::Viewport> = if count == 0 {
            Vec::new()
        } else {
            if viewports.is_null() {
                abort_capture("Direct3D 12 RSSetViewports received a null viewport array");
            }
            unsafe { std::slice::from_raw_parts(viewports, count as usize) }
                .iter()
                .map(|viewport| md::Viewport {
                    top_left_x: viewport.TopLeftX,
                    top_left_y: viewport.TopLeftY,
                    width: viewport.Width,
                    height: viewport.Height,
                    min_depth: viewport.MinDepth,
                    max_depth: viewport.MaxDepth,
                })
                .collect()
        };
        Ok(md::Command::RSSetViewports { viewports: model })
    });
}

unsafe extern "system" fn command_list_rs_set_scissor_rects(
    this: *mut c_void,
    count: u32,
    rects: *const windows::Win32::Foundation::RECT,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.RSSetScissorRects)(wrapper.inner, count, rects) };
    record_command(wrapper, |_| {
        let model: Vec<md::Rect> = if count == 0 {
            Vec::new()
        } else {
            if rects.is_null() {
                abort_capture("Direct3D 12 RSSetScissorRects received a null rect array");
            }
            unsafe { std::slice::from_raw_parts(rects, count as usize) }
                .iter()
                .map(|rect| md::Rect {
                    left: rect.left,
                    top: rect.top,
                    right: rect.right,
                    bottom: rect.bottom,
                })
                .collect()
        };
        Ok(md::Command::RSSetScissorRects { rects: model })
    });
}

unsafe extern "system" fn command_list_om_set_blend_factor(this: *mut c_void, factor: *const f32) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.OMSetBlendFactor)(wrapper.inner, factor) };
    if factor.is_null() {
        return;
    }
    let factor = unsafe { *(factor as *const [f32; 4]) };
    record_command(wrapper, |_| Ok(md::Command::OMSetBlendFactor { factor }));
}

unsafe extern "system" fn command_list_om_set_stencil_ref(this: *mut c_void, value: u32) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.OMSetStencilRef)(wrapper.inner, value) };
    record_command(wrapper, |_| Ok(md::Command::OMSetStencilRef { value }));
}

unsafe extern "system" fn command_list_om_set_render_targets(
    this: *mut c_void,
    count: u32,
    targets: *const D3D12_CPU_DESCRIPTOR_HANDLE,
    single_handle: windows::core::BOOL,
    depth_stencil: *const D3D12_CPU_DESCRIPTOR_HANDLE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe {
        (vtable.OMSetRenderTargets)(wrapper.inner, count, targets, single_handle, depth_stencil)
    };
    record_command(wrapper, |guard| {
        let handles = if count == 0 {
            Vec::new()
        } else {
            if targets.is_null() {
                abort_capture("Direct3D 12 OMSetRenderTargets received a null target array");
            }
            unsafe { std::slice::from_raw_parts(targets, count as usize) }.to_vec()
        };
        let render_targets = if single_handle.0 != 0 && handles.len() > 1 {
            let (heap, index) = guard.resolve_cpu_handle(handles[0])?;
            let mut model = Vec::with_capacity(handles.len());
            for offset in 0..handles.len() {
                model.push(md::DescriptorRef {
                    heap: ObjectId::from_raw(heap),
                    index: index + offset as u32,
                });
            }
            model
        } else {
            let mut model = Vec::with_capacity(handles.len());
            for handle in &handles {
                let (heap, index) = guard.resolve_cpu_handle(*handle)?;
                model.push(md::DescriptorRef {
                    heap: ObjectId::from_raw(heap),
                    index,
                });
            }
            model
        };
        let depth_stencil = if depth_stencil.is_null() {
            None
        } else {
            let handle = unsafe { *depth_stencil };
            if handle.ptr == 0 {
                None
            } else {
                let (heap, index) = guard.resolve_cpu_handle(handle)?;
                Some(md::DescriptorRef {
                    heap: ObjectId::from_raw(heap),
                    index,
                })
            }
        };
        Ok(md::Command::OMSetRenderTargets {
            render_targets,
            depth_stencil,
        })
    });
}

unsafe extern "system" fn command_list_clear_depth_stencil_view(
    this: *mut c_void,
    view: D3D12_CPU_DESCRIPTOR_HANDLE,
    flags: windows::Win32::Graphics::Direct3D12::D3D12_CLEAR_FLAGS,
    depth: f32,
    stencil: u8,
    count: u32,
    rects: *const windows::Win32::Foundation::RECT,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe {
        (vtable.ClearDepthStencilView)(wrapper.inner, view, flags, depth, stencil, count, rects)
    };
    record_command(wrapper, |guard| {
        let model_rects: Vec<md::Rect> = if count == 0 {
            Vec::new()
        } else {
            if rects.is_null() {
                abort_capture("Direct3D 12 ClearDepthStencilView received a null rect array");
            }
            unsafe { std::slice::from_raw_parts(rects, count as usize) }
                .iter()
                .map(|rect| md::Rect {
                    left: rect.left,
                    top: rect.top,
                    right: rect.right,
                    bottom: rect.bottom,
                })
                .collect()
        };
        let (heap, index) = guard.resolve_cpu_handle(view)?;
        Ok(md::Command::ClearDepthStencilView {
            view: md::DescriptorRef {
                heap: ObjectId::from_raw(heap),
                index,
            },
            flags: flags.0 as u32,
            depth,
            stencil,
            rects: model_rects,
        })
    });
}

unsafe extern "system" fn command_list_clear_render_target_view(
    this: *mut c_void,
    view: D3D12_CPU_DESCRIPTOR_HANDLE,
    color: *const f32,
    count: u32,
    rects: *const windows::Win32::Foundation::RECT,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.ClearRenderTargetView)(wrapper.inner, view, color, count, rects) };
    record_command(wrapper, |guard| {
        if color.is_null() {
            abort_capture("Direct3D 12 ClearRenderTargetView received a null color");
        }
        let color = unsafe { *(color as *const [f32; 4]) };
        let model_rects: Vec<md::Rect> = if count == 0 {
            Vec::new()
        } else {
            if rects.is_null() {
                abort_capture("Direct3D 12 ClearRenderTargetView received a null rect array");
            }
            unsafe { std::slice::from_raw_parts(rects, count as usize) }
                .iter()
                .map(|rect| md::Rect {
                    left: rect.left,
                    top: rect.top,
                    right: rect.right,
                    bottom: rect.bottom,
                })
                .collect()
        };
        let (heap, index) = guard.resolve_cpu_handle(view)?;
        Ok(md::Command::ClearRenderTargetView {
            view: md::DescriptorRef {
                heap: ObjectId::from_raw(heap),
                index,
            },
            color,
            rects: model_rects,
        })
    });
}

unsafe fn clear_uav_common(
    this: *mut c_void,
    gpu_view: D3D12_GPU_DESCRIPTOR_HANDLE,
    cpu_view: D3D12_CPU_DESCRIPTOR_HANDLE,
    resource: *mut c_void,
    values: *const c_void,
    count: u32,
    rects: *const windows::Win32::Foundation::RECT,
    float: bool,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (resource_id, resource_inner) = unsafe { resolve_resource(resource) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    if float {
        let values = values.cast::<f32>();
        unsafe {
            (vtable.ClearUnorderedAccessViewFloat)(
                wrapper.inner,
                gpu_view,
                cpu_view,
                resource_inner,
                values,
                count,
                rects,
            )
        };
        record_command(wrapper, |guard| {
            let model_rects = clear_uav_rects(count, rects);
            let (heap, index) = guard.resolve_cpu_handle(cpu_view)?;
            let cpu_view = md::DescriptorRef {
                heap: ObjectId::from_raw(heap),
                index,
            };
            let gpu_view = guard.resolve_gpu_handle(gpu_view)?;
            let descriptor = guard
                .descriptor_heaps
                .get(gpu_view.heap.raw())
                .and_then(|heap| heap.descriptors.get(gpu_view.index))
                .or_else(|| {
                    guard
                        .descriptor_heaps
                        .get(heap)
                        .and_then(|heap| heap.descriptors.get(index))
                })
                .cloned()
                .map(Box::new);
            Ok(md::Command::ClearUnorderedAccessViewFloat {
                gpu_view,
                cpu_view,
                descriptor,
                resource: resource_id,
                values: unsafe { *(values as *const [f32; 4]) },
                rects: model_rects,
            })
        });
    } else {
        let values = values.cast::<u32>();
        unsafe {
            (vtable.ClearUnorderedAccessViewUint)(
                wrapper.inner,
                gpu_view,
                cpu_view,
                resource_inner,
                values,
                count,
                rects,
            )
        };
        record_command(wrapper, |guard| {
            let model_rects = clear_uav_rects(count, rects);
            let (heap, index) = guard.resolve_cpu_handle(cpu_view)?;
            let cpu_view = md::DescriptorRef {
                heap: ObjectId::from_raw(heap),
                index,
            };
            let gpu_view = guard.resolve_gpu_handle(gpu_view)?;
            let descriptor = guard
                .descriptor_heaps
                .get(gpu_view.heap.raw())
                .and_then(|heap| heap.descriptors.get(gpu_view.index))
                .or_else(|| {
                    guard
                        .descriptor_heaps
                        .get(heap)
                        .and_then(|heap| heap.descriptors.get(index))
                })
                .cloned()
                .map(Box::new);
            Ok(md::Command::ClearUnorderedAccessViewUint {
                gpu_view,
                cpu_view,
                descriptor,
                resource: resource_id,
                values: unsafe { *(values as *const [u32; 4]) },
                rects: model_rects,
            })
        });
    }
}

fn clear_uav_rects(count: u32, rects: *const windows::Win32::Foundation::RECT) -> Vec<md::Rect> {
    if count == 0 {
        return Vec::new();
    }
    if rects.is_null() {
        abort_capture("Direct3D 12 ClearUnorderedAccessView received a null rect array");
    }
    unsafe { std::slice::from_raw_parts(rects, count as usize) }
        .iter()
        .map(|rect| md::Rect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        })
        .collect()
}

unsafe extern "system" fn command_list_clear_unordered_access_view_uint(
    this: *mut c_void,
    gpu_view: D3D12_GPU_DESCRIPTOR_HANDLE,
    cpu_view: D3D12_CPU_DESCRIPTOR_HANDLE,
    resource: *mut c_void,
    values: *const u32,
    count: u32,
    rects: *const windows::Win32::Foundation::RECT,
) {
    unsafe {
        clear_uav_common(
            this,
            gpu_view,
            cpu_view,
            resource,
            values.cast(),
            count,
            rects,
            false,
        )
    };
}

unsafe extern "system" fn command_list_clear_unordered_access_view_float(
    this: *mut c_void,
    gpu_view: D3D12_GPU_DESCRIPTOR_HANDLE,
    cpu_view: D3D12_CPU_DESCRIPTOR_HANDLE,
    resource: *mut c_void,
    values: *const f32,
    count: u32,
    rects: *const windows::Win32::Foundation::RECT,
) {
    unsafe {
        clear_uav_common(
            this,
            gpu_view,
            cpu_view,
            resource,
            values.cast(),
            count,
            rects,
            true,
        )
    };
}

unsafe extern "system" fn command_list_set_marker(
    this: *mut c_void,
    metadata: u32,
    data: *const c_void,
    size: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.SetMarker)(wrapper.inner, metadata, data, size) };
    record_command(wrapper, |_| {
        let bytes = match marker_bytes(data, size) {
            Ok(bytes) => bytes,
            Err(message) => abort_capture(&message),
        };
        Ok(md::Command::Marker(md::Marker {
            kind: md::MarkerKind::Set,
            metadata,
            data: bytes,
        }))
    });
}

unsafe extern "system" fn command_list_begin_event(
    this: *mut c_void,
    metadata: u32,
    data: *const c_void,
    size: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.BeginEvent)(wrapper.inner, metadata, data, size) };
    record_command(wrapper, |_| {
        let bytes = match marker_bytes(data, size) {
            Ok(bytes) => bytes,
            Err(message) => abort_capture(&message),
        };
        Ok(md::Command::Marker(md::Marker {
            kind: md::MarkerKind::Begin,
            metadata,
            data: bytes,
        }))
    });
}

unsafe extern "system" fn command_list_end_event(this: *mut c_void) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.EndEvent)(wrapper.inner) };
    record_command(wrapper, |_| {
        Ok(md::Command::Marker(md::Marker {
            kind: md::MarkerKind::End,
            metadata: 0,
            data: Vec::new(),
        }))
    });
}

fn marker_bytes(data: *const c_void, size: u32) -> Result<Vec<u8>, String> {
    if size == 0 {
        return Ok(Vec::new());
    }
    if data.is_null() {
        return Err("Direct3D 12 event marker has a null data pointer".to_owned());
    }
    Ok(unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size as usize) }.to_vec())
}

unsafe extern "system" fn command_list_clear_state(this: *mut c_void, pipeline: *mut c_void) {
    let wrapper = unsafe { wrapper_from(this) };
    let (pipeline_id, pipeline_inner) = unsafe { resolve_pipeline(pipeline) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.ClearState)(wrapper.inner, pipeline_inner) };
    record_command(wrapper, |_| {
        Ok(md::Command::ClearState {
            pipeline: pipeline_id,
        })
    });
}

unsafe extern "system" fn command_list_resolve_subresource(
    this: *mut c_void,
    destination: *mut c_void,
    destination_subresource: u32,
    source: *mut c_void,
    source_subresource: u32,
    format: DXGI_FORMAT,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (destination_id, destination_inner) = unsafe { resolve_resource(destination) };
    let (source_id, source_inner) = unsafe { resolve_resource(source) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe {
        (vtable.ResolveSubresource)(
            wrapper.inner,
            destination_inner,
            destination_subresource,
            source_inner,
            source_subresource,
            format,
        )
    };
    record_command(wrapper, |_| {
        Ok(md::Command::ResolveSubresource {
            destination: destination_id,
            destination_subresource,
            source: source_id,
            source_subresource,
            format: format.0 as u32,
        })
    });
}

unsafe extern "system" fn command_list_so_set_targets(
    this: *mut c_void,
    start_slot: u32,
    count: u32,
    views: *const D3D12_STREAM_OUTPUT_BUFFER_VIEW,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.SOSetTargets)(wrapper.inner, start_slot, count, views) };
    let source = if count == 0 {
        &[][..]
    } else {
        if views.is_null() {
            abort_capture("Direct3D 12 SOSetTargets received a null view array");
        }
        unsafe { std::slice::from_raw_parts(views, count as usize) }
    };
    record_command(wrapper, |guard| {
        let mut targets = Vec::with_capacity(source.len());
        for view in source {
            let (buffer, offset) = guard.resolve_gpu_address(view.BufferLocation)?;
            let (filled_size_buffer, filled_size_offset) =
                guard.resolve_gpu_address(view.BufferFilledSizeLocation)?;
            targets.push(md::StreamOutputTarget {
                buffer,
                offset,
                size: view.SizeInBytes,
                filled_size_buffer,
                filled_size_offset,
            });
        }
        Ok(md::Command::SOSetTargets {
            start_slot,
            targets,
        })
    });
}

unsafe extern "system" fn command_list_begin_query(
    this: *mut c_void,
    heap: *mut c_void,
    query_type: D3D12_QUERY_TYPE,
    index: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (heap_id, heap_inner) = unsafe { resolve_query_heap(heap) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.BeginQuery)(wrapper.inner, heap_inner, query_type, index) };
    record_command(wrapper, |guard| {
        guard.query_types.insert(heap_id.raw(), query_type.0 as u32);
        Ok(md::Command::BeginQuery {
            heap: heap_id,
            query_type: query_type.0 as u32,
            index,
        })
    });
}

unsafe extern "system" fn command_list_end_query(
    this: *mut c_void,
    heap: *mut c_void,
    query_type: D3D12_QUERY_TYPE,
    index: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (heap_id, heap_inner) = unsafe { resolve_query_heap(heap) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.EndQuery)(wrapper.inner, heap_inner, query_type, index) };
    record_command(wrapper, |guard| {
        guard.query_types.insert(heap_id.raw(), query_type.0 as u32);
        Ok(md::Command::EndQuery {
            heap: heap_id,
            query_type: query_type.0 as u32,
            index,
        })
    });
}

unsafe extern "system" fn command_list_resolve_query_data(
    this: *mut c_void,
    heap: *mut c_void,
    query_type: D3D12_QUERY_TYPE,
    start_index: u32,
    query_count: u32,
    destination: *mut c_void,
    destination_offset: u64,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (heap_id, heap_inner) = unsafe { resolve_query_heap(heap) };
    let (destination_id, destination_inner) = unsafe { resolve_resource(destination) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe {
        (vtable.ResolveQueryData)(
            wrapper.inner,
            heap_inner,
            query_type,
            start_index,
            query_count,
            destination_inner,
            destination_offset,
        )
    };
    record_command(wrapper, |guard| {
        guard.query_types.insert(heap_id.raw(), query_type.0 as u32);
        Ok(md::Command::ResolveQueryData {
            heap: heap_id,
            query_type: query_type.0 as u32,
            start_index,
            query_count,
            destination: destination_id,
            destination_offset,
        })
    });
}

unsafe extern "system" fn command_list_set_predication(
    this: *mut c_void,
    buffer: *mut c_void,
    offset: u64,
    operation: D3D12_PREDICATION_OP,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (buffer_id, buffer_inner) = if buffer.is_null() {
        (None, std::ptr::null_mut())
    } else {
        let (id, inner) = unsafe { resolve_resource(buffer) };
        (Some(id), inner)
    };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.SetPredication)(wrapper.inner, buffer_inner, offset, operation) };
    record_command(wrapper, |_| {
        Ok(md::Command::SetPredication {
            buffer: buffer_id,
            offset,
            operation: operation.0 as u32,
        })
    });
}

unsafe extern "system" fn command_list_execute_indirect(
    this: *mut c_void,
    command_signature: *mut c_void,
    max_command_count: u32,
    argument_buffer: *mut c_void,
    argument_buffer_offset: u64,
    count_buffer: *mut c_void,
    count_buffer_offset: u64,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (signature_id, signature_inner) = unsafe { resolve_command_signature(command_signature) };
    let (argument_id, argument_inner) = unsafe { resolve_resource(argument_buffer) };
    let (count_id, count_inner) = if count_buffer.is_null() {
        (None, std::ptr::null_mut())
    } else {
        let (id, inner) = unsafe { resolve_resource(count_buffer) };
        (Some(id), inner)
    };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe {
        (vtable.ExecuteIndirect)(
            wrapper.inner,
            signature_inner,
            max_command_count,
            argument_inner,
            argument_buffer_offset,
            count_inner,
            count_buffer_offset,
        )
    };
    record_command(wrapper, |_| {
        Ok(md::Command::ExecuteIndirect {
            command_signature: signature_id,
            max_command_count,
            argument_buffer: argument_id,
            argument_buffer_offset,
            count_buffer: count_id,
            count_buffer_offset,
        })
    });
}

unsafe fn render_pass_beginning_from_windows(
    access: &windows::Win32::Graphics::Direct3D12::D3D12_RENDER_PASS_BEGINNING_ACCESS,
) -> Result<md::RenderPassBeginningAccess, String> {
    use windows::Win32::Graphics::Direct3D12::*;
    let kind = access.Type;
    if kind == D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_DISCARD {
        Ok(md::RenderPassBeginningAccess::Discard)
    } else if kind == D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_PRESERVE {
        Ok(md::RenderPassBeginningAccess::Preserve)
    } else if kind == D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_CLEAR {
        let clear = unsafe { access.Anonymous.Clear.ClearValue };
        Ok(md::RenderPassBeginningAccess::Clear(
            resource::clear_from_windows(&clear),
        ))
    } else if kind == D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_NO_ACCESS {
        Ok(md::RenderPassBeginningAccess::NoAccess)
    } else if kind == D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_PRESERVE_LOCAL_RENDER {
        let local = unsafe { access.Anonymous.PreserveLocal };
        Ok(md::RenderPassBeginningAccess::PreserveLocalRender {
            additional_width: local.AdditionalWidth,
            additional_height: local.AdditionalHeight,
        })
    } else if kind == D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_PRESERVE_LOCAL_SRV {
        let local = unsafe { access.Anonymous.PreserveLocal };
        Ok(md::RenderPassBeginningAccess::PreserveLocalSrv {
            additional_width: local.AdditionalWidth,
            additional_height: local.AdditionalHeight,
        })
    } else if kind == D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_PRESERVE_LOCAL_UAV {
        let local = unsafe { access.Anonymous.PreserveLocal };
        Ok(md::RenderPassBeginningAccess::PreserveLocalUav {
            additional_width: local.AdditionalWidth,
            additional_height: local.AdditionalHeight,
        })
    } else {
        Err(format!(
            "Direct3D 12 BeginRenderPass received unknown beginning access type {}",
            kind.0
        ))
    }
}

fn render_pass_beginning_to_windows(
    access: &md::RenderPassBeginningAccess,
) -> windows::Win32::Graphics::Direct3D12::D3D12_RENDER_PASS_BEGINNING_ACCESS {
    use windows::Win32::Graphics::Direct3D12::*;
    let (kind, anonymous) = match *access {
        md::RenderPassBeginningAccess::Discard => (
            D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_DISCARD,
            D3D12_RENDER_PASS_BEGINNING_ACCESS_0 {
                PreserveLocal: D3D12_RENDER_PASS_BEGINNING_ACCESS_PRESERVE_LOCAL_PARAMETERS {
                    AdditionalWidth: 0,
                    AdditionalHeight: 0,
                },
            },
        ),
        md::RenderPassBeginningAccess::Preserve => (
            D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_PRESERVE,
            D3D12_RENDER_PASS_BEGINNING_ACCESS_0 {
                PreserveLocal: D3D12_RENDER_PASS_BEGINNING_ACCESS_PRESERVE_LOCAL_PARAMETERS {
                    AdditionalWidth: 0,
                    AdditionalHeight: 0,
                },
            },
        ),
        md::RenderPassBeginningAccess::Clear(clear) => (
            D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_CLEAR,
            D3D12_RENDER_PASS_BEGINNING_ACCESS_0 {
                Clear: D3D12_RENDER_PASS_BEGINNING_ACCESS_CLEAR_PARAMETERS {
                    ClearValue: resource::clear_to_windows(clear),
                },
            },
        ),
        md::RenderPassBeginningAccess::NoAccess => (
            D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_NO_ACCESS,
            D3D12_RENDER_PASS_BEGINNING_ACCESS_0 {
                PreserveLocal: D3D12_RENDER_PASS_BEGINNING_ACCESS_PRESERVE_LOCAL_PARAMETERS {
                    AdditionalWidth: 0,
                    AdditionalHeight: 0,
                },
            },
        ),
        md::RenderPassBeginningAccess::PreserveLocalRender {
            additional_width,
            additional_height,
        } => (
            D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_PRESERVE_LOCAL_RENDER,
            D3D12_RENDER_PASS_BEGINNING_ACCESS_0 {
                PreserveLocal: D3D12_RENDER_PASS_BEGINNING_ACCESS_PRESERVE_LOCAL_PARAMETERS {
                    AdditionalWidth: additional_width,
                    AdditionalHeight: additional_height,
                },
            },
        ),
        md::RenderPassBeginningAccess::PreserveLocalSrv {
            additional_width,
            additional_height,
        } => (
            D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_PRESERVE_LOCAL_SRV,
            D3D12_RENDER_PASS_BEGINNING_ACCESS_0 {
                PreserveLocal: D3D12_RENDER_PASS_BEGINNING_ACCESS_PRESERVE_LOCAL_PARAMETERS {
                    AdditionalWidth: additional_width,
                    AdditionalHeight: additional_height,
                },
            },
        ),
        md::RenderPassBeginningAccess::PreserveLocalUav {
            additional_width,
            additional_height,
        } => (
            D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_PRESERVE_LOCAL_UAV,
            D3D12_RENDER_PASS_BEGINNING_ACCESS_0 {
                PreserveLocal: D3D12_RENDER_PASS_BEGINNING_ACCESS_PRESERVE_LOCAL_PARAMETERS {
                    AdditionalWidth: additional_width,
                    AdditionalHeight: additional_height,
                },
            },
        ),
    };
    D3D12_RENDER_PASS_BEGINNING_ACCESS {
        Type: kind,
        Anonymous: anonymous,
    }
}

unsafe fn render_pass_ending_from_windows(
    access: &windows::Win32::Graphics::Direct3D12::D3D12_RENDER_PASS_ENDING_ACCESS,
) -> Result<
    (
        md::RenderPassEndingAccess,
        windows::Win32::Graphics::Direct3D12::D3D12_RENDER_PASS_ENDING_ACCESS,
    ),
    String,
> {
    use windows::Win32::Graphics::Direct3D12::*;
    let kind = access.Type;
    let simple = |model: md::RenderPassEndingAccess, native_type| {
        let native = D3D12_RENDER_PASS_ENDING_ACCESS {
            Type: native_type,
            Anonymous: D3D12_RENDER_PASS_ENDING_ACCESS_0 {
                PreserveLocal: D3D12_RENDER_PASS_ENDING_ACCESS_PRESERVE_LOCAL_PARAMETERS {
                    AdditionalWidth: 0,
                    AdditionalHeight: 0,
                },
            },
        };
        Ok((model, native))
    };
    if kind == D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_DISCARD {
        simple(
            md::RenderPassEndingAccess::Discard,
            D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_DISCARD,
        )
    } else if kind == D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_PRESERVE {
        simple(
            md::RenderPassEndingAccess::Preserve,
            D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_PRESERVE,
        )
    } else if kind == D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_NO_ACCESS {
        simple(
            md::RenderPassEndingAccess::NoAccess,
            D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_NO_ACCESS,
        )
    } else if kind == D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_PRESERVE_LOCAL_RENDER {
        let local = unsafe { access.Anonymous.PreserveLocal };
        let model = md::RenderPassEndingAccess::PreserveLocalRender {
            additional_width: local.AdditionalWidth,
            additional_height: local.AdditionalHeight,
        };
        let native = D3D12_RENDER_PASS_ENDING_ACCESS {
            Type: kind,
            Anonymous: D3D12_RENDER_PASS_ENDING_ACCESS_0 {
                PreserveLocal: local,
            },
        };
        Ok((model, native))
    } else if kind == D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_PRESERVE_LOCAL_SRV {
        let local = unsafe { access.Anonymous.PreserveLocal };
        let model = md::RenderPassEndingAccess::PreserveLocalSrv {
            additional_width: local.AdditionalWidth,
            additional_height: local.AdditionalHeight,
        };
        let native = D3D12_RENDER_PASS_ENDING_ACCESS {
            Type: kind,
            Anonymous: D3D12_RENDER_PASS_ENDING_ACCESS_0 {
                PreserveLocal: local,
            },
        };
        Ok((model, native))
    } else if kind == D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_PRESERVE_LOCAL_UAV {
        let local = unsafe { access.Anonymous.PreserveLocal };
        let model = md::RenderPassEndingAccess::PreserveLocalUav {
            additional_width: local.AdditionalWidth,
            additional_height: local.AdditionalHeight,
        };
        let native = D3D12_RENDER_PASS_ENDING_ACCESS {
            Type: kind,
            Anonymous: D3D12_RENDER_PASS_ENDING_ACCESS_0 {
                PreserveLocal: local,
            },
        };
        Ok((model, native))
    } else if kind == D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_RESOLVE {
        let resolve = unsafe { &access.Anonymous.Resolve };
        let source_raw = option_raw(&resolve.pSrcResource);
        let destination_raw = option_raw(&resolve.pDstResource);
        if source_raw.is_null() || destination_raw.is_null() {
            return Err("Direct3D 12 render pass resolve has a null resource".to_owned());
        }
        let (source, source_inner) = unsafe { resolve_resource(source_raw) };
        let (destination, destination_inner) = unsafe { resolve_resource(destination_raw) };
        let count = resolve.SubresourceCount as usize;
        let mut subresources = Vec::with_capacity(count.min(64));
        if count != 0 {
            if resolve.pSubresourceParameters.is_null() {
                return Err(
                    "Direct3D 12 render pass resolve has null subresource parameters".to_owned(),
                );
            }
            let source =
                unsafe { std::slice::from_raw_parts(resolve.pSubresourceParameters, count) };
            for item in source {
                subresources.push(md::RenderPassResolveSubresource {
                    source_subresource: item.SrcSubresource,
                    destination_subresource: item.DstSubresource,
                    destination_x: item.DstX,
                    destination_y: item.DstY,
                    source_rect: md::Rect {
                        left: item.SrcRect.left,
                        top: item.SrcRect.top,
                        right: item.SrcRect.right,
                        bottom: item.SrcRect.bottom,
                    },
                });
            }
        }
        let model = md::RenderPassEndingAccess::Resolve(md::RenderPassResolve {
            source,
            destination,
            subresources,
            format: resolve.Format.0 as u32,
            mode: resolve.ResolveMode.0 as u32,
            preserve_source: resolve.PreserveResolveSource.as_bool(),
        });
        let native = D3D12_RENDER_PASS_ENDING_ACCESS {
            Type: kind,
            Anonymous: D3D12_RENDER_PASS_ENDING_ACCESS_0 {
                Resolve: ManuallyDrop::new(D3D12_RENDER_PASS_ENDING_ACCESS_RESOLVE_PARAMETERS {
                    pSrcResource: unsafe { resource_option(source_inner) },
                    pDstResource: unsafe { resource_option(destination_inner) },
                    SubresourceCount: resolve.SubresourceCount,
                    pSubresourceParameters: resolve.pSubresourceParameters,
                    Format: resolve.Format,
                    ResolveMode: resolve.ResolveMode,
                    PreserveResolveSource: resolve.PreserveResolveSource,
                }),
            },
        };
        Ok((model, native))
    } else {
        Err(format!(
            "Direct3D 12 BeginRenderPass received unknown ending access type {}",
            kind.0
        ))
    }
}

type PreparedRenderPass = (
    Vec<windows::Win32::Graphics::Direct3D12::D3D12_RENDER_PASS_RENDER_TARGET_DESC>,
    Option<windows::Win32::Graphics::Direct3D12::D3D12_RENDER_PASS_DEPTH_STENCIL_DESC>,
    Option<md::Command>,
);

unsafe fn prepare_render_pass(
    guard: &State,
    count: u32,
    render_targets: *const windows::Win32::Graphics::Direct3D12::D3D12_RENDER_PASS_RENDER_TARGET_DESC,
    depth_stencil: *const windows::Win32::Graphics::Direct3D12::D3D12_RENDER_PASS_DEPTH_STENCIL_DESC,
) -> Result<PreparedRenderPass, String> {
    use windows::Win32::Graphics::Direct3D12::*;
    if count != 0 && render_targets.is_null() {
        return Err("Direct3D 12 BeginRenderPass received null render targets".to_owned());
    }
    let source = if count == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(render_targets, count as usize) }
    };
    let mut native_targets = Vec::with_capacity(source.len());
    let mut model_targets = Vec::with_capacity(source.len());
    for target in source {
        let view = if guard.finished {
            md::DescriptorRef {
                heap: ObjectId::from_raw(0),
                index: 0,
            }
        } else {
            let (heap, index) = guard.resolve_cpu_handle(target.cpuDescriptor)?;
            md::DescriptorRef {
                heap: ObjectId::from_raw(heap),
                index,
            }
        };
        let beginning = unsafe { render_pass_beginning_from_windows(&target.BeginningAccess) }?;
        let (ending, native_ending) =
            unsafe { render_pass_ending_from_windows(&target.EndingAccess) }?;
        native_targets.push(D3D12_RENDER_PASS_RENDER_TARGET_DESC {
            cpuDescriptor: target.cpuDescriptor,
            BeginningAccess: render_pass_beginning_to_windows(&beginning),
            EndingAccess: native_ending,
        });
        if !guard.finished {
            model_targets.push(md::RenderPassRenderTarget {
                view,
                beginning,
                ending,
            });
        }
    }
    let mut native_depth = None;
    let mut model_depth = None;
    if !depth_stencil.is_null() {
        let depth = unsafe { &*depth_stencil };
        let view = if guard.finished {
            md::DescriptorRef {
                heap: ObjectId::from_raw(0),
                index: 0,
            }
        } else {
            let (heap, index) = guard.resolve_cpu_handle(depth.cpuDescriptor)?;
            md::DescriptorRef {
                heap: ObjectId::from_raw(heap),
                index,
            }
        };
        let depth_beginning =
            unsafe { render_pass_beginning_from_windows(&depth.DepthBeginningAccess) }?;
        let (depth_ending, native_depth_ending) =
            unsafe { render_pass_ending_from_windows(&depth.DepthEndingAccess) }?;
        let stencil_beginning =
            unsafe { render_pass_beginning_from_windows(&depth.StencilBeginningAccess) }?;
        let (stencil_ending, native_stencil_ending) =
            unsafe { render_pass_ending_from_windows(&depth.StencilEndingAccess) }?;
        native_depth = Some(D3D12_RENDER_PASS_DEPTH_STENCIL_DESC {
            cpuDescriptor: depth.cpuDescriptor,
            DepthBeginningAccess: render_pass_beginning_to_windows(&depth_beginning),
            StencilBeginningAccess: render_pass_beginning_to_windows(&stencil_beginning),
            DepthEndingAccess: native_depth_ending,
            StencilEndingAccess: native_stencil_ending,
        });
        if !guard.finished {
            model_depth = Some(md::RenderPassDepthStencil {
                view,
                depth_beginning,
                depth_ending,
                stencil_beginning,
                stencil_ending,
            });
        }
    }
    let model = if guard.finished {
        None
    } else {
        Some(md::Command::BeginRenderPass {
            render_targets: model_targets,
            depth_stencil: model_depth,
            flags: 0,
        })
    };
    Ok((native_targets, native_depth, model))
}

unsafe fn command_list_atomic_copy_buffer(
    this: *mut c_void,
    destination: *mut c_void,
    destination_offset: u64,
    source: *mut c_void,
    source_offset: u64,
    dependencies: u32,
    dependent_resources: *const *mut c_void,
    dependent_ranges: *const D3D12_SUBRESOURCE_RANGE_UINT64,
    wide: bool,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (destination_id, destination_inner) = unsafe { resolve_resource(destination) };
    let (source_id, source_inner) = unsafe { resolve_resource(source) };
    let pointers = if dependencies == 0 {
        &[][..]
    } else {
        if dependent_resources.is_null() {
            abort_capture("Direct3D 12 AtomicCopyBuffer received null dependencies");
        }
        unsafe { std::slice::from_raw_parts(dependent_resources, dependencies as usize) }
    };
    let ranges = if dependencies == 0 {
        &[][..]
    } else {
        if dependent_ranges.is_null() {
            abort_capture("Direct3D 12 AtomicCopyBuffer received null dependency ranges");
        }
        unsafe { std::slice::from_raw_parts(dependent_ranges, dependencies as usize) }
    };
    let mut inner_pointers = Vec::with_capacity(pointers.len());
    let mut model_dependencies = Vec::with_capacity(pointers.len());
    for (pointer, range) in pointers.iter().zip(ranges.iter()) {
        let (id, inner) = unsafe { resolve_resource(*pointer) };
        inner_pointers.push(inner);
        model_dependencies.push(md::AtomicCopyDependency {
            resource: id,
            subresource: range.Subresource,
            range_begin: range.Range.Begin,
            range_end: range.Range.End,
        });
    }
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList1_Vtbl) };
    let dependency_pointer = if inner_pointers.is_empty() {
        std::ptr::null()
    } else {
        inner_pointers.as_ptr()
    };
    unsafe {
        if wide {
            (vtable.AtomicCopyBufferUINT64)(
                wrapper.inner,
                destination_inner,
                destination_offset,
                source_inner,
                source_offset,
                dependencies,
                dependency_pointer,
                dependent_ranges,
            )
        } else {
            (vtable.AtomicCopyBufferUINT)(
                wrapper.inner,
                destination_inner,
                destination_offset,
                source_inner,
                source_offset,
                dependencies,
                dependency_pointer,
                dependent_ranges,
            )
        }
    };
    record_command(wrapper, |_| {
        Ok(md::Command::AtomicCopyBuffer {
            destination: destination_id,
            destination_offset,
            source: source_id,
            source_offset,
            dependencies: model_dependencies,
            wide,
        })
    });
}

unsafe extern "system" fn command_list_atomic_copy_buffer_uint(
    this: *mut c_void,
    destination: *mut c_void,
    destination_offset: u64,
    source: *mut c_void,
    source_offset: u64,
    dependencies: u32,
    dependent_resources: *const *mut c_void,
    dependent_ranges: *const D3D12_SUBRESOURCE_RANGE_UINT64,
) {
    unsafe {
        command_list_atomic_copy_buffer(
            this,
            destination,
            destination_offset,
            source,
            source_offset,
            dependencies,
            dependent_resources,
            dependent_ranges,
            false,
        )
    };
}

unsafe extern "system" fn command_list_atomic_copy_buffer_uint64(
    this: *mut c_void,
    destination: *mut c_void,
    destination_offset: u64,
    source: *mut c_void,
    source_offset: u64,
    dependencies: u32,
    dependent_resources: *const *mut c_void,
    dependent_ranges: *const D3D12_SUBRESOURCE_RANGE_UINT64,
) {
    unsafe {
        command_list_atomic_copy_buffer(
            this,
            destination,
            destination_offset,
            source,
            source_offset,
            dependencies,
            dependent_resources,
            dependent_ranges,
            true,
        )
    };
}

unsafe extern "system" fn command_list_execute_bundle(this: *mut c_void, bundle: *mut c_void) {
    let wrapper = unsafe { wrapper_from(this) };
    if bundle.is_null() {
        abort_capture("Direct3D 12 ExecuteBundle received a null command list");
    }
    let entry = unsafe { interface_entry(bundle) };
    let Some((_inner, kind, _object_id)) = entry else {
        let vtable = unsafe { list_vtable(wrapper.inner) };
        unsafe { (vtable.ExecuteBundle)(wrapper.inner, bundle) };
        let mut guard = state();
        foreign_notice(&mut guard, "Direct3D 12 ExecuteBundle");
        return;
    };
    if kind != Kind::CommandList {
        abort_capture("Direct3D 12 ExecuteBundle received an untracked command list");
    }
    let bundle_wrapper = unsafe { &*(bundle as *const Wrapper) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.ExecuteBundle)(wrapper.inner, bundle_wrapper.inner) };
    if FINISHED.load(Ordering::Acquire) {
        return;
    }
    let recording = RECORDING.load(Ordering::Acquire);
    let state_ops = bundle_wrapper
        .state_ops
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    if !state_ops.is_empty() {
        wrapper
            .state_ops
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .extend(state_ops);
    }
    if recording || wrapper.always_record {
        let commands = bundle_wrapper
            .commands
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let stacks = bundle_wrapper
            .command_stacks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let mut nested = Vec::with_capacity(commands.len() + 2);
        let mut nested_stacks = Vec::with_capacity(commands.len() + 2);
        nested.push(md::Command::Marker(md::Marker {
            kind: md::MarkerKind::Begin,
            metadata: md::SYNTHETIC_MARKER_METADATA,
            data: format!("execute-bundle #{}", bundle_wrapper.bundle_id).into_bytes(),
        }));
        nested_stacks.push(0);
        nested.extend(commands);
        nested_stacks.extend(stacks);
        nested.push(md::Command::Marker(md::Marker {
            kind: md::MarkerKind::End,
            metadata: md::SYNTHETIC_MARKER_METADATA,
            data: Vec::new(),
        }));
        nested_stacks.push(0);
        wrapper
            .commands
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .extend(nested);
        wrapper
            .command_stacks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .extend(nested_stacks);
    }
}

unsafe extern "system" fn command_list_discard_resource(
    this: *mut c_void,
    resource: *mut c_void,
    region: *const D3D12_DISCARD_REGION,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (resource_id, resource_inner) = unsafe { resolve_resource(resource) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.DiscardResource)(wrapper.inner, resource_inner, region) };
    let model_region = if region.is_null() {
        None
    } else {
        let source = unsafe { &*region };
        let rects = if source.NumRects == 0 {
            Vec::new()
        } else {
            if source.pRects.is_null() {
                abort_capture("Direct3D 12 DiscardResource received null rectangles");
            }
            unsafe { std::slice::from_raw_parts(source.pRects, source.NumRects as usize) }
                .iter()
                .map(|rect| md::Rect {
                    left: rect.left,
                    top: rect.top,
                    right: rect.right,
                    bottom: rect.bottom,
                })
                .collect()
        };
        Some(md::DiscardRegion {
            rects,
            first_subresource: source.FirstSubresource,
            num_subresources: source.NumSubresources,
        })
    };
    record_command(wrapper, |_| {
        Ok(md::Command::DiscardResource {
            resource: resource_id,
            region: model_region.clone(),
        })
    });
}

unsafe extern "system" fn command_list_begin_render_pass(
    this: *mut c_void,
    count: u32,
    render_targets: *const D3D12_RENDER_PASS_RENDER_TARGET_DESC,
    depth_stencil: *const D3D12_RENDER_PASS_DEPTH_STENCIL_DESC,
    flags: D3D12_RENDER_PASS_FLAGS,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let prepared = {
        let guard = state();
        unsafe { prepare_render_pass(&guard, count, render_targets, depth_stencil) }
    };
    let (native_targets, native_depth, model) = match prepared {
        Ok(prepared) => prepared,
        Err(message) => abort_capture(&message),
    };
    let target_pointer = if native_targets.is_empty() {
        std::ptr::null()
    } else {
        native_targets.as_ptr()
    };
    let depth_pointer = native_depth
        .as_ref()
        .map_or(std::ptr::null(), std::ptr::from_ref);
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList4_Vtbl) };
    unsafe {
        (vtable.BeginRenderPass)(
            wrapper.inner,
            native_targets.len() as u32,
            target_pointer,
            depth_pointer,
            flags,
        )
    };
    if let Some(md::Command::BeginRenderPass {
        render_targets,
        depth_stencil,
        ..
    }) = model
    {
        record_command(wrapper, |_| {
            Ok(md::Command::BeginRenderPass {
                render_targets,
                depth_stencil,
                flags: flags.0 as u32,
            })
        });
    }
}

unsafe extern "system" fn command_list_end_render_pass(this: *mut c_void) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList4_Vtbl) };
    unsafe { (vtable.EndRenderPass)(wrapper.inner) };
    record_command(wrapper, |_| Ok(md::Command::EndRenderPass));
}

unsafe extern "system" fn command_list_initialize_meta_command(
    this: *mut c_void,
    meta_command: *mut c_void,
    parameters: *const c_void,
    size: usize,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (meta_command_id, inner) = unsafe { resolve_meta_command(meta_command) };
    let Some(meta_command_id) = meta_command_id else {
        abort_capture("Direct3D 12 InitializeMetaCommand received a null meta command");
    };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList4_Vtbl) };
    unsafe { (vtable.InitializeMetaCommand)(wrapper.inner, inner, parameters, size) };
    record_command(wrapper, |guard| {
        let live = guard
            .meta_commands
            .get(&meta_command_id.raw())
            .ok_or_else(|| {
                "Direct3D 12 InitializeMetaCommand referenced an unknown meta command".to_owned()
            })?;
        let stage = live
            .model
            .stages
            .iter()
            .find(|stage| stage.stage == 1)
            .ok_or_else(|| "Direct3D 12 meta command has no initialization stage".to_owned())?;
        let payload = parse_meta_command_payload(guard, parameters, size, stage)?;
        Ok(md::Command::InitializeMetaCommand {
            meta_command: meta_command_id,
            payload,
        })
    });
}

unsafe extern "system" fn command_list_execute_meta_command(
    this: *mut c_void,
    meta_command: *mut c_void,
    parameters: *const c_void,
    size: usize,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (meta_command_id, inner) = unsafe { resolve_meta_command(meta_command) };
    let Some(meta_command_id) = meta_command_id else {
        abort_capture("Direct3D 12 ExecuteMetaCommand received a null meta command");
    };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList4_Vtbl) };
    unsafe { (vtable.ExecuteMetaCommand)(wrapper.inner, inner, parameters, size) };
    record_command(wrapper, |guard| {
        let live = guard
            .meta_commands
            .get(&meta_command_id.raw())
            .ok_or_else(|| {
                "Direct3D 12 ExecuteMetaCommand referenced an unknown meta command".to_owned()
            })?;
        let stage = live
            .model
            .stages
            .iter()
            .find(|stage| stage.stage == 2)
            .ok_or_else(|| "Direct3D 12 meta command has no execution stage".to_owned())?;
        let payload = parse_meta_command_payload(guard, parameters, size, stage)?;
        Ok(md::Command::ExecuteMetaCommand {
            meta_command: meta_command_id,
            payload,
        })
    });
}

unsafe extern "system" fn command_list_copy_tiles(
    this: *mut c_void,
    resource: *mut c_void,
    start: *const D3D12_TILED_RESOURCE_COORDINATE,
    region_size: *const D3D12_TILE_REGION_SIZE,
    buffer: *mut c_void,
    buffer_offset: u64,
    flags: D3D12_TILE_COPY_FLAGS,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (resource_id, resource_inner) = unsafe { resolve_resource(resource) };
    let (buffer_id, buffer_inner) = unsafe { resolve_resource(buffer) };
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe {
        (vtable.CopyTiles)(
            wrapper.inner,
            resource_inner,
            start,
            region_size,
            buffer_inner,
            buffer_offset,
            flags,
        )
    };
    if start.is_null() || region_size.is_null() {
        abort_capture("Direct3D 12 CopyTiles received a null region");
    }
    let start = unsafe { &*start };
    let region = unsafe { &*region_size };
    let coordinate = md::TileCoordinate {
        x: start.X,
        y: start.Y,
        z: start.Z,
        subresource: start.Subresource,
    };
    let size = md::TileRegionSize {
        num_tiles: region.NumTiles,
        use_box: region.UseBox.as_bool(),
        width: region.Width,
        height: region.Height,
        depth: region.Depth,
    };
    record_command(wrapper, |_| {
        Ok(md::Command::CopyTiles {
            resource: resource_id,
            start: coordinate,
            region_size: size,
            buffer: buffer_id,
            buffer_offset,
            flags: flags.0 as u32,
        })
    });
}

unsafe extern "system" fn command_list_om_set_depth_bounds(
    this: *mut c_void,
    min_depth: f32,
    max_depth: f32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList1_Vtbl) };
    unsafe { (vtable.OMSetDepthBounds)(wrapper.inner, min_depth, max_depth) };
    record_command(wrapper, |_| {
        Ok(md::Command::OMSetDepthBounds {
            min_depth,
            max_depth,
        })
    });
}

unsafe extern "system" fn command_list_set_sample_positions(
    this: *mut c_void,
    samples_per_pixel: u32,
    pixels: u32,
    positions: *const D3D12_SAMPLE_POSITION,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let count = (samples_per_pixel as usize).saturating_mul(pixels as usize);
    let model = if count == 0 {
        Vec::new()
    } else {
        if positions.is_null() {
            abort_capture("Direct3D 12 SetSamplePositions received a null array");
        }
        unsafe { std::slice::from_raw_parts(positions, count) }
            .iter()
            .map(|position| md::SamplePosition {
                x: position.X,
                y: position.Y,
            })
            .collect()
    };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList1_Vtbl) };
    unsafe { (vtable.SetSamplePositions)(wrapper.inner, samples_per_pixel, pixels, positions) };
    record_command(wrapper, |_| {
        Ok(md::Command::SetSamplePositions {
            samples_per_pixel,
            pixels,
            positions: model,
        })
    });
}

unsafe extern "system" fn command_list_resolve_subresource_region(
    this: *mut c_void,
    destination: *mut c_void,
    destination_subresource: u32,
    destination_x: u32,
    destination_y: u32,
    source: *mut c_void,
    source_subresource: u32,
    source_rect: *const windows::Win32::Foundation::RECT,
    format: DXGI_FORMAT,
    resolve_mode: D3D12_RESOLVE_MODE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (destination_id, destination_inner) = unsafe { resolve_resource(destination) };
    let (source_id, source_inner) = unsafe { resolve_resource(source) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList1_Vtbl) };
    unsafe {
        (vtable.ResolveSubresourceRegion)(
            wrapper.inner,
            destination_inner,
            destination_subresource,
            destination_x,
            destination_y,
            source_inner,
            source_subresource,
            source_rect,
            format,
            resolve_mode,
        )
    };
    let rect = if source_rect.is_null() {
        None
    } else {
        let rect = unsafe { &*source_rect };
        Some(md::Rect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        })
    };
    record_command(wrapper, |_| {
        Ok(md::Command::ResolveSubresourceRegion {
            destination: destination_id,
            destination_subresource,
            destination_x,
            destination_y,
            source: source_id,
            source_subresource,
            source_rect: rect,
            format: format.0 as u32,
            resolve_mode: resolve_mode.0 as u32,
        })
    });
}

unsafe extern "system" fn command_list_set_view_instance_mask(this: *mut c_void, mask: u32) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList1_Vtbl) };
    unsafe { (vtable.SetViewInstanceMask)(wrapper.inner, mask) };
    record_command(wrapper, |_| Ok(md::Command::SetViewInstanceMask { mask }));
}

unsafe extern "system" fn command_list_write_buffer_immediate(
    this: *mut c_void,
    count: u32,
    parameters: *const D3D12_WRITEBUFFERIMMEDIATE_PARAMETER,
    modes: *const D3D12_WRITEBUFFERIMMEDIATE_MODE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList2_Vtbl) };
    unsafe { (vtable.WriteBufferImmediate)(wrapper.inner, count, parameters, modes) };
    let source = if count == 0 {
        &[][..]
    } else {
        if parameters.is_null() {
            abort_capture("Direct3D 12 WriteBufferImmediate received a null parameter array");
        }
        unsafe { std::slice::from_raw_parts(parameters, count as usize) }
    };
    let model_modes = if count == 0 || modes.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(modes, count as usize) }
            .iter()
            .map(|mode| mode.0 as u32)
            .collect()
    };
    record_command(wrapper, |guard| {
        let mut values = Vec::with_capacity(source.len());
        for parameter in source {
            let (resource, offset) = guard.resolve_gpu_address(parameter.Dest)?;
            values.push(md::BufferImmediateWrite {
                resource,
                offset,
                value: parameter.Value,
            });
        }
        Ok(md::Command::WriteBufferImmediate {
            values,
            modes: model_modes,
        })
    });
}

struct PreparedBarriers {
    model: Vec<md::EnhancedBarrier>,
    groups: Vec<agility::BarrierGroup>,
    _globals: Vec<D3D12_GLOBAL_BARRIER>,
    _textures: Vec<D3D12_TEXTURE_BARRIER>,
    _buffers: Vec<D3D12_BUFFER_BARRIER>,
    _descriptor_heaps: Vec<agility::DescriptorHeapBarrier>,
}

unsafe fn prepare_enhanced_barriers(
    count: u32,
    groups: *const D3D12_BARRIER_GROUP,
) -> PreparedBarriers {
    if count == 0 {
        return PreparedBarriers {
            model: Vec::new(),
            groups: Vec::new(),
            _globals: Vec::new(),
            _textures: Vec::new(),
            _buffers: Vec::new(),
            _descriptor_heaps: Vec::new(),
        };
    }
    if groups.is_null() {
        abort_capture("Direct3D 12 Barrier received a null group array");
    }
    let source = unsafe { std::slice::from_raw_parts(groups, count as usize) };
    let mut globals = Vec::new();
    let mut textures = Vec::new();
    let mut buffers = Vec::new();
    let mut descriptor_heaps = Vec::new();
    let mut model = Vec::new();
    for group in source {
        match group.Type {
            D3D12_BARRIER_TYPE_GLOBAL => {
                let entries = if group.NumBarriers == 0 {
                    &[][..]
                } else {
                    let pointer = unsafe { group.Anonymous.pGlobalBarriers };
                    if pointer.is_null() {
                        abort_capture("Direct3D 12 global barrier group has a null array");
                    }
                    unsafe { std::slice::from_raw_parts(pointer, group.NumBarriers as usize) }
                };
                for barrier in entries {
                    globals.push(*barrier);
                    model.push(md::EnhancedBarrier::Global {
                        sync_before: barrier.SyncBefore.0 as u32,
                        sync_after: barrier.SyncAfter.0 as u32,
                        access_before: barrier.AccessBefore.0 as u32,
                        access_after: barrier.AccessAfter.0 as u32,
                    });
                }
            }
            D3D12_BARRIER_TYPE_TEXTURE => {
                let entries = if group.NumBarriers == 0 {
                    &[][..]
                } else {
                    let pointer = unsafe { group.Anonymous.pTextureBarriers };
                    if pointer.is_null() {
                        abort_capture("Direct3D 12 texture barrier group has a null array");
                    }
                    unsafe { std::slice::from_raw_parts(pointer, group.NumBarriers as usize) }
                };
                for barrier in entries {
                    let raw = option_raw(&barrier.pResource);
                    let (resource, inner) = unsafe { resolve_resource(raw) };
                    if !resource.is_none() {
                        let range = barrier.Subresources;
                        model.push(md::EnhancedBarrier::Texture {
                            resource,
                            range: md::BarrierSubresourceRange {
                                index_or_first_mip: range.IndexOrFirstMipLevel,
                                num_mip_levels: range.NumMipLevels,
                                first_array_slice: range.FirstArraySlice,
                                num_array_slices: range.NumArraySlices,
                                first_plane: range.FirstPlane,
                                num_planes: range.NumPlanes,
                            },
                            sync_before: barrier.SyncBefore.0 as u32,
                            sync_after: barrier.SyncAfter.0 as u32,
                            access_before: barrier.AccessBefore.0 as u32,
                            access_after: barrier.AccessAfter.0 as u32,
                            layout_before: barrier.LayoutBefore.0 as u32,
                            layout_after: barrier.LayoutAfter.0 as u32,
                            flags: barrier.Flags.0 as u32,
                        });
                    }
                    let mut patched = barrier.clone();
                    patched.pResource = unsafe { resource_option(inner) };
                    textures.push(patched);
                }
            }
            D3D12_BARRIER_TYPE_BUFFER => {
                let entries = if group.NumBarriers == 0 {
                    &[][..]
                } else {
                    let pointer = unsafe { group.Anonymous.pBufferBarriers };
                    if pointer.is_null() {
                        abort_capture("Direct3D 12 buffer barrier group has a null array");
                    }
                    unsafe { std::slice::from_raw_parts(pointer, group.NumBarriers as usize) }
                };
                for barrier in entries {
                    let raw = option_raw(&barrier.pResource);
                    let (resource, inner) = unsafe { resolve_resource(raw) };
                    if !resource.is_none() {
                        model.push(md::EnhancedBarrier::Buffer {
                            resource,
                            offset: barrier.Offset,
                            size: barrier.Size,
                            sync_before: barrier.SyncBefore.0 as u32,
                            sync_after: barrier.SyncAfter.0 as u32,
                            access_before: barrier.AccessBefore.0 as u32,
                            access_after: barrier.AccessAfter.0 as u32,
                        });
                    }
                    let mut patched = barrier.clone();
                    patched.pResource = unsafe { resource_option(inner) };
                    buffers.push(patched);
                }
            }
            D3D12_BARRIER_TYPE(3) => {
                let raw_group = unsafe {
                    std::ptr::read_unaligned(
                        std::ptr::from_ref(group).cast::<agility::BarrierGroup>(),
                    )
                };
                let entries = if group.NumBarriers == 0 {
                    &[][..]
                } else {
                    let pointer = raw_group.barriers.cast::<agility::DescriptorHeapBarrier>();
                    if pointer.is_null() {
                        abort_capture("Direct3D 12 descriptor heap barrier group has a null array");
                    }
                    unsafe { std::slice::from_raw_parts(pointer, group.NumBarriers as usize) }
                };
                let guard = state();
                for barrier in entries {
                    let descriptor = match guard.resolve_gpu_handle(D3D12_GPU_DESCRIPTOR_HANDLE {
                        ptr: barrier.base_descriptor.ptr,
                    }) {
                        Ok(value) => Some(value),
                        Err(message) if foreign_take() => {
                            let _ = message;
                            None
                        }
                        Err(message) => {
                            drop(guard);
                            abort_capture(&message);
                        }
                    };
                    descriptor_heaps.push(*barrier);
                    if let Some(descriptor) = descriptor {
                        model.push(md::EnhancedBarrier::DescriptorHeap {
                            descriptor,
                            num_descriptors: barrier.num_descriptors,
                            sync_before: barrier.sync_before as u32,
                            sync_after: barrier.sync_after as u32,
                            access_before: barrier.access_before as u32,
                            access_after: barrier.access_after as u32,
                        });
                    } else {
                        foreign_mark();
                    }
                }
            }
            _ => {
                abort_capture("Direct3D 12 Barrier received an unknown group type");
            }
        }
    }
    let mut patched_groups = Vec::new();
    if !globals.is_empty() {
        patched_groups.push(agility::BarrierGroup {
            kind: 0,
            num_barriers: globals.len() as u32,
            barriers: globals.as_ptr().cast(),
        });
    }
    if !textures.is_empty() {
        patched_groups.push(agility::BarrierGroup {
            kind: 1,
            num_barriers: textures.len() as u32,
            barriers: textures.as_ptr().cast(),
        });
    }
    if !buffers.is_empty() {
        patched_groups.push(agility::BarrierGroup {
            kind: 2,
            num_barriers: buffers.len() as u32,
            barriers: buffers.as_ptr().cast(),
        });
    }
    if !descriptor_heaps.is_empty() {
        patched_groups.push(agility::BarrierGroup {
            kind: 3,
            num_barriers: descriptor_heaps.len() as u32,
            barriers: descriptor_heaps.as_ptr().cast(),
        });
    }
    PreparedBarriers {
        model,
        groups: patched_groups,
        _globals: globals,
        _textures: textures,
        _buffers: buffers,
        _descriptor_heaps: descriptor_heaps,
    }
}

unsafe fn record_enhanced_barriers(
    wrapper: &Wrapper,
    count: u32,
    groups: *const D3D12_BARRIER_GROUP,
) {
    if count == 0 {
        return;
    }
    let prepared = unsafe { prepare_enhanced_barriers(count, groups) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList7_Vtbl) };
    unsafe {
        (vtable.Barrier)(
            wrapper.inner,
            prepared.groups.len() as u32,
            prepared.groups.as_ptr().cast(),
        )
    };
    let PreparedBarriers {
        model,
        groups,
        _globals,
        _textures,
        _buffers,
        _descriptor_heaps,
    } = prepared;
    drop(groups);
    record_state_command(wrapper, |_| {
        Ok(md::Command::EnhancedBarriers { barriers: model })
    });
}

unsafe extern "system" fn command_list_enhanced_barrier(
    this: *mut c_void,
    count: u32,
    groups: *const D3D12_BARRIER_GROUP,
) {
    let wrapper = unsafe { wrapper_from(this) };
    unsafe { record_enhanced_barriers(wrapper, count, groups) };
}

unsafe extern "system" fn command_list_rs_set_shading_rate(
    this: *mut c_void,
    base: D3D12_SHADING_RATE,
    combiners: *const D3D12_SHADING_RATE_COMBINER,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList5_Vtbl) };
    unsafe { (vtable.RSSetShadingRate)(wrapper.inner, base, combiners) };
    let model = if combiners.is_null() {
        None
    } else {
        let values = unsafe { std::slice::from_raw_parts(combiners, 2) };
        Some([values[0].0 as u32, values[1].0 as u32])
    };
    record_command(wrapper, |_| {
        Ok(md::Command::RSSetShadingRate {
            base: base.0 as u32,
            combiners: model,
        })
    });
}

unsafe extern "system" fn command_list_rs_set_shading_rate_image(
    this: *mut c_void,
    resource: *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let resource_id = unsafe { resolve_optional_resource(resource) };
    let inner = if resource.is_null() {
        std::ptr::null_mut()
    } else {
        unsafe { resolve_resource(resource) }.1
    };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList5_Vtbl) };
    unsafe { (vtable.RSSetShadingRateImage)(wrapper.inner, inner) };
    record_command(wrapper, |_| {
        Ok(md::Command::RSSetShadingRateImage {
            resource: resource_id,
        })
    });
}

unsafe extern "system" fn command_list_dispatch_mesh(this: *mut c_void, x: u32, y: u32, z: u32) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList6_Vtbl) };
    unsafe { (vtable.DispatchMesh)(wrapper.inner, x, y, z) };
    record_command(wrapper, |_| Ok(md::Command::DispatchMesh { x, y, z }));
}

unsafe extern "system" fn command_list_om_set_front_and_back_stencil_ref(
    this: *mut c_void,
    front: u32,
    back: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList8_Vtbl) };
    unsafe { (vtable.OMSetFrontAndBackStencilRef)(wrapper.inner, front, back) };
    record_command(wrapper, |_| {
        Ok(md::Command::OMSetFrontAndBackStencilRef { front, back })
    });
}

unsafe extern "system" fn command_list_rs_set_depth_bias(
    this: *mut c_void,
    depth_bias: f32,
    depth_bias_clamp: f32,
    slope_scaled_depth_bias: f32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList9_Vtbl) };
    unsafe {
        (vtable.RSSetDepthBias)(
            wrapper.inner,
            depth_bias,
            depth_bias_clamp,
            slope_scaled_depth_bias,
        )
    };
    record_command(wrapper, |_| {
        Ok(md::Command::RSSetDepthBias {
            depth_bias,
            depth_bias_clamp,
            slope_scaled_depth_bias,
        })
    });
}

unsafe extern "system" fn command_list_ia_set_index_buffer_strip_cut_value(
    this: *mut c_void,
    value: D3D12_INDEX_BUFFER_STRIP_CUT_VALUE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList9_Vtbl) };
    unsafe { (vtable.IASetIndexBufferStripCutValue)(wrapper.inner, value) };
    record_command(wrapper, |_| {
        Ok(md::Command::IASetIndexBufferStripCutValue {
            value: value.0 as u32,
        })
    });
}

unsafe extern "system" fn command_list_build_raytracing_acceleration_structure(
    this: *mut c_void,
    desc: *const D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC,
    postbuild_count: u32,
    postbuild: *const D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if desc.is_null() {
        abort_capture(
            "Direct3D 12 BuildRaytracingAccelerationStructure received a null descriptor",
        );
    }
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList4_Vtbl) };
    unsafe {
        (vtable.BuildRaytracingAccelerationStructure)(
            wrapper.inner,
            desc,
            postbuild_count,
            postbuild,
        )
    };
    record_state_command(wrapper, |guard| {
        let mut resolve = |address: u64| -> Result<md::BufferAddress, String> {
            let (resource, offset) = guard.resolve_gpu_address(address)?;
            Ok(md::BufferAddress { resource, offset })
        };
        let build = raytracing::build_from_windows(
            unsafe { &*desc },
            postbuild_count,
            postbuild,
            &mut resolve,
        )?;
        Ok(md::Command::BuildRaytracingAccelerationStructure { build })
    });
}

unsafe extern "system" fn command_list_emit_raytracing_postbuild_info(
    this: *mut c_void,
    desc: *const D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC,
    source_count: u32,
    sources: *const u64,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if desc.is_null() {
        abort_capture(
            "Direct3D 12 EmitRaytracingAccelerationStructurePostbuildInfo received a null descriptor",
        );
    }
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList4_Vtbl) };
    unsafe {
        (vtable.EmitRaytracingAccelerationStructurePostbuildInfo)(
            wrapper.inner,
            desc,
            source_count,
            sources,
        )
    };
    record_state_command(wrapper, |guard| {
        let mut resolve = |address: u64| -> Result<md::BufferAddress, String> {
            let (resource, offset) = guard.resolve_gpu_address(address)?;
            Ok(md::BufferAddress { resource, offset })
        };
        let emit =
            raytracing::emit_from_windows(unsafe { &*desc }, source_count, sources, &mut resolve)?;
        Ok(md::Command::EmitRaytracingPostbuildInfo { emit })
    });
}

unsafe extern "system" fn command_list_copy_raytracing_acceleration_structure(
    this: *mut c_void,
    destination: u64,
    source: u64,
    mode: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList4_Vtbl) };
    unsafe {
        (vtable.CopyRaytracingAccelerationStructure)(wrapper.inner, destination, source, mode)
    };
    record_state_command(wrapper, |guard| {
        let mut resolve = |address: u64| -> Result<md::BufferAddress, String> {
            let (resource, offset) = guard.resolve_gpu_address(address)?;
            Ok(md::BufferAddress { resource, offset })
        };
        let copy = raytracing::copy_from_windows(destination, source, mode, &mut resolve)?;
        Ok(md::Command::CopyRaytracingAccelerationStructure { copy })
    });
}

unsafe extern "system" fn command_list_set_pipeline_state1(
    this: *mut c_void,
    state_object: *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (state_object_id, state_object_inner) = unsafe { resolve_state_object(state_object) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList4_Vtbl) };
    unsafe { (vtable.SetPipelineState1)(wrapper.inner, state_object_inner) };
    record_command(wrapper, |_| {
        Ok(md::Command::SetStateObject {
            state_object: state_object_id,
        })
    });
}

unsafe extern "system" fn command_list_dispatch_rays(
    this: *mut c_void,
    desc: *const D3D12_DISPATCH_RAYS_DESC,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if desc.is_null() {
        abort_capture("Direct3D 12 DispatchRays received a null descriptor");
    }
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList4_Vtbl) };
    unsafe { (vtable.DispatchRays)(wrapper.inner, desc) };
    record_command(wrapper, |guard| {
        let mut resolve = |address: u64| -> Result<md::BufferAddress, String> {
            let (resource, offset) = guard.resolve_gpu_address(address)?;
            Ok(md::BufferAddress { resource, offset })
        };
        let desc = raytracing::dispatch_rays_from_windows(unsafe { &*desc }, &mut resolve)?;
        Ok(md::Command::DispatchRays { desc })
    });
}

unsafe extern "system" fn command_list_set_program(
    this: *mut c_void,
    desc: *const D3D12_SET_PROGRAM_DESC,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if desc.is_null() {
        abort_capture("Direct3D 12 SetProgram received a null descriptor");
    }
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList10_Vtbl) };
    unsafe { (vtable.SetProgram)(wrapper.inner, desc) };
    record_command(wrapper, |guard| {
        let mut resolve = |address: u64| -> Result<md::BufferAddress, String> {
            let (resource, offset) = guard.resolve_gpu_address(address)?;
            Ok(md::BufferAddress { resource, offset })
        };
        let program = raytracing::set_program_from_windows(unsafe { &*desc }, &mut resolve)?;
        Ok(md::Command::SetProgram { program })
    });
}

unsafe extern "system" fn command_list_dispatch_graph(
    this: *mut c_void,
    desc: *const D3D12_DISPATCH_GRAPH_DESC,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if desc.is_null() {
        abort_capture("Direct3D 12 DispatchGraph received a null descriptor");
    }
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D12GraphicsCommandList10_Vtbl) };
    unsafe { (vtable.DispatchGraph)(wrapper.inner, desc) };
    record_command(wrapper, |guard| {
        let state_ref: &State = guard;
        let mut resolve = |address: u64| -> Result<md::BufferAddress, String> {
            let (resource, offset) = state_ref.resolve_gpu_address(address)?;
            Ok(md::BufferAddress { resource, offset })
        };
        let mut resolve_descriptor = |pointer: u64| -> Result<md::DescriptorRef, String> {
            state_ref.resolve_gpu_handle(D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pointer })
        };
        let input = raytracing::dispatch_graph_from_windows(
            unsafe { &*desc },
            &mut resolve,
            &mut resolve_descriptor,
        )?;
        Ok(md::Command::DispatchGraph { input })
    });
}

fn box_from_windows(value: &D3D12_BOX) -> md::Box3D {
    md::Box3D {
        left: value.left,
        top: value.top,
        front: value.front,
        right: value.right,
        bottom: value.bottom,
        back: value.back,
    }
}

unsafe extern "system" fn command_list_wait_barrier(
    this: *mut c_void,
    num_barrier_groups: u32,
    barrier_groups: *const D3D12_BARRIER_GROUP,
    num_fences: u32,
    fences: *const *mut c_void,
    fence_values: *const u64,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let prepared = unsafe { prepare_enhanced_barriers(num_barrier_groups, barrier_groups) };
    if num_fences != 0 && (fences.is_null() || fence_values.is_null()) {
        abort_capture("Direct3D 12 WaitBarrier received a null fence array");
    }
    let mut model_fences = Vec::with_capacity(num_fences as usize);
    let mut fence_inners = Vec::with_capacity(num_fences as usize);
    for index in 0..num_fences as usize {
        let (fence, inner) = unsafe { resolve_fence(*fences.add(index)) };
        let value = unsafe { *fence_values.add(index) };
        model_fences.push(md::FenceWait { fence, value });
        fence_inners.push(inner);
    }
    let group_count = prepared.groups.len() as u32;
    let groups_pointer = if prepared.groups.is_empty() {
        std::ptr::null()
    } else {
        prepared.groups.as_ptr()
    };
    let fence_pointer = if fence_inners.is_empty() {
        std::ptr::null()
    } else {
        fence_inners.as_ptr()
    };
    let values_pointer = if num_fences == 0 {
        std::ptr::null()
    } else {
        fence_values
    };
    unsafe {
        agility::wait_barrier(
            wrapper.inner,
            groups_pointer,
            group_count,
            fence_pointer,
            num_fences,
            values_pointer,
        )
    };
    let PreparedBarriers {
        model,
        groups,
        _globals,
        _textures,
        _buffers,
        _descriptor_heaps,
    } = prepared;
    drop(groups);
    record_state_command(wrapper, |_| {
        Ok(md::Command::FenceWaitBarrier {
            barriers: model,
            fences: model_fences,
        })
    });
}

unsafe extern "system" fn command_list_signal_barrier(
    this: *mut c_void,
    num_barrier_groups: u32,
    barrier_groups: *const D3D12_BARRIER_GROUP,
    fence: *mut c_void,
    value: u64,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (fence_id, fence_inner) = unsafe { resolve_fence(fence) };
    let prepared = unsafe { prepare_enhanced_barriers(num_barrier_groups, barrier_groups) };
    let group_count = prepared.groups.len() as u32;
    let groups_pointer = if prepared.groups.is_empty() {
        std::ptr::null()
    } else {
        prepared.groups.as_ptr()
    };
    unsafe {
        agility::signal_barrier(
            wrapper.inner,
            groups_pointer,
            group_count,
            fence_inner,
            value,
        )
    };
    let PreparedBarriers {
        model,
        groups,
        _globals,
        _textures,
        _buffers,
        _descriptor_heaps,
    } = prepared;
    drop(groups);
    record_state_command(wrapper, |_| {
        Ok(md::Command::FenceSignalBarrier {
            barriers: model,
            fence: fence_id,
            value,
        })
    });
}

unsafe extern "system" fn command_list_copy_buffer_regions(
    this: *mut c_void,
    num_regions: u32,
    destination_buffers: *const *mut c_void,
    destination_offsets: *const u64,
    source_buffers: *const *mut c_void,
    source_offsets: *const u64,
    sizes: *const u64,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if num_regions != 0
        && (destination_buffers.is_null()
            || destination_offsets.is_null()
            || source_buffers.is_null()
            || source_offsets.is_null()
            || sizes.is_null())
    {
        abort_capture("Direct3D 12 CopyBufferRegions received a null region array");
    }
    let mut model_regions = Vec::with_capacity(num_regions as usize);
    let mut destination_inners = Vec::with_capacity(num_regions as usize);
    let mut source_inners = Vec::with_capacity(num_regions as usize);
    for index in 0..num_regions as usize {
        let (destination, destination_inner) =
            unsafe { resolve_resource(*destination_buffers.add(index)) };
        let (source, source_inner) = unsafe { resolve_resource(*source_buffers.add(index)) };
        let destination_offset = unsafe { *destination_offsets.add(index) };
        let source_offset = unsafe { *source_offsets.add(index) };
        let size = unsafe { *sizes.add(index) };
        model_regions.push(md::BufferRegionCopy {
            destination,
            destination_offset,
            source,
            source_offset,
            size,
        });
        destination_inners.push(destination_inner);
        source_inners.push(source_inner);
    }
    let destination_pointer = if destination_inners.is_empty() {
        std::ptr::null()
    } else {
        destination_inners.as_ptr()
    };
    let source_pointer = if source_inners.is_empty() {
        std::ptr::null()
    } else {
        source_inners.as_ptr()
    };
    unsafe {
        agility::copy_buffer_regions(
            wrapper.inner,
            num_regions,
            destination_pointer,
            destination_offsets,
            source_pointer,
            source_offsets,
            sizes,
        )
    };
    record_command(wrapper, |_| {
        Ok(md::Command::CopyBufferRegions {
            regions: model_regions,
        })
    });
}

unsafe extern "system" fn command_list_copy_texture_regions(
    this: *mut c_void,
    num_descs: u32,
    copy_descs: *const agility::TextureCopyDesc,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if num_descs != 0 && copy_descs.is_null() {
        abort_capture("Direct3D 12 CopyTextureRegions received a null descriptor array");
    }
    let source = if num_descs == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(copy_descs, num_descs as usize) }
    };
    let mut patched_descs = Vec::with_capacity(source.len());
    let mut model_copies = Vec::with_capacity(source.len());
    for desc in source {
        let mut patched = *desc;
        let model_desc = match desc.kind {
            0 => {
                let value = unsafe { desc.data.texture_to_texture };
                let (destination, destination_inner) =
                    unsafe { resolve_resource(value.destination) };
                let (source, source_inner) = unsafe { resolve_resource(value.source) };
                patched.data = agility::TextureCopyData {
                    texture_to_texture: agility::TextureTextureCopyDesc {
                        destination: destination_inner,
                        destination_subresource: value.destination_subresource,
                        source: source_inner,
                        source_subresource: value.source_subresource,
                    },
                };
                md::TextureCopyDesc::TextureToTexture {
                    destination,
                    destination_subresource: value.destination_subresource,
                    source,
                    source_subresource: value.source_subresource,
                }
            }
            1 | 2 => {
                let value = unsafe { desc.data.buffer_texture };
                let (buffer, buffer_inner) = unsafe { resolve_resource(value.buffer) };
                let (texture, texture_inner) = unsafe { resolve_resource(value.texture) };
                patched.data = agility::TextureCopyData {
                    buffer_texture: agility::BufferTextureCopyDesc {
                        buffer: buffer_inner,
                        texture: texture_inner,
                        subresource: value.subresource,
                        placed_footprint: value.placed_footprint,
                    },
                };
                let footprint = md::SubresourceFootprint {
                    format: value.placed_footprint.Footprint.Format.0 as u32,
                    width: value.placed_footprint.Footprint.Width,
                    height: value.placed_footprint.Footprint.Height,
                    depth: value.placed_footprint.Footprint.Depth,
                    row_pitch: value.placed_footprint.Footprint.RowPitch,
                };
                let offset = value.placed_footprint.Offset;
                if desc.kind == 1 {
                    md::TextureCopyDesc::BufferToTexture {
                        buffer,
                        texture,
                        subresource: value.subresource,
                        offset,
                        footprint,
                    }
                } else {
                    md::TextureCopyDesc::TextureToBuffer {
                        buffer,
                        texture,
                        subresource: value.subresource,
                        offset,
                        footprint,
                    }
                }
            }
            value => abort_capture(&format!(
                "Direct3D 12 CopyTextureRegions received unknown copy type {value}"
            )),
        };
        let mut regions = Vec::new();
        if desc.num_regions != 0 {
            if desc.copy_regions.is_null() {
                abort_capture("Direct3D 12 CopyTextureRegions received a null region array");
            }
            for region in
                unsafe { std::slice::from_raw_parts(desc.copy_regions, desc.num_regions as usize) }
            {
                let source_box = if region.source_box.is_null() {
                    None
                } else {
                    Some(box_from_windows(unsafe { &*region.source_box }))
                };
                regions.push(md::TextureCopyRegion {
                    destination_x: region.destination_x,
                    destination_y: region.destination_y,
                    destination_z: region.destination_z,
                    source_box,
                });
            }
        }
        patched_descs.push(patched);
        model_copies.push(md::TextureCopyBatch {
            desc: model_desc,
            regions,
        });
    }
    let pointer = if patched_descs.is_empty() {
        std::ptr::null()
    } else {
        patched_descs.as_ptr()
    };
    unsafe { agility::copy_texture_regions(wrapper.inner, patched_descs.len() as u32, pointer) };
    record_command(wrapper, |_| {
        Ok(md::Command::CopyTextureRegions {
            copies: model_copies,
        })
    });
}

unsafe extern "system" fn command_list_copy_resources(
    this: *mut c_void,
    num_pairs: u32,
    destination_resources: *const *mut c_void,
    source_resources: *const *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if num_pairs != 0 && (destination_resources.is_null() || source_resources.is_null()) {
        abort_capture("Direct3D 12 CopyResources received a null resource array");
    }
    let mut pairs = Vec::with_capacity(num_pairs as usize);
    let mut destination_inners = Vec::with_capacity(num_pairs as usize);
    let mut source_inners = Vec::with_capacity(num_pairs as usize);
    for index in 0..num_pairs as usize {
        let (destination, destination_inner) =
            unsafe { resolve_resource(*destination_resources.add(index)) };
        let (source, source_inner) = unsafe { resolve_resource(*source_resources.add(index)) };
        pairs.push(md::ResourceCopyPair {
            destination,
            source,
        });
        destination_inners.push(destination_inner);
        source_inners.push(source_inner);
    }
    let destination_pointer = if destination_inners.is_empty() {
        std::ptr::null()
    } else {
        destination_inners.as_ptr()
    };
    let source_pointer = if source_inners.is_empty() {
        std::ptr::null()
    } else {
        source_inners.as_ptr()
    };
    unsafe {
        agility::copy_resources(
            wrapper.inner,
            num_pairs,
            destination_pointer,
            source_pointer,
        )
    };
    record_command(wrapper, |_| Ok(md::Command::CopyResources { pairs }));
}

unsafe extern "system" fn command_list_copy_tiles_async(
    this: *mut c_void,
    resource: *mut c_void,
    start: *const D3D12_TILED_RESOURCE_COORDINATE,
    region_size: *const D3D12_TILE_REGION_SIZE,
    buffer: *mut c_void,
    buffer_offset: u64,
    flags: D3D12_TILE_COPY_FLAGS,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if start.is_null() || region_size.is_null() {
        abort_capture("Direct3D 12 CopyTilesAsync received a null region");
    }
    let (resource_id, resource_inner) = unsafe { resolve_resource(resource) };
    let (buffer_id, buffer_inner) = unsafe { resolve_resource(buffer) };
    unsafe {
        agility::copy_tiles_async(
            wrapper.inner,
            resource_inner,
            start,
            region_size,
            buffer_inner,
            buffer_offset,
            flags.0,
        )
    };
    let start = unsafe { *start };
    let region = unsafe { *region_size };
    record_command(wrapper, |_| {
        Ok(md::Command::CopyTilesAsync {
            resource: resource_id,
            start: md::TileCoordinate {
                x: start.X,
                y: start.Y,
                z: start.Z,
                subresource: start.Subresource,
            },
            region_size: md::TileRegionSize {
                num_tiles: region.NumTiles,
                use_box: region.UseBox.as_bool(),
                width: region.Width,
                height: region.Height,
                depth: region.Depth,
            },
            buffer: buffer_id,
            buffer_offset,
            flags: flags.0 as u32,
        })
    });
}

unsafe extern "system" fn command_list_resolve_subresource_region_async(
    this: *mut c_void,
    destination: *mut c_void,
    destination_subresource: u32,
    destination_x: u32,
    destination_y: u32,
    source: *mut c_void,
    source_subresource: u32,
    source_rect: *const windows::Win32::Foundation::RECT,
    format: DXGI_FORMAT,
    resolve_mode: D3D12_RESOLVE_MODE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (destination_id, destination_inner) = unsafe { resolve_resource(destination) };
    let (source_id, source_inner) = unsafe { resolve_resource(source) };
    unsafe {
        agility::resolve_subresource_region_async(
            wrapper.inner,
            destination_inner,
            destination_subresource,
            destination_x,
            destination_y,
            source_inner,
            source_subresource,
            source_rect,
            format.0,
            resolve_mode.0,
        )
    };
    let model_rect = if source_rect.is_null() {
        None
    } else {
        let rect = unsafe { &*source_rect };
        Some(md::Rect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        })
    };
    record_command(wrapper, |_| {
        Ok(md::Command::ResolveSubresourceRegionAsync {
            destination: destination_id,
            destination_subresource,
            destination_x,
            destination_y,
            source: source_id,
            source_subresource,
            source_rect: model_rect,
            format: format.0 as u32,
            resolve_mode: resolve_mode.0 as u32,
        })
    });
}

unsafe extern "system" fn command_list_resolve_query_data_async(
    this: *mut c_void,
    heap: *mut c_void,
    query_type: D3D12_QUERY_TYPE,
    start_index: u32,
    query_count: u32,
    destination: *mut c_void,
    destination_offset: u64,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (heap_id, heap_inner) = unsafe { resolve_query_heap(heap) };
    let (destination_id, destination_inner) = unsafe { resolve_resource(destination) };
    unsafe {
        agility::resolve_query_data_async(
            wrapper.inner,
            heap_inner,
            query_type.0,
            start_index,
            query_count,
            destination_inner,
            destination_offset,
        )
    };
    record_command(wrapper, |guard| {
        guard.query_types.insert(heap_id.raw(), query_type.0 as u32);
        Ok(md::Command::ResolveQueryDataAsync {
            heap: heap_id,
            query_type: query_type.0 as u32,
            start_index,
            query_count,
            destination: destination_id,
            destination_offset,
        })
    });
}

unsafe extern "system" fn command_list_clear_bound_depth_stencil_view(
    this: *mut c_void,
    flags: D3D12_CLEAR_FLAGS,
    depth: f32,
    stencil: u8,
    num_regions: u32,
    regions: *const D3D12_BOX,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if num_regions != 0 && regions.is_null() {
        abort_capture("Direct3D 12 ClearBoundDepthStencilView received a null region array");
    }
    let model_regions = if num_regions == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(regions, num_regions as usize) }
            .iter()
            .map(box_from_windows)
            .collect()
    };
    unsafe {
        agility::clear_bound_depth_stencil_view(
            wrapper.inner,
            flags.0,
            depth,
            stencil,
            regions,
            num_regions,
        )
    };
    record_command(wrapper, |_| {
        Ok(md::Command::ClearBoundDepthStencilView {
            flags: flags.0 as u32,
            depth,
            stencil,
            regions: model_regions,
        })
    });
}

unsafe extern "system" fn command_list_clear_bound_render_target_views(
    this: *mut c_void,
    render_target_mask: u32,
    clear_values: *const ClearData,
    num_regions: *const u32,
    regions: *const *const D3D12_BOX,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if render_target_mask & !0xff != 0 {
        abort_capture("Direct3D 12 ClearBoundRenderTargetViews received an invalid mask");
    }
    if render_target_mask != 0 && clear_values.is_null() {
        abort_capture("Direct3D 12 ClearBoundRenderTargetViews received null clear values");
    }
    if !num_regions.is_null() && regions.is_null() {
        abort_capture("Direct3D 12 ClearBoundRenderTargetViews received null region pointers");
    }
    let mut targets = Vec::new();
    for slot in 0..8u32 {
        if render_target_mask & (1 << slot) == 0 {
            continue;
        }
        let clear_value =
            agility::clear_data_from_windows(unsafe { *clear_values.add(slot as usize) });
        let model_regions = if num_regions.is_null() {
            None
        } else {
            let count = unsafe { *num_regions.add(slot as usize) };
            let pointer = unsafe { *regions.add(slot as usize) };
            if pointer.is_null() {
                None
            } else {
                Some(
                    unsafe { std::slice::from_raw_parts(pointer, count as usize) }
                        .iter()
                        .map(box_from_windows)
                        .collect(),
                )
            }
        };
        targets.push(md::BoundRenderTargetClear {
            slot,
            clear_value,
            regions: model_regions,
        });
    }
    unsafe {
        agility::clear_bound_render_target_views(
            wrapper.inner,
            render_target_mask,
            clear_values,
            num_regions,
            regions,
        )
    };
    record_command(wrapper, |_| {
        Ok(md::Command::ClearBoundRenderTargetViews { targets })
    });
}

unsafe extern "system" fn command_list_clear_texture_subresources(
    this: *mut c_void,
    num_descs: u32,
    clear_descs: *const agility::ClearTextureDesc,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if num_descs != 0 && clear_descs.is_null() {
        abort_capture("Direct3D 12 ClearTextureSubresources received a null descriptor array");
    }
    let source = if num_descs == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(clear_descs, num_descs as usize) }
    };
    let mut patched_descs = Vec::with_capacity(source.len());
    let mut clears = Vec::with_capacity(source.len());
    for desc in source {
        let (texture, inner) = unsafe { resolve_resource(desc.texture) };
        let mut patched = *desc;
        patched.texture = inner;
        let region = if desc.region.is_null() {
            None
        } else {
            Some(box_from_windows(unsafe { &*desc.region }))
        };
        patched_descs.push(patched);
        clears.push(md::ClearTextureDesc {
            texture,
            subresource_index: desc.subresource_index,
            clear_value: agility::clear_data_from_windows(desc.clear_value),
            format: desc.format,
            region,
        });
    }
    let pointer = if patched_descs.is_empty() {
        std::ptr::null()
    } else {
        patched_descs.as_ptr()
    };
    unsafe {
        agility::clear_texture_subresources(wrapper.inner, patched_descs.len() as u32, pointer)
    };
    record_command(wrapper, |_| {
        Ok(md::Command::ClearTextureSubresources { clears })
    });
}

unsafe extern "system" fn command_list_convert_linear_algebra_matrix(
    this: *mut c_void,
    desc: *const agility::LinearAlgebraMatrixConversionInfo,
    count: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if count != 0 && desc.is_null() {
        abort_capture("Direct3D 12 ConvertLinearAlgebraMatrix received a null descriptor array");
    }
    let source = if count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(desc, count as usize) }.to_vec()
    };
    unsafe { agility::command_list13_convert_linear_algebra_matrix(wrapper.inner, desc, count) };
    record_command(wrapper, |guard| {
        let mut conversions = Vec::with_capacity(source.len());
        for item in &source {
            let (dest_resource, dest_offset) = guard.resolve_gpu_address(item.data.dest_va)?;
            let (source_resource, source_offset) = guard.resolve_gpu_address(item.data.src_va)?;
            conversions.push(md::LinearAlgebraMatrixConversion {
                dest_size: item.dest_info.dest_size,
                dest_layout: item.dest_info.dest_layout,
                dest_stride: item.dest_info.dest_stride,
                num_rows: item.dest_info.num_rows,
                num_columns: item.dest_info.num_columns,
                dest_data_type: item.dest_info.dest_data_type,
                destination: md::BufferAddress {
                    resource: dest_resource,
                    offset: dest_offset,
                },
                source: md::BufferAddress {
                    resource: source_resource,
                    offset: source_offset,
                },
                source_size: item.src_info.src_size,
                source_data_type: item.src_info.src_data_type,
                source_layout: item.src_info.src_layout,
                source_stride: item.src_info.src_stride,
            });
        }
        Ok(md::Command::LinearAlgebraMatrixConversion { conversions })
    });
}

unsafe extern "system" fn command_list_fill_buffers(
    this: *mut c_void,
    num_descs: u32,
    fill_descs: *const agility::FillBufferDesc,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if num_descs != 0 && fill_descs.is_null() {
        abort_capture("Direct3D 12 FillBuffers received a null descriptor array");
    }
    let source = if num_descs == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(fill_descs, num_descs as usize) }
    };
    let mut patched_descs = Vec::with_capacity(source.len());
    let mut fills = Vec::with_capacity(source.len());
    for desc in source {
        let (buffer, inner) = unsafe { resolve_resource(desc.buffer) };
        let mut patched = *desc;
        patched.buffer = inner;
        patched_descs.push(patched);
        fills.push(md::BufferFillDesc {
            buffer,
            offset: desc.offset,
            fill_value: agility::clear_data_from_windows(desc.fill_value),
            format: desc.format,
            raw_pattern_size_in_bytes: desc.raw_pattern_size_in_bytes,
            repeat_count: desc.repeat_count,
        });
    }
    let pointer = if patched_descs.is_empty() {
        std::ptr::null()
    } else {
        patched_descs.as_ptr()
    };
    unsafe { agility::fill_buffers(wrapper.inner, patched_descs.len() as u32, pointer) };
    record_command(wrapper, |_| Ok(md::Command::FillBuffers { fills }));
}

unsafe extern "system" fn queue_execute_command_lists(
    this: *mut c_void,
    count: u32,
    lists: *const *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if lists.is_null() && count != 0 {
        abort_capture("Direct3D 12 ExecuteCommandLists received a null list array");
    }
    let list_pointers = if count == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(lists, count as usize) }
    };
    let mut real_lists = Vec::with_capacity(list_pointers.len());
    let mut submitted = Vec::with_capacity(list_pointers.len());
    for pointer in list_pointers {
        if pointer.is_null() {
            real_lists.push(std::ptr::null_mut());
            continue;
        }
        let entry = unsafe { interface_entry(*pointer) };
        let Some((_inner, kind, _object_id)) = entry else {
            foreign_mark();
            real_lists.push(*pointer);
            continue;
        };
        if !matches!(
            kind,
            Kind::CommandList
                | Kind::VideoDecodeCommandList
                | Kind::VideoProcessCommandList
                | Kind::VideoEncodeCommandList
        ) {
            abort_capture("ExecuteCommandLists received an untracked Direct3D 12 command list");
        }
        let list = unsafe { &*(*pointer as *const Wrapper) };
        real_lists.push(list.inner);
        if command_list_full(list) {
            let commands = list
                .commands
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            let stacks = list
                .command_stacks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            let diagnostics = std::mem::take(
                &mut *list
                    .diagnostics
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()),
            );
            submitted.push(SubmittedList {
                full: true,
                commands,
                stacks,
                state_ops: Vec::new(),
                diagnostics,
            });
        } else {
            let state_ops = list
                .state_ops
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            submitted.push(SubmittedList {
                full: false,
                commands: Vec::new(),
                stacks: Vec::new(),
                state_ops,
                diagnostics: Vec::new(),
            });
        }
    }
    let all_full = submitted.iter().all(|entry| entry.full);
    let queue_id = ObjectId::from_raw(wrapper.object_id);
    let mut guard = state();
    if foreign_take() {
        foreign_notice(&mut guard, "Direct3D 12 ExecuteCommandLists");
    }
    if guard.finished {
        drop(guard);
        unsafe { execute_queue(wrapper.inner, &real_lists) };
        return;
    }
    poll_live_trigger(&mut guard);
    if guard.mode == FrameMode::Legacy {
        guard.frames = guard.frames.saturating_add(1);
        let frame = guard.frames;
        if frame_is_active(&guard, frame) && !all_full {
            reject_incomplete_frame(&mut guard, frame);
        }
        if frame < guard.settings.first {
            journal_acceleration_prestate(&mut guard, &submitted);
            if guard.settings.path.is_some() {
                if let Err(message) = record_video_prestate(&mut guard, queue_id, &submitted) {
                    fail_capture_session(&mut guard, &message);
                }
            } else {
                journal_video_prestate(&mut guard, queue_id, &submitted);
            }
            for entry in &submitted {
                entry.apply_tracking(&mut guard);
            }
            drop(guard);
            unsafe { execute_queue(wrapper.inner, &real_lists) };
            return;
        }
        if frame > guard.settings.last || guard.settings.path.is_none() {
            for entry in &submitted {
                entry.apply_tracking(&mut guard);
            }
            drop(guard);
            unsafe { execute_queue(wrapper.inner, &real_lists) };
            return;
        }
        let SplitSubmission {
            mut commands,
            mut stacks,
            lengths: mut list_lengths,
            diagnostics: mut pending_diagnostics,
        } = split_submitted(submitted);
        if let Err(message) = begin_frame(&mut guard, frame) {
            fail_capture_session(&mut guard, &message);
            drop(guard);
            unsafe { execute_queue(wrapper.inner, &real_lists) };
            return;
        }
        prepend_descriptor_writes(
            &mut guard,
            &mut commands,
            &mut stacks,
            &mut list_lengths,
            &mut pending_diagnostics,
        );
        record_pending_diagnostics(&mut guard, frame, &pending_diagnostics);
        apply_descriptor_copies(&mut guard.descriptor_heaps, &commands);
        let mut referenced = submission_references(&mut guard, &commands);
        add_sbt_referenced_resources(&mut guard, &commands, &mut referenced);
        let mut start_ids: BTreeSet<ObjectId> = referenced.keys().copied().collect();
        start_ids.extend(acceleration_prestate_references(
            &guard.acceleration_prestate,
        ));
        flush_mapped_buffers(&mut guard, Some(&start_ids));
        let capture_list = match ensure_start_resources_deferred(&mut guard, queue_id, &start_ids) {
            Ok(list) => list,
            Err(message) => {
                fail_capture_session(&mut guard, &message);
                drop(guard);
                unsafe { execute_queue(wrapper.inner, &real_lists) };
                return;
            }
        };
        mark_active_writes(
            &mut guard,
            referenced
                .iter()
                .filter(|(_, access)| access.writes())
                .map(|(resource, _)| *resource),
        );
        mark_active_reads(
            &mut guard,
            referenced
                .iter()
                .filter(|(_, access)| access.reads())
                .map(|(resource, _)| *resource),
        );
        let state_ref = &mut *guard;
        apply_aliasing_commands(
            &mut state_ref.alias_clock,
            &mut state_ref.alias_activations,
            &commands,
        );
        if let State {
            active, resources, ..
        } = &mut *guard
            && let Some(active) = active.as_mut()
        {
            apply_barrier_states(
                &mut active.states,
                &mut active.layouts,
                resources,
                &commands,
            );
        }
        let first_event = guard.active_events.saturating_add(1);
        if let Some(active) = guard.active.as_mut() {
            active.queries.track_commands(&commands, first_event);
        }
        let mut commands = commands.into_iter();
        let mut stacks = stacks.into_iter();
        guard.next_execute_batch = guard.next_execute_batch.saturating_add(1);
        let batch = guard.next_execute_batch;
        for length in list_lengths {
            let list_commands: Vec<md::Command> = commands.by_ref().take(length).collect();
            let list_stacks: Vec<u32> = stacks.by_ref().take(length).collect();
            let submission = md::Submission::Execute {
                queue: queue_id,
                batch: Some(batch),
                commands: list_commands,
            };
            guard
                .records
                .push(md::Record::Submission { frame, submission });
            record_event_stacks(&mut guard, frame, &list_stacks);
        }
        drop(guard);
        if let Some(list) = capture_list {
            real_lists.insert(0, list);
        }
        unsafe { execute_queue(wrapper.inner, &real_lists) };
        let mut guard = state();
        let pending = match finish_frame(&mut guard, None) {
            Ok(pending) => pending,
            Err(message) => {
                fail_capture_session(&mut guard, &message);
                None
            }
        };
        drop(guard);
        publish_capture(pending);
        return;
    }
    let frame = guard.frames.saturating_add(1);
    if frame_is_active(&guard, frame) && !all_full {
        reject_incomplete_frame(&mut guard, frame);
    }
    let frame_active = frame_is_active(&guard, frame);
    if !frame_active {
        if frame < guard.settings.first {
            journal_acceleration_prestate(&mut guard, &submitted);
        }
        if guard.settings.path.is_some() && frame < guard.settings.first {
            if let Err(message) = record_video_prestate(&mut guard, queue_id, &submitted) {
                fail_capture_session(&mut guard, &message);
            }
        } else if guard.settings.path.is_none() {
            journal_video_prestate(&mut guard, queue_id, &submitted);
        }
        for entry in &submitted {
            entry.apply_tracking(&mut guard);
        }
        drop(guard);
        unsafe { execute_queue(wrapper.inner, &real_lists) };
        return;
    }
    let SplitSubmission {
        mut commands,
        mut stacks,
        lengths: mut list_lengths,
        diagnostics: mut pending_diagnostics,
    } = split_submitted(submitted);
    if let Err(message) = prepare_queue_operation(&mut guard) {
        fail_capture_session(&mut guard, &message);
        drop(guard);
        unsafe { execute_queue(wrapper.inner, &real_lists) };
        return;
    }
    prepend_descriptor_writes(
        &mut guard,
        &mut commands,
        &mut stacks,
        &mut list_lengths,
        &mut pending_diagnostics,
    );
    if guard
        .active
        .as_ref()
        .is_some_and(|active| active.frame == guard.frames.saturating_add(1))
    {
        let frame = guard.frames.saturating_add(1);
        record_pending_diagnostics(&mut guard, frame, &pending_diagnostics);
    }
    apply_descriptor_copies(&mut guard.descriptor_heaps, &commands);
    let mut capture_list = None;
    if guard.active.is_some() {
        let mut referenced = submission_references(&mut guard, &commands);
        add_sbt_referenced_resources(&mut guard, &commands, &mut referenced);
        let mut start_ids: BTreeSet<ObjectId> = referenced.keys().copied().collect();
        start_ids.extend(acceleration_prestate_references(
            &guard.acceleration_prestate,
        ));
        flush_mapped_buffers(&mut guard, Some(&start_ids));
        capture_list = match ensure_start_resources_deferred(&mut guard, queue_id, &start_ids) {
            Ok(list) => list,
            Err(message) => {
                fail_capture_session(&mut guard, &message);
                drop(guard);
                unsafe { execute_queue(wrapper.inner, &real_lists) };
                return;
            }
        };
        mark_active_writes(
            &mut guard,
            referenced
                .iter()
                .filter(|(_, access)| access.writes())
                .map(|(resource, _)| *resource),
        );
        mark_active_reads(
            &mut guard,
            referenced
                .iter()
                .filter(|(_, access)| access.reads())
                .map(|(resource, _)| *resource),
        );
    }
    let mut commands = commands.into_iter();
    let mut stacks = stacks.into_iter();
    guard.next_execute_batch = guard.next_execute_batch.saturating_add(1);
    let batch = guard.next_execute_batch;
    for length in list_lengths {
        let list_commands: Vec<md::Command> = commands.by_ref().take(length).collect();
        let list_stacks: Vec<u32> = stacks.by_ref().take(length).collect();
        let submission = md::Submission::Execute {
            queue: queue_id,
            batch: Some(batch),
            commands: list_commands,
        };
        record_present_submission(&mut guard, submission, &list_stacks);
    }
    drop(guard);
    if let Some(list) = capture_list {
        real_lists.insert(0, list);
    }
    unsafe { execute_queue(wrapper.inner, &real_lists) };
}

unsafe extern "system" fn queue_signal(
    this: *mut c_void,
    fence: *mut c_void,
    value: u64,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let _ = foreign_take();
    let (fence_id, fence_inner) = unsafe { resolve_fence(fence) };
    let fence_foreign = fence_id.is_none();
    let _ = foreign_take();
    if !RECORDING.load(Ordering::Acquire) {
        let vtable = unsafe { queue_vtable(wrapper.inner) };
        return unsafe { (vtable.Signal)(wrapper.inner, fence_inner, value) };
    }
    {
        let mut guard = state();
        if guard.finished {
            drop(guard);
            let vtable = unsafe { queue_vtable(wrapper.inner) };
            return unsafe { (vtable.Signal)(wrapper.inner, fence_inner, value) };
        }
        if let Err(message) = prepare_queue_operation(&mut guard) {
            fail_capture_session(&mut guard, &message);
        }
    }
    let vtable = unsafe { queue_vtable(wrapper.inner) };
    let result = unsafe { (vtable.Signal)(wrapper.inner, fence_inner, value) };
    if result.0 >= 0 && !fence_foreign {
        let mut guard = state();
        record_present_submission(
            &mut guard,
            md::Submission::Signal {
                queue: ObjectId::from_raw(wrapper.object_id),
                fence: fence_id,
                value,
            },
            &[],
        );
    }
    result
}

unsafe extern "system" fn queue_wait(this: *mut c_void, fence: *mut c_void, value: u64) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let _ = foreign_take();
    let (fence_id, fence_inner) = unsafe { resolve_fence(fence) };
    let fence_foreign = fence_id.is_none();
    let _ = foreign_take();
    if !RECORDING.load(Ordering::Acquire) {
        let vtable = unsafe { queue_vtable(wrapper.inner) };
        return unsafe { (vtable.Wait)(wrapper.inner, fence_inner, value) };
    }
    {
        let mut guard = state();
        if guard.finished {
            drop(guard);
            let vtable = unsafe { queue_vtable(wrapper.inner) };
            return unsafe { (vtable.Wait)(wrapper.inner, fence_inner, value) };
        }
        if let Err(message) = prepare_queue_operation(&mut guard) {
            fail_capture_session(&mut guard, &message);
        }
    }
    let vtable = unsafe { queue_vtable(wrapper.inner) };
    let result = unsafe { (vtable.Wait)(wrapper.inner, fence_inner, value) };
    if result.0 >= 0 && !fence_foreign {
        let mut guard = state();
        record_present_submission(
            &mut guard,
            md::Submission::Wait {
                queue: ObjectId::from_raw(wrapper.object_id),
                fence: fence_id,
                value,
            },
            &[],
        );
    }
    result
}

unsafe fn queue_marker(
    this: *mut c_void,
    kind: md::MarkerKind,
    metadata: u32,
    data: *const c_void,
    size: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { queue_vtable(wrapper.inner) };
    match kind {
        md::MarkerKind::Set => unsafe { (vtable.SetMarker)(wrapper.inner, metadata, data, size) },
        md::MarkerKind::Begin => unsafe {
            (vtable.BeginEvent)(wrapper.inner, metadata, data, size)
        },
        md::MarkerKind::End => unsafe { (vtable.EndEvent)(wrapper.inner) },
    }
    if !RECORDING.load(Ordering::Acquire) {
        return;
    }
    let bytes = match marker_bytes(data, size) {
        Ok(bytes) => bytes,
        Err(message) => abort_capture(&message),
    };
    let mut guard = state();
    if guard.finished {
        return;
    }
    if let Err(message) = prepare_queue_operation(&mut guard) {
        fail_capture_session(&mut guard, &message);
    }
    record_present_submission(
        &mut guard,
        md::Submission::Marker {
            queue: ObjectId::from_raw(wrapper.object_id),
            marker: md::Marker {
                kind,
                metadata,
                data: bytes,
            },
        },
        &[],
    );
}

unsafe extern "system" fn queue_set_marker(
    this: *mut c_void,
    metadata: u32,
    data: *const c_void,
    size: u32,
) {
    unsafe { queue_marker(this, md::MarkerKind::Set, metadata, data, size) };
}

unsafe extern "system" fn queue_begin_event(
    this: *mut c_void,
    metadata: u32,
    data: *const c_void,
    size: u32,
) {
    unsafe { queue_marker(this, md::MarkerKind::Begin, metadata, data, size) };
}

unsafe extern "system" fn queue_end_event(this: *mut c_void) {
    unsafe { queue_marker(this, md::MarkerKind::End, 0, std::ptr::null(), 0) };
}

fn tile_region_from_windows(region: &D3D12_TILE_REGION_SIZE) -> md::TileRegionSize {
    md::TileRegionSize {
        num_tiles: region.NumTiles,
        use_box: region.UseBox.as_bool(),
        width: region.Width,
        height: region.Height,
        depth: region.Depth,
    }
}

fn tile_coordinate_from_windows(
    coordinate: &D3D12_TILED_RESOURCE_COORDINATE,
) -> md::TileCoordinate {
    md::TileCoordinate {
        x: coordinate.X,
        y: coordinate.Y,
        z: coordinate.Z,
        subresource: coordinate.Subresource,
    }
}

fn tile_region_indices(
    resource: &LiveResource,
    start: md::TileCoordinate,
    region: md::TileRegionSize,
) -> Vec<u32> {
    if resource.desc.is_buffer() {
        let count = if region.use_box {
            region
                .width
                .saturating_mul(u32::from(region.height))
                .saturating_mul(u32::from(region.depth))
        } else {
            region.num_tiles
        };
        let total = resource.tile_mapping.as_ref().map_or(0, |map| map.tiles);
        return (0..count)
            .map(|offset| start.x.saturating_add(offset))
            .filter(|tile| (*tile as usize) < total)
            .collect();
    }
    resource
        .texture_tiling
        .as_ref()
        .map(|tiling| tiling.region_tiles(start, region))
        .unwrap_or_default()
}

fn apply_tile_mapping_update(map: &mut TileMapping, tiles: &[u32], update: &md::TileMappingUpdate) {
    let mut cursor = 0usize;
    for range in &update.ranges {
        let count = range.tile_count as usize;
        let flag = range.flags & 0xF;
        for _ in 0..count {
            let Some(&tile) = tiles.get(cursor) else {
                return;
            };
            cursor += 1;
            match flag {
                1 => map.set(tile as usize, false),
                2 => {}
                4 => map.set(tile as usize, true),
                _ => map.set(tile as usize, update.heap.is_some()),
            }
        }
    }
}

fn apply_tile_operation_state(guard: &mut State, operation: &md::TileMappingOperation) {
    match operation {
        md::TileMappingOperation::Update(update) => {
            let Some(resource) = guard.resources.get_mut(&update.resource.raw()) else {
                return;
            };
            if resource.desc.placement != md::ResourcePlacement::Reserved {
                return;
            }
            let total_tiles = resource.tile_mapping.as_ref().map_or(0, |map| map.tiles);
            let tiles: Vec<u32> = if update.whole_resource {
                (0..total_tiles as u32).collect()
            } else {
                let mut tiles = Vec::new();
                for region in &update.regions {
                    tiles.extend(tile_region_indices(resource, region.start, region.size));
                }
                tiles
            };
            let Some(map) = resource.tile_mapping.as_mut() else {
                return;
            };
            apply_tile_mapping_update(map, &tiles, update);
        }
        md::TileMappingOperation::Copy(copy) => {
            let source_tiles = guard
                .resources
                .get(&copy.source.raw())
                .map(|resource| {
                    tile_region_indices(resource, copy.source_coordinate, copy.region_size)
                })
                .unwrap_or_default();
            let source_bits: Vec<bool> = guard
                .resources
                .get(&copy.source.raw())
                .and_then(|resource| resource.tile_mapping.as_ref())
                .map(|map| {
                    source_tiles
                        .iter()
                        .map(|tile| map.get(*tile as usize))
                        .collect()
                })
                .unwrap_or_default();
            let destination_tiles = guard
                .resources
                .get(&copy.destination.raw())
                .map(|resource| {
                    tile_region_indices(resource, copy.destination_coordinate, copy.region_size)
                })
                .unwrap_or_default();
            if let Some(map) = guard
                .resources
                .get_mut(&copy.destination.raw())
                .and_then(|resource| resource.tile_mapping.as_mut())
            {
                for (tile, mapped) in destination_tiles.into_iter().zip(source_bits) {
                    map.set(tile as usize, mapped);
                }
            }
        }
    }
}

const SPARSE_READ_BATCH_BYTES: u64 = 256 << 20;

struct ReservedBufferRead {
    id: u32,
    inner: usize,
    device_inner: usize,
    state: u32,
    reads: Vec<(u64, u64)>,
    missing: u64,
}

struct ReservedCapture {
    chunks: BTreeMap<u32, Vec<md::SparseContentChunk>>,
    missing: BTreeMap<u32, u64>,
}

fn collect_reserved_buffer_reads(
    guard: &State,
    filter: Option<&BTreeSet<u32>>,
    budget: u64,
) -> Vec<ReservedBufferRead> {
    let mut reads = Vec::new();
    let mut remaining = budget.min(MAX_FRAME_CONTENT_BYTES);
    for resource in guard.resources.values() {
        if resource.desc.placement != md::ResourcePlacement::Reserved {
            continue;
        }
        let md::ResourceKind::Buffer { size } = &resource.desc.kind else {
            continue;
        };
        if let Some(filter) = filter
            && !filter.contains(&resource.id.raw())
        {
            continue;
        }
        let Some(map) = resource.tile_mapping.as_ref() else {
            continue;
        };
        let ranges = map.byte_ranges(*size);
        if ranges.is_empty() {
            continue;
        }
        let mut selected = Vec::new();
        let mut missing = 0u64;
        for (start, end) in ranges {
            let len = end - start;
            if remaining == 0 {
                missing = missing.saturating_add(len);
                continue;
            }
            let take = if len <= remaining {
                len
            } else {
                (remaining / BUFFER_TILE_BYTES) * BUFFER_TILE_BYTES
            };
            if take == 0 {
                missing = missing.saturating_add(len);
                continue;
            }
            selected.push((start, start + take));
            remaining -= take;
            if take < len {
                missing = missing.saturating_add(len - take);
            }
        }
        reads.push(ReservedBufferRead {
            id: resource.id.raw(),
            inner: resource.inner,
            device_inner: resource.device_inner,
            state: resource.states.first().copied().unwrap_or(0),
            reads: selected,
            missing,
        });
    }
    reads
}

fn read_reserved_buffers(
    guard: &mut State,
    reads: &[ReservedBufferRead],
) -> Result<ReservedCapture, String> {
    let mut capture = ReservedCapture {
        chunks: BTreeMap::new(),
        missing: BTreeMap::new(),
    };
    let mut grouped: BTreeMap<usize, Vec<&ReservedBufferRead>> = BTreeMap::new();
    for read in reads {
        grouped.entry(read.device_inner).or_default().push(read);
    }
    for (device_inner, group) in grouped {
        ensure_internal(guard, device_inner)?;
        let device =
            unsafe { ManuallyDrop::new(ID3D12Device::from_raw(device_inner as *mut c_void)) };
        let allocator: ID3D12CommandAllocator =
            unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }.map_err(
                |error| format!("CreateCommandAllocator for reserved read failed: {error}"),
            )?;
        let list: ID3D12GraphicsCommandList = unsafe {
            device.CreateCommandList(
                0,
                D3D12_COMMAND_LIST_TYPE_DIRECT,
                &allocator,
                None::<&ID3D12PipelineState>,
            )
        }
        .map_err(|error| format!("CreateCommandList for reserved read failed: {error}"))?;
        if let Err(error) = unsafe { list.Close() } {
            return Err(format!("Close reserved readback list failed: {error}"));
        }
        let list_raw = Interface::as_raw(&list);
        let queue = guard
            .internal
            .get(&device_inner)
            .ok_or_else(|| "internal capture state is missing".to_owned())?
            .queue
            .clone();
        let queue_raw = Interface::as_raw(&queue);
        for read in group {
            let mut chunks = Vec::new();
            let ranges = &read.reads;
            let mut index = 0usize;
            let mut offset_in_range = 0u64;
            while index < ranges.len() {
                let mut batch: Vec<(u64, u64)> = Vec::new();
                let mut batch_bytes = 0u64;
                while index < ranges.len() && batch_bytes < SPARSE_READ_BATCH_BYTES {
                    let (start, end) = ranges[index];
                    let current = start + offset_in_range;
                    let room = SPARSE_READ_BATCH_BYTES - batch_bytes;
                    let take = (end - current).min(room);
                    if take == 0 {
                        index += 1;
                        offset_in_range = 0;
                        continue;
                    }
                    batch.push((current, current + take));
                    batch_bytes += take;
                    if current + take == end {
                        index += 1;
                        offset_in_range = 0;
                    } else {
                        offset_in_range += take;
                    }
                }
                if batch.is_empty() {
                    break;
                }
                let readback = create_buffer(
                    &device,
                    md::HeapType::Readback,
                    batch_bytes,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                )?;
                let readback_raw = Interface::as_raw(&readback);
                let source_raw = read.inner as *mut c_void;
                let copy_source = D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32;
                if let Err(error) = unsafe { allocator.Reset() } {
                    return Err(format!("Reset allocator for reserved read failed: {error}"));
                }
                if let Err(error) = unsafe { list.Reset(&allocator, None::<&ID3D12PipelineState>) }
                {
                    return Err(format!("Reset list for reserved read failed: {error}"));
                }
                if read.state != copy_source {
                    let barrier = transition_barrier(source_raw, 0, read.state, copy_source);
                    unsafe { list_barrier(list_raw, &barrier) };
                }
                let mut destination = 0u64;
                for &(start, end) in &batch {
                    let len = end - start;
                    unsafe {
                        list_copy_buffer(
                            list_raw,
                            readback_raw,
                            destination,
                            source_raw,
                            start,
                            len,
                        );
                    }
                    destination += len;
                }
                if read.state != copy_source {
                    let barrier = transition_barrier(source_raw, 0, copy_source, read.state);
                    unsafe { list_barrier(list_raw, &barrier) };
                }
                if let Err(error) = unsafe { list.Close() } {
                    return Err(format!("Close reserved readback list failed: {error}"));
                }
                unsafe { execute_queue(queue_raw, &[list_raw]) };
                let internal = guard
                    .internal
                    .get_mut(&device_inner)
                    .ok_or_else(|| "internal capture state is missing".to_owned())?;
                wait_internal_idle(internal)?;
                let mapped = unsafe { map_read(readback_raw, batch_bytes)? };
                let mut cursor = 0usize;
                for &(start, end) in &batch {
                    let len = usize::try_from(end - start)
                        .map_err(|_| "reserved read range exceeds this host".to_owned())?;
                    let slice = mapped
                        .get(cursor..cursor + len)
                        .ok_or_else(|| "reserved readback is truncated".to_owned())?;
                    chunks.push(md::SparseContentChunk {
                        offset: start,
                        data: slice.to_vec(),
                    });
                    cursor += len;
                }
            }
            if !chunks.is_empty() {
                capture.chunks.insert(read.id, chunks);
            }
            if read.missing > 0 {
                capture.missing.insert(read.id, read.missing);
            }
        }
    }
    Ok(capture)
}

struct ReservedTextureRead {
    id: u32,
    inner: usize,
    device_inner: usize,
    desc: md::ResourceDesc,
    tiling: TextureTileLayout,
    states: Vec<u32>,
    layouts: Vec<Option<u32>>,
    tiles: Vec<u32>,
    subresources: Vec<u32>,
    missing: u64,
}

struct ReservedTextureCapture {
    contents: BTreeMap<u32, md::SparseTextureContent>,
}

fn collect_reserved_texture_reads(
    guard: &State,
    filter: Option<&BTreeSet<u32>>,
    budget: u64,
    frame_states: Option<&BTreeMap<u32, Vec<u32>>>,
    frame_layouts: Option<&BTreeMap<u32, Vec<Option<u32>>>>,
) -> Result<Vec<ReservedTextureRead>, String> {
    let mut reads = Vec::new();
    let mut remaining = budget.min(MAX_FRAME_CONTENT_BYTES);
    for resource in guard.resources.values() {
        if resource.desc.placement != md::ResourcePlacement::Reserved || resource.desc.is_buffer() {
            continue;
        }
        if let Some(filter) = filter
            && !filter.contains(&resource.id.raw())
        {
            continue;
        }
        let Some(map) = resource.tile_mapping.as_ref() else {
            continue;
        };
        let Some(tiling) = resource.texture_tiling.as_ref() else {
            continue;
        };
        let mut mapped_tiles = Vec::new();
        for subresource in 0..tiling.subresource_count() {
            let Some((start, count)) = tiling.standard_tiles(subresource) else {
                continue;
            };
            for local in 0..count {
                let tile = start.saturating_add(local);
                if map.get(tile as usize) {
                    mapped_tiles.push(tile);
                }
            }
        }
        mapped_tiles.sort_unstable();
        let mut selected_tiles = Vec::new();
        let mut missing = 0u64;
        for tile in mapped_tiles {
            if remaining >= BUFFER_TILE_BYTES {
                selected_tiles.push(tile);
                remaining -= BUFFER_TILE_BYTES;
            } else {
                missing = missing.saturating_add(BUFFER_TILE_BYTES);
            }
        }
        let mut packed_candidates = Vec::new();
        for subresource in 0..tiling.subresource_count() {
            if !tiling.is_packed(subresource) {
                continue;
            }
            let Some(base) = tiling.packed_slice_start(subresource) else {
                continue;
            };
            if tiling.packed_tiles == 0 {
                continue;
            }
            let mapped = (0..tiling.packed_tiles)
                .all(|offset| map.get(base.saturating_add(offset) as usize));
            if mapped {
                packed_candidates.push(subresource);
            }
        }
        let mut packed_subresources = Vec::new();
        if !packed_candidates.is_empty() {
            let device = unsafe {
                ManuallyDrop::new(ID3D12Device::from_raw(resource.device_inner as *mut c_void))
            };
            let (layouts, _) = texture_layouts(&device, &resource.desc)?;
            for subresource in packed_candidates {
                let Some(layout) = layouts.get(subresource as usize) else {
                    continue;
                };
                let bytes = canonical_subresource_bytes(layout)?;
                if remaining >= bytes {
                    packed_subresources.push(subresource);
                    remaining -= bytes;
                } else {
                    missing = missing.saturating_add(bytes);
                }
            }
        }
        if selected_tiles.is_empty() && packed_subresources.is_empty() && missing == 0 {
            continue;
        }
        let states = frame_states
            .and_then(|states| states.get(&resource.id.raw()))
            .cloned()
            .unwrap_or_else(|| resource.states.clone());
        let layouts = frame_layouts
            .and_then(|layouts| layouts.get(&resource.id.raw()))
            .cloned()
            .unwrap_or_else(|| resource.layouts.clone());
        reads.push(ReservedTextureRead {
            id: resource.id.raw(),
            inner: resource.inner,
            device_inner: resource.device_inner,
            desc: resource.desc.clone(),
            tiling: tiling.clone(),
            states,
            layouts,
            tiles: selected_tiles,
            subresources: packed_subresources,
            missing,
        });
    }
    Ok(reads)
}

fn read_reserved_textures(
    guard: &mut State,
    reads: &[ReservedTextureRead],
) -> Result<ReservedTextureCapture, String> {
    const TILE_BATCH: usize = (SPARSE_READ_BATCH_BYTES / BUFFER_TILE_BYTES) as usize;
    let mut capture = ReservedTextureCapture {
        contents: BTreeMap::new(),
    };
    let mut grouped: BTreeMap<usize, Vec<&ReservedTextureRead>> = BTreeMap::new();
    for read in reads {
        grouped.entry(read.device_inner).or_default().push(read);
    }
    for (device_inner, group) in grouped {
        ensure_internal(guard, device_inner)?;
        let device =
            unsafe { ManuallyDrop::new(ID3D12Device::from_raw(device_inner as *mut c_void)) };
        let allocator: ID3D12CommandAllocator =
            unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }.map_err(
                |error| format!("CreateCommandAllocator for reserved texture read failed: {error}"),
            )?;
        let list: ID3D12GraphicsCommandList = unsafe {
            device.CreateCommandList(
                0,
                D3D12_COMMAND_LIST_TYPE_DIRECT,
                &allocator,
                None::<&ID3D12PipelineState>,
            )
        }
        .map_err(|error| format!("CreateCommandList for reserved texture read failed: {error}"))?;
        if let Err(error) = unsafe { list.Close() } {
            return Err(format!("Close reserved texture read list failed: {error}"));
        }
        let list_raw = Interface::as_raw(&list);
        let enhanced = list.cast::<ID3D12GraphicsCommandList7>().ok();
        let queue = guard
            .internal
            .get(&device_inner)
            .ok_or_else(|| "internal capture state is missing".to_owned())?
            .queue
            .clone();
        let queue_raw = Interface::as_raw(&queue);
        for read in group {
            let request = ReadRequest {
                id: read.id,
                inner: read.inner,
                desc: read.desc.clone(),
                device_inner,
                states: read.states.clone(),
                layouts: read.layouts.clone(),
                protected: false,
            };
            let source_raw = read.inner as *mut c_void;
            let copy_source = D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32;
            let mut content = md::SparseTextureContent {
                missing: read.missing,
                ..Default::default()
            };
            for chunk in read.tiles.chunks(TILE_BATCH) {
                let total = (chunk.len() as u64).saturating_mul(BUFFER_TILE_BYTES);
                let readback = create_buffer(
                    &device,
                    md::HeapType::Readback,
                    total,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                )?;
                let readback_raw = Interface::as_raw(&readback);
                if let Err(error) = unsafe { allocator.Reset() } {
                    return Err(format!(
                        "Reset allocator for reserved texture read failed: {error}"
                    ));
                }
                if let Err(error) = unsafe { list.Reset(&allocator, None::<&ID3D12PipelineState>) }
                {
                    return Err(format!(
                        "Reset list for reserved texture read failed: {error}"
                    ));
                }
                record_request_access(
                    list_raw,
                    enhanced.as_ref(),
                    &request,
                    source_raw,
                    copy_source,
                    7,
                )?;
                for (index, &tile) in chunk.iter().enumerate() {
                    let coordinate = read.tiling.tile_coordinate(tile)?;
                    let region = D3D12_TILE_REGION_SIZE {
                        NumTiles: 1,
                        UseBox: windows::core::BOOL(0),
                        Width: 0,
                        Height: 0,
                        Depth: 0,
                    };
                    unsafe {
                        (list_vtable(list_raw).CopyTiles)(
                            list_raw,
                            source_raw,
                            &coordinate,
                            &region,
                            readback_raw,
                            index as u64 * BUFFER_TILE_BYTES,
                            D3D12_TILE_COPY_FLAG_SWIZZLED_TILED_RESOURCE_TO_LINEAR_BUFFER,
                        );
                    }
                }
                record_request_restore(
                    list_raw,
                    enhanced.as_ref(),
                    &request,
                    source_raw,
                    copy_source,
                    7,
                )?;
                if let Err(error) = unsafe { list.Close() } {
                    return Err(format!("Close reserved texture read list failed: {error}"));
                }
                unsafe { execute_queue(queue_raw, &[list_raw]) };
                let internal = guard
                    .internal
                    .get_mut(&device_inner)
                    .ok_or_else(|| "internal capture state is missing".to_owned())?;
                wait_internal_idle(internal)?;
                let mapped = unsafe { map_read(readback_raw, total)? };
                for (index, &tile) in chunk.iter().enumerate() {
                    let start = index * BUFFER_TILE_BYTES as usize;
                    let end = start + BUFFER_TILE_BYTES as usize;
                    let data = mapped
                        .get(start..end)
                        .ok_or_else(|| "reserved texture readback is truncated".to_owned())?
                        .to_vec();
                    content.tiles.push(md::SparseTextureTile { tile, data });
                }
            }
            if !read.subresources.is_empty() {
                let (full_layouts, _) = texture_layouts(&device, &read.desc)?;
                let (compact, total) = compact_layouts(&full_layouts, &read.subresources)?;
                if total > 0 {
                    let readback = create_buffer(
                        &device,
                        md::HeapType::Readback,
                        total,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    )?;
                    let readback_raw = Interface::as_raw(&readback);
                    if let Err(error) = unsafe { allocator.Reset() } {
                        return Err(format!(
                            "Reset allocator for reserved texture read failed: {error}"
                        ));
                    }
                    if let Err(error) =
                        unsafe { list.Reset(&allocator, None::<&ID3D12PipelineState>) }
                    {
                        return Err(format!(
                            "Reset list for reserved texture read failed: {error}"
                        ));
                    }
                    record_request_access(
                        list_raw,
                        enhanced.as_ref(),
                        &request,
                        source_raw,
                        copy_source,
                        7,
                    )?;
                    for (index, &subresource) in read.subresources.iter().enumerate() {
                        let layout = &compact[index];
                        let destination = placed_location(
                            readback_raw,
                            layout.offset,
                            layout.footprint.Footprint,
                        );
                        let source = subresource_location(source_raw, subresource);
                        unsafe { list_copy_texture(list_raw, &destination, &source) };
                    }
                    record_request_restore(
                        list_raw,
                        enhanced.as_ref(),
                        &request,
                        source_raw,
                        copy_source,
                        7,
                    )?;
                    if let Err(error) = unsafe { list.Close() } {
                        return Err(format!("Close reserved texture read list failed: {error}"));
                    }
                    unsafe { execute_queue(queue_raw, &[list_raw]) };
                    let internal = guard
                        .internal
                        .get_mut(&device_inner)
                        .ok_or_else(|| "internal capture state is missing".to_owned())?;
                    wait_internal_idle(internal)?;
                    let mapped = unsafe { map_read(readback_raw, total)? };
                    let packed = pack_canonical(&mapped, &compact)?;
                    let mut cursor = 0usize;
                    for (index, &subresource) in read.subresources.iter().enumerate() {
                        let len = usize::try_from(canonical_subresource_bytes(
                            &full_layouts[subresource as usize],
                        )?)
                        .map_err(|_| {
                            "reserved texture subresource size exceeds this host".to_owned()
                        })?;
                        let end = cursor
                            .checked_add(len)
                            .ok_or_else(|| "reserved texture canonical size overflow".to_owned())?;
                        let data = packed
                            .get(cursor..end)
                            .ok_or_else(|| {
                                "reserved texture canonical data is truncated".to_owned()
                            })?
                            .to_vec();
                        cursor = end;
                        content
                            .subresources
                            .push(md::SparseTextureSubresource { subresource, data });
                        let _ = index;
                    }
                }
            }
            if !content.is_empty() || content.missing > 0 {
                capture.contents.insert(read.id, content);
            }
        }
    }
    Ok(capture)
}

fn record_queue_tile_operation(
    guard: &mut State,
    queue: ObjectId,
    operation: md::TileMappingOperation,
) {
    if guard.finished {
        return;
    }
    apply_tile_operation_state(guard, &operation);
    if guard.mode == FrameMode::Present {
        guard.frame_submissions = guard.frame_submissions.saturating_add(1);
        let frame = guard.frames + 1;
        if frame < guard.settings.first {
            guard.records.push(md::Record::TileMapping {
                frame: guard.frames,
                operation,
            });
            return;
        }
        if frame > guard.settings.last {
            return;
        }
        let submission = match operation {
            md::TileMappingOperation::Update(update) => {
                mark_active_write(guard, update.resource.raw());
                if let Some(pool) = update.heap {
                    mark_active_write(guard, pool.raw());
                }
                md::Submission::UpdateTileMappings { queue, update }
            }
            md::TileMappingOperation::Copy(copy) => {
                mark_active_write(guard, copy.destination.raw());
                mark_active_write(guard, copy.source.raw());
                md::Submission::CopyTileMappings { queue, copy }
            }
        };
        guard
            .records
            .push(md::Record::Submission { frame, submission });
    } else if guard.active.is_some()
        && guard.frames >= guard.settings.first
        && guard.frames <= guard.settings.last
    {
        let frame = guard.frames;
        let submission = match operation {
            md::TileMappingOperation::Update(update) => {
                mark_active_write(guard, update.resource.raw());
                if let Some(pool) = update.heap {
                    mark_active_write(guard, pool.raw());
                }
                md::Submission::UpdateTileMappings { queue, update }
            }
            md::TileMappingOperation::Copy(copy) => {
                mark_active_write(guard, copy.destination.raw());
                mark_active_write(guard, copy.source.raw());
                md::Submission::CopyTileMappings { queue, copy }
            }
        };
        guard
            .records
            .push(md::Record::Submission { frame, submission });
    } else {
        guard.records.push(md::Record::TileMapping {
            frame: guard.frames,
            operation,
        });
    }
}

unsafe extern "system" fn queue_update_tile_mappings(
    this: *mut c_void,
    resource: *mut c_void,
    num_resource_regions: u32,
    resource_region_starts: *const D3D12_TILED_RESOURCE_COORDINATE,
    resource_region_sizes: *const D3D12_TILE_REGION_SIZE,
    heap: *mut c_void,
    num_ranges: u32,
    range_flags: *const D3D12_TILE_RANGE_FLAGS,
    heap_range_start_offsets: *const u32,
    range_tile_counts: *const u32,
    flags: D3D12_TILE_MAPPING_FLAGS,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (resource_id, resource_inner) = unsafe { resolve_resource(resource) };
    let (heap_id, heap_inner) = unsafe { resolve_memory_heap(heap) };
    {
        let mut guard = state();
        if !guard.finished {
            let referenced = if !resource_id.is_none() {
                BTreeSet::from([resource_id])
            } else {
                BTreeSet::new()
            };
            flush_mapped_buffers(&mut guard, Some(&referenced));
            if let Err(message) = prepare_queue_operation(&mut guard) {
                fail_capture_session(&mut guard, &message);
            }
            if !resource_id.is_none()
                && let Err(message) =
                    ensure_start_resources(&mut guard, &BTreeSet::from([resource_id]))
            {
                fail_capture_session(&mut guard, &message);
            }
        }
    }
    let vtable = unsafe { queue_vtable(wrapper.inner) };
    unsafe {
        (vtable.UpdateTileMappings)(
            wrapper.inner,
            resource_inner,
            num_resource_regions,
            resource_region_starts,
            resource_region_sizes,
            heap_inner,
            num_ranges,
            range_flags,
            heap_range_start_offsets,
            range_tile_counts,
            flags,
        )
    };
    if resource_id == ObjectId::NONE {
        return;
    }
    let whole_resource = resource_region_starts.is_null() || resource_region_sizes.is_null();
    let mut regions = Vec::new();
    if num_resource_regions != 0 && !whole_resource {
        for index in 0..num_resource_regions as usize {
            let start = unsafe { &*resource_region_starts.add(index) };
            let size = unsafe { &*resource_region_sizes.add(index) };
            regions.push(md::TileRegion {
                start: tile_coordinate_from_windows(start),
                size: tile_region_from_windows(size),
            });
        }
    }
    let mut ranges = Vec::new();
    if num_ranges != 0 {
        if range_tile_counts.is_null() && whole_resource {
            abort_capture(
                "Direct3D 12 UpdateTileMappings received whole-resource regions with null tile counts, which this capture cannot reconstruct",
            );
        }
        let mut sequential_offset = 0u32;
        for index in 0..num_ranges as usize {
            let flags = if range_flags.is_null() {
                0
            } else {
                unsafe { (*range_flags.add(index)).0 as u32 }
            };
            let tile_count = if range_tile_counts.is_null() {
                let Some(region) = regions.get(index) else {
                    abort_capture(
                        "Direct3D 12 UpdateTileMappings received null tile counts beyond the region list",
                    );
                };
                if region.size.use_box {
                    region.size.width * u32::from(region.size.height) * u32::from(region.size.depth)
                } else {
                    region.size.width
                }
            } else {
                unsafe { *range_tile_counts.add(index) }
            };
            let heap_start_offset = if heap_range_start_offsets.is_null() {
                sequential_offset
            } else {
                unsafe { *heap_range_start_offsets.add(index) }
            };
            sequential_offset = sequential_offset.wrapping_add(tile_count);
            ranges.push(md::TileRange {
                flags,
                heap_start_offset,
                tile_count,
            });
        }
    }
    let update = md::TileMappingUpdate {
        resource: resource_id,
        regions,
        heap: heap_id,
        ranges,
        flags: flags.0 as u32,
        whole_resource,
    };
    let mut guard = state();
    record_queue_tile_operation(
        &mut guard,
        ObjectId::from_raw(wrapper.object_id),
        md::TileMappingOperation::Update(update),
    );
}

unsafe extern "system" fn queue_copy_tile_mappings(
    this: *mut c_void,
    destination: *mut c_void,
    destination_coordinate: *const D3D12_TILED_RESOURCE_COORDINATE,
    source: *mut c_void,
    source_coordinate: *const D3D12_TILED_RESOURCE_COORDINATE,
    region_size: *const D3D12_TILE_REGION_SIZE,
    flags: D3D12_TILE_MAPPING_FLAGS,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let (destination_id, destination_inner) = unsafe { resolve_resource(destination) };
    let (source_id, source_inner) = unsafe { resolve_resource(source) };
    {
        let mut guard = state();
        if !guard.finished {
            let mut referenced = BTreeSet::new();
            if !destination_id.is_none() {
                referenced.insert(destination_id);
            }
            if !source_id.is_none() {
                referenced.insert(source_id);
            }
            flush_mapped_buffers(&mut guard, Some(&referenced));
            if let Err(message) = prepare_queue_operation(&mut guard) {
                fail_capture_session(&mut guard, &message);
            }
            if let Err(message) = ensure_start_resources(&mut guard, &referenced) {
                fail_capture_session(&mut guard, &message);
            }
        }
    }
    let vtable = unsafe { queue_vtable(wrapper.inner) };
    unsafe {
        (vtable.CopyTileMappings)(
            wrapper.inner,
            destination_inner,
            destination_coordinate,
            source_inner,
            source_coordinate,
            region_size,
            flags,
        )
    };
    if destination_coordinate.is_null() || source_coordinate.is_null() || region_size.is_null() {
        abort_capture("Direct3D 12 CopyTileMappings received a null region");
    }
    let copy = md::TileMappingCopy {
        destination: destination_id,
        destination_coordinate: tile_coordinate_from_windows(unsafe { &*destination_coordinate }),
        source: source_id,
        source_coordinate: tile_coordinate_from_windows(unsafe { &*source_coordinate }),
        region_size: tile_region_from_windows(unsafe { &*region_size }),
        flags: flags.0 as u32,
    };
    let mut guard = state();
    record_queue_tile_operation(
        &mut guard,
        ObjectId::from_raw(wrapper.object_id),
        md::TileMappingOperation::Copy(copy),
    );
}

fn apply_command_barriers(
    desc: &md::ResourceDesc,
    states: &mut [u32],
    layouts: &mut [Option<u32>],
    commands: &[md::Command],
) {
    for command in commands {
        match command {
            md::Command::Barrier(md::ResourceBarrier::Transition {
                resource: _,
                subresource,
                after,
                ..
            }) => {
                if *subresource == ALL_SUBRESOURCES {
                    states.fill(*after);
                    layouts.fill(None);
                } else if let Some(slot) = states.get_mut(*subresource as usize) {
                    *slot = *after;
                    if let Some(layout) = layouts.get_mut(*subresource as usize) {
                        *layout = None;
                    }
                }
            }
            md::Command::EnhancedBarriers { barriers }
            | md::Command::FenceWaitBarrier { barriers, .. }
            | md::Command::FenceSignalBarrier { barriers, .. } => {
                for barrier in barriers {
                    if let md::EnhancedBarrier::Texture {
                        range,
                        layout_after,
                        ..
                    } = barrier
                    {
                        barrier_state::apply_enhanced_texture_states(
                            desc,
                            range,
                            *layout_after,
                            states,
                            layouts,
                        );
                    }
                }
            }
            _ => {}
        }
    }
}

fn apply_aliasing_barrier(
    clock: &mut u64,
    activations: &mut BTreeMap<u32, u64>,
    before: Option<ObjectId>,
    after: Option<ObjectId>,
) {
    if let Some(before) = before {
        activations.remove(&before.raw());
    }
    if let Some(after) = after {
        *clock = clock.wrapping_add(1);
        activations.insert(after.raw(), *clock);
    }
}

fn apply_aliasing_commands(
    clock: &mut u64,
    activations: &mut BTreeMap<u32, u64>,
    commands: &[md::Command],
) {
    for command in commands {
        if let md::Command::Barrier(md::ResourceBarrier::Aliasing { before, after }) = command {
            apply_aliasing_barrier(clock, activations, *before, *after);
        }
    }
}

fn apply_barrier_states(
    states: &mut BTreeMap<u32, Vec<u32>>,
    layouts: &mut BTreeMap<u32, Vec<Option<u32>>>,
    resources: &BTreeMap<u32, LiveResource>,
    commands: &[md::Command],
) {
    for command in commands {
        match command {
            md::Command::Barrier(md::ResourceBarrier::Transition { resource, .. }) => {
                let id = resource.raw();
                let Some(desc) = resources.get(&id).map(|resource| &resource.desc) else {
                    continue;
                };
                let Some(current) = states.get_mut(&id) else {
                    continue;
                };
                let mut layout_current = layouts
                    .remove(&id)
                    .unwrap_or_else(|| vec![None; desc.subresource_count() as usize]);
                apply_command_barriers(
                    desc,
                    current,
                    &mut layout_current,
                    std::slice::from_ref(command),
                );
                layouts.insert(id, layout_current);
            }
            md::Command::EnhancedBarriers { barriers }
            | md::Command::FenceWaitBarrier { barriers, .. }
            | md::Command::FenceSignalBarrier { barriers, .. } => {
                for barrier in barriers {
                    if let md::EnhancedBarrier::Texture {
                        resource,
                        range,
                        layout_after,
                        ..
                    } = barrier
                    {
                        let id = resource.raw();
                        let Some(desc) = resources.get(&id).map(|resource| &resource.desc) else {
                            continue;
                        };
                        let Some(current) = states.get_mut(&id) else {
                            continue;
                        };
                        let mut layout_current = layouts
                            .remove(&id)
                            .unwrap_or_else(|| vec![None; desc.subresource_count() as usize]);
                        barrier_state::apply_enhanced_texture_states(
                            desc,
                            range,
                            *layout_after,
                            current,
                            &mut layout_current,
                        );
                        layouts.insert(id, layout_current);
                    }
                }
            }
            _ => {}
        }
    }
}

fn apply_states(guard: &mut State, commands: &[md::Command]) {
    apply_aliasing_commands(
        &mut guard.alias_clock,
        &mut guard.alias_activations,
        commands,
    );
    for command in commands {
        match command {
            md::Command::Barrier(md::ResourceBarrier::Transition { resource, .. }) => {
                let id = resource.raw();
                let Some(desc) = guard.resources.get(&id).map(|r| r.desc.clone()) else {
                    continue;
                };
                let Some(live) = guard.resources.get_mut(&id) else {
                    continue;
                };
                let mut states = live.states.clone();
                let mut layouts = live.layouts.clone();
                apply_command_barriers(
                    &desc,
                    &mut states,
                    &mut layouts,
                    std::slice::from_ref(command),
                );
                if let Some(live) = guard.resources.get_mut(&id) {
                    live.states = states;
                    live.layouts = layouts;
                }
            }
            md::Command::EnhancedBarriers { barriers }
            | md::Command::FenceWaitBarrier { barriers, .. }
            | md::Command::FenceSignalBarrier { barriers, .. } => {
                for barrier in barriers {
                    if let md::EnhancedBarrier::Texture {
                        resource,
                        range,
                        layout_after,
                        ..
                    } = barrier
                    {
                        let id = resource.raw();
                        let Some(desc) = guard.resources.get(&id).map(|r| r.desc.clone()) else {
                            continue;
                        };
                        let Some(live) = guard.resources.get_mut(&id) else {
                            continue;
                        };
                        let mut states = live.states.clone();
                        let mut layouts = live.layouts.clone();
                        barrier_state::apply_enhanced_texture_states(
                            &desc,
                            range,
                            *layout_after,
                            &mut states,
                            &mut layouts,
                        );
                        if let Some(live) = guard.resources.get_mut(&id) {
                            live.states = states;
                            live.layouts = layouts;
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

unsafe fn execute_queue(queue: *mut c_void, lists: &[*mut c_void]) {
    let vtable = unsafe { queue_vtable(queue) };
    unsafe { (vtable.ExecuteCommandLists)(queue, lists.len() as u32, lists.as_ptr()) };
}

unsafe fn queue_signal_raw(queue: *mut c_void, fence: *mut c_void, value: u64) -> HRESULT {
    let vtable = unsafe { queue_vtable(queue) };
    unsafe { (vtable.Signal)(queue, fence, value) }
}

unsafe fn queue_wait_raw(queue: *mut c_void, fence: *mut c_void, value: u64) -> HRESULT {
    let vtable = unsafe { queue_vtable(queue) };
    unsafe { (vtable.Wait)(queue, fence, value) }
}

unsafe fn fence_wait_event(fence: *mut c_void, value: u64, event: HANDLE) -> HRESULT {
    let vtable = unsafe { &**(fence as *const *const ID3D12Fence_Vtbl) };
    unsafe { (vtable.SetEventOnCompletion)(fence, value, event) }
}

struct LiveSnapshot {
    id: u32,
    inner: usize,
    desc: md::ResourceDesc,
    device_inner: usize,
    states: Vec<u32>,
    layouts: Vec<Option<u32>>,
    protected: bool,
    _owned: ID3D12Resource,
}

#[derive(Clone)]
struct ReadRequest {
    id: u32,
    inner: usize,
    desc: md::ResourceDesc,
    device_inner: usize,
    states: Vec<u32>,
    layouts: Vec<Option<u32>>,
    protected: bool,
}

impl ReadRequest {
    fn new(snapshot: &LiveSnapshot) -> Self {
        Self {
            id: snapshot.id,
            inner: snapshot.inner,
            desc: snapshot.desc.clone(),
            device_inner: snapshot.device_inner,
            states: snapshot.states.clone(),
            layouts: snapshot.layouts.clone(),
            protected: snapshot.protected,
        }
    }
}

fn frame_is_active(guard: &State, frame: u32) -> bool {
    frame >= guard.settings.first && frame <= guard.settings.last
}

fn prepare_queue_operation(guard: &mut State) -> Result<(), String> {
    if guard.finished || guard.mode != FrameMode::Present {
        return Ok(());
    }
    let frame = guard.frames + 1;
    if frame_is_active(guard, frame) && guard.active.is_none() {
        begin_frame(guard, frame)?;
    }
    Ok(())
}

fn record_event_stacks(guard: &mut State, frame: u32, stacks: &[u32]) {
    if stacks.is_empty() {
        return;
    }
    let first = guard.active_events.saturating_add(1);
    guard.active_events = guard.active_events.saturating_add(stacks.len() as u32);
    if stacks.iter().any(|stack| *stack != 0) {
        guard.records.push(md::Record::EventStacks {
            frame,
            first,
            stacks: stacks.to_vec(),
        });
    }
}

fn is_video_queue(guard: &State, queue_id: ObjectId) -> bool {
    guard.queues.get(&queue_id.raw()).is_some_and(|queue| {
        crate::engine::video::command_list_type_for_kind(queue.queue_type as i32).is_some()
            || queue.queue_type == D3D12_COMMAND_LIST_TYPE_VIDEO_ENCODE.0 as u32
    })
}

fn record_video_prestate(
    guard: &mut State,
    queue_id: ObjectId,
    submitted: &[SubmittedList],
) -> Result<(), String> {
    let Some(prestate) = build_video_prestate(guard, queue_id, submitted, false)? else {
        return Ok(());
    };
    guard.records.push(md::Record::VideoPrestate(prestate));
    Ok(())
}

const MAX_VIDEO_PRESTATE_ENTRIES: usize = 4096;
const MAX_VIDEO_PRESTATE_BYTES: u64 = 32 << 20;

fn journal_video_prestate(guard: &mut State, queue_id: ObjectId, submitted: &[SubmittedList]) {
    let Ok(Some(prestate)) = build_video_prestate(guard, queue_id, submitted, true) else {
        return;
    };
    guard.video_prestate_journal.push(queue_id, prestate);
}

fn journal_acceleration_prestate(guard: &mut State, submitted: &[SubmittedList]) {
    for entry in submitted {
        let ops = if entry.full {
            entry.commands.as_slice()
        } else {
            entry.state_ops.as_slice()
        };
        let mut relevant = BTreeSet::new();
        for command in ops {
            if matches!(
                command,
                md::Command::BuildRaytracingAccelerationStructure { .. }
                    | md::Command::CopyRaytracingAccelerationStructure { .. }
                    | md::Command::EmitRaytracingPostbuildInfo { .. }
            ) {
                let mut references = md::CommandReferences::default();
                md::collect_command_references(command, &mut references);
                for (reference, _) in references.into_accesses() {
                    if let md::CommandReference::Resource(resource) = reference
                        && !resource.is_none()
                    {
                        relevant.insert(resource);
                    }
                }
            }
        }
        if relevant.is_empty() {
            continue;
        }
        for command in ops {
            match command {
                md::Command::Barrier(_) | md::Command::EnhancedBarriers { .. } => {
                    let mut references = md::CommandReferences::default();
                    md::collect_command_references(command, &mut references);
                    let touches = references.into_accesses().into_iter().any(|(reference, _)| {
                        matches!(
                            reference,
                            md::CommandReference::Resource(resource) if relevant.contains(&resource)
                        )
                    });
                    if touches {
                        guard.acceleration_prestate.push(command.clone());
                    }
                }
                md::Command::BuildRaytracingAccelerationStructure { .. }
                | md::Command::CopyRaytracingAccelerationStructure { .. }
                | md::Command::EmitRaytracingPostbuildInfo { .. } => {
                    guard.acceleration_prestate.push(command.clone());
                }
                _ => {}
            }
        }
    }
}

fn acceleration_prestate_references(commands: &[md::Command]) -> BTreeSet<ObjectId> {
    let mut resources = BTreeSet::new();
    for command in commands {
        let mut references = md::CommandReferences::default();
        md::collect_command_references(command, &mut references);
        for (reference, access) in references.into_accesses() {
            if let md::CommandReference::Resource(resource) = reference
                && !resource.is_none()
                && access.reads()
                && !access.writes()
            {
                resources.insert(resource);
            }
        }
    }
    resources
}

fn build_video_prestate(
    guard: &mut State,
    queue_id: ObjectId,
    submitted: &[SubmittedList],
    journal: bool,
) -> Result<Option<md::VideoPrestate>, String> {
    if !is_video_queue(guard, queue_id) {
        return Ok(None);
    }
    if submitted.iter().any(|entry| !entry.full) {
        if journal {
            return Ok(None);
        }
        return Err(
            "Direct3D 12 video command list recorded before the capture window is incomplete"
                .to_owned(),
        );
    }
    let commands: Vec<md::Command> = submitted
        .iter()
        .flat_map(|entry| entry.commands.iter().cloned())
        .collect();
    if commands.is_empty() {
        return Ok(None);
    }
    let mut references = md::CommandReferences::default();
    for command in &commands {
        if matches!(
            command,
            md::Command::Barrier(_) | md::Command::EnhancedBarriers { .. }
        ) {
            continue;
        }
        md::collect_command_references(command, &mut references);
    }
    let mut read_ids = BTreeSet::new();
    for (reference, access) in references.into_accesses() {
        if access.reads()
            && let md::CommandReference::Resource(resource) = reference
            && !resource.is_none()
        {
            read_ids.insert(resource);
        }
    }
    const REFERENCE_FLAGS: u32 = (D3D12_RESOURCE_FLAG_VIDEO_DECODE_REFERENCE_ONLY.0
        | D3D12_RESOURCE_FLAG_VIDEO_ENCODE_REFERENCE_ONLY.0)
        as u32;
    let journal_encode = journal
        && !commands
            .iter()
            .any(|command| matches!(command, md::Command::VideoDecodeFrame { .. }));
    let requests: Vec<ReadRequest> = read_ids
        .into_iter()
        .filter_map(|resource| {
            let live = guard.resources.get(&resource.raw())?;
            if live.protected
                || live.desc.is_acceleration_structure_buffer()
                || live.desc.flags & REFERENCE_FLAGS != 0
            {
                return None;
            }
            if journal_encode && (!live.desc.is_buffer() || !live.desc.heap.is_cpu_accessible()) {
                return None;
            }
            Some(ReadRequest {
                id: live.id.raw(),
                inner: live.inner,
                desc: live.desc.clone(),
                device_inner: live.device_inner,
                states: live.states.clone(),
                layouts: live.layouts.clone(),
                protected: live.protected,
            })
        })
        .collect();
    let needs_gpu_read = requests
        .iter()
        .any(|request| !request.desc.is_buffer() || !request.desc.heap.is_cpu_accessible());
    if needs_gpu_read {
        if journal {
            return Ok(None);
        }
        wait_all_queues_idle(guard)?;
    }
    let contents = if requests.is_empty() {
        Vec::new()
    } else {
        read_live(guard, &requests)?
            .into_iter()
            .map(|(resource, data)| md::VideoPrestateContent {
                resource: ObjectId::from_raw(resource),
                data,
            })
            .collect()
    };
    Ok(Some(md::VideoPrestate {
        submission: md::Submission::Execute {
            queue: queue_id,
            batch: None,
            commands,
        },
        contents,
    }))
}

fn record_present_submission(guard: &mut State, submission: md::Submission, stacks: &[u32]) {
    if guard.finished || guard.mode != FrameMode::Present {
        return;
    }
    guard.frame_submissions = guard.frame_submissions.saturating_add(1);
    let frame = guard.frames + 1;
    if frame < guard.settings.first {
        if let md::Submission::Execute { commands, .. } = &submission {
            apply_states(guard, commands);
        }
        return;
    }
    if frame > guard.settings.last {
        return;
    }
    let execute = matches!(submission, md::Submission::Execute { .. });
    if let md::Submission::Execute { commands, .. } = &submission {
        let state_ref = &mut *guard;
        apply_aliasing_commands(
            &mut state_ref.alias_clock,
            &mut state_ref.alias_activations,
            commands,
        );
        if let State {
            active, resources, ..
        } = &mut *guard
            && let Some(active) = active.as_mut()
        {
            apply_barrier_states(&mut active.states, &mut active.layouts, resources, commands);
        }
        let first_event = guard.active_events.saturating_add(1);
        if let Some(active) = guard.active.as_mut() {
            active.queries.track_commands(commands, first_event);
        }
    }
    guard
        .records
        .push(md::Record::Submission { frame, submission });
    if execute {
        record_event_stacks(guard, frame, stacks);
    }
}

fn publish_capture(pending: Option<PendingWrite>) {
    let Some(pending) = pending else {
        return;
    };
    let PendingWrite {
        path,
        mut records,
        capture_id,
        max_bytes,
    } = pending;
    crate::debug::collect_d3d12(&mut records, &crate::debug::capture_search_roots(&path));
    match crate::d3d12::write_limited(&path, &records, max_bytes) {
        Ok(_) => {
            if let Some(id) = capture_id
                && let Some(control) = godray_control::global()
            {
                control.finish(id, Ok(path));
            }
        }
        Err(error) => {
            let message = format!("Direct3D 12 capture could not be written: {error}");
            failure_message(&message);
            if let Some(id) = capture_id
                && let Some(control) = godray_control::global()
            {
                control.reject(id, message);
            }
        }
    }
}

fn descriptor_resources_valid(descriptor: &md::Descriptor, valid: &BTreeSet<u32>) -> bool {
    let present = |resource: Option<ObjectId>| {
        resource.is_none_or(|resource| valid.contains(&resource.raw()))
    };
    match descriptor {
        md::Descriptor::ConstantBufferView { buffer, .. } => present(*buffer),
        md::Descriptor::ShaderResourceView { resource, desc } => {
            present(*resource)
                && match desc.as_ref().map(|desc| &desc.dimension) {
                    Some(md::SrvDimension::AccelerationStructure {
                        location: Some(location),
                    }) => valid.contains(&location.resource.raw()),
                    _ => true,
                }
        }
        md::Descriptor::RenderTargetView { resource, .. }
        | md::Descriptor::DepthStencilView { resource, .. } => present(*resource),
        md::Descriptor::UnorderedAccessView {
            resource,
            counter_resource,
            ..
        } => present(*resource) && present(*counter_resource),
        md::Descriptor::SamplerFeedbackUnorderedAccessView { resource, feedback } => {
            present(*resource) && present(*feedback)
        }
        md::Descriptor::Sampler(_) => true,
    }
}

fn compact_records(guard: &mut State) {
    let mut live_ids: BTreeSet<u32> = wrapper_registry()
        .entries
        .values()
        .filter(|entry| entry.2 != 0)
        .map(|entry| entry.2)
        .collect();
    live_ids.extend(guard.resources.keys().copied());
    live_ids.extend(guard.root_signatures.keys().copied());
    live_ids.extend(guard.state_objects.keys().copied());
    live_ids.extend(guard.descriptor_heaps.ids());
    live_ids.extend(guard.heaps.keys().copied());
    live_ids.extend(guard.queues.keys().copied());
    live_ids.extend(guard.fences.keys().copied());
    live_ids.extend(guard.query_heaps.keys().copied());
    live_ids.extend(guard.meta_commands.keys().copied());
    live_ids.extend(guard.shader_cache_sessions.keys().copied());
    live_ids.extend(guard.dxgi.swapchains.keys().copied());
    for record in &guard.records {
        let md::Record::VideoPrestate(prestate) = record else {
            continue;
        };
        for command in prestate.submission.commands() {
            let mut references = md::CommandReferences::default();
            md::collect_command_references(command, &mut references);
            for (reference, _) in references.into_accesses() {
                if let md::CommandReference::Resource(resource) = reference
                    && !resource.is_none()
                {
                    live_ids.insert(resource.raw());
                }
            }
        }
    }
    let dropped_databases: BTreeSet<u32> = guard
        .records
        .iter()
        .filter_map(|record| match record {
            md::Record::StateObjectDatabase { id, .. } if !live_ids.contains(&id.raw()) => {
                Some(id.raw())
            }
            _ => None,
        })
        .collect();
    guard.records.retain(|record| match record {
        md::Record::Resource { id, .. }
        | md::Record::RootSignature { id, .. }
        | md::Record::Pipeline { id, .. }
        | md::Record::DescriptorHeap { id, .. }
        | md::Record::Queue { id, .. }
        | md::Record::Fence { id, .. }
        | md::Record::Heap { id, .. }
        | md::Record::QueryHeap { id, .. }
        | md::Record::CommandSignature { id, .. }
        | md::Record::Swapchain { id, .. }
        | md::Record::StateObject { id, .. }
        | md::Record::MetaCommand { id, .. }
        | md::Record::ProtectedSession { id, .. }
        | md::Record::ShaderCacheSession { id, .. }
        | md::Record::Video { id, .. }
        | md::Record::StateObjectDatabase { id, .. }
        | md::Record::ObjectNamed { id, .. } => live_ids.contains(&id.raw()),
        md::Record::StateObjectDatabaseOperation {
            database,
            operation,
        } => {
            if dropped_databases.contains(&database.raw()) {
                return false;
            }
            let state_object_live = |state_object: &md::StateObjectDesc| {
                state_object
                    .subobjects
                    .iter()
                    .all(|subobject| match subobject {
                        md::StateSubobject::GlobalRootSignature {
                            root_signature: Some(root),
                        }
                        | md::StateSubobject::LocalRootSignature {
                            root_signature: Some(root),
                        } => live_ids.contains(&root.raw()),
                        md::StateSubobject::ExistingCollection {
                            collection: Some(collection),
                            ..
                        } => live_ids.contains(&collection.raw()),
                        md::StateSubobject::Psdb {
                            session: Some(session),
                            ..
                        } => live_ids.contains(&session.raw()),
                        _ => true,
                    })
            };
            match operation {
                md::StateObjectDatabaseOperation::StoreStateObjectDesc { state_object, .. } => {
                    state_object_live(state_object)
                }
                md::StateObjectDatabaseOperation::StoreStateObjectDesc1 {
                    state_object,
                    created_object,
                    grow_from_object,
                    ..
                } => {
                    state_object_live(state_object)
                        && created_object
                            .iter()
                            .chain(grow_from_object.iter())
                            .all(|object| live_ids.contains(&object.raw()))
                }
                _ => true,
            }
        }
        md::Record::BufferAddress { resource, .. } | md::Record::ResourceStack { resource, .. } => {
            live_ids.contains(&resource.raw())
        }
        md::Record::ProtectedObject { object, .. } => live_ids.contains(&object.raw()),
        md::Record::TileMapping { operation, .. } => match operation {
            md::TileMappingOperation::Update(update) => {
                live_ids.contains(&update.resource.raw())
                    && update
                        .heap
                        .is_none_or(|heap| heap.is_none() || live_ids.contains(&heap.raw()))
            }
            md::TileMappingOperation::Copy(copy) => {
                live_ids.contains(&copy.destination.raw()) && live_ids.contains(&copy.source.raw())
            }
        },
        _ => true,
    });
}

fn emit_acceleration_prestate(guard: &mut State) -> Result<(), String> {
    if guard.acceleration_prestate.is_empty() {
        return Ok(());
    }
    let commands = std::mem::take(&mut guard.acceleration_prestate);
    let mut latest: BTreeMap<(ObjectId, u64), usize> = BTreeMap::new();
    for (index, command) in commands.iter().enumerate() {
        match command {
            md::Command::BuildRaytracingAccelerationStructure { build } => {
                latest.insert(
                    (build.destination.resource, build.destination.offset),
                    index,
                );
            }
            md::Command::CopyRaytracingAccelerationStructure { copy } => {
                latest.insert((copy.destination.resource, copy.destination.offset), index);
            }
            _ => {}
        }
    }
    let targets: Vec<(ObjectId, u64)> = latest.keys().copied().collect();
    let contents = serialize_acceleration_restores(guard, &targets)?;
    let mut producers: BTreeMap<ObjectId, usize> = BTreeMap::new();
    for (&(resource, _), &index) in &latest {
        producers
            .entry(resource)
            .and_modify(|current| *current = (*current).max(index))
            .or_insert(index);
    }
    let latest: BTreeSet<usize> = latest.into_values().collect();
    let mut kept = Vec::new();
    let mut dropped = 0usize;
    for (index, mut command) in commands.into_iter().enumerate() {
        let barrier = matches!(
            command,
            md::Command::Barrier(_) | md::Command::EnhancedBarriers { .. }
        );
        if !latest.contains(&index) {
            if !barrier {
                continue;
            }
            let mut references = md::CommandReferences::default();
            md::collect_command_references(&command, &mut references);
            let visible = references.into_references().into_iter().any(|reference| {
                matches!(
                    reference,
                    md::CommandReference::Resource(resource)
                        if producers.get(&resource).is_some_and(|producer| *producer < index)
                )
            });
            if !visible {
                continue;
            }
        }
        if let md::Command::BuildRaytracingAccelerationStructure { build } = &mut command {
            if build.source == Some(build.destination) {
                build.source = None;
                match &mut build.inputs {
                    md::AccelerationStructureInputs::TopLevel { flags, .. }
                    | md::AccelerationStructureInputs::BottomLevel { flags, .. }
                    | md::AccelerationStructureInputs::OpacityMicromapArray { flags, .. } => {
                        *flags &= !32;
                    }
                }
            }
            build.scratch = None;
        }
        let mut references = md::CommandReferences::default();
        md::collect_command_references(&command, &mut references);
        let live = references
            .into_references()
            .into_iter()
            .all(|reference| match reference {
                md::CommandReference::Resource(resource) => {
                    resource.is_none() || guard.resources.contains_key(&resource.raw())
                }
                md::CommandReference::Descriptor(_) => true,
            });
        if live {
            kept.push(command);
        } else {
            dropped += 1;
        }
    }
    if dropped != 0 {
        guard.records.push(md::Record::Warning(format!(
            "Direct3D 12 acceleration structure prestate dropped {dropped} command(s) that reference resources not alive in the captured frame; their surviving structures are restored from serialized content"
        )));
    }
    if !contents.is_empty() {
        guard.records.push(md::Record::AccelerationContent {
            frame: guard.settings.first,
            entries: contents,
        });
    }
    if !kept.is_empty() {
        guard
            .records
            .push(md::Record::AccelerationPrestate(kept.clone()));
    }
    guard.acceleration_prestate = kept;
    Ok(())
}
const MAX_ACCELERATION_CONTENT_BYTES: u64 = 256 << 20;

fn create_flagged_buffer(
    device: &ID3D12Device,
    heap: md::HeapType,
    size: u64,
    initial_state: D3D12_RESOURCE_STATES,
    flags: D3D12_RESOURCE_FLAGS,
) -> Result<ID3D12Resource, String> {
    let properties = D3D12_HEAP_PROPERTIES {
        Type: crate::engine::translate::resource::heap_to_windows(heap),
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
        MemoryPoolPreference: D3D12_MEMORY_POOL_UNKNOWN,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: size.max(1),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
    };
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        device
            .CreateCommittedResource(
                &properties,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                initial_state,
                None,
                &mut resource,
            )
            .map_err(|error| format!("CreateCommittedResource failed: {error}"))?;
    }
    resource.ok_or_else(|| "CreateCommittedResource returned no resource".to_owned())
}

fn serialize_acceleration_restores(
    guard: &mut State,
    targets: &[(ObjectId, u64)],
) -> Result<Vec<md::AccelerationContent>, String> {
    let mut seen = BTreeSet::new();
    let mut grouped: BTreeMap<usize, Vec<(ObjectId, u64, u64)>> = BTreeMap::new();
    for &(resource, offset) in targets {
        if !seen.insert((resource, offset)) {
            continue;
        }
        let Some(live) = guard.resources.get(&resource.raw()) else {
            continue;
        };
        if !live.desc.is_acceleration_structure_buffer() {
            continue;
        }
        let Some(size) = live.desc.buffer_size() else {
            continue;
        };
        if offset >= size || live.gpu_base == 0 {
            continue;
        }
        let address = live.gpu_base + offset;
        if address % 256 != 0 {
            continue;
        }
        grouped
            .entry(live.device_inner)
            .or_default()
            .push((resource, offset, address));
    }
    let mut results = Vec::new();
    for (device_inner, targets) in grouped {
        ensure_internal(guard, device_inner)?;
        let device =
            unsafe { ManuallyDrop::new(ID3D12Device::from_raw(device_inner as *mut c_void)) };
        let info_size = (targets.len() as u64 * 16).div_ceil(256) * 256;
        let info = create_flagged_buffer(
            &device,
            md::HeapType::Default,
            info_size,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        )?;
        let info_readback = create_buffer(
            &device,
            md::HeapType::Readback,
            info_size,
            D3D12_RESOURCE_STATE_COPY_DEST,
        )?;
        let info_va = unsafe { info.GetGPUVirtualAddress() };
        {
            let internal = guard
                .internal
                .get_mut(&device_inner)
                .ok_or_else(|| "internal capture state is missing".to_owned())?;
            unsafe { internal.allocator.Reset() }.map_err(|error| {
                format!("Reset allocator for acceleration serialization failed: {error}")
            })?;
            unsafe {
                internal
                    .list
                    .Reset(&internal.allocator, None::<&ID3D12PipelineState>)
            }
            .map_err(|error| {
                format!("Reset list for acceleration serialization failed: {error}")
            })?;
            let list_raw = Interface::as_raw(&internal.list);
            let to_uav = transition_barrier(
                Interface::as_raw(&info),
                0,
                D3D12_RESOURCE_STATE_COMMON.0 as u32,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS.0 as u32,
            );
            unsafe { list_barrier(list_raw, &to_uav) };
            let list4: ID3D12GraphicsCommandList4 = internal
                .list
                .cast()
                .map_err(|error| format!("ID3D12GraphicsCommandList4 unavailable: {error}"))?;
            let sources: Vec<u64> = targets.iter().map(|target| target.2).collect();
            let desc = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC {
                DestBuffer: info_va,
                InfoType: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_TYPE(2),
            };
            unsafe {
                list4.EmitRaytracingAccelerationStructurePostbuildInfo(&desc, &sources);
            }
            let to_copy = transition_barrier(
                Interface::as_raw(&info),
                0,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS.0 as u32,
                D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32,
            );
            unsafe { list_barrier(list_raw, &to_copy) };
            unsafe {
                list_copy_buffer(
                    list_raw,
                    Interface::as_raw(&info_readback),
                    0,
                    Interface::as_raw(&info),
                    0,
                    info_size,
                );
            }
            unsafe { internal.list.Close() }
                .map_err(|error| format!("Close acceleration info list failed: {error}"))?;
            let queue_raw = Interface::as_raw(&internal.queue);
            unsafe { execute_queue(queue_raw, &[list_raw]) };
            wait_internal_idle(internal)?;
        }
        let info_bytes = unsafe { map_read(Interface::as_raw(&info_readback), info_size)? };
        let mut jobs = Vec::new();
        let mut serialized = 0u64;
        for (index, (resource, offset, address)) in targets.iter().enumerate() {
            let base = index * 16;
            let size = u64::from_le_bytes(
                info_bytes[base..base + 8]
                    .try_into()
                    .expect("serialization size field"),
            );
            let pointers = u64::from_le_bytes(
                info_bytes[base + 8..base + 16]
                    .try_into()
                    .expect("serialization pointer count field"),
            );
            if size == 0
                || size > MAX_ACCELERATION_CONTENT_BYTES
                || pointers != 0
                || serialized.saturating_add(size) > MAX_ACCELERATION_CONTENT_BYTES
            {
                continue;
            }
            serialized = serialized.saturating_add(size);
            let dest = create_flagged_buffer(
                &device,
                md::HeapType::Default,
                size,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            )?;
            let readback = create_buffer(
                &device,
                md::HeapType::Readback,
                size,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )?;
            let clone_size = guard
                .resources
                .get(&resource.raw())
                .and_then(|live| live.desc.buffer_size())
                .unwrap_or(0);
            let clone = create_flagged_buffer(
                &device,
                md::HeapType::Default,
                clone_size,
                D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE,
                D3D12_RESOURCE_FLAGS(
                    D3D12_RESOURCE_FLAG_RAYTRACING_ACCELERATION_STRUCTURE.0
                        | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0,
                ),
            )?;
            jobs.push((*resource, *offset, *address, size, dest, readback, clone));
        }
        if jobs.is_empty() {
            continue;
        }
        {
            let internal = guard
                .internal
                .get_mut(&device_inner)
                .ok_or_else(|| "internal capture state is missing".to_owned())?;
            unsafe { internal.allocator.Reset() }.map_err(|error| {
                format!("Reset allocator for acceleration serialization failed: {error}")
            })?;
            unsafe {
                internal
                    .list
                    .Reset(&internal.allocator, None::<&ID3D12PipelineState>)
            }
            .map_err(|error| {
                format!("Reset list for acceleration serialization failed: {error}")
            })?;
            let list_raw = Interface::as_raw(&internal.list);
            let list4: ID3D12GraphicsCommandList4 = internal
                .list
                .cast()
                .map_err(|error| format!("ID3D12GraphicsCommandList4 unavailable: {error}"))?;
            for (_, _, address, size, dest, readback, clone) in &jobs {
                let clone_va = unsafe { clone.GetGPUVirtualAddress() };
                unsafe {
                    list4.CopyRaytracingAccelerationStructure(
                        clone_va,
                        *address,
                        D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE(0),
                    );
                }
                let clone_barrier = multisample::uav_barrier(Interface::as_raw(clone));
                unsafe { list_barrier(list_raw, &clone_barrier) };
                let dest_va = unsafe { dest.GetGPUVirtualAddress() };
                unsafe {
                    list4.CopyRaytracingAccelerationStructure(
                        dest_va,
                        clone_va,
                        D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE(3),
                    );
                }
                let to_copy = transition_barrier(
                    Interface::as_raw(dest),
                    0,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS.0 as u32,
                    D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32,
                );
                unsafe { list_barrier(list_raw, &to_copy) };
                unsafe {
                    list_copy_buffer(
                        list_raw,
                        Interface::as_raw(readback),
                        0,
                        Interface::as_raw(dest),
                        0,
                        *size,
                    );
                }
            }
            unsafe { internal.list.Close() }.map_err(|error| {
                format!("Close acceleration serialization list failed: {error}")
            })?;
            let queue_raw = Interface::as_raw(&internal.queue);
            unsafe { execute_queue(queue_raw, &[list_raw]) };
            wait_internal_idle(internal)?;
        }
        for (resource, offset, _, size, _, readback, _) in jobs {
            let data = unsafe { map_read(Interface::as_raw(&readback), size)? };
            results.push(md::AccelerationContent {
                resource,
                offset,
                data,
            });
        }
    }
    Ok(results)
}

fn begin_frame(guard: &mut State, frame: u32) -> Result<(), String> {
    ensure_internal(guard, guard.device_inner)?;
    wait_all_queues_idle(guard)?;
    flush_mapped_buffers(guard, None);
    let _ = drain_d3d12_diagnostics(guard, None, None);
    if frame == guard.settings.first {
        compact_records(guard);
        emit_acceleration_prestate(guard)?;
    }
    let live: Vec<LiveSnapshot> = guard
        .resources
        .values()
        .map(|resource| {
            unsafe { raw_add_ref(resource.inner as *mut c_void) };
            let owned = unsafe { ID3D12Resource::from_raw(resource.inner as *mut c_void) };
            LiveSnapshot {
                id: resource.id.raw(),
                inner: resource.inner,
                desc: resource.desc.clone(),
                device_inner: resource.device_inner,
                states: resource.states.clone(),
                layouts: resource.layouts.clone(),
                protected: resource.protected,
                _owned: owned,
            }
        })
        .collect();
    let states: BTreeMap<u32, Vec<u32>> = live
        .iter()
        .map(|resource| (resource.id, resource.states.clone()))
        .collect();
    let layouts: BTreeMap<u32, Vec<Option<u32>>> = live
        .iter()
        .map(|resource| (resource.id, resource.layouts.clone()))
        .collect();
    guard.records.push(md::Record::FrameBegin(frame));
    let record_start = guard.records.len() - 1;
    let valid_resources: BTreeSet<u32> = live.iter().map(|resource| resource.id).collect();
    let mut descriptors = Vec::new();
    for heap in guard.descriptor_heaps.values_sorted() {
        for (index, descriptor) in heap.descriptors.iter() {
            if descriptor_resources_valid(descriptor, &valid_resources) {
                descriptors.push((heap.id.raw(), index, descriptor.clone()));
            }
        }
    }
    for (heap, index, descriptor) in descriptors {
        guard.records.push(md::Record::Descriptor {
            frame,
            heap: ObjectId::from_raw(heap),
            index,
            descriptor,
        });
    }
    guard.descriptor_writes.clear();
    let fence_values: Vec<(ObjectId, u64)> = guard
        .fences
        .values()
        .map(|fence| (fence.id, unsafe { fence.fence.GetCompletedValue() }))
        .collect();
    for (fence, value) in fence_values {
        guard.records.push(md::Record::FenceValue {
            frame,
            fence,
            value,
        });
    }
    for resource in &live {
        guard.records.push(md::Record::ResourceState {
            frame,
            resource: ObjectId::from_raw(resource.id),
            states: resource.states.clone(),
        });
        guard.records.push(md::Record::ResourceLayout {
            frame,
            resource: ObjectId::from_raw(resource.id),
            layouts: resource.layouts.clone(),
        });
    }
    guard.active_events = 0;
    guard.active = Some(ActiveFrame {
        frame,
        record_start,
        live,
        created: BTreeSet::new(),
        start: BTreeMap::new(),
        start_sparse: BTreeMap::new(),
        start_sparse_missing: BTreeMap::new(),
        start_sparse_texture: BTreeMap::new(),
        start_reused: BTreeMap::new(),
        start_pending: BTreeSet::new(),
        mapped_synced: BTreeSet::new(),
        pending_readbacks: Vec::new(),
        writes: BTreeSet::new(),
        reads: BTreeSet::new(),
        content_skipped: BTreeSet::new(),
        snapshot_bytes: 0,
        small_snapshot_bytes: 0,
        states,
        layouts,
        queries: query::QueryCapture::default(),
    });
    let reserved_budget = MAX_FRAME_CONTENT_BYTES;
    let reserved_reads = collect_reserved_buffer_reads(guard, None, reserved_budget);
    let mut reserved_used = 0u64;
    if !reserved_reads.is_empty() {
        let captured = read_reserved_buffers(guard, &reserved_reads)?;
        let bytes: u64 = captured
            .chunks
            .values()
            .flat_map(|chunks| chunks.iter())
            .map(|chunk| chunk.data.len() as u64)
            .sum();
        reserved_used = bytes;
        if let Some(active) = guard.active.as_mut() {
            active.start_sparse = captured.chunks;
            active.start_sparse_missing = captured.missing;
            active.snapshot_bytes = active.snapshot_bytes.saturating_add(bytes);
        }
    }
    let texture_reads = collect_reserved_texture_reads(
        guard,
        None,
        reserved_budget.saturating_sub(reserved_used),
        None,
        None,
    )?;
    if !texture_reads.is_empty() {
        let captured = read_reserved_textures(guard, &texture_reads)?;
        let bytes: u64 = captured
            .contents
            .values()
            .map(md::SparseTextureContent::data_bytes)
            .sum();
        if let Some(active) = guard.active.as_mut() {
            active.start_sparse_texture = captured.contents;
            active.snapshot_bytes = active.snapshot_bytes.saturating_add(bytes);
        }
    }
    let mut mapped_changed: BTreeSet<u32> = BTreeSet::new();
    let mut mapped_fallback: BTreeSet<ObjectId> = BTreeSet::new();
    {
        let State {
            resources, active, ..
        } = &mut *guard;
        let _ = active;
        for resource in resources.values_mut() {
            if resource.mapped.is_empty() || resource.desc.is_buffer() {
                continue;
            }
            let id = resource.id.raw();
            let object = resource.id;
            for mapped in resource.mapped.values_mut() {
                let pointer = mapped.pointer;
                if pointer == 0 {
                    if mapped.shadow.take().is_some() {
                        mapped_changed.insert(id);
                    }
                    continue;
                }
                if let Some(layout) = mapped.standard_swizzle {
                    let canonical = match standard_swizzle_canonical(layout, pointer) {
                        Ok(canonical) => canonical,
                        Err(message) => abort_capture(&message),
                    };
                    if mapped.shadow.as_deref() != Some(canonical.as_slice()) {
                        mapped.shadow = Some(canonical);
                        mapped_changed.insert(id);
                    }
                } else if mapped.shadow.take().is_some() {
                    mapped_changed.insert(id);
                }
            }
            mapped_fallback.insert(object);
        }
    }
    for id in mapped_changed {
        crate::engine::com::bump_content_generation(&mut guard.content_generations, id);
    }
    if !mapped_fallback.is_empty() {
        ensure_start_resources(guard, &mapped_fallback)?;
    }
    Ok(())
}

fn ensure_pipeline_access(guard: &mut State, commands: &[md::Command]) {
    let mut missing = BTreeSet::new();
    for command in commands {
        if let md::Command::SetPipelineState {
            pipeline: Some(pipeline),
        } = command
        {
            let raw = pipeline.raw();
            if !guard.pipeline_access.contains_key(&raw) {
                missing.insert(raw);
            }
        }
    }
    for raw in missing {
        let access =
            find_pipeline_record(&guard.records, raw).and_then(references::pipeline_access);
        guard.pipeline_access.insert(raw, access);
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct BufferScore {
    activation: u64,
    at_base: bool,
    reverse_offset: std::cmp::Reverse<u64>,
}

fn lookup_sbt_buffer(guard: &State, address: u64) -> Option<ObjectId> {
    if address == 0 {
        return None;
    }
    if let Some((&base, entries)) = guard.gpu_buffers.range(..=address).next_back() {
        let offset = address - base;
        let mut matched = None;
        for entry in entries {
            let in_range = if entry.size == 0 {
                offset == 0
            } else {
                offset < entry.size
            };
            if in_range && matched.is_none_or(|id: u32| entry.id < id) {
                matched = Some(entry.id);
            }
        }
        if let Some(id) = matched {
            return Some(ObjectId::from_raw(id));
        }
    }
    let mut best: Option<(BufferScore, ObjectId)> = None;
    for resource in guard.resources.values() {
        let md::ResourceKind::Buffer { size } = &resource.desc.kind else {
            continue;
        };
        if resource.gpu_base == 0 || address < resource.gpu_base {
            continue;
        }
        let offset = address - resource.gpu_base;
        let in_range = if *size == 0 {
            offset == 0
        } else {
            offset < *size
        };
        if !in_range {
            continue;
        }
        let activation = guard
            .alias_activations
            .get(&resource.id.raw())
            .copied()
            .unwrap_or(0);
        let score = BufferScore {
            activation,
            at_base: offset == 0,
            reverse_offset: std::cmp::Reverse(offset),
        };
        if best
            .as_ref()
            .is_none_or(|(best_score, _)| score > *best_score)
        {
            best = Some((score, resource.id));
        }
    }
    best.map(|(_, id)| id)
}

fn mark_referenced_resource(
    referenced: &mut BTreeMap<ObjectId, godray_model::ResourceAccess>,
    resource: Option<ObjectId>,
) {
    let Some(resource) = resource else {
        return;
    };
    if resource.is_none() {
        return;
    }
    referenced
        .entry(resource)
        .and_modify(|access| *access = access.combine(godray_model::ResourceAccess::Read))
        .or_insert(godray_model::ResourceAccess::Read);
}

fn mark_descriptor_resources(
    descriptor: &md::Descriptor,
    referenced: &mut BTreeMap<ObjectId, godray_model::ResourceAccess>,
) {
    match descriptor {
        md::Descriptor::ConstantBufferView { buffer, .. } => {
            mark_referenced_resource(referenced, *buffer)
        }
        md::Descriptor::ShaderResourceView { resource, desc } => {
            mark_referenced_resource(referenced, *resource);
            if let Some(md::SrvDimension::AccelerationStructure {
                location: Some(location),
            }) = desc.as_ref().map(|desc| &desc.dimension)
            {
                mark_referenced_resource(referenced, Some(location.resource));
            }
        }
        md::Descriptor::UnorderedAccessView {
            resource,
            counter_resource,
            ..
        } => {
            mark_referenced_resource(referenced, *resource);
            mark_referenced_resource(referenced, *counter_resource);
        }
        md::Descriptor::RenderTargetView { resource, .. }
        | md::Descriptor::DepthStencilView { resource, .. } => {
            mark_referenced_resource(referenced, *resource)
        }
        md::Descriptor::Sampler(_) => {}
        md::Descriptor::SamplerFeedbackUnorderedAccessView { resource, feedback } => {
            mark_referenced_resource(referenced, *resource);
            mark_referenced_resource(referenced, *feedback);
        }
    }
}

fn lookup_sbt_heap(guard: &State, value: u64) -> Option<&LiveDescriptorHeap> {
    if value == 0 {
        return None;
    }
    for heap in guard.descriptor_heaps.iter() {
        if heap.gpu_start == 0 || heap.increment == 0 || value < heap.gpu_start {
            continue;
        }
        let delta = value - heap.gpu_start;
        let increment = u64::from(heap.increment);
        if !delta.is_multiple_of(increment) {
            continue;
        }
        if delta / increment < u64::from(heap.desc.num_descriptors) {
            return Some(heap);
        }
    }
    None
}

fn add_sbt_referenced_resources(
    guard: &mut State,
    commands: &[md::Command],
    referenced: &mut BTreeMap<ObjectId, godray_model::ResourceAccess>,
) {
    let mut tables: Vec<(ObjectId, u64, u64, u64)> = Vec::new();
    for command in commands {
        let md::Command::DispatchRays { desc } = command else {
            continue;
        };
        if let Some(range) = desc.ray_generation
            && range.size > 32
        {
            tables.push((range.address.resource, range.address.offset, range.size, 0));
        }
        for table in [desc.miss, desc.hit_group, desc.callable]
            .into_iter()
            .flatten()
        {
            if table.size > 32 {
                tables.push((
                    table.address.resource,
                    table.address.offset,
                    table.size,
                    table.stride,
                ));
            }
        }
    }
    if tables.is_empty() {
        return;
    }
    let mut contents: BTreeMap<ObjectId, Option<Vec<u8>>> = BTreeMap::new();
    for (resource, offset, size, stride) in tables {
        contents.entry(resource).or_insert_with(|| {
            let live = guard.resources.get(&resource.raw())?;
            let total = live.desc.buffer_size()?;
            if total > 64 * 1024 * 1024 {
                return None;
            }
            let device_inner = live.device_inner;
            let inner = live.inner;
            let device = guard.device_refs.get(&device_inner)?.clone();
            if ensure_internal(guard, device_inner).is_err() {
                return None;
            }
            read_upload_range(guard, &device, device_inner, inner, 0, total).ok()
        });
        let Some(Some(content)) = contents.get(&resource) else {
            continue;
        };
        let mut visit = |start: u64, end: u64| {
            let Some(bytes) = content.as_slice().get(..) else {
                return;
            };
            let mut position = start.div_ceil(8).saturating_mul(8);
            while position.saturating_add(8) <= end {
                let Some(relative) = usize::try_from(position).ok() else {
                    break;
                };
                let Some(slice) = bytes.get(relative..relative + 8) else {
                    break;
                };
                let value = u64::from_le_bytes(slice.try_into().expect("eight byte value"));
                if let Some(target) = lookup_sbt_buffer(guard, value) {
                    mark_referenced_resource(referenced, Some(target));
                } else if let Some(heap) = lookup_sbt_heap(guard, value) {
                    for (_, descriptor) in heap.descriptors.iter() {
                        mark_descriptor_resources(descriptor, referenced);
                    }
                }
                position = position.saturating_add(8);
            }
        };
        if stride == 0 {
            visit(offset.saturating_add(32), offset.saturating_add(size));
        } else if let Some(count) = size.checked_div(stride) {
            for index in 0..count {
                let base = offset.saturating_add(index.saturating_mul(stride));
                let remaining = size.saturating_sub(index.saturating_mul(stride));
                let record_end = base.saturating_add(stride.min(remaining));
                if record_end > base.saturating_add(32) {
                    visit(base.saturating_add(32), record_end);
                }
            }
        }
    }
}

fn submission_references(
    guard: &mut State,
    commands: &[md::Command],
) -> BTreeMap<ObjectId, godray_model::ResourceAccess> {
    ensure_pipeline_access(guard, commands);
    references::collect_submission_accesses(
        &guard.descriptor_heaps,
        &guard.root_signature_blobs,
        &guard.command_signatures,
        &guard.pipeline_access,
        commands,
    )
    .into_iter()
    .filter(|(resource, _)| guard.resources.contains_key(&resource.raw()))
    .collect()
}

fn mark_active_writes(guard: &mut State, resources: impl IntoIterator<Item = ObjectId>) {
    let mut written = Vec::new();
    for resource in resources {
        if !resource.is_none() {
            written.push(resource.raw());
        }
    }
    if let Some(active) = guard.active.as_mut() {
        active.writes.extend(written.iter().copied());
    }
    for resource in written {
        crate::engine::com::bump_content_generation(&mut guard.content_generations, resource);
    }
}

fn mark_active_reads(guard: &mut State, resources: impl IntoIterator<Item = ObjectId>) {
    let mut read = Vec::new();
    for resource in resources {
        if !resource.is_none() {
            read.push(resource.raw());
        }
    }
    if let Some(active) = guard.active.as_mut() {
        active.reads.extend(read);
    }
}

fn mark_active_write(guard: &mut State, resource: u32) {
    if let Some(active) = guard.active.as_mut() {
        active.writes.insert(resource);
    }
    crate::engine::com::bump_content_generation(&mut guard.content_generations, resource);
}

fn push_content_reuse(
    records: &mut Vec<md::Record>,
    frame: u32,
    stage: ContentStage,
    resource: ObjectId,
    source: godray_model::ContentSource,
) {
    records.push(md::Record::ContentReuse(godray_model::ContentReuse {
        frame,
        stage,
        resource,
        source,
    }));
}

fn emit_content_parts(
    records: &mut Vec<md::Record>,
    frame: u32,
    stage: ContentStage,
    resource: ObjectId,
    source: godray_model::ContentSource,
    spans: &[godray_model::ContentSpan],
    data: &[u8],
) -> Result<(), String> {
    let total = u64::try_from(data.len())
        .map_err(|_| "Direct3D 12 content length does not fit in u64".to_owned())?;
    for span in spans {
        if span.reused {
            records.push(md::Record::ContentPartReuse(
                godray_model::ContentPartReuse {
                    frame,
                    stage,
                    resource,
                    offset: span.offset,
                    len: span.len,
                    total,
                    source,
                },
            ));
        } else {
            let start = usize::try_from(span.offset)
                .map_err(|_| "Direct3D 12 content offset does not fit this host".to_owned())?;
            let end =
                start
                    .checked_add(usize::try_from(span.len).map_err(|_| {
                        "Direct3D 12 content length does not fit this host".to_owned()
                    })?)
                    .ok_or_else(|| "Direct3D 12 content span overflow".to_owned())?;
            let bytes = data
                .get(start..end)
                .ok_or_else(|| "Direct3D 12 content span exceeds content".to_owned())?;
            records.push(md::Record::ContentPart {
                frame,
                stage,
                resource,
                offset: span.offset,
                total,
                data: bytes.to_vec(),
            });
        }
    }
    Ok(())
}

fn texture_content_spans(
    desc: &md::ResourceDesc,
    baseline: &[u8],
    current: &[u8],
) -> Option<Vec<godray_model::ContentSpan>> {
    let ranges = crate::subresource::content_ranges(desc)?;
    godray_model::diff_content_spans(baseline, current, &ranges)
}

fn estimated_resource_size(desc: &md::ResourceDesc) -> u64 {
    if let Some(size) = desc.buffer_size() {
        return size;
    }
    if desc.sample_count() > 1 {
        return crate::layout::msaa_layout(desc)
            .map(|layout| layout.total_bytes)
            .unwrap_or(0);
    }
    let mut total = 0u64;
    for subresource in 0..desc.subresource_count() {
        if let Ok(layout) = crate::subresource::layout(desc, subresource) {
            total = total.saturating_add(
                u64::from(layout.row_bytes)
                    .saturating_mul(u64::from(layout.rows))
                    .saturating_mul(u64::from(layout.depth)),
            );
        }
    }
    total
}

fn collect_start_requests(
    guard: &mut State,
    resources: &BTreeSet<ObjectId>,
) -> (Vec<ReadRequest>, Vec<(u32, ContentBaseline)>) {
    let Some(active) = guard.active.as_ref() else {
        return (Vec::new(), Vec::new());
    };
    let mut reused: Vec<(u32, ContentBaseline)> = Vec::new();
    let mut candidates: Vec<(u64, u32)> = Vec::new();
    for resource in resources {
        let id = resource.raw();
        if active.content_skipped.contains(&id)
            || active.start.contains_key(&id)
            || active.start_reused.contains_key(&id)
            || active.start_pending.contains(&id)
        {
            continue;
        }
        let mapped = guard
            .resources
            .get(&id)
            .is_some_and(|resource| !resource.mapped.is_empty());
        if !mapped
            && let Some(baseline) = guard.content_baselines.get(&id)
            && baseline.generation == guard.content_generations.get(&id).copied().unwrap_or(0)
        {
            reused.push((id, baseline.clone()));
            continue;
        }
        let Some(snapshot) = active.live.iter().find(|candidate| candidate.id == id) else {
            continue;
        };
        if active.start_sparse.contains_key(&id)
            || active.start_sparse_texture.contains_key(&id)
            || snapshot.desc.placement == md::ResourcePlacement::Reserved
        {
            continue;
        }
        candidates.push((estimated_resource_size(&snapshot.desc), id));
    }
    candidates.sort();
    let mut used = active.snapshot_bytes;
    let mut small = active.small_snapshot_bytes;
    let mut requests: Vec<ReadRequest> = Vec::new();
    let mut skip: Vec<u32> = Vec::new();
    for (size, id) in candidates {
        if !snapshot_budget(used, small, size) {
            skip.push(id);
            continue;
        }
        snapshot_charge(&mut used, &mut small, size);
        let snapshot = active
            .live
            .iter()
            .find(|candidate| candidate.id == id)
            .expect("candidate snapshot exists");
        let mut request = ReadRequest::new(snapshot);
        if let Some(states) = active.states.get(&id) {
            request.states = states.clone();
        }
        if let Some(layouts) = active.layouts.get(&id) {
            request.layouts = layouts.clone();
        }
        requests.push(request);
    }
    if let Some(active) = guard.active.as_mut() {
        active.snapshot_bytes = used;
        active.small_snapshot_bytes = small;
        active.content_skipped.extend(skip);
    }
    (requests, reused)
}

fn ensure_start_resources(guard: &mut State, resources: &BTreeSet<ObjectId>) -> Result<(), String> {
    let (requests, reused) = collect_start_requests(guard, resources);
    let read = if requests.is_empty() {
        BTreeMap::new()
    } else {
        read_live(guard, &requests)?
    };
    if let Some(active) = guard.active.as_mut() {
        active.start_reused.extend(reused);
        active.start.extend(read);
    }
    Ok(())
}

fn ensure_present_start(guard: &mut State, image: ObjectId) -> Result<(), String> {
    let id = image.raw();
    let needed = guard.active.as_ref().is_some_and(|active| {
        !active.start.contains_key(&id)
            && !active.start_reused.contains_key(&id)
            && !active.start_pending.contains(&id)
    });
    if !needed {
        return Ok(());
    }
    let Some(mut request) = guard
        .active
        .as_ref()
        .and_then(|active| active.live.iter().find(|candidate| candidate.id == id))
        .map(ReadRequest::new)
    else {
        return Ok(());
    };
    if let Some(active) = guard.active.as_ref() {
        if let Some(states) = active.states.get(&id) {
            request.states = states.clone();
        }
        if let Some(layouts) = active.layouts.get(&id) {
            request.layouts = layouts.clone();
        }
    }
    if request.desc.placement == md::ResourcePlacement::Reserved {
        return Ok(());
    }
    let read = read_live(guard, std::slice::from_ref(&request))?;
    let size = estimated_resource_size(&request.desc);
    if let Some(active) = guard.active.as_mut() {
        active.content_skipped.remove(&id);
        active.start_pending.insert(id);
        let mut used = active.snapshot_bytes;
        let mut small = active.small_snapshot_bytes;
        snapshot_charge(&mut used, &mut small, size);
        active.snapshot_bytes = used;
        active.small_snapshot_bytes = small;
        active.start.extend(read);
    }
    Ok(())
}

fn submit_readback_synced(
    guard: &mut State,
    device_inner: usize,
    capture_queue_raw: usize,
    batch: &StartReadbackBatch,
) -> Result<(), String> {
    ensure_internal(guard, device_inner)?;
    let internal = guard
        .internal
        .get_mut(&device_inner)
        .ok_or_else(|| "internal capture state is missing".to_owned())?;
    internal.sync_value = internal
        .sync_value
        .checked_add(2)
        .ok_or_else(|| "Direct3D 12 capture sync fence overflow".to_owned())?;
    let before = internal.sync_value - 1;
    let after = internal.sync_value;
    let fence_raw = Interface::as_raw(&internal.sync_fence);
    let signal = unsafe { queue_signal_raw(capture_queue_raw as *mut c_void, fence_raw, before) };
    if signal.0 < 0 {
        return Err(format!(
            "capture queue Signal failed for readback ordering: 0x{:08x}",
            signal.0
        ));
    }
    let queue_raw = Interface::as_raw(&internal.queue);
    let wait = unsafe { queue_wait_raw(queue_raw, fence_raw, before) };
    if wait.0 < 0 {
        return Err(format!(
            "internal queue Wait failed for readback ordering: 0x{:08x}",
            wait.0
        ));
    }
    let list_raw = batch.list_raw();
    unsafe { execute_queue(queue_raw, &[list_raw]) };
    let signal = unsafe { queue_signal_raw(queue_raw, fence_raw, after) };
    if signal.0 < 0 {
        return Err(format!(
            "internal queue Signal failed for readback ordering: 0x{:08x}",
            signal.0
        ));
    }
    let wait = unsafe { queue_wait_raw(capture_queue_raw as *mut c_void, fence_raw, after) };
    if wait.0 < 0 {
        return Err(format!(
            "capture queue Wait failed for readback ordering: 0x{:08x}",
            wait.0
        ));
    }
    Ok(())
}

fn ensure_start_resources_deferred(
    guard: &mut State,
    queue_id: ObjectId,
    resources: &BTreeSet<ObjectId>,
) -> Result<Option<*mut c_void>, String> {
    let (requests, reused) = collect_start_requests(guard, resources);

    if requests.is_empty() && reused.is_empty() {
        return Ok(None);
    }
    let requested: BTreeSet<u32> = requests.iter().map(|request| request.id).collect();
    let mut results = BTreeMap::new();
    let mut batches = Vec::new();
    let mut capture_list = None;
    if !requests.is_empty() {
        let queue = guard.queues.get(&queue_id.raw()).map(|queue| {
            (
                queue.device_inner,
                queue.queue_type,
                Interface::as_raw(&queue.queue) as usize,
            )
        });
        let (queue_device, list_type, queue_raw) = match queue {
            Some((device_inner, queue_type, queue_raw)) => (
                device_inner,
                match queue_type {
                    0 => Some(D3D12_COMMAND_LIST_TYPE_DIRECT),
                    2 => Some(D3D12_COMMAND_LIST_TYPE_COMPUTE),
                    _ => None,
                },
                Some(queue_raw),
            ),
            None => (guard.device_inner, None, None),
        };
        let mut grouped: BTreeMap<usize, Vec<ReadRequest>> = BTreeMap::new();
        for request in requests {
            grouped
                .entry(request.device_inner)
                .or_default()
                .push(request);
        }
        for (device_inner, requests) in grouped {
            if device_inner == queue_device
                && let Some(list_type) = list_type
            {
                let (mut immediate, batch) = prepare_readbacks(
                    guard,
                    device_inner,
                    D3D12_COMMAND_LIST_TYPE_DIRECT,
                    &requests,
                )?;
                results.append(&mut immediate);
                if let Some(batch) = batch {
                    if list_type == D3D12_COMMAND_LIST_TYPE_DIRECT {
                        capture_list = Some(batch.list_raw());
                        batches.push(batch);
                    } else {
                        let queue_raw = queue_raw
                            .ok_or_else(|| "captured queue is missing for readback".to_owned())?;
                        submit_readback_synced(guard, device_inner, queue_raw, &batch)?;
                        batches.push(batch);
                    }
                }
            } else {
                results.extend(read_live_device(guard, device_inner, &requests)?);
            }
        }
    }
    if let Some(active) = guard.active.as_mut() {
        active.start_reused.extend(reused);
        active.start.extend(results);
        active.start_pending.extend(requested);
        active.pending_readbacks.extend(batches);
    }
    Ok(capture_list)
}

fn aliased_resource_ids(resources: &BTreeMap<u32, LiveResource>) -> BTreeSet<u32> {
    let mut by_heap: BTreeMap<ObjectId, Vec<(u64, u64, u32)>> = BTreeMap::new();
    for resource in resources.values() {
        let md::ResourcePlacement::Placed { heap, offset } = resource.desc.placement else {
            continue;
        };
        let size = estimated_resource_size(&resource.desc);
        if size == 0 {
            continue;
        }
        by_heap.entry(heap).or_default().push((
            offset,
            offset.saturating_add(size),
            resource.id.raw(),
        ));
    }
    let mut aliased = BTreeSet::new();
    for mut ranges in by_heap.into_values() {
        ranges.sort_unstable();
        for index in 0..ranges.len() {
            for later in (index + 1)..ranges.len() {
                if ranges[later].0 >= ranges[index].1 {
                    break;
                }
                aliased.insert(ranges[index].2);
                aliased.insert(ranges[later].2);
            }
        }
    }
    aliased
}

fn finish_frame(
    guard: &mut State,
    present: Option<md::Present>,
) -> Result<Option<PendingWrite>, String> {
    if let Some(present) = &present
        && !present.image.is_none()
    {
        let image = present.image;
        ensure_start_resources(guard, &BTreeSet::from([image]))?;
        ensure_present_start(guard, image)?;
        mark_active_writes(guard, [image]);
    }
    let synced: BTreeSet<ObjectId> = guard
        .active
        .as_ref()
        .map(|active| {
            active
                .mapped_synced
                .iter()
                .map(|id| ObjectId::from_raw(*id))
                .collect()
        })
        .unwrap_or_default();
    if !synced.is_empty() {
        flush_mapped_buffers(guard, Some(&synced));
    }
    let aliased = aliased_resource_ids(&guard.resources);
    let Some(active) = guard.active.take() else {
        return Ok(None);
    };
    let ActiveFrame {
        frame,
        live,
        mut start,
        mut start_sparse,
        mut start_sparse_missing,
        mut start_sparse_texture,
        mut start_reused,
        pending_readbacks,
        writes,
        reads,
        content_skipped,
        states,
        layouts,
        mut queries,
        ..
    } = active;
    let multiple_adapters = live.iter().any(|resource| {
        guard
            .devices
            .get(&resource.device_inner)
            .is_some_and(|luid| *luid != guard.device_record_luid)
    });
    if multiple_adapters
        && guard
            .fault_keys
            .insert(("multiple Direct3D 12 adapters".to_owned(), 0))
    {
        guard.records.push(md::Record::Warning(
            "Direct3D 12 devices were used on different adapters; replay recreates all devices on the presenting device's adapter".to_owned(),
        ));
    }
    wait_all_queues_idle(guard)?;
    for batch in pending_readbacks {
        start.extend(batch.resolve()?);
    }
    let live_ids: BTreeSet<u32> = live.iter().map(|resource| resource.id).collect();
    let end_reserved_reads =
        collect_reserved_buffer_reads(guard, Some(&live_ids), MAX_FRAME_CONTENT_BYTES);
    let (mut end_sparse, mut end_sparse_missing) = if end_reserved_reads.is_empty() {
        (BTreeMap::new(), BTreeMap::new())
    } else {
        let captured = read_reserved_buffers(guard, &end_reserved_reads)?;
        (captured.chunks, captured.missing)
    };
    let end_reserved_used: u64 = end_sparse
        .values()
        .flat_map(|chunks| chunks.iter())
        .map(|chunk| chunk.data.len() as u64)
        .sum();
    let end_texture_reads = collect_reserved_texture_reads(
        guard,
        Some(&live_ids),
        MAX_FRAME_CONTENT_BYTES.saturating_sub(end_reserved_used),
        Some(&states),
        Some(&layouts),
    )?;
    let mut end_sparse_texture = if end_texture_reads.is_empty() {
        BTreeMap::new()
    } else {
        read_reserved_textures(guard, &end_texture_reads)?.contents
    };
    queries.capture_mapped(&guard.resources);
    query::capture_query_heaps(guard, &mut queries)?;
    let query_results = queries.take_results();
    let end_requests: Vec<ReadRequest> = live
        .iter()
        .filter(|resource| {
            (start.contains_key(&resource.id) || start_reused.contains_key(&resource.id))
                && (writes.contains(&resource.id) || reads.contains(&resource.id))
        })
        .map(|resource| {
            let mut request = ReadRequest::new(resource);
            if let Some(current) = states.get(&resource.id) {
                request.states = current.clone();
            }
            if let Some(current) = layouts.get(&resource.id) {
                request.layouts = current.clone();
            }
            request
        })
        .collect();
    let mut end = read_live(guard, &end_requests)?;

    let externally_written: Vec<u32> = reads
        .iter()
        .copied()
        .filter(|id| !writes.contains(id))
        .collect();
    for raw in externally_written {
        if let Some(data) = end.remove(&raw) {
            start.remove(&raw);
            start_reused.remove(&raw);
            start.insert(raw, data);
        }
    }
    let mut capture_stats = godray_model::ContentCaptureStats::default();
    for resource in &live {
        let bytes = start
            .get(&resource.id)
            .map(|data| data.len() as u64)
            .or_else(|| {
                start_reused
                    .get(&resource.id)
                    .map(|baseline| baseline.bytes)
            })
            .or_else(|| {
                start_sparse.get(&resource.id).and_then(|chunks| {
                    let bytes = chunks
                        .iter()
                        .map(|chunk| chunk.data.len() as u64)
                        .sum::<u64>();
                    (bytes > 0).then_some(bytes)
                })
            })
            .or_else(|| {
                start_sparse_texture
                    .get(&resource.id)
                    .map(md::SparseTextureContent::data_bytes)
                    .filter(|bytes| *bytes > 0)
            });
        if let Some(bytes) = bytes {
            capture_stats.captured = capture_stats.captured.saturating_add(1);
            capture_stats.captured_bytes = capture_stats.captured_bytes.saturating_add(bytes);
            if start_reused.contains_key(&resource.id) || !writes.contains(&resource.id) {
                capture_stats.reused = capture_stats.reused.saturating_add(1);
                capture_stats.reused_bytes = capture_stats.reused_bytes.saturating_add(bytes);
            }
        } else {
            capture_stats.skipped = capture_stats.skipped.saturating_add(1);
            capture_stats.skipped_bytes = capture_stats
                .skipped_bytes
                .saturating_add(estimated_resource_size(&resource.desc));
        }
    }
    if !content_skipped.is_empty() {
        let mut oversized = (0usize, 0u64);
        let mut budget = (0usize, 0u64);
        for id in &content_skipped {
            let size = guard
                .resources
                .get(id)
                .map_or(0, |resource| estimated_resource_size(&resource.desc));
            if size > MAX_RESOURCE_CONTENT_BYTES {
                oversized.0 += 1;
                oversized.1 = oversized.1.saturating_add(size);
            } else {
                budget.0 += 1;
                budget.1 = budget.1.saturating_add(size);
            }
        }
        if oversized.0 > 0 {
            guard.records.push(md::Record::Warning(format!(
                "Direct3D 12 content capture skipped {} resource(s) totaling {} bytes because each exceeds the {} MiB per-resource snapshot limit",
                oversized.0,
                oversized.1,
                MAX_RESOURCE_CONTENT_BYTES >> 20
            )));
        }
        if budget.0 > 0 {
            guard.records.push(md::Record::Warning(format!(
                "Direct3D 12 content capture skipped {} resource(s) totaling {} bytes because they exceed the {} MiB per-frame snapshot budget",
                budget.0,
                budget.1,
                MAX_FRAME_CONTENT_BYTES >> 20
            )));
        }
    }
    if let Some(present) = present {
        guard.records.push(md::Record::Present { frame, present });
    }
    for message in drain_d3d12_diagnostics(guard, Some(frame), None) {
        guard.records.push(md::Record::Diagnostic(message));
    }
    guard.records.push(md::Record::FrameEnd(frame));
    guard.records.push(md::Record::ContentStats {
        frame,
        stats: capture_stats,
    });
    for resource in &live {
        let raw = resource.id;
        let id = ObjectId::from_raw(raw);
        let desc = &resource.desc;
        let start_missing = start_sparse_missing.remove(&raw).unwrap_or(0);
        let end_missing = end_sparse_missing.remove(&raw).unwrap_or(0);
        let start_chunks = start_sparse.remove(&raw).unwrap_or_default();
        let end_chunks = end_sparse.remove(&raw).unwrap_or_default();
        if !start_chunks.is_empty() || start_missing > 0 {
            if start_missing > 0 {
                guard.records.push(md::Record::Warning(format!(
                    "Direct3D 12 sparse content capture for resource #{} at frame {frame} start is missing {} byte(s) because the frame content budget was exhausted",
                    id.raw(),
                    start_missing
                )));
            }
            guard.records.push(md::Record::SparseContent {
                frame,
                stage: ContentStage::Start,
                resource: id,
                total: desc.buffer_size().unwrap_or(0),
                missing: start_missing,
                chunks: start_chunks,
            });
        }
        if !end_chunks.is_empty() || end_missing > 0 {
            if end_missing > 0 {
                guard.records.push(md::Record::Warning(format!(
                    "Direct3D 12 sparse content capture for resource #{} at frame {frame} end is missing {} byte(s) because the frame content budget was exhausted",
                    id.raw(),
                    end_missing
                )));
            }
            guard.records.push(md::Record::SparseContent {
                frame,
                stage: ContentStage::End,
                resource: id,
                total: desc.buffer_size().unwrap_or(0),
                missing: end_missing,
                chunks: end_chunks,
            });
        }
        for (stage, content) in [
            (ContentStage::Start, start_sparse_texture.remove(&raw)),
            (ContentStage::End, end_sparse_texture.remove(&raw)),
        ] {
            let Some(content) = content else {
                continue;
            };
            if content.missing > 0 {
                guard.records.push(md::Record::Warning(format!(
                    "Direct3D 12 sparse texture content capture for resource #{} at frame {frame} {} is missing {} byte(s) because the frame content budget was exhausted",
                    id.raw(),
                    stage.name(),
                    content.missing
                )));
            }
            guard.records.push(md::Record::SparseTexture {
                frame,
                stage,
                resource: id,
                content,
            });
        }
        let previous_baseline = guard.content_baselines.get(&raw).cloned();
        let generation = guard.content_generations.get(&raw).copied().unwrap_or(0);
        let start_actual_data = start.remove(&raw);
        let mut reused_start = start_reused.remove(&raw);
        let mut had_start = false;
        let mut start_actual = false;
        let mut start_full: Option<Arc<Vec<u8>>> = None;
        if let Some(data) = start_actual_data {
            had_start = true;
            let mut emitted = false;
            if let Some(baseline) = &previous_baseline
                && let Some(spans) = texture_content_spans(desc, &baseline.data, &data)
            {
                if spans.iter().all(|span| span.reused) {
                    push_content_reuse(
                        &mut guard.records,
                        frame,
                        ContentStage::Start,
                        id,
                        baseline.source,
                    );
                    reused_start = Some(baseline.clone());
                    start_full = Some(baseline.data.clone());
                } else {
                    emit_content_parts(
                        &mut guard.records,
                        frame,
                        ContentStage::Start,
                        id,
                        baseline.source,
                        &spans,
                        &data,
                    )?;
                    start_full = Some(Arc::new(data.clone()));
                    start_actual = true;
                }
                emitted = true;
            }
            if !emitted {
                let snapshot = Arc::new(data.clone());
                guard.records.push(md::Record::Content {
                    frame,
                    stage: ContentStage::Start,
                    resource: id,
                    data,
                });
                start_full = Some(snapshot);
                start_actual = true;
            }
        } else if let Some(baseline) = &reused_start {
            had_start = true;
            push_content_reuse(
                &mut guard.records,
                frame,
                ContentStage::Start,
                id,
                baseline.source,
            );
            start_full = Some(baseline.data.clone());
        }
        if let Some(data) = end.remove(&raw) {
            let bytes = u64::try_from(data.len())
                .map_err(|_| "Direct3D 12 content length does not fit in u64".to_owned())?;
            let mut emitted = false;
            let mut reuses_start = false;
            if let Some(start_bytes) = start_full.as_ref()
                && let Some(spans) = texture_content_spans(desc, start_bytes, &data)
            {
                if spans.iter().all(|span| span.reused) {
                    push_content_reuse(
                        &mut guard.records,
                        frame,
                        ContentStage::End,
                        id,
                        godray_model::ContentSource::new(frame, ContentStage::Start),
                    );
                    reuses_start = true;
                } else {
                    emit_content_parts(
                        &mut guard.records,
                        frame,
                        ContentStage::End,
                        id,
                        godray_model::ContentSource::new(frame, ContentStage::Start),
                        &spans,
                        &data,
                    )?;
                }
                emitted = true;
            }
            if reuses_start {
                if start_actual && let Some(start_bytes) = start_full {
                    guard.content_baselines.insert(
                        raw,
                        ContentBaseline {
                            source: godray_model::ContentSource::new(frame, ContentStage::Start),
                            generation,
                            bytes: u64::try_from(start_bytes.len()).unwrap_or(u64::MAX),
                            data: start_bytes,
                        },
                    );
                } else if let Some(baseline) = reused_start {
                    guard.content_baselines.insert(
                        raw,
                        ContentBaseline {
                            source: baseline.source,
                            generation,
                            bytes: baseline.bytes,
                            data: baseline.data,
                        },
                    );
                }
            } else {
                let baseline_data = if emitted {
                    Arc::new(data)
                } else {
                    let snapshot = Arc::new(data.clone());
                    guard.records.push(md::Record::Content {
                        frame,
                        stage: ContentStage::End,
                        resource: id,
                        data,
                    });
                    snapshot
                };
                guard.content_baselines.insert(
                    raw,
                    ContentBaseline {
                        source: godray_model::ContentSource::new(frame, ContentStage::End),
                        generation,
                        bytes,
                        data: baseline_data,
                    },
                );
            }
        } else if had_start && !writes.contains(&raw) && !aliased.contains(&raw) {
            push_content_reuse(
                &mut guard.records,
                frame,
                ContentStage::End,
                id,
                godray_model::ContentSource::new(frame, ContentStage::Start),
            );
            if start_actual && let Some(start_bytes) = start_full {
                guard.content_baselines.insert(
                    raw,
                    ContentBaseline {
                        source: godray_model::ContentSource::new(frame, ContentStage::Start),
                        generation,
                        bytes: u64::try_from(start_bytes.len()).unwrap_or(u64::MAX),
                        data: start_bytes,
                    },
                );
            } else if let Some(baseline) = reused_start {
                guard.content_baselines.insert(
                    raw,
                    ContentBaseline {
                        source: baseline.source,
                        generation,
                        bytes: baseline.bytes,
                        data: baseline.data,
                    },
                );
            }
        } else if writes.contains(&raw) {
            guard.content_baselines.remove(&raw);
        }
    }
    for result in query_results {
        guard
            .records
            .push(md::Record::QueryResult { frame, result });
    }
    for (id, current) in &states {
        if let Some(resource) = guard.resources.get_mut(id) {
            resource.states = current.clone();
        }
    }
    for (id, current) in &layouts {
        if let Some(resource) = guard.resources.get_mut(id) {
            resource.layouts = current.clone();
        }
    }
    guard.descriptor_writes.clear();
    if frame != guard.settings.last {
        return Ok(None);
    }
    let Some(path) = guard.settings.path.clone() else {
        return Err("Direct3D 12 capture finished without an output path".to_owned());
    };
    let capture_id = guard.settings.capture_id.take();
    let max_bytes = guard.settings.max_bytes;
    let all = std::mem::take(&mut guard.records);
    let (baseline, capture): (Vec<md::Record>, Vec<md::Record>) =
        all.into_iter().partition(persistent_record);
    let baseline = baseline
        .into_iter()
        .map(|record| match record {
            md::Record::Resource {
                id,
                resource,
                created: _,
            } => md::Record::Resource {
                id,
                resource,
                created: 1,
            },
            other => other,
        })
        .collect::<Vec<_>>();
    guard.records = baseline.clone();
    let mut records = baseline;
    records.extend(capture);
    reset_capture_session(guard);
    RECORDING.store(false, Ordering::Release);
    FINISHED.store(false, Ordering::Release);
    Ok(Some(PendingWrite {
        path,
        records,
        capture_id,
        max_bytes,
    }))
}

fn ensure_internal(guard: &mut State, device_inner: usize) -> Result<(), String> {
    if guard.internal.contains_key(&device_inner) {
        return Ok(());
    }
    let device_raw = device_inner as *mut c_void;
    let device = unsafe { ManuallyDrop::new(ID3D12Device::from_raw(device_raw)) };
    let queue: ID3D12CommandQueue = unsafe {
        device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
            Type: windows::Win32::Graphics::Direct3D12::D3D12_COMMAND_LIST_TYPE_DIRECT,
            Priority: 0,
            Flags: windows::Win32::Graphics::Direct3D12::D3D12_COMMAND_QUEUE_FLAG_NONE,
            NodeMask: 0,
        })
    }
    .map_err(|error| format!("CreateCommandQueue for capture failed: {error}"))?;
    let allocator: ID3D12CommandAllocator = unsafe {
        device.CreateCommandAllocator(
            windows::Win32::Graphics::Direct3D12::D3D12_COMMAND_LIST_TYPE_DIRECT,
        )
    }
    .map_err(|error| format!("CreateCommandAllocator failed: {error}"))?;
    let list: ID3D12GraphicsCommandList = unsafe {
        device.CreateCommandList(
            0,
            windows::Win32::Graphics::Direct3D12::D3D12_COMMAND_LIST_TYPE_DIRECT,
            &allocator,
            None::<&ID3D12PipelineState>,
        )
    }
    .map_err(|error| format!("CreateCommandList failed: {error}"))?;
    unsafe { list.Close() }
        .map_err(|error| format!("Close internal command list failed: {error}"))?;
    let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
        .map_err(|error| format!("CreateFence failed: {error}"))?;
    let sync_fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
        .map_err(|error| format!("CreateFence failed: {error}"))?;
    let multisampler = Multisampler::create(&device)?;
    guard.internal.insert(
        device_inner,
        Internal {
            allocator,
            list,
            queue,
            fence,
            event: Event::new()?,
            value: 0,
            sync_fence,
            sync_value: 0,
            multisampler,
        },
    );
    Ok(())
}

fn wait_internal_idle(internal: &mut Internal) -> Result<(), String> {
    internal.value += 1;
    let value = internal.value;
    let queue_raw = Interface::as_raw(&internal.queue);
    let fence_raw = Interface::as_raw(&internal.fence);
    let signal = unsafe { queue_signal_raw(queue_raw, fence_raw, value) };
    if signal.0 < 0 {
        return Err(format!("internal queue Signal failed: 0x{:08x}", signal.0));
    }
    let waiting =
        unsafe { fence_wait_event(fence_raw, value, HANDLE(internal.event.0 as *mut c_void)) };
    if waiting.0 < 0 {
        return Err(format!(
            "internal fence wait setup failed: 0x{:08x}",
            waiting.0
        ));
    }
    if unsafe { WaitForSingleObject(HANDLE(internal.event.0 as *mut c_void), u32::MAX) }
        != WAIT_OBJECT_0
    {
        return Err("internal Direct3D 12 fence wait failed".to_owned());
    }
    Ok(())
}

fn capture_query_event(guard: &mut State) -> Result<HANDLE, String> {
    let device_inner = guard.device_inner;
    ensure_internal(guard, device_inner)?;
    let internal = guard
        .internal
        .get(&device_inner)
        .ok_or_else(|| "internal capture state is missing".to_owned())?;
    Ok(HANDLE(internal.event.0 as *mut c_void))
}

fn wait_all_queues_idle(guard: &mut State) -> Result<(), String> {
    let event = capture_query_event(guard)?;

    for queue in guard.queues.values_mut() {
        queue.wait_value += 1;
        let value = queue.wait_value;
        unsafe { queue.queue.Signal(&queue.wait_fence, value) }
            .map_err(|error| format!("queue tracking Signal failed: {error}"))?;
        unsafe { queue.wait_fence.SetEventOnCompletion(value, event) }
            .map_err(|error| format!("queue tracking fence wait setup failed: {error}"))?;
        if unsafe { WaitForSingleObject(event, u32::MAX) } != WAIT_OBJECT_0 {
            return Err("Direct3D 12 queue tracking fence wait failed".to_owned());
        }
    }
    Ok(())
}

fn transition_barrier(
    resource: *mut c_void,
    subresource: u32,
    before: u32,
    after: u32,
) -> windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER {
    let transition = windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_TRANSITION_BARRIER {
        pResource: unsafe { resource_option(resource) },
        Subresource: subresource,
        StateBefore: D3D12_RESOURCE_STATES(before as i32),
        StateAfter: D3D12_RESOURCE_STATES(after as i32),
    };
    windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER {
        Type: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(transition),
        },
    }
}

unsafe fn list_barrier(
    list: *mut c_void,
    barrier: &windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER,
) {
    let vtable = unsafe { list_vtable(list) };
    unsafe { (vtable.ResourceBarrier)(list, 1, std::ptr::from_ref(barrier)) };
}

unsafe fn list_copy_buffer(
    list: *mut c_void,
    destination: *mut c_void,
    destination_offset: u64,
    source: *mut c_void,
    source_offset: u64,
    size: u64,
) {
    let vtable = unsafe { list_vtable(list) };
    unsafe {
        (vtable.CopyBufferRegion)(
            list,
            destination,
            destination_offset,
            source,
            source_offset,
            size,
        )
    };
}

unsafe fn list_copy_texture(
    list: *mut c_void,
    destination: &D3D12_TEXTURE_COPY_LOCATION,
    source: &D3D12_TEXTURE_COPY_LOCATION,
) {
    let vtable = unsafe { list_vtable(list) };
    unsafe { (vtable.CopyTextureRegion)(list, destination, 0, 0, 0, source, std::ptr::null()) };
}

unsafe fn list_enhanced_texture_barrier(
    list: &ID3D12GraphicsCommandList7,
    resource: *mut c_void,
    subresource: u32,
    layout_before: u32,
    layout_after: u32,
    sync_before: u32,
    sync_after: u32,
    access_before: u32,
    access_after: u32,
) {
    let barrier = D3D12_TEXTURE_BARRIER {
        SyncBefore: D3D12_BARRIER_SYNC(sync_before as i32),
        SyncAfter: D3D12_BARRIER_SYNC(sync_after as i32),
        AccessBefore: D3D12_BARRIER_ACCESS(access_before as i32),
        AccessAfter: D3D12_BARRIER_ACCESS(access_after as i32),
        LayoutBefore: D3D12_BARRIER_LAYOUT(layout_before as i32),
        LayoutAfter: D3D12_BARRIER_LAYOUT(layout_after as i32),
        pResource: unsafe { resource_option(resource) },
        Subresources: D3D12_BARRIER_SUBRESOURCE_RANGE {
            IndexOrFirstMipLevel: subresource,
            NumMipLevels: 0,
            FirstArraySlice: 0,
            NumArraySlices: 0,
            FirstPlane: 0,
            NumPlanes: 0,
        },
        Flags: D3D12_TEXTURE_BARRIER_FLAGS(0),
    };
    let group = D3D12_BARRIER_GROUP {
        Type: D3D12_BARRIER_TYPE_TEXTURE,
        NumBarriers: 1,
        Anonymous: D3D12_BARRIER_GROUP_0 {
            pTextureBarriers: std::ptr::from_ref(&barrier),
        },
    };
    unsafe { list.Barrier(&[group]) };
}

fn placed_location(
    resource: *mut c_void,
    offset: u64,
    footprint: windows::Win32::Graphics::Direct3D12::D3D12_SUBRESOURCE_FOOTPRINT,
) -> D3D12_TEXTURE_COPY_LOCATION {
    let mut location = D3D12_TEXTURE_COPY_LOCATION {
        pResource: unsafe { resource_option(resource) },
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        ..Default::default()
    };
    let placed = windows::Win32::Graphics::Direct3D12::D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
        Offset: offset,
        Footprint: footprint,
    };
    location.Anonymous.PlacedFootprint = placed;
    location
}

fn subresource_location(resource: *mut c_void, subresource: u32) -> D3D12_TEXTURE_COPY_LOCATION {
    let mut location = D3D12_TEXTURE_COPY_LOCATION {
        pResource: unsafe { resource_option(resource) },
        Type: windows::Win32::Graphics::Direct3D12::D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        ..Default::default()
    };
    location.Anonymous.SubresourceIndex = subresource;
    location
}

fn record_request_access(
    list_raw: *mut c_void,
    enhanced: Option<&ID3D12GraphicsCommandList7>,
    request: &ReadRequest,
    resource_raw: *mut c_void,
    target_state: u32,
    target_layout: u32,
) -> Result<(), String> {
    let count = request.desc.subresource_count() as usize;
    let (sync_after, access_after) = layout_sync_access(target_layout);
    for index in 0..count {
        if let Some(layout) = request.layouts.get(index).copied().flatten() {
            if layout != target_layout {
                let enhanced = enhanced.ok_or_else(|| {
                    "capture device does not expose ID3D12GraphicsCommandList7 for multisample reads"
                        .to_owned()
                })?;
                let (sync_before, access_before) = layout_sync_access(layout);
                unsafe {
                    list_enhanced_texture_barrier(
                        enhanced,
                        resource_raw,
                        index as u32,
                        layout,
                        target_layout,
                        sync_before,
                        sync_after,
                        access_before,
                        access_after,
                    );
                }
            }
        } else {
            let state = request
                .states
                .get(index)
                .copied()
                .unwrap_or(request.desc.initial_state);
            if state != target_state {
                let barrier = transition_barrier(resource_raw, index as u32, state, target_state);
                unsafe { list_barrier(list_raw, &barrier) };
            }
        }
    }
    Ok(())
}

fn record_request_restore(
    list_raw: *mut c_void,
    enhanced: Option<&ID3D12GraphicsCommandList7>,
    request: &ReadRequest,
    resource_raw: *mut c_void,
    target_state: u32,
    target_layout: u32,
) -> Result<(), String> {
    let count = request.desc.subresource_count() as usize;
    for index in 0..count {
        if let Some(layout) = request.layouts.get(index).copied().flatten() {
            if layout != target_layout {
                let enhanced = enhanced.ok_or_else(|| {
                    "capture device does not expose ID3D12GraphicsCommandList7 for multisample reads"
                        .to_owned()
                })?;
                let (sync_before, access_before) = layout_sync_access(target_layout);
                let (sync_after, access_after) = layout_sync_access(layout);
                unsafe {
                    list_enhanced_texture_barrier(
                        enhanced,
                        resource_raw,
                        index as u32,
                        target_layout,
                        layout,
                        sync_before,
                        sync_after,
                        access_before,
                        access_after,
                    );
                }
            }
        } else {
            let state = request
                .states
                .get(index)
                .copied()
                .unwrap_or(request.desc.initial_state);
            if state != target_state {
                let barrier = transition_barrier(resource_raw, index as u32, target_state, state);
                unsafe { list_barrier(list_raw, &barrier) };
            }
        }
    }
    Ok(())
}

fn read_live(
    guard: &mut State,
    requests: &[ReadRequest],
) -> Result<BTreeMap<u32, Vec<u8>>, String> {
    let mut results = BTreeMap::new();
    let mut grouped: BTreeMap<usize, Vec<ReadRequest>> = BTreeMap::new();
    for request in requests {
        grouped
            .entry(request.device_inner)
            .or_default()
            .push(request.clone());
    }
    for (device_inner, requests) in grouped {
        results.extend(read_live_device(guard, device_inner, &requests)?);
    }
    Ok(results)
}

type PreparedReadbacks = (BTreeMap<u32, Vec<u8>>, Option<StartReadbackBatch>);

fn prepare_readbacks(
    guard: &mut State,
    device_inner: usize,
    list_type: D3D12_COMMAND_LIST_TYPE,
    requests: &[ReadRequest],
) -> Result<PreparedReadbacks, String> {
    ensure_internal(guard, device_inner)?;
    let device = unsafe { ManuallyDrop::new(ID3D12Device::from_raw(device_inner as *mut c_void)) };
    let mut results = BTreeMap::new();
    let mut pending = Vec::new();
    let mut skipped = BTreeSet::new();
    let mut residency: Vec<(usize, usize)> = Vec::new();
    let mut needs_list = false;
    let describe = |desc: &md::ResourceDesc| match &desc.kind {
        md::ResourceKind::Texture(texture) => format!(
            "{}x{}x{} mips={} format={} samples={} layout={} flags={:#x}",
            texture.width,
            texture.height,
            texture.depth_or_array_size,
            texture.mip_levels,
            texture.format,
            texture.sample_count,
            texture.layout,
            desc.flags
        ),
        md::ResourceKind::Buffer { size } => format!("{size} bytes"),
    };
    for request in requests {
        if request.protected
            || request.desc.is_acceleration_structure_buffer()
            || request.desc.flags
                & (D3D12_RESOURCE_FLAG_VIDEO_DECODE_REFERENCE_ONLY.0
                    | D3D12_RESOURCE_FLAG_VIDEO_ENCODE_REFERENCE_ONLY.0) as u32
                != 0
        {
            continue;
        }
        if request.desc.is_buffer() {
            let size = request.desc.buffer_size().unwrap_or(0);
            if request.desc.heap.is_cpu_accessible() {
                results.insert(request.id, unsafe {
                    map_read(request.inner as *mut c_void, size)?
                });
                continue;
            }
            if size == 0 {
                results.insert(request.id, Vec::new());
                continue;
            }
            if !boost_readback_residency(guard, request, describe(&request.desc), &mut residency) {
                skipped.insert(request.id);
                continue;
            }
            let readback = match create_buffer(
                &device,
                md::HeapType::Readback,
                size,
                D3D12_RESOURCE_STATE_COPY_DEST,
            ) {
                Ok(readback) => readback,
                Err(error) => {
                    guard.records.push(md::Record::Warning(format!(
                        "resource #{} ({}) was captured without content: {error}",
                        request.id,
                        describe(&request.desc)
                    )));
                    skipped.insert(request.id);
                    continue;
                }
            };
            pending.push(PendingReadback::Buffer {
                id: request.id,
                readback,
                size,
            });
            needs_list = true;
        } else if request.desc.sample_count() > 1 {
            if !boost_readback_residency(guard, request, describe(&request.desc), &mut residency) {
                skipped.insert(request.id);
                continue;
            }
            let prepared = (|| -> Result<PendingReadback, String> {
                let plan = multisample::plan(&request.desc)?;
                let total = plan.layout.total_bytes;
                let temp = multisample::create_shader_readable_temp(&device, &request.desc)?;
                let source_raw = match &temp {
                    Some(resource) => Interface::as_raw(resource),
                    None => request.inner as *mut c_void,
                };
                let srvs = multisample::create_extract_srvs(&device, source_raw, &plan)?;
                let output = multisample::create_uav_buffer(&device, total)?;
                let readback = create_buffer(
                    &device,
                    md::HeapType::Readback,
                    total,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                )?;
                Ok(PendingReadback::Msaa {
                    id: request.id,
                    readback,
                    output,
                    temp,
                    srvs,
                    plan,
                })
            })();
            match prepared {
                Ok(prepared) => {
                    pending.push(prepared);
                    needs_list = true;
                }
                Err(error) => {
                    guard.records.push(md::Record::Warning(format!(
                        "resource #{} ({}) was captured without content: {error}",
                        request.id,
                        describe(&request.desc)
                    )));
                    skipped.insert(request.id);
                    continue;
                }
            }
        } else {
            let (layouts, total) = match texture_layouts(&device, &request.desc) {
                Ok(layout) => layout,
                Err(error) => {
                    guard.records.push(md::Record::Warning(format!(
                        "resource #{} ({}) was captured without content: {error}",
                        request.id,
                        describe(&request.desc)
                    )));
                    skipped.insert(request.id);
                    continue;
                }
            };
            if !boost_readback_residency(guard, request, describe(&request.desc), &mut residency) {
                skipped.insert(request.id);
                continue;
            }

            let readback = match create_buffer(
                &device,
                md::HeapType::Readback,
                total,
                D3D12_RESOURCE_STATE_COPY_DEST,
            ) {
                Ok(readback) => readback,
                Err(error) => {
                    guard.records.push(md::Record::Warning(format!(
                        "resource #{} ({}) was captured without content: {error}",
                        request.id,
                        describe(&request.desc)
                    )));
                    skipped.insert(request.id);
                    continue;
                }
            };
            pending.push(PendingReadback::Texture {
                id: request.id,
                readback,
                layouts,
                total,
            });
            needs_list = true;
        }
    }
    if !needs_list {
        evict_pageables(&residency);
        return Ok((results, None));
    }
    let allocator: ID3D12CommandAllocator = unsafe { device.CreateCommandAllocator(list_type) }
        .map_err(|error| format!("CreateCommandAllocator for readback failed: {error}"))?;
    let list: ID3D12GraphicsCommandList =
        unsafe { device.CreateCommandList(0, list_type, &allocator, None::<&ID3D12PipelineState>) }
            .map_err(|error| format!("CreateCommandList for readback failed: {error}"))?;
    let list_raw = Interface::as_raw(&list);
    let multisampler = &mut guard
        .internal
        .get_mut(&device_inner)
        .ok_or_else(|| "internal capture state is missing".to_owned())?
        .multisampler;
    let enhanced = list.cast::<ID3D12GraphicsCommandList7>().ok();
    let mut pending_cursor = 0usize;
    let mut trace: Vec<String> = Vec::new();
    for request in requests {
        if request.protected
            || request.desc.is_acceleration_structure_buffer()
            || request.desc.flags
                & (D3D12_RESOURCE_FLAG_VIDEO_DECODE_REFERENCE_ONLY.0
                    | D3D12_RESOURCE_FLAG_VIDEO_ENCODE_REFERENCE_ONLY.0) as u32
                != 0
            || skipped.contains(&request.id)
        {
            continue;
        }
        if request.desc.is_buffer() {
            if request.desc.heap.is_cpu_accessible() || request.desc.buffer_size().unwrap_or(0) == 0
            {
                continue;
            }
            let PendingReadback::Buffer { readback, size, .. } = &pending[pending_cursor] else {
                unreachable!()
            };
            let readback_raw = Interface::as_raw(readback);
            pending_cursor += 1;
            let state = request
                .states
                .first()
                .copied()
                .unwrap_or(request.desc.initial_state);
            trace.push(format!(
                "buffer #{} size={} state={:#x}",
                request.id, size, state
            ));
            let request_raw = request.inner as *mut c_void;
            if state != D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32 {
                let barrier = transition_barrier(
                    request_raw,
                    0,
                    state,
                    D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32,
                );
                unsafe { list_barrier(list_raw, &barrier) };
            }
            unsafe {
                list_copy_buffer(list_raw, readback_raw, 0, request_raw, 0, *size);
            }
            if state != D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32 {
                let barrier = transition_barrier(
                    request_raw,
                    0,
                    D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32,
                    state,
                );
                unsafe { list_barrier(list_raw, &barrier) };
            }
        } else if request.desc.sample_count() > 1 {
            let PendingReadback::Msaa {
                readback,
                output,
                temp,
                srvs,
                plan,
                ..
            } = &pending[pending_cursor]
            else {
                unreachable!()
            };
            pending_cursor += 1;
            let original_raw = request.inner as *mut c_void;
            if let Some(temp_resource) = temp.as_ref() {
                let copy_state = D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32;
                let copy_layout = 7u32;
                record_request_access(
                    list_raw,
                    enhanced.as_ref(),
                    request,
                    original_raw,
                    copy_state,
                    copy_layout,
                )?;
                let temp_raw = Interface::as_raw(temp_resource);
                let to_dest = transition_barrier(
                    temp_raw,
                    ALL_SUBRESOURCES,
                    D3D12_RESOURCE_STATE_COMMON.0 as u32,
                    D3D12_RESOURCE_STATE_COPY_DEST.0 as u32,
                );
                unsafe { list_barrier(list_raw, &to_dest) };
                multisample::record_full_subresource_copy(
                    &list,
                    original_raw,
                    temp_resource,
                    &request.desc,
                );
                record_request_restore(
                    list_raw,
                    enhanced.as_ref(),
                    request,
                    original_raw,
                    copy_state,
                    copy_layout,
                )?;
                let to_shader = transition_barrier(
                    temp_raw,
                    ALL_SUBRESOURCES,
                    D3D12_RESOURCE_STATE_COPY_DEST.0 as u32,
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0 as u32,
                );
                unsafe { list_barrier(list_raw, &to_shader) };
            } else {
                let read_state = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0 as u32;
                let read_layout = 6u32;
                record_request_access(
                    list_raw,
                    enhanced.as_ref(),
                    request,
                    original_raw,
                    read_state,
                    read_layout,
                )?;
            }
            let output_raw = Interface::as_raw(output);
            let output_va = unsafe {
                ManuallyDrop::new(ID3D12Resource::from_raw(output_raw)).GetGPUVirtualAddress()
            };
            let to_uav = transition_barrier(
                output_raw,
                0,
                D3D12_RESOURCE_STATE_COMMON.0 as u32,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS.0 as u32,
            );
            unsafe { list_barrier(list_raw, &to_uav) };
            multisampler.record_extract(&device, &list, plan, srvs, output_va)?;
            let barrier = multisample::uav_barrier(output_raw);
            unsafe { list_barrier(list_raw, &barrier) };
            let to_copy = transition_barrier(
                output_raw,
                0,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS.0 as u32,
                D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32,
            );
            unsafe { list_barrier(list_raw, &to_copy) };
            let size = plan.layout.total_bytes;
            unsafe {
                list_copy_buffer(
                    list_raw,
                    Interface::as_raw(readback),
                    0,
                    output_raw,
                    0,
                    size,
                );
            }
            if temp.is_none() {
                let read_state = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0 as u32;
                let read_layout = 6u32;
                record_request_restore(
                    list_raw,
                    enhanced.as_ref(),
                    request,
                    original_raw,
                    read_state,
                    read_layout,
                )?;
            }
        } else {
            let PendingReadback::Texture {
                readback, layouts, ..
            } = &pending[pending_cursor]
            else {
                unreachable!()
            };
            pending_cursor += 1;
            let readback_raw = Interface::as_raw(readback);
            let request_raw = request.inner as *mut c_void;
            trace.push(format!(
                "texture #{} states={:?} layouts={:?} desc={}",
                request.id,
                request.states,
                request.layouts,
                describe(&request.desc)
            ));
            for (index, layout) in layouts.iter().enumerate() {
                let state = request
                    .states
                    .get(index)
                    .copied()
                    .unwrap_or(request.desc.initial_state);
                let enhanced_layout = request.layouts.get(index).copied().flatten();
                let copy_source_layout = matches!(enhanced_layout, Some(7 | 22 | 28));
                if let Some(enhanced_layout) = enhanced_layout {
                    if !copy_source_layout {
                        let Some(enhanced) = enhanced.as_ref() else {
                            return Err(
                                "capture device does not expose ID3D12GraphicsCommandList7 for enhanced barrier reads"
                                    .to_owned(),
                            );
                        };
                        let (sync_before, access_before) = layout_sync_access(enhanced_layout);
                        let (sync_after, access_after) = layout_sync_access(7);
                        unsafe {
                            list_enhanced_texture_barrier(
                                enhanced,
                                request_raw,
                                index as u32,
                                enhanced_layout,
                                7,
                                sync_before,
                                sync_after,
                                access_before,
                                access_after,
                            )
                        };
                    }
                } else if state != D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32 {
                    let barrier = transition_barrier(
                        request_raw,
                        index as u32,
                        state,
                        D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32,
                    );
                    unsafe { list_barrier(list_raw, &barrier) };
                }
                let destination =
                    placed_location(readback_raw, layout.offset, layout.footprint.Footprint);
                let source = subresource_location(request_raw, index as u32);
                unsafe { list_copy_texture(list_raw, &destination, &source) };
                if let Some(enhanced_layout) = enhanced_layout {
                    if !copy_source_layout {
                        let Some(enhanced) = enhanced.as_ref() else {
                            return Err(
                                "capture device does not expose ID3D12GraphicsCommandList7 for enhanced barrier reads"
                                    .to_owned(),
                            );
                        };
                        let (sync_before, access_before) = layout_sync_access(7);
                        let (sync_after, access_after) = layout_sync_access(enhanced_layout);
                        unsafe {
                            list_enhanced_texture_barrier(
                                enhanced,
                                request_raw,
                                index as u32,
                                7,
                                enhanced_layout,
                                sync_before,
                                sync_after,
                                access_before,
                                access_after,
                            )
                        };
                    }
                } else if state != D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32 {
                    let barrier = transition_barrier(
                        request_raw,
                        index as u32,
                        D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32,
                        state,
                    );
                    unsafe { list_barrier(list_raw, &barrier) };
                }
            }
        }
    }
    if let Err(error) = unsafe { list.Close() } {
        let diagnostics = drain_d3d12_diagnostics(guard, None, None);
        let mut detail = diagnostics
            .iter()
            .rev()
            .take(8)
            .map(|message| format!("[{}] {}", message.id, message.message))
            .collect::<Vec<_>>()
            .join("; ");
        if detail.is_empty() {
            let inner = guard.device_inner as *mut c_void;
            let raw = if inner.is_null() {
                None
            } else {
                unsafe { raw_query_interface_object(inner, &ID3D12InfoQueue::IID) }
            };
            match raw {
                Some(raw) => {
                    let queue = unsafe { ID3D12InfoQueue::from_raw(raw) };
                    let count = unsafe { queue.GetNumStoredMessages() };
                    let mut list = Vec::new();
                    for index in 0..count {
                        let mut length = 0usize;
                        let _ = unsafe { queue.GetMessage(index, None, &mut length) };
                        if length == 0 {
                            continue;
                        }
                        let mut buffer = vec![0u64; length.div_ceil(8)];
                        let pointer = buffer.as_mut_ptr().cast::<D3D12_MESSAGE>();
                        if unsafe { queue.GetMessage(index, Some(pointer), &mut length) }.is_err() {
                            continue;
                        }
                        let message = unsafe { &*pointer };
                        if message.pDescription.is_null() || message.DescriptionByteLength == 0 {
                            continue;
                        }
                        let bytes = unsafe {
                            std::slice::from_raw_parts(
                                message.pDescription,
                                message.DescriptionByteLength,
                            )
                        };
                        let end = bytes
                            .iter()
                            .position(|byte| *byte == 0)
                            .unwrap_or(bytes.len());
                        list.push(format!(
                            "[{}] {}",
                            message.ID.0,
                            String::from_utf8_lossy(&bytes[..end])
                        ));
                    }
                    detail = format!(
                        "messages={count} {}",
                        list.into_iter()
                            .rev()
                            .take(8)
                            .collect::<Vec<_>>()
                            .join("; ")
                    );
                }
                None => detail = "no info queue".to_owned(),
            }
        }
        return Err(format!(
            "Close readback list failed: {error}: {detail}: ops {}",
            trace.join(" | ")
        ));
    }
    Ok((
        results,
        Some(StartReadbackBatch {
            _allocator: allocator,
            list,
            items: pending,
            residency,
        }),
    ))
}

impl StartReadbackBatch {
    fn list_raw(&self) -> *mut c_void {
        Interface::as_raw(&self.list)
    }

    fn resolve(mut self) -> Result<BTreeMap<u32, Vec<u8>>, String> {
        let mut results = BTreeMap::new();
        let items = std::mem::take(&mut self.items);
        for item in items {
            match item {
                PendingReadback::Buffer { id, readback, size } => {
                    let data = unsafe { map_read(Interface::as_raw(&readback), size)? };
                    results.insert(id, data);
                }
                PendingReadback::Texture {
                    id,
                    readback,
                    layouts,
                    total,
                } => {
                    let mapped = unsafe { map_read(Interface::as_raw(&readback), total)? };
                    let data = pack_canonical(&mapped, &layouts)?;
                    results.insert(id, data);
                }
                PendingReadback::Msaa {
                    id, readback, plan, ..
                } => {
                    let data =
                        unsafe { map_read(Interface::as_raw(&readback), plan.layout.total_bytes)? };
                    results.insert(id, data);
                }
            }
        }
        drop(self);
        Ok(results)
    }
}

fn read_upload_range(
    guard: &mut State,
    device: &ID3D12Device,
    device_inner: usize,
    inner: usize,
    offset: u64,
    size: u64,
) -> Result<Vec<u8>, String> {
    let readback = create_buffer(
        device,
        md::HeapType::Readback,
        size,
        D3D12_RESOURCE_STATE_COPY_DEST,
    )?;
    let readback_raw = Interface::as_raw(&readback);
    let internal = guard
        .internal
        .get_mut(&device_inner)
        .ok_or_else(|| "internal capture state is missing".to_owned())?;
    {
        let Internal {
            allocator,
            list,
            queue,
            ..
        } = &mut *internal;
        let list_raw = Interface::as_raw(&*list);
        unsafe { allocator.Reset() }.map_err(|error| format!("Reset allocator failed: {error}"))?;
        unsafe { list.Reset(&*allocator, None::<&ID3D12PipelineState>) }
            .map_err(|error| format!("Reset list failed: {error}"))?;
        unsafe {
            list_copy_buffer(
                list_raw,
                readback_raw,
                0,
                inner as *mut c_void,
                offset,
                size,
            );
        }
        unsafe { list.Close() }.map_err(|error| format!("Close readback list failed: {error}"))?;
        let queue_raw = Interface::as_raw(&*queue);
        unsafe { execute_queue(queue_raw, &[list_raw]) };
    }
    wait_internal_idle(internal)?;
    unsafe { map_read(readback_raw, size) }
}

fn read_live_device(
    guard: &mut State,
    device_inner: usize,
    requests: &[ReadRequest],
) -> Result<BTreeMap<u32, Vec<u8>>, String> {
    let (mut results, batch) = prepare_readbacks(
        guard,
        device_inner,
        D3D12_COMMAND_LIST_TYPE_DIRECT,
        requests,
    )?;
    if let Some(batch) = batch {
        let list_raw = batch.list_raw();
        let queue_raw = {
            let internal = guard
                .internal
                .get(&device_inner)
                .ok_or_else(|| "internal capture state is missing".to_owned())?;
            Interface::as_raw(&internal.queue)
        };
        unsafe { execute_queue(queue_raw, &[list_raw]) };
        {
            let internal = guard
                .internal
                .get_mut(&device_inner)
                .ok_or_else(|| "internal capture state is missing".to_owned())?;
            wait_internal_idle(internal)?;
        }
        results.extend(batch.resolve()?);
    }
    Ok(results)
}

unsafe fn map_read(resource: *mut c_void, size: u64) -> Result<Vec<u8>, String> {
    let resource = unsafe { ManuallyDrop::new(ID3D12Resource::from_raw(resource)) };
    let length = usize::try_from(size)
        .map_err(|_| format!("resource size {size} does not fit this host"))?;
    let range = D3D12_RANGE {
        Begin: 0,
        End: length,
    };
    let empty = D3D12_RANGE { Begin: 0, End: 0 };
    let mut pointer: *mut c_void = std::ptr::null_mut();
    let mut data = vec![0u8; length];
    unsafe {
        resource
            .Map(0, Some(&range), Some(&mut pointer))
            .map_err(|error| format!("Map read failed: {error}"))?;
        if length != 0 {
            std::ptr::copy_nonoverlapping(pointer.cast::<u8>(), data.as_mut_ptr(), length);
        }
        resource.Unmap(0, Some(&empty));
    }
    Ok(data)
}

fn create_buffer(
    device: &ID3D12Device,
    heap: md::HeapType,
    size: u64,
    initial_state: D3D12_RESOURCE_STATES,
) -> Result<ID3D12Resource, String> {
    let properties = D3D12_HEAP_PROPERTIES {
        Type: crate::engine::translate::resource::heap_to_windows(heap),
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
        MemoryPoolPreference: D3D12_MEMORY_POOL_UNKNOWN,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: size.max(1),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_NONE,
    };
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        device
            .CreateCommittedResource(
                &properties,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                initial_state,
                None,
                &mut resource,
            )
            .map_err(|error| format!("CreateCommittedResource failed: {error}"))?;
    }
    resource.ok_or_else(|| "CreateCommittedResource returned no resource".to_owned())
}

macro_rules! define_slot_functions {
    ($($forward:ident => $blocked:ident => $slot:literal),* $(,)?) => {
        $(
            unsafe extern "system" fn $forward(
                this: *mut c_void,
                a1: usize, a2: usize, a3: usize, a4: usize, a5: usize, a6: usize,
                a7: usize, a8: usize, a9: usize, a10: usize, a11: usize, a12: usize,
            ) -> usize {
                unsafe {
                    forward_slot(
                        $slot,
                        this,
                        [a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12],
                    )
                }
            }
            unsafe extern "system" fn $blocked(
                this: *mut c_void,
                a1: usize, a2: usize, a3: usize, a4: usize, a5: usize, a6: usize,
                a7: usize, a8: usize, a9: usize, a10: usize, a11: usize, a12: usize,
            ) -> usize {
                unsafe {
                    blocked_slot(
                        $slot,
                        this,
                        [a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12],
                    )
                }
            }
        )*
        fn forwarder(slot: usize) -> usize {
            match slot {
                $($slot => $forward as *const () as usize,)*
                _ => blocked_slot_table(slot),
            }
        }
        fn blocker(slot: usize) -> usize {
            match slot {
                $($slot => $blocked as *const () as usize,)*
                _ => abort_capture("Direct3D 12 vtable slot exceeds the supported table"),
            }
        }
    };
}

fn blocked_slot_table(slot: usize) -> usize {
    abort_capture(&format!(
        "Direct3D 12 vtable slot {slot} exceeds the supported table"
    ))
}

unsafe fn forward_slot(slot: usize, this: *mut c_void, args: [usize; 12]) -> usize {
    let wrapper = unsafe { wrapper_from(this) };
    let inner = wrapper.inner;
    let original = unsafe { *(inner as *const *const usize) };
    let function = unsafe { *original.add(slot) };
    let call: unsafe extern "system" fn(
        *mut c_void,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
    ) -> usize = unsafe { std::mem::transmute(function) };
    unsafe {
        call(
            inner, args[0], args[1], args[2], args[3], args[4], args[5], args[6], args[7], args[8],
            args[9], args[10], args[11],
        )
    }
}

unsafe fn blocked_slot(slot: usize, this: *mut c_void, args: [usize; 12]) -> usize {
    let wrapper = unsafe { wrapper_from(this) };
    if state().finished {
        return unsafe { forward_slot(slot, this, args) };
    }
    abort_capture(&format!(
        "the captured program called an unsupported Direct3D 12 {} method (vtable slot {slot}), so this capture cannot record it",
        wrapper.kind.name()
    ))
}

define_slot_functions! {
    forward_0 => blocked_0 => 0, forward_1 => blocked_1 => 1, forward_2 => blocked_2 => 2, forward_3 => blocked_3 => 3,
    forward_4 => blocked_4 => 4, forward_5 => blocked_5 => 5, forward_6 => blocked_6 => 6, forward_7 => blocked_7 => 7,
    forward_8 => blocked_8 => 8, forward_9 => blocked_9 => 9, forward_10 => blocked_10 => 10, forward_11 => blocked_11 => 11,
    forward_12 => blocked_12 => 12, forward_13 => blocked_13 => 13, forward_14 => blocked_14 => 14, forward_15 => blocked_15 => 15,
    forward_16 => blocked_16 => 16, forward_17 => blocked_17 => 17, forward_18 => blocked_18 => 18, forward_19 => blocked_19 => 19,
    forward_20 => blocked_20 => 20, forward_21 => blocked_21 => 21, forward_22 => blocked_22 => 22, forward_23 => blocked_23 => 23,
    forward_24 => blocked_24 => 24, forward_25 => blocked_25 => 25, forward_26 => blocked_26 => 26, forward_27 => blocked_27 => 27,
    forward_28 => blocked_28 => 28, forward_29 => blocked_29 => 29, forward_30 => blocked_30 => 30, forward_31 => blocked_31 => 31,
    forward_32 => blocked_32 => 32, forward_33 => blocked_33 => 33, forward_34 => blocked_34 => 34, forward_35 => blocked_35 => 35,
    forward_36 => blocked_36 => 36, forward_37 => blocked_37 => 37, forward_38 => blocked_38 => 38, forward_39 => blocked_39 => 39,
    forward_40 => blocked_40 => 40, forward_41 => blocked_41 => 41, forward_42 => blocked_42 => 42, forward_43 => blocked_43 => 43,
    forward_44 => blocked_44 => 44, forward_45 => blocked_45 => 45, forward_46 => blocked_46 => 46, forward_47 => blocked_47 => 47,
    forward_48 => blocked_48 => 48, forward_49 => blocked_49 => 49, forward_50 => blocked_50 => 50, forward_51 => blocked_51 => 51,
    forward_52 => blocked_52 => 52, forward_53 => blocked_53 => 53, forward_54 => blocked_54 => 54, forward_55 => blocked_55 => 55,
    forward_56 => blocked_56 => 56, forward_57 => blocked_57 => 57, forward_58 => blocked_58 => 58, forward_59 => blocked_59 => 59,
    forward_60 => blocked_60 => 60, forward_61 => blocked_61 => 61, forward_62 => blocked_62 => 62, forward_63 => blocked_63 => 63,
    forward_64 => blocked_64 => 64, forward_65 => blocked_65 => 65, forward_66 => blocked_66 => 66, forward_67 => blocked_67 => 67,
    forward_68 => blocked_68 => 68, forward_69 => blocked_69 => 69, forward_70 => blocked_70 => 70, forward_71 => blocked_71 => 71,
    forward_72 => blocked_72 => 72, forward_73 => blocked_73 => 73, forward_74 => blocked_74 => 74, forward_75 => blocked_75 => 75,
    forward_76 => blocked_76 => 76, forward_77 => blocked_77 => 77, forward_78 => blocked_78 => 78, forward_79 => blocked_79 => 79,
    forward_80 => blocked_80 => 80, forward_81 => blocked_81 => 81, forward_82 => blocked_82 => 82, forward_83 => blocked_83 => 83,
    forward_84 => blocked_84 => 84, forward_85 => blocked_85 => 85, forward_86 => blocked_86 => 86, forward_87 => blocked_87 => 87,
    forward_88 => blocked_88 => 88, forward_89 => blocked_89 => 89, forward_90 => blocked_90 => 90, forward_91 => blocked_91 => 91,
    forward_92 => blocked_92 => 92, forward_93 => blocked_93 => 93, forward_94 => blocked_94 => 94, forward_95 => blocked_95 => 95,
    forward_96 => blocked_96 => 96, forward_97 => blocked_97 => 97, forward_98 => blocked_98 => 98, forward_99 => blocked_99 => 99,
    forward_100 => blocked_100 => 100, forward_101 => blocked_101 => 101, forward_102 => blocked_102 => 102, forward_103 => blocked_103 => 103,
    forward_104 => blocked_104 => 104, forward_105 => blocked_105 => 105, forward_106 => blocked_106 => 106, forward_107 => blocked_107 => 107,
    forward_108 => blocked_108 => 108, forward_109 => blocked_109 => 109, forward_110 => blocked_110 => 110, forward_111 => blocked_111 => 111,
    forward_112 => blocked_112 => 112, forward_113 => blocked_113 => 113, forward_114 => blocked_114 => 114, forward_115 => blocked_115 => 115,
    forward_116 => blocked_116 => 116, forward_117 => blocked_117 => 117, forward_118 => blocked_118 => 118, forward_119 => blocked_119 => 119,
    forward_120 => blocked_120 => 120, forward_121 => blocked_121 => 121, forward_122 => blocked_122 => 122, forward_123 => blocked_123 => 123,
    forward_124 => blocked_124 => 124, forward_125 => blocked_125 => 125, forward_126 => blocked_126 => 126, forward_127 => blocked_127 => 127,
}
