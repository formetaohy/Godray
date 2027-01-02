use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::c_void;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::mem::ManuallyDrop;
use std::sync::{Mutex, OnceLock};

use godray_core::{GraphicsApi, ObjectId};
use godray_model::ContentStage;
use godray_model::capability::{CapabilityAction, CapabilityDiagnostic, CapabilityNegotiation};
use godray_model::d3d12 as md;
use godray_model::profile::{ProfileCommand, ProfileKind, ProfileSample};
use godray_shader::trace::{Invocation, TraceStage};
use windows::Win32::Foundation::{CloseHandle, HANDLE, RECT, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::{D3D_FEATURE_LEVEL, D3D_PRIMITIVE_TOPOLOGY};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{GUID, Interface, PCWSTR};

use crate::Error;
use crate::d3d12::{Capture, Frame};
mod database;
mod video;
use crate::engine::agility::{self, BuiltSessionDesc1};
use crate::engine::barrier as barrier_state;
use crate::engine::com::validate_access_stage;
use crate::engine::multisample::{self, ExtractSrvSet, MsaaPlan, Multisampler, layout_sync_access};
use crate::engine::root_signature;
use crate::engine::texture::{
    TextureTileLayout, canonical_size, compact_layouts, pack_canonical, texture_layouts,
    unpack_canonical,
};
use crate::engine::trace as d3d_trace;
use crate::engine::translate::{pipeline, resource, signature, state_object, view};
use crate::engine::{
    Comparison, ComparisonDifference, InstrumentationEvent, InstrumentationReport, OverdrawRequest,
    Profile, ProfilePhase, ReplayOptions, ReplayOutcome, ReplayReadbacks, ReplayVariantKind,
    ShaderInstrumentationReport, ValidationReport,
};

#[derive(Clone, Copy)]
struct ProfileWrite {
    before: Option<u32>,
    after: Option<u32>,
}

struct ProfileSlot {
    event: u32,
    start: u32,
    end: u32,
    frequency: u64,
}

struct ProfileCounterSlot {
    query: u32,
    kind: ProfileKind,
}

struct D3d12ProfileCounters {
    heap: ID3D12QueryHeap,
    readback: ID3D12Resource,
    queries: BTreeMap<u32, ProfileCounterSlot>,
    count: u32,
}

struct D3d12Profiler {
    heap: ID3D12QueryHeap,
    readback: ID3D12Resource,
    writes: BTreeMap<u32, ProfileWrite>,
    slots: Vec<ProfileSlot>,
    counters: Option<D3d12ProfileCounters>,
}

type BufferPatchMap = BTreeMap<ObjectId, BTreeSet<u64>>;
type BufferScanMap = BTreeMap<ObjectId, BTreeSet<(u64, u64)>>;
type HostWritePatchMap = BTreeMap<(usize, ObjectId), Vec<(u64, Vec<u8>)>>;

#[derive(Clone, Copy)]
struct DescriptorHeapRelocation {
    captured_start: u64,
    captured_increment: u32,
    count: u32,
    replay_start: u64,
    replay_increment: u32,
}

fn relocate_descriptor_handle(
    value: u64,
    heaps: &[DescriptorHeapRelocation],
    inverse: bool,
) -> Option<u64> {
    heaps.iter().find_map(|heap| {
        let (source_start, source_increment, target_start, target_increment) = if inverse {
            (
                heap.replay_start,
                heap.replay_increment,
                heap.captured_start,
                heap.captured_increment,
            )
        } else {
            (
                heap.captured_start,
                heap.captured_increment,
                heap.replay_start,
                heap.replay_increment,
            )
        };
        if source_increment == 0 || value < source_start {
            return None;
        }
        let delta = value - source_start;
        let increment = u64::from(source_increment);
        if !delta.is_multiple_of(increment) {
            return None;
        }
        let index = delta / increment;
        if index > u64::from(heap.count) {
            return None;
        }
        Some(target_start + index * u64::from(target_increment))
    })
}

#[derive(Default)]
struct Relocation {
    addresses: BTreeMap<u64, (u64, u64)>,
    inverse_addresses: BTreeMap<u64, (u64, u64)>,
    acceleration_addresses: BTreeMap<u64, u64>,
    inverse_acceleration_addresses: BTreeMap<u64, u64>,
    acceleration_scan: BTreeSet<ObjectId>,
    descriptor_heaps: Vec<DescriptorHeapRelocation>,
    identifiers: BTreeMap<[u8; 32], [u8; 32]>,
    inverse_identifiers: BTreeMap<[u8; 32], [u8; 32]>,
    buffer_patches: BTreeMap<ObjectId, Vec<u64>>,
    buffer_scan: BTreeMap<ObjectId, Vec<(u64, u64)>>,
    host_write_patches: HostWritePatchMap,
}

fn lookup_address(map: &BTreeMap<u64, (u64, u64)>, value: u64) -> Option<u64> {
    let (&base, &(size, target)) = map.range(..=value).next_back()?;
    if size == 0 {
        return (value == base).then_some(target);
    }
    let offset = value - base;
    if offset >= size {
        return None;
    }
    let target = target.checked_add(offset)?;
    Some(target)
}

impl Relocation {
    fn insert_address(&mut self, captured: u64, replay: u64, size: u64) -> Result<(), Error> {
        if let Some(&(existing_size, existing_replay)) = self.addresses.get(&captured) {
            if existing_replay != replay {
                return Err(Error::Windows(format!(
                    "Direct3D 12 replay buffer address relocation conflicts at 0x{captured:x} -> 0x{replay:x}"
                )));
            }
            let merged = existing_size.max(size);
            self.addresses.insert(captured, (merged, replay));
            self.inverse_addresses.insert(replay, (merged, captured));
            return Ok(());
        }
        if let Some(&(existing_size, existing_captured)) = self.inverse_addresses.get(&replay) {
            self.addresses.insert(captured, (size, replay));
            self.inverse_addresses.insert(
                replay,
                (existing_size.max(size), existing_captured.min(captured)),
            );
            return Ok(());
        }
        self.addresses.insert(captured, (size, replay));
        self.inverse_addresses.insert(replay, (size, captured));
        Ok(())
    }

    fn insert_identifier(&mut self, captured: &[u8], replay: &[u8]) -> Result<(), Error> {
        if captured.len() != 32 || replay.len() != 32 {
            return Err(Error::Windows(format!(
                "Direct3D 12 replay identifier has {}/{} bytes, expected 32",
                captured.len(),
                replay.len()
            )));
        }
        let captured: [u8; 32] = captured.try_into().expect("checked identifier length");
        let replay: [u8; 32] = replay.try_into().expect("checked identifier length");
        if let Some(existing) = self.identifiers.get(&captured)
            && *existing != replay
        {
            return Err(Error::Windows(
                "Direct3D 12 replay shader identifier relocation conflicts".to_owned(),
            ));
        }
        if let Some(existing) = self.inverse_identifiers.get(&replay)
            && *existing != captured
        {
            return Err(Error::Windows(
                "Direct3D 12 replay shader identifier inverse relocation conflicts".to_owned(),
            ));
        }
        self.identifiers.insert(captured, replay);
        self.inverse_identifiers.insert(replay, captured);
        Ok(())
    }

    fn redirect_identifier(&mut self, captured: &[u8], replay: &[u8]) -> Result<(), Error> {
        if captured.len() != 32 || replay.len() != 32 {
            return Err(Error::Windows(format!(
                "Direct3D 12 replay identifier has {}/{} bytes, expected 32",
                captured.len(),
                replay.len()
            )));
        }
        let captured: [u8; 32] = captured.try_into().expect("checked identifier length");
        let replay: [u8; 32] = replay.try_into().expect("checked identifier length");
        if let Some(previous) = self.identifiers.insert(captured, replay)
            && previous != replay
            && self.inverse_identifiers.get(&previous) == Some(&captured)
        {
            self.inverse_identifiers.remove(&previous);
        }
        self.inverse_identifiers.insert(replay, captured);
        Ok(())
    }

    fn rewrite_identifiers(
        data: &mut [u8],
        base_offset: u64,
        identifiers: &BTreeMap<[u8; 32], [u8; 32]>,
    ) {
        if identifiers.is_empty() || data.len() < 32 {
            return;
        }
        let alignment = ((8 - (base_offset % 8)) % 8) as usize;
        let mut offset = alignment;
        while offset + 32 <= data.len() {
            let key: [u8; 32] = data[offset..offset + 32]
                .try_into()
                .expect("thirty-two byte identifier slice");
            if let Some(target) = identifiers.get(&key) {
                data[offset..offset + 32].copy_from_slice(target);
            }
            offset += 8;
        }
    }

    fn patch_address_at(
        data: &mut [u8],
        base_offset: u64,
        position: u64,
        addresses: &BTreeMap<u64, (u64, u64)>,
    ) {
        let Some(relative) = position
            .checked_sub(base_offset)
            .and_then(|value| usize::try_from(value).ok())
        else {
            return;
        };
        let Some(end) = relative.checked_add(8) else {
            return;
        };
        let Some(slice) = data.get(relative..end) else {
            return;
        };
        let value = u64::from_le_bytes(slice.try_into().expect("eight byte address slice"));
        if let Some(target) = lookup_address(addresses, value) {
            data[relative..end].copy_from_slice(&target.to_le_bytes());
        }
    }

    fn scan_addresses(
        data: &mut [u8],
        base_offset: u64,
        ranges: &[(u64, u64)],
        skipped: Option<&[u64]>,
        addresses: &BTreeMap<u64, (u64, u64)>,
        heaps: &[DescriptorHeapRelocation],
        inverse: bool,
    ) {
        if (addresses.is_empty() && heaps.is_empty()) || data.len() < 8 {
            return;
        }
        let data_end = base_offset.saturating_add(data.len() as u64);
        for &(start, end) in ranges {
            let start = start.max(base_offset);
            let end = end.min(data_end);
            let mut absolute = start.div_ceil(8).saturating_mul(8);
            while absolute.saturating_add(8) <= end {
                let skip =
                    skipped.is_some_and(|positions| positions.binary_search(&absolute).is_ok());
                if !skip {
                    let relative = usize::try_from(absolute - base_offset).expect("window offset");
                    let value = u64::from_le_bytes(
                        data[relative..relative + 8]
                            .try_into()
                            .expect("eight byte address slice"),
                    );
                    let target = lookup_address(addresses, value)
                        .or_else(|| relocate_descriptor_handle(value, heaps, inverse));
                    if let Some(target) = target {
                        data[relative..relative + 8].copy_from_slice(&target.to_le_bytes());
                    }
                }
                absolute = absolute.saturating_add(8);
            }
        }
    }

    fn rewrite_acceleration_addresses(
        &self,
        resource: ObjectId,
        data: &mut [u8],
        base_offset: u64,
        inverse: bool,
    ) {
        if !self.acceleration_scan.contains(&resource) || data.len() < 8 {
            return;
        }
        let addresses = if inverse {
            &self.inverse_acceleration_addresses
        } else {
            &self.acceleration_addresses
        };
        if addresses.is_empty() {
            return;
        }
        let alignment = ((8 - (base_offset % 8)) % 8) as usize;
        let mut offset = alignment;
        while offset + 8 <= data.len() {
            let value = u64::from_le_bytes(
                data[offset..offset + 8]
                    .try_into()
                    .expect("eight byte acceleration address slice"),
            );
            if let Some(&target) = addresses.get(&value) {
                data[offset..offset + 8].copy_from_slice(&target.to_le_bytes());
            }
            offset += 8;
        }
    }

    fn patch_buffer(&self, resource: ObjectId, data: &mut [u8], inverse: bool) {
        let (addresses, identifiers) = if inverse {
            (&self.inverse_addresses, &self.inverse_identifiers)
        } else {
            (&self.addresses, &self.identifiers)
        };
        Self::rewrite_identifiers(data, 0, identifiers);
        self.rewrite_acceleration_addresses(resource, data, 0, inverse);
        let positions = self.buffer_patches.get(&resource).map(Vec::as_slice);
        if let Some(positions) = positions {
            for &position in positions {
                Self::patch_address_at(data, 0, position, addresses);
            }
        }
        if let Some(ranges) = self.buffer_scan.get(&resource) {
            Self::scan_addresses(
                data,
                0,
                ranges,
                positions,
                addresses,
                &self.descriptor_heaps,
                inverse,
            );
        }
    }

    fn patch_host_write(
        &self,
        resource: ObjectId,
        base_offset: u64,
        data: &mut [u8],
    ) -> Result<(), Error> {
        Self::rewrite_identifiers(data, base_offset, &self.identifiers);
        self.rewrite_acceleration_addresses(resource, data, base_offset, false);
        let data_end = base_offset
            .checked_add(data.len() as u64)
            .ok_or_else(|| Error::Windows("Direct3D 12 host write range overflows".to_owned()))?;
        let positions = self.buffer_patches.get(&resource).map(Vec::as_slice);
        if let Some(positions) = positions {
            for &position in positions {
                let end = position.checked_add(8).ok_or_else(|| {
                    Error::Windows(format!(
                        "Direct3D 12 relocated address at offset {position} of buffer #{} overflows",
                        resource.raw()
                    ))
                })?;
                if end <= base_offset || position >= data_end {
                    continue;
                }
                if position < base_offset || end > data_end {
                    continue;
                }
                Self::patch_address_at(data, base_offset, position, &self.addresses);
            }
        }
        if let Some(ranges) = self.buffer_scan.get(&resource) {
            let clipped: Vec<(u64, u64)> = ranges
                .iter()
                .filter_map(|&(start, end)| {
                    let start = start.max(base_offset);
                    let end = end.min(data_end);
                    (start < end).then_some((start, end))
                })
                .collect();
            Self::scan_addresses(
                data,
                base_offset,
                &clipped,
                positions,
                &self.addresses,
                &self.descriptor_heaps,
                false,
            );
        }
        Ok(())
    }

    fn program_identifier(
        &self,
        identifier: &md::ProgramIdentifier,
    ) -> Result<D3D12_PROGRAM_IDENTIFIER, Error> {
        let mut captured = Vec::with_capacity(32);
        for word in identifier.opaque_data {
            captured.extend_from_slice(&word.to_le_bytes());
        }
        let key: [u8; 32] = captured
            .as_slice()
            .try_into()
            .expect("program identifier is thirty-two bytes");
        let mapped = self.identifiers.get(&key).ok_or_else(|| {
            Error::Windows(
                "Direct3D 12 SetProgram used a program identifier that was not recorded by capture"
                    .to_owned(),
            )
        })?;
        let mut opaque_data = [0u64; 4];
        for (index, word) in opaque_data.iter_mut().enumerate() {
            *word = u64::from_le_bytes(
                mapped[index * 8..(index + 1) * 8]
                    .try_into()
                    .expect("program identifier word"),
            );
        }
        Ok(D3D12_PROGRAM_IDENTIFIER {
            OpaqueData: opaque_data,
        })
    }
}

struct Event(HANDLE);

impl Event {
    fn new() -> Result<Self, Error> {
        let handle = unsafe { CreateEventW(None, false, false, None) }
            .map_err(|error| Error::Windows(format!("CreateEventW failed: {error}")))?;
        Ok(Self(handle))
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn device_removed_reason(device: &ID3D12Device) -> Option<String> {
    let error = unsafe { device.GetDeviceRemovedReason() }.err()?;
    let code = error.code().0 as u32;
    let name = match code {
        0x887A0005 => "DXGI_ERROR_DEVICE_REMOVED",
        0x887A0006 => "DXGI_ERROR_DEVICE_HUNG",
        0x887A0007 => "DXGI_ERROR_DEVICE_RESET",
        0x887A0020 => "DXGI_ERROR_DRIVER_INTERNAL_ERROR",
        0x8007000E => "E_OUTOFMEMORY",
        _ => "unknown",
    };
    Some(format!("{name} (0x{code:08x})"))
}

struct Internal {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    event: Event,
    fence_value: u64,
}

impl Internal {
    fn new(device: &ID3D12Device) -> Result<Self, Error> {
        let queue: ID3D12CommandQueue = unsafe {
            device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                Priority: 0,
                Flags: D3D12_COMMAND_QUEUE_FLAG_NONE,
                NodeMask: 0,
            })
        }
        .map_err(windows_error("CreateCommandQueue"))?;
        let allocator: ID3D12CommandAllocator =
            unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }
                .map_err(windows_error("CreateCommandAllocator"))?;
        let list: ID3D12GraphicsCommandList = unsafe {
            device.CreateCommandList(
                0,
                D3D12_COMMAND_LIST_TYPE_DIRECT,
                &allocator,
                None::<&ID3D12PipelineState>,
            )
        }
        .map_err(windows_error("CreateCommandList"))?;
        unsafe { list.Close() }.map_err(windows_error("Close internal command list"))?;
        let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
            .map_err(windows_error("CreateFence"))?;
        Ok(Self {
            device: device.clone(),
            queue,
            allocator,
            list,
            fence,
            event: Event::new()?,
            fence_value: 0,
        })
    }

    fn begin(&self) -> Result<(), Error> {
        unsafe {
            self.allocator
                .Reset()
                .map_err(windows_error("Reset allocator"))?;
            self.list
                .Reset(&self.allocator, None::<&ID3D12PipelineState>)
                .map_err(windows_error("Reset list"))
        }
    }

    fn close(&self) -> Result<(), Error> {
        unsafe { self.list.Close() }.map_err(windows_error("Close internal command list"))
    }

    fn finish(&mut self) -> Result<(), Error> {
        let raw = Interface::as_raw(&self.list);
        unsafe { execute_lists(&self.queue, &[raw]) };
        self.fence_value += 1;
        let value = self.fence_value;
        unsafe {
            self.queue
                .Signal(&self.fence, value)
                .map_err(windows_error("Signal"))?;
            self.fence
                .SetEventOnCompletion(value, self.event.0)
                .map_err(windows_error("SetEventOnCompletion"))?;
        }
        if unsafe { WaitForSingleObject(self.event.0, u32::MAX) } != WAIT_OBJECT_0 {
            return Err(Error::Windows(
                "Direct3D 12 replay fence wait failed".to_owned(),
            ));
        }
        if let Some(reason) = device_removed_reason(&self.device) {
            return Err(Error::Windows(format!(
                "Direct3D 12 replay device removed during upload: {reason}"
            )));
        }
        Ok(())
    }
}

struct ReplayQueue {
    queue: ID3D12CommandQueue,
    list_type: D3D12_COMMAND_LIST_TYPE,
}

struct IdleFence {
    fence: ID3D12Fence,
    value: u64,
}

struct ReplayResource {
    resource: ID3D12Resource,
    desc: md::ResourceDesc,
    gpu_base: u64,
    states: Vec<u32>,
    layouts: Vec<Option<u32>>,
}

struct ScratchDescriptors {
    chunks: Vec<ScratchChunk>,
}

struct ScratchChunk {
    _cpu_heap: ID3D12DescriptorHeap,
    cpu_start: D3D12_CPU_DESCRIPTOR_HANDLE,
    gpu_heap: ID3D12DescriptorHeap,
    gpu_cpu_start: D3D12_CPU_DESCRIPTOR_HANDLE,
    gpu_start: D3D12_GPU_DESCRIPTOR_HANDLE,
    increment: u32,
    next: u32,
}

const SCRATCH_DESCRIPTOR_CHUNK: u32 = 64;

impl ScratchChunk {
    fn create(device: &ID3D12Device) -> Result<Self, Error> {
        let heap = |flags| {
            let heap: ID3D12DescriptorHeap = unsafe {
                device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: SCRATCH_DESCRIPTOR_CHUNK,
                    Flags: flags,
                    NodeMask: 0,
                })
            }
            .map_err(windows_error("CreateDescriptorHeap"))?;
            Ok::<_, Error>(heap)
        };
        let cpu_heap = heap(D3D12_DESCRIPTOR_HEAP_FLAG_NONE)?;
        let gpu_heap = heap(D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE)?;
        let increment = unsafe {
            device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
        };
        Ok(Self {
            cpu_start: unsafe { cpu_heap.GetCPUDescriptorHandleForHeapStart() },
            gpu_cpu_start: unsafe { gpu_heap.GetCPUDescriptorHandleForHeapStart() },
            gpu_start: unsafe { gpu_heap.GetGPUDescriptorHandleForHeapStart() },
            increment,
            next: 0,
            _cpu_heap: cpu_heap,
            gpu_heap,
        })
    }
}

impl ScratchDescriptors {
    fn create() -> Self {
        Self { chunks: Vec::new() }
    }

    fn next_chunk_slot(
        &mut self,
        device: &ID3D12Device,
    ) -> Result<
        (
            ID3D12DescriptorHeap,
            D3D12_CPU_DESCRIPTOR_HANDLE,
            D3D12_GPU_DESCRIPTOR_HANDLE,
            D3D12_CPU_DESCRIPTOR_HANDLE,
        ),
        Error,
    > {
        if self
            .chunks
            .last()
            .is_none_or(|chunk| chunk.next >= SCRATCH_DESCRIPTOR_CHUNK)
        {
            self.chunks.push(ScratchChunk::create(device)?);
        }
        let chunk = self.chunks.last_mut().expect("scratch chunk exists");
        let index = chunk.next;
        chunk.next += 1;
        let offset_cpu = index as usize * chunk.increment as usize;
        let offset_gpu = u64::from(index) * u64::from(chunk.increment);
        Ok((
            chunk.gpu_heap.clone(),
            D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: chunk.gpu_cpu_start.ptr + offset_cpu,
            },
            D3D12_GPU_DESCRIPTOR_HANDLE {
                ptr: chunk.gpu_start.ptr + offset_gpu,
            },
            D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: chunk.cpu_start.ptr + offset_cpu,
            },
        ))
    }
}

struct ReplayHeap {
    heap: ID3D12DescriptorHeap,
    desc: md::DescriptorHeapDesc,
    cpu_start: D3D12_CPU_DESCRIPTOR_HANDLE,
    gpu_start: D3D12_GPU_DESCRIPTOR_HANDLE,
    increment: u32,
}

#[derive(Clone)]
enum RootArgument {
    Table {
        parameter: u32,
        handle: D3D12_GPU_DESCRIPTOR_HANDLE,
    },
    Constant {
        parameter: u32,
        value: u32,
        offset: u32,
    },
    Constants {
        parameter: u32,
        values: Vec<u32>,
        offset: u32,
    },
    BufferView {
        parameter: u32,
        kind: md::RootBufferViewKind,
        address: u64,
    },
}

#[derive(Clone, Copy)]
enum StencilRef {
    Single(u32),
    FrontBack(u32, u32),
}

impl Default for StencilRef {
    fn default() -> Self {
        Self::Single(0)
    }
}

#[derive(Clone)]
struct RenderPassRecord {
    render_targets: Vec<md::RenderPassRenderTarget>,
    render_target_resources: Vec<Option<ObjectId>>,
    depth_stencil: Option<md::RenderPassDepthStencil>,
    depth_resource: Option<ObjectId>,
    flags: u32,
}

#[derive(Clone, Default)]
struct GraphicsState {
    pipeline: Option<ObjectId>,
    state_object: Option<ObjectId>,
    program: Option<md::SetProgram>,
    root_signature: Option<ObjectId>,
    root_arguments: Vec<RootArgument>,
    viewports: Vec<md::Viewport>,
    scissors: Vec<md::Rect>,
    topology: Option<u32>,
    recorded_topology: Option<u32>,
    render_targets: Vec<md::DescriptorRef>,
    depth_stencil: Option<md::DescriptorRef>,
    stencil_ref: StencilRef,
    in_render_pass: bool,
    active_render_pass: Option<RenderPassRecord>,
    suspended_render_pass: Option<RenderPassRecord>,
}

#[derive(Clone, Default)]
struct ComputeState {
    root_signature: Option<ObjectId>,
    root_arguments: Vec<RootArgument>,
}

#[derive(Clone)]
enum TraceBinding {
    Pipeline {
        pipeline: ID3D12PipelineState,
        compute: bool,
    },
    Raytracing {
        state_object: ID3D12StateObject,
        _keep_alive: Vec<ID3D12StateObject>,
    },
    WorkGraph {
        _state_object: ID3D12StateObject,
        _keep_alive: Vec<ID3D12StateObject>,
    },
    GenericProgram {
        program_identifier: [u64; 4],
        _keep_alive: Vec<ID3D12StateObject>,
    },
}

struct InstrumentationState {
    heap: ID3D12QueryHeap,
    readback: ID3D12Resource,
    capacity: u32,
    next: u32,
    events: Vec<(u32, &'static str, u32)>,
}

struct TraceState {
    event: u32,
    root_parameter: u32,
    root_signature: ID3D12RootSignature,
    buffer: ID3D12Resource,
    size: u64,
    binding: TraceBinding,
    address_offset: u64,
}

#[derive(Clone, Copy)]
struct TraceBatchPlacement<'a> {
    shared: &'a TraceBatchShared,
    offset: u64,
}

struct TraceBatch {
    buffer: ID3D12Resource,
    capacity: u32,
    slots: Vec<TraceBatchSlot>,
    traces: BTreeMap<u32, TraceState>,
}

struct TraceBatchShared {
    buffer: ID3D12Resource,
}

struct TraceBatchSlot {
    plan_index: usize,
    event: u32,
    tag: u32,
    width: u32,
    height: u32,
}

struct OverdrawBatchPlan {
    index: usize,
    event: u32,
    width: u32,
    height: u32,
    tag: u32,
    plan: d3d_trace::TracePlan,
}

#[derive(Clone)]
enum MirrorBinding {
    Pipeline(ID3D12PipelineState),
    GenericProgram {
        program_identifier: [u64; 4],
        _keep_alive: Vec<ID3D12StateObject>,
    },
}

struct MirrorState {
    event: u32,
    root_parameter: u32,
    root_signature: ID3D12RootSignature,
    bindings: Vec<MirrorBinding>,
    buffer: ID3D12Resource,
    upload: ID3D12Resource,
    size: u64,
    passes: Vec<md::Command>,
    pass_bytes: u64,
}

enum ReplayCommandList {
    Graphics(ID3D12GraphicsCommandList),
    Video(video::VideoList),
}

fn negotiate_replay_capabilities(
    capture: &Capture,
    device: &ID3D12Device,
) -> Result<Vec<CapabilityDiagnostic>, Error> {
    let api = GraphicsApi::Direct3D12;
    let mut negotiation = CapabilityNegotiation::new();
    if capture.debug_break.is_some() {
        let (always_break, force_nop) = captured_debug_break_flags(capture);
        if always_break || force_nop {
            let replay = replay_debug_break_support(device);
            if always_break {
                negotiation.require(
                    api,
                    "debug-break",
                    "DebugBreakAlwaysBreak",
                    CapabilityAction::ClearFeature,
                    replay.halt_supported,
                    "replay device does not support Direct3D 12 DebugBreak always-break pipeline flags captured by this frame",
                );
            }
            if force_nop {
                negotiation.require(
                    api,
                    "debug-break",
                    "DebugBreakForceNop",
                    CapabilityAction::ClearFeature,
                    replay.halt_supported
                        || replay.live_debugging_supported
                        || replay.cpu_supported,
                    "replay device does not support Direct3D 12 DebugBreak pipeline flags captured by this frame",
                );
            }
        }
    }
    if let Some(captured) = capture.depth_uav
        && captured.supported
    {
        let replay = replay_depth_uav_support(device);
        let supported = negotiation.require(
            api,
            "depth-uav",
            "UAV of depth-stencil textures",
            CapabilityAction::ClearFeature,
            replay.supported,
            "replay device does not support Direct3D 12 UAVs of depth-stencil textures captured by this frame",
        );
        if supported {
            let uses_d32s8 = capture.resources.values().any(|resource| {
                resource.resource.supports_depth_uav()
                    && matches!(
                        resource.resource.pixel_format(),
                        Some(godray_image::PixelFormat::D32SfloatS8Uint)
                    )
            });
            if uses_d32s8 {
                let captured_layout = if captured.d32s8_interleaved {
                    "interleaved"
                } else {
                    "separate"
                };
                let replay_layout = if replay.d32s8_interleaved {
                    "interleaved"
                } else {
                    "separate"
                };
                negotiation.require(
                    api,
                    "depth-uav-d32s8-layout",
                    "D32S8 depth-stencil layout",
                    CapabilityAction::ClearFeature,
                    captured.d32s8_interleaved == replay.d32s8_interleaved,
                    format!(
                        "capture used {captured_layout} D32S8 depth-stencil layout, but the replay device uses {replay_layout} layout"
                    ),
                );
            }
            for resource in capture.resources.values() {
                if !resource.resource.supports_depth_uav() {
                    continue;
                }
                let Some(format) = resource.resource.pixel_format() else {
                    continue;
                };
                let Some(formats) = depth_uav_view_formats(format, captured.d32s8_interleaved)
                else {
                    continue;
                };
                for view_format in formats {
                    let message = format!(
                        "replay device does not support Direct3D 12 depth-stencil UAV view format 0x{view_format:x} required by captured resource {}",
                        resource.id.raw()
                    );
                    negotiation.require(
                        api,
                        "depth-uav",
                        format!("view format 0x{view_format:x}"),
                        CapabilityAction::ClearFeature,
                        replay_format_supports_uav(device, view_format),
                        message,
                    );
                }
            }
        }
    }
    let usage = captured_group_shared_usage(capture);
    if !usage.is_empty() {
        let limits = replay_variable_group_shared_limits(device);
        for (kind, bytes) in usage {
            let limit = limits.limit_for_shader_kind(kind);
            negotiation.require(
                api,
                "variable-group-shared",
                format!("shader kind {kind} group shared memory"),
                CapabilityAction::ClearFeature,
                bytes <= limit,
                format!(
                    "replay device group shared memory limit {limit} is smaller than the {bytes} bytes required by a captured shader"
                ),
            );
        }
    }
    if captured_allow_clusters(capture) {
        negotiation.require(
            api,
            "raytracing2-clusters",
            "clustered geometry raytracing pipeline flags",
            CapabilityAction::ClearFeature,
            replay_raytracing2_support(device).clusters_and_ptlas_supported,
            "replay device does not support Direct3D 12 clustered geometry raytracing pipeline flags captured by this frame",
        );
    }
    if capture_uses_byte_offset_views(capture) {
        let supported = replay_byte_offset_views_support(device).supported;
        negotiation.require(
            api,
            "byte-offset-views",
            "byte-offset buffer views",
            CapabilityAction::ClearFeature,
            supported,
            "replay device does not support Direct3D 12 byte-offset buffer views captured by this frame",
        );
        if supported {
            let device15 = unsafe {
                agility::supports_interface(Interface::as_raw(device), &agility::IID_DEVICE15)
            };
            negotiation.require(
                api,
                "byte-offset-views",
                "ID3D12Device15",
                CapabilityAction::ClearFeature,
                device15,
                "replay device does not expose ID3D12Device15 for byte-offset buffer views captured by this frame",
            );
        }
    }
    if let Some(message) = negotiation.failure() {
        return Err(Error::Windows(message.to_owned()));
    }
    Ok(negotiation.into_diagnostics())
}
struct ReplayState {
    device: ID3D12Device,
    internal: Internal,
    queues: BTreeMap<ObjectId, ReplayQueue>,
    idle: BTreeMap<ObjectId, IdleFence>,
    fences: BTreeMap<ObjectId, ID3D12Fence>,
    protected_sessions: BTreeMap<ObjectId, ID3D12ProtectedResourceSession>,
    video: video::VideoState,
    resources: BTreeMap<ObjectId, ReplayResource>,
    roots: BTreeMap<ObjectId, ID3D12RootSignature>,
    pipelines: BTreeMap<ObjectId, ID3D12PipelineState>,
    patch_pipelines: BTreeSet<ObjectId>,
    state_objects: BTreeMap<ObjectId, ID3D12StateObject>,
    state_object_types: BTreeMap<ObjectId, u32>,
    bound_state_object: Option<ObjectId>,
    bound_program: Option<u8>,
    graphics: GraphicsState,
    compute: ComputeState,
    mesh: Option<MirrorState>,
    trace: Option<TraceState>,
    trace_batch: Option<TraceBatch>,
    profile: Option<D3d12Profiler>,
    instrumentation: Option<InstrumentationState>,
    relocation: Relocation,
    acceleration_prestate_applied: bool,
    restored_acceleration: BTreeSet<(ObjectId, u64)>,
    prestate: bool,
    synthetic_vertex: u64,
    synthetic_instances: u64,
    aliased: BTreeSet<ObjectId>,
    discarded: BTreeSet<ObjectId>,
    view_resources: BTreeMap<md::DescriptorRef, ObjectId>,
    needs_synthetic_tlas: bool,
    descriptor_heaps: BTreeMap<ObjectId, ReplayHeap>,
    scratch_descriptors: ScratchDescriptors,
    bound_heaps: Vec<ObjectId>,
    memory_heaps: BTreeMap<ObjectId, ID3D12Heap>,
    query_heaps: BTreeMap<ObjectId, ID3D12QueryHeap>,
    performed_queries: BTreeMap<ObjectId, BTreeSet<u32>>,
    open_queries: Vec<(ObjectId, u32, u32)>,
    command_signatures: BTreeMap<ObjectId, ID3D12CommandSignature>,
    meta_commands: BTreeMap<ObjectId, ID3D12MetaCommand>,
    shader_cache_sessions: BTreeMap<ObjectId, ID3D12ShaderCacheSession>,
    state_object_databases: BTreeMap<ObjectId, database::ReplayDatabase>,
    applied_psdb: Option<md::PsdbBinding>,
    in_flight: Vec<(ID3D12CommandAllocator, ReplayCommandList)>,
    pending_resources: BTreeSet<ObjectId>,
    keep_alive: Vec<Box<dyn Any>>,
    info_queue: Option<ID3D12InfoQueue>,
    multisampler: Option<Multisampler>,
    warnings: Vec<String>,
    capabilities: Vec<CapabilityDiagnostic>,
    state_override: godray_model::StateOverride,
    _runtime_factory: Option<agility::DeviceFactory>,
    _device_lease: Option<DeviceLease>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct IdentityKey {
    executable: String,
    name: String,
    version: u64,
    engine: String,
    engine_version: u64,
    app_id: [u8; 16],
}

impl IdentityKey {
    fn of(identity: &md::ApplicationIdentity) -> Self {
        Self {
            executable: identity.executable.clone(),
            name: identity.name.clone(),
            version: identity.version,
            engine: identity.engine.clone(),
            engine_version: identity.engine_version,
            app_id: identity.app_id,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct DeviceKey {
    runtime_version: u32,
    runtime_directory: Option<String>,
    validate: bool,
    driver_messages: Option<bool>,
    feature_level: u32,
    adapter_luid: Option<u64>,
    annotation_mode: Option<u32>,
    application_identity: Option<IdentityKey>,
}

impl DeviceKey {
    fn of(
        capture: &Capture,
        runtime: Option<&crate::engine::runtime::SelectedRuntime>,
        validate: bool,
        feature_level: u32,
    ) -> Self {
        Self {
            runtime_version: runtime.map_or(0, |runtime| runtime.sdk_version),
            runtime_directory: runtime.map(|runtime| runtime.directory.clone()),
            validate,
            driver_messages: capture.driver_messages,
            feature_level,
            adapter_luid: capture.device.as_ref().map(|device| device.adapter_luid),
            annotation_mode: capture.annotation_mode,
            application_identity: capture.application_identity.as_ref().map(IdentityKey::of),
        }
    }
}

struct SendDevice(ID3D12Device);

unsafe impl Send for SendDevice {}

struct DevicePool {
    devices: Mutex<HashMap<DeviceKey, Vec<SendDevice>>>,
}

const POOL_LIMIT_PER_KEY: usize = 8;
const POOL_KEY_LIMIT: usize = 32;

fn device_pool() -> &'static DevicePool {
    static POOL: OnceLock<DevicePool> = OnceLock::new();
    POOL.get_or_init(|| DevicePool {
        devices: Mutex::new(HashMap::new()),
    })
}

fn take_pooled_device(key: &DeviceKey) -> Option<ID3D12Device> {
    device_pool()
        .devices
        .lock()
        .expect("Direct3D 12 replay device pool lock poisoned")
        .get_mut(key)
        .and_then(Vec::pop)
        .map(|device| device.0)
}

struct DeviceLease {
    key: DeviceKey,
    device: ID3D12Device,
}

impl Drop for DeviceLease {
    fn drop(&mut self) {
        let mut pool = device_pool()
            .devices
            .lock()
            .expect("Direct3D 12 replay device pool lock poisoned");
        if pool.len() >= POOL_KEY_LIMIT && !pool.contains_key(&self.key) {
            pool.clear();
        }
        let devices = pool.entry(self.key.clone()).or_default();
        if devices.len() < POOL_LIMIT_PER_KEY {
            devices.push(SendDevice(self.device.clone()));
        }
    }
}

fn reset_default_psdb(device: &ID3D12Device) -> Result<(), Error> {
    let raw = Interface::as_raw(device);
    if !unsafe { agility::supports_interface(raw, &agility::IID_DEVICE17) } {
        return Ok(());
    }
    let result = unsafe {
        agility::set_default_precompiled_shader_cache_session(raw, std::ptr::null_mut(), 0)
    };
    if result.0 < 0 {
        return Err(Error::Windows(format!(
            "SetDefaultPrecompiledShaderCacheSession failed: 0x{:08x}",
            result.0
        )));
    }
    Ok(())
}

fn view_descriptor_resource(descriptor: &md::Descriptor) -> Option<ObjectId> {
    match descriptor {
        md::Descriptor::RenderTargetView {
            resource: Some(resource),
            ..
        }
        | md::Descriptor::DepthStencilView {
            resource: Some(resource),
            ..
        } => Some(*resource),
        _ => None,
    }
}

fn view_resources_for_frame(
    capture: &Capture,
    frame: u32,
) -> BTreeMap<md::DescriptorRef, ObjectId> {
    capture
        .descriptors_for_frame(frame)
        .into_iter()
        .filter_map(|(reference, descriptor)| {
            view_descriptor_resource(descriptor).map(|resource| (reference, resource))
        })
        .collect()
}

fn apply_render_pass_begin(
    state: &mut ReplayState,
    render_targets: &[md::RenderPassRenderTarget],
    render_target_resources: &[Option<ObjectId>],
    depth_stencil: Option<&md::RenderPassDepthStencil>,
    depth_resource: Option<ObjectId>,
) {
    for (target, resource) in render_targets.iter().zip(render_target_resources) {
        let Some(resource) = *resource else {
            continue;
        };
        match target.beginning {
            md::RenderPassBeginningAccess::Clear(_) => {
                state.discarded.remove(&resource);
            }
            md::RenderPassBeginningAccess::Discard => {
                state.discarded.insert(resource);
            }
            _ => {}
        }
    }
    if let (Some(depth), Some(resource)) = (depth_stencil, depth_resource) {
        let beginnings = [&depth.depth_beginning, &depth.stencil_beginning];
        if beginnings
            .iter()
            .any(|beginning| matches!(beginning, md::RenderPassBeginningAccess::Discard))
        {
            state.discarded.insert(resource);
        } else if beginnings
            .iter()
            .any(|beginning| matches!(beginning, md::RenderPassBeginningAccess::Clear(_)))
        {
            state.discarded.remove(&resource);
        }
    }
}

fn apply_render_pass_end(state: &mut ReplayState, pass: &RenderPassRecord) {
    for (target, resource) in pass
        .render_targets
        .iter()
        .zip(&pass.render_target_resources)
    {
        let Some(resource) = *resource else {
            continue;
        };
        match &target.ending {
            md::RenderPassEndingAccess::Discard => {
                state.discarded.insert(resource);
            }
            md::RenderPassEndingAccess::NoAccess => {}
            md::RenderPassEndingAccess::Resolve(resolve) => {
                state.discarded.remove(&resource);
                state.discarded.remove(&resolve.destination);
            }
            _ => {
                state.discarded.remove(&resource);
            }
        }
    }
    if let (Some(depth), Some(resource)) = (&pass.depth_stencil, pass.depth_resource) {
        let endings = [&depth.depth_ending, &depth.stencil_ending];
        if endings
            .iter()
            .any(|ending| matches!(ending, md::RenderPassEndingAccess::Discard))
        {
            state.discarded.insert(resource);
        } else {
            for ending in endings {
                if let md::RenderPassEndingAccess::Resolve(resolve) = ending {
                    state.discarded.remove(&resolve.destination);
                }
            }
            if endings
                .iter()
                .all(|ending| !matches!(ending, md::RenderPassEndingAccess::NoAccess))
            {
                state.discarded.remove(&resource);
            }
        }
    }
}

fn windows_error(operation: &'static str) -> impl Fn(windows::core::Error) -> Error {
    move |error| Error::Windows(format!("{operation} failed: {error}"))
}

fn query_result_bytes(query_type: u32) -> Option<u64> {
    Some(match query_type {
        0..=2 => 8,
        3 => 88,
        4..=7 => 16,
        10 => 112,
        _ => return None,
    })
}

fn performed_query_runs(
    performed: Option<&BTreeSet<u32>>,
    start_index: u32,
    query_count: u32,
    query_type: u32,
) -> Vec<(u32, u32, u64)> {
    if query_count == 0 {
        return Vec::new();
    }
    let end = start_index.saturating_add(query_count);
    let Some(performed) = performed else {
        return Vec::new();
    };
    let Some(stride) = query_result_bytes(query_type) else {
        let all = (start_index..end).all(|index| performed.contains(&index));
        return if all {
            vec![(start_index, query_count, 0)]
        } else {
            Vec::new()
        };
    };
    let mut runs = Vec::new();
    let mut index = start_index;
    while index < end {
        if !performed.contains(&index) {
            index += 1;
            continue;
        }
        let run_start = index;
        while index < end && performed.contains(&index) {
            index += 1;
        }
        runs.push((
            run_start,
            index - run_start,
            u64::from(run_start - start_index) * stride,
        ));
    }
    runs
}

fn format_supports_logic_op(device: &ID3D12Device, format: u32) -> bool {
    if format == 0 {
        return false;
    }
    let mut support: D3D12_FEATURE_DATA_FORMAT_SUPPORT = unsafe { std::mem::zeroed() };
    support.Format = DXGI_FORMAT(format as i32);
    let ok = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_FORMAT_SUPPORT,
            (&mut support as *mut D3D12_FEATURE_DATA_FORMAT_SUPPORT).cast(),
            std::mem::size_of::<D3D12_FEATURE_DATA_FORMAT_SUPPORT>() as u32,
        )
    }
    .is_ok();
    ok && (support.Support2.0 & D3D12_FORMAT_SUPPORT2_OUTPUT_MERGER_LOGIC_OP.0) != 0
}

fn render_targets_support_logic_op(
    device: &ID3D12Device,
    num_render_targets: u32,
    formats: &[u32; 8],
) -> bool {
    let count = usize::try_from(num_render_targets.min(8)).unwrap_or(0);
    count > 0
        && formats[..count]
            .iter()
            .all(|format| format_supports_logic_op(device, *format))
}

fn pipeline_supports_logic_op(device: &ID3D12Device, desc: &md::PipelineDesc) -> bool {
    match desc {
        md::PipelineDesc::Graphics(graphics) => render_targets_support_logic_op(
            device,
            graphics.num_render_targets,
            &graphics.rtv_formats,
        ),
        md::PipelineDesc::Compute(_) => false,
        md::PipelineDesc::Stream(stream) => stream.subobjects.iter().any(|subobject| {
            matches!(
                subobject,
                md::PipelineSubobject::RenderTargetFormats {
                    num_render_targets,
                    formats
                } if render_targets_support_logic_op(device, *num_render_targets, formats)
            )
        }),
    }
}

fn state_object_supports_logic_op(device: &ID3D12Device, desc: &md::StateObjectDesc) -> bool {
    desc.subobjects.iter().any(|subobject| {
        let md::StateSubobject::Graphics(graphics) = subobject else {
            return false;
        };
        matches!(
            graphics.as_ref(),
            md::PipelineSubobject::RenderTargetFormats {
                num_render_targets,
                formats
            } if render_targets_support_logic_op(device, *num_render_targets, formats)
        )
    })
}

fn standard_swizzle_supported(device: &ID3D12Device) -> bool {
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
    unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS,
            (&mut options as *mut D3D12_FEATURE_DATA_D3D12_OPTIONS).cast(),
            std::mem::size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS>() as u32,
        )
    }
    .is_ok()
        && options.StandardSwizzle64KBSupported.0 != 0
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DebugBreakFeatureData {
    halt_supported: i32,
    live_debugging_supported: i32,
    cpu_supported: i32,
}

fn replay_debug_break_support(device: &ID3D12Device) -> md::DebugBreakSupport {
    let mut data = DebugBreakFeatureData::default();
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE(74),
            (&mut data as *mut DebugBreakFeatureData).cast(),
            std::mem::size_of::<DebugBreakFeatureData>() as u32,
        )
    };
    if result.is_err() {
        return md::DebugBreakSupport::default();
    }
    md::DebugBreakSupport {
        halt_supported: data.halt_supported != 0,
        live_debugging_supported: data.live_debugging_supported != 0,
        cpu_supported: data.cpu_supported != 0,
    }
}

fn captured_debug_break_flags(capture: &Capture) -> (bool, bool) {
    fn note_pipeline(flags: u32, always_break: &mut bool, force_nop: &mut bool) {
        *always_break |= flags & md::names::PIPELINE_STATE_FLAG_DEBUG_BREAK_ALWAYS_BREAK != 0;
        *force_nop |= flags & md::names::PIPELINE_STATE_FLAG_DEBUG_BREAK_FORCE_NOP != 0;
    }
    let mut always_break = false;
    let mut force_nop = false;
    for pipeline in capture.pipelines.values() {
        match pipeline {
            md::PipelineDesc::Graphics(graphics) => {
                note_pipeline(graphics.flags, &mut always_break, &mut force_nop)
            }
            md::PipelineDesc::Compute(compute) => {
                note_pipeline(compute.flags, &mut always_break, &mut force_nop)
            }
            md::PipelineDesc::Stream(stream) => {
                for subobject in &stream.subobjects {
                    if let md::PipelineSubobject::Flags(flags) = subobject {
                        note_pipeline(*flags, &mut always_break, &mut force_nop);
                    }
                }
            }
        }
    }
    for state_object in capture.state_objects.values() {
        for subobject in &state_object.desc.subobjects {
            match subobject {
                md::StateSubobject::StateObjectConfig { flags } => {
                    always_break |=
                        flags & md::names::STATE_OBJECT_FLAG_DEBUG_BREAK_ALWAYS_BREAK != 0;
                    force_nop |= flags & md::names::STATE_OBJECT_FLAG_DEBUG_BREAK_FORCE_NOP != 0;
                }
                md::StateSubobject::Flags { flags } => {
                    note_pipeline(*flags, &mut always_break, &mut force_nop);
                }
                md::StateSubobject::Graphics(subobject) => {
                    if let md::PipelineSubobject::Flags(flags) = subobject.as_ref() {
                        note_pipeline(*flags, &mut always_break, &mut force_nop);
                    }
                }
                _ => {}
            }
        }
    }
    (always_break, force_nop)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DepthUavFeatureData {
    supported: i32,
    d32s8_interleaved: i32,
}

fn replay_depth_uav_support(device: &ID3D12Device) -> md::DepthUavSupport {
    let mut data = DepthUavFeatureData::default();
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE(81),
            (&mut data as *mut DepthUavFeatureData).cast(),
            std::mem::size_of::<DepthUavFeatureData>() as u32,
        )
    };
    if result.is_err() {
        return md::DepthUavSupport::default();
    }
    md::DepthUavSupport {
        supported: data.supported != 0,
        d32s8_interleaved: data.d32s8_interleaved != 0,
    }
}

fn depth_uav_view_formats(
    format: godray_image::PixelFormat,
    interleaved: bool,
) -> Option<Vec<u32>> {
    match format {
        godray_image::PixelFormat::D32Sfloat => Some(vec![41]),
        godray_image::PixelFormat::D16Unorm => Some(vec![56]),
        godray_image::PixelFormat::D32SfloatS8Uint => {
            Some(if interleaved { vec![17] } else { vec![21, 22] })
        }
        _ => None,
    }
}

fn replay_format_supports_uav(device: &ID3D12Device, format: u32) -> bool {
    let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT {
        Format: DXGI_FORMAT(format as i32),
        ..Default::default()
    };
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_FORMAT_SUPPORT,
            (&mut support as *mut D3D12_FEATURE_DATA_FORMAT_SUPPORT).cast(),
            std::mem::size_of::<D3D12_FEATURE_DATA_FORMAT_SUPPORT>() as u32,
        )
    };
    let required = D3D12_FORMAT_SUPPORT2_UAV_TYPED_LOAD.0 | D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE.0;
    result.is_ok() && support.Support2.0 & required == required
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VariableGroupSharedFeatureData {
    compute: u32,
    amplification: u32,
    mesh: u32,
}

fn replay_variable_group_shared_limits(device: &ID3D12Device) -> md::VariableGroupSharedLimits {
    let mut data = VariableGroupSharedFeatureData::default();
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE(72),
            (&mut data as *mut VariableGroupSharedFeatureData).cast(),
            std::mem::size_of::<VariableGroupSharedFeatureData>() as u32,
        )
    };
    if result.is_ok() {
        return md::VariableGroupSharedLimits {
            compute: data.compute,
            amplification: data.amplification,
            mesh: data.mesh,
        };
    }
    let mut preview = [0u32; 5];
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE(72),
            preview.as_mut_ptr().cast(),
            std::mem::size_of_val(&preview) as u32,
        )
    };
    if result.is_ok() {
        return md::VariableGroupSharedLimits {
            compute: preview[0],
            amplification: preview[1],
            mesh: preview[2],
        };
    }
    md::VariableGroupSharedLimits::legacy()
}

fn shader_group_shared_usage(
    bytecode: &[u8],
    library: bool,
    stage_kind: Option<u32>,
) -> Vec<(u32, u32)> {
    if library {
        let Ok(Some(library)) = godray_shader::dxil::reflect::library_reflection(
            bytecode,
            godray_shader::reflect::ShaderStage::Compute,
        ) else {
            return Vec::new();
        };
        library
            .functions
            .iter()
            .filter_map(|function| match &function.extension {
                Some(godray_shader::dxil::rdat::StageExtension::Compute(info)) => {
                    Some((5, info.group_shared_bytes))
                }
                Some(godray_shader::dxil::rdat::StageExtension::Mesh(info)) => {
                    Some((13, info.group_shared_bytes))
                }
                Some(godray_shader::dxil::rdat::StageExtension::Amplification(info)) => {
                    Some((14, info.group_shared_bytes))
                }
                Some(godray_shader::dxil::rdat::StageExtension::Node(info)) => {
                    Some((15, info.group_shared_bytes))
                }
                _ => None,
            })
            .collect()
    } else {
        let Ok(Some(reflection)) = godray_shader::dxil::reflect::reflection(bytecode) else {
            return Vec::new();
        };
        reflection
            .entries
            .iter()
            .filter_map(|entry| {
                let kind = stage_kind.or(entry.shader_kind).unwrap_or(5);
                let bytes = entry
                    .group_shared_bytes
                    .unwrap_or(0)
                    .max(entry.group_shared_limit.unwrap_or(0));
                (bytes > 0).then_some((kind, bytes))
            })
            .collect()
    }
}

fn captured_group_shared_usage(capture: &Capture) -> Vec<(u32, u32)> {
    let mut usage = Vec::new();
    for pipeline in capture.pipelines.values() {
        match pipeline {
            md::PipelineDesc::Compute(compute) => {
                usage.extend(shader_group_shared_usage(&compute.cs, false, Some(5)));
            }
            md::PipelineDesc::Stream(stream) => {
                for subobject in &stream.subobjects {
                    match subobject {
                        md::PipelineSubobject::ComputeShader(bytes) => {
                            usage.extend(shader_group_shared_usage(bytes, false, Some(5)));
                        }
                        md::PipelineSubobject::AmplificationShader(bytes) => {
                            usage.extend(shader_group_shared_usage(bytes, false, Some(14)));
                        }
                        md::PipelineSubobject::MeshShader(bytes) => {
                            usage.extend(shader_group_shared_usage(bytes, false, Some(13)));
                        }
                        _ => {}
                    }
                }
            }
            md::PipelineDesc::Graphics(_) => {}
        }
    }
    for state_object in capture.state_objects.values() {
        for subobject in &state_object.desc.subobjects {
            if let md::StateSubobject::DxilLibrary { library, .. } = subobject {
                usage.extend(shader_group_shared_usage(library, true, None));
            }
        }
    }
    usage
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Raytracing2FeatureData {
    clusters_and_ptlas_supported: i32,
    template_instance_prefers_compressed1: i32,
}

fn replay_raytracing2_support(device: &ID3D12Device) -> md::Raytracing2Support {
    let mut data = Raytracing2FeatureData::default();
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE(75),
            (&mut data as *mut Raytracing2FeatureData).cast(),
            std::mem::size_of::<Raytracing2FeatureData>() as u32,
        )
    };
    if result.is_err() {
        return md::Raytracing2Support::default();
    }
    md::Raytracing2Support {
        clusters_and_ptlas_supported: data.clusters_and_ptlas_supported != 0,
        template_instance_prefers_compressed1: data.template_instance_prefers_compressed1 != 0,
    }
}

fn captured_allow_clusters(capture: &Capture) -> bool {
    let pipeline_flag = |flags: u32| {
        flags & md::names::PIPELINE_STATE_FLAG_RAYQUERY_ALLOW_CLUSTERED_GEOMETRY_ON_PRE_SM69_SHADERS
            != 0
    };
    let state_object_flag = |flags: u32| {
        flags & md::names::STATE_OBJECT_FLAG_RAYQUERY_ALLOW_CLUSTERED_GEOMETRY_ON_PRE_SM69_SHADERS
            != 0
    };
    let has_pipeline = capture.pipelines.values().any(|pipeline| match pipeline {
        md::PipelineDesc::Graphics(graphics) => pipeline_flag(graphics.flags),
        md::PipelineDesc::Compute(compute) => pipeline_flag(compute.flags),
        md::PipelineDesc::Stream(stream) => stream.subobjects.iter().any(|subobject| {
            matches!(
                subobject,
                md::PipelineSubobject::Flags(flags) if pipeline_flag(*flags)
            )
        }),
    });
    if has_pipeline {
        return true;
    }
    capture.state_objects.values().any(|state_object| {
        state_object
            .desc
            .subobjects
            .iter()
            .any(|subobject| match subobject {
                md::StateSubobject::RaytracingPipelineConfig1 { flags, .. } => {
                    flags & md::names::RAYTRACING_PIPELINE_FLAG_ALLOW_CLUSTERED_GEOMETRY != 0
                }
                md::StateSubobject::StateObjectConfig { flags }
                | md::StateSubobject::Flags { flags } => state_object_flag(*flags),
                md::StateSubobject::Graphics(subobject) => matches!(
                    subobject.as_ref(),
                    md::PipelineSubobject::Flags(flags) if pipeline_flag(*flags)
                ),
                _ => false,
            })
    })
}

fn replay_byte_offset_views_support(device: &ID3D12Device) -> md::ByteOffsetViewsSupport {
    let mut data = agility::Options22FeatureData::default();
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE(65),
            (&mut data as *mut agility::Options22FeatureData).cast(),
            std::mem::size_of::<agility::Options22FeatureData>() as u32,
        )
    };
    if result.is_err() {
        return md::ByteOffsetViewsSupport::default();
    }
    md::ByteOffsetViewsSupport {
        supported: data.create_byte_offset_views_supported != 0,
    }
}

fn descriptor_uses_byte_offset_views(descriptor: &md::Descriptor) -> bool {
    matches!(
        descriptor,
        md::Descriptor::ShaderResourceView {
            desc: Some(md::SrvDesc {
                dimension: md::SrvDimension::BufferByteOffset { .. },
                ..
            }),
            ..
        } | md::Descriptor::UnorderedAccessView {
            desc: Some(md::UavDesc {
                dimension: md::UavDimension::BufferByteOffset { .. },
                ..
            }),
            ..
        }
    )
}

fn capture_uses_byte_offset_views(capture: &Capture) -> bool {
    capture
        .descriptors
        .values()
        .any(descriptor_uses_byte_offset_views)
        || capture.frames.values().any(|frame| {
            frame.commands().any(|command| {
                let md::Command::DescriptorWrites { writes } = command else {
                    return false;
                };
                writes
                    .iter()
                    .filter_map(|write| write.descriptor.as_ref())
                    .any(descriptor_uses_byte_offset_views)
            })
        })
}

fn bytes_to_guid(bytes: [u8; 16]) -> windows::core::GUID {
    let mut guid = windows::core::GUID::default();
    unsafe {
        std::ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            std::ptr::from_mut(&mut guid).cast::<u8>(),
            16,
        );
    }
    guid
}

fn patch_meta_command_payload(
    state: &ReplayState,
    payload: &md::MetaCommandPayload,
) -> Result<Vec<u8>, Error> {
    let mut data = payload.data.clone();
    for reference in &payload.references {
        let offset = reference.offset() as usize;
        let end = offset.checked_add(8).ok_or_else(|| {
            Error::Windows("Direct3D 12 meta command reference offset overflow".to_owned())
        })?;
        if end > data.len() {
            return Err(Error::Windows(format!(
                "Direct3D 12 meta command reference offset {offset} exceeds {} payload bytes",
                data.len()
            )));
        }
        let value = match reference {
            md::MetaCommandReference::BufferAddress { address, .. } => {
                state.buffer_address(*address)?
            }
            md::MetaCommandReference::CpuDescriptor { descriptor, .. } => {
                state.cpu_handle(*descriptor)?.ptr as u64
            }
            md::MetaCommandReference::GpuDescriptor { descriptor, .. } => {
                state.gpu_handle(*descriptor)?.ptr
            }
        };
        data[offset..end].copy_from_slice(&value.to_le_bytes());
    }
    Ok(data)
}

fn create_root_signature(
    device: &ID3D12Device,
    root: &md::RootSignature,
) -> Result<ID3D12RootSignature, Error> {
    if let Some(library) = &root.library {
        let mut wide: Vec<u16> = library.subobject_name.encode_utf16().collect();
        wide.push(0);
        let raw_device = Interface::as_raw(device);
        let vtable = unsafe { &**(raw_device as *const *const ID3D12Device14_Vtbl) };
        let mut raw: *mut c_void = std::ptr::null_mut();
        let result = unsafe {
            (vtable.CreateRootSignatureFromSubobjectInLibrary)(
                raw_device,
                root.node_mask,
                library.blob.as_ptr().cast(),
                library.blob.len(),
                PCWSTR(wide.as_ptr()),
                &ID3D12RootSignature::IID,
                &mut raw,
            )
        };
        if result.0 < 0 || raw.is_null() {
            return Err(Error::Windows(format!(
                "CreateRootSignatureFromSubobjectInLibrary failed: 0x{:08x}",
                result.0
            )));
        }
        return Ok(unsafe { ID3D12RootSignature::from_raw(raw) });
    }
    unsafe { device.CreateRootSignature(root.node_mask, &root.blob) }
        .map_err(windows_error("CreateRootSignature"))
}

fn enable_debug_layer(
    factory: Option<&agility::DeviceFactory>,
    driver_messages: Option<bool>,
) -> Result<(), Error> {
    let mut debug: Option<ID3D12Debug> = None;
    if let Some(factory) = factory {
        let raw = factory
            .get_configuration_interface(&agility::CLSID_DEBUG, &agility::IID_DEBUG)
            .map_err(Error::Windows)?;
        debug = Some(unsafe { ID3D12Debug::from_raw(raw) });
    } else {
        unsafe { D3D12GetDebugInterface(&mut debug) }.map_err(|error| {
            Error::Windows(format!("Direct3D 12 debug layer is unavailable: {error}"))
        })?;
    }
    let debug = debug.ok_or_else(|| {
        Error::Windows("D3D12GetDebugInterface returned no debug layer".to_owned())
    })?;
    unsafe { debug.EnableDebugLayer() };
    if driver_messages == Some(true) {
        let raw = Interface::as_raw(&debug);
        let Some(debug7) = (unsafe { agility::query_interface(raw, &agility::IID_DEBUG7) }) else {
            return Err(Error::Windows(
                "replay runtime does not expose ID3D12Debug7 for driver reported messages"
                    .to_owned(),
            ));
        };
        unsafe { agility::debug7_set_enable_driver_reported_messages(debug7, 1) };
        unsafe { agility::release(debug7) };
    }
    Ok(())
}

fn apply_annotation_mode(device: &ID3D12Device, mode: Option<u32>) -> Result<(), Error> {
    let Some(mode) = mode else {
        return Ok(());
    };
    let raw = Interface::as_raw(device);
    let Some(tools) = (unsafe { agility::query_interface(raw, &agility::IID_DEVICE_TOOLS2) })
    else {
        return Err(Error::Windows(
            "replay device does not expose ID3D12DeviceTools2 for annotation mode".to_owned(),
        ));
    };
    let result =
        unsafe { agility::device_tools2_set_user_defined_annotation_mode(tools, mode as i32) };
    unsafe { agility::release(tools) };
    if result.0 < 0 {
        return Err(Error::Windows(format!(
            "SetUserDefinedAnnotationMode({mode}) failed: 0x{:08x}",
            result.0
        )));
    }
    Ok(())
}

fn apply_dump_file(
    device: &ID3D12Device,
    config: Option<&md::DumpFileConfig>,
) -> Result<(), Error> {
    let Some(config) = config else {
        return Ok(());
    };
    if config.options.is_none() && config.retain.is_none() {
        return Ok(());
    }
    let raw = Interface::as_raw(device);
    let Some(dump) = (unsafe { agility::query_interface(raw, &agility::IID_DEVICE_DUMP_FILE) })
    else {
        return Err(Error::Windows(
            "replay device does not expose ID3D12DeviceDumpFile".to_owned(),
        ));
    };
    if let Some(options) = config.options {
        let result = unsafe { agility::device_dump_file_configure(dump, options) };
        if result.0 < 0 {
            unsafe { agility::release(dump) };
            return Err(Error::Windows(format!(
                "ConfigureDumpFile({options:#x}) failed: 0x{:08x}",
                result.0
            )));
        }
    }
    if let Some(retain) = config.retain {
        unsafe { agility::device_dump_file_retain(dump, i32::from(retain)) };
    }
    unsafe { agility::release(dump) };
    Ok(())
}

fn collect_validation(info: &ID3D12InfoQueue) -> Result<ValidationReport, Error> {
    let mut report = ValidationReport::default();
    let count = unsafe { info.GetNumStoredMessages() };
    for index in 0..count {
        let mut length = 0usize;
        let _ = unsafe { info.GetMessage(index, None, &mut length) };
        if length == 0 {
            continue;
        }
        let mut buffer = vec![0u8; length];
        if unsafe {
            info.GetMessage(
                index,
                Some(buffer.as_mut_ptr().cast::<D3D12_MESSAGE>()),
                &mut length,
            )
        }
        .is_err()
        {
            continue;
        }
        let message = unsafe { &*(buffer.as_ptr().cast::<D3D12_MESSAGE>()) };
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
        let severity = if message.Severity.0 <= D3D12_MESSAGE_SEVERITY_ERROR.0 {
            "error"
        } else if message.Severity == D3D12_MESSAGE_SEVERITY_WARNING {
            "warning"
        } else {
            "info"
        };
        let message = format!("{severity} {description}");
        if !report.messages.contains(&message) {
            if severity == "error" {
                report.errors += 1;
            }
            report.messages.push(message);
        }
    }
    Ok(report)
}

unsafe fn execute_lists(queue: &ID3D12CommandQueue, lists: &[*mut c_void]) {
    let raw = Interface::as_raw(queue);
    let vtable = unsafe {
        &**(raw as *const *const windows::Win32::Graphics::Direct3D12::ID3D12CommandQueue_Vtbl)
    };
    unsafe { (vtable.ExecuteCommandLists)(raw, lists.len() as u32, lists.as_ptr()) };
}

fn device_vtable(device: &ID3D12Device) -> &'static ID3D12Device_Vtbl {
    let raw = Interface::as_raw(device);
    unsafe { &**(raw as *const *const ID3D12Device_Vtbl) }
}

fn queue_vtable(queue: &ID3D12CommandQueue) -> &'static ID3D12CommandQueue_Vtbl {
    let raw = Interface::as_raw(queue);
    unsafe { &**(raw as *const *const ID3D12CommandQueue_Vtbl) }
}

unsafe fn resource_option(raw: *mut c_void) -> ManuallyDrop<Option<ID3D12Resource>> {
    ManuallyDrop::new(if raw.is_null() {
        None
    } else {
        Some(unsafe { ID3D12Resource::from_raw(raw) })
    })
}

fn create_replay_device(
    factory: Option<&agility::DeviceFactory>,
    capture: &Capture,
    feature_level: u32,
) -> Result<ID3D12Device, Error> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
    if let Some(factory) = factory {
        if let Some(info) = &capture.device
            && let Ok(dxgi) = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }
        {
            let mut index = 0u32;
            while let Ok(adapter) = unsafe { dxgi.EnumAdapters1(index) } {
                index += 1;
                let Ok(description) = (unsafe { adapter.GetDesc1() }) else {
                    continue;
                };
                let luid = (u64::from(description.AdapterLuid.HighPart as u32) << 32)
                    | u64::from(description.AdapterLuid.LowPart);
                if luid != info.adapter_luid {
                    continue;
                }
                let mut raw: *mut c_void = std::ptr::null_mut();
                let result = unsafe {
                    factory.create_device(
                        Interface::as_raw(&adapter),
                        feature_level as i32,
                        &ID3D12Device::IID,
                        &mut raw,
                    )
                };
                if result.0 >= 0 && !raw.is_null() {
                    return Ok(unsafe { ID3D12Device::from_raw(raw) });
                }
            }
        }
        let mut raw: *mut c_void = std::ptr::null_mut();
        let result = unsafe {
            factory.create_device(
                std::ptr::null_mut(),
                feature_level as i32,
                &ID3D12Device::IID,
                &mut raw,
            )
        };
        if result.0 < 0 || raw.is_null() {
            return Err(Error::Windows(format!(
                "Direct3D 12 device creation failed: 0x{:08x}",
                result.0
            )));
        }
        return Ok(unsafe { ID3D12Device::from_raw(raw) });
    }
    if let Some(info) = &capture.device
        && let Ok(factory) = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }
    {
        let mut index = 0u32;
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(index) } {
            index += 1;
            let Ok(description) = (unsafe { adapter.GetDesc1() }) else {
                continue;
            };
            let luid = (u64::from(description.AdapterLuid.HighPart as u32) << 32)
                | u64::from(description.AdapterLuid.LowPart);
            if luid != info.adapter_luid {
                continue;
            }
            let mut device: Option<ID3D12Device> = None;
            if unsafe {
                D3D12CreateDevice(
                    &adapter,
                    D3D_FEATURE_LEVEL(feature_level as i32),
                    &mut device,
                )
            }
            .is_ok()
                && let Some(device) = device
            {
                return Ok(device);
            }
        }
    }
    let mut device: Option<ID3D12Device> = None;
    unsafe {
        D3D12CreateDevice(
            None::<&windows::core::IUnknown>,
            D3D_FEATURE_LEVEL(feature_level as i32),
            &mut device,
        )
    }
    .map_err(|error| Error::Windows(format!("D3D12CreateDevice failed: {error}")))?;
    device.ok_or_else(|| Error::Windows("D3D12CreateDevice returned no device".to_owned()))
}

fn create_shader_cache_sessions(
    device: &ID3D12Device,
    models: &BTreeMap<ObjectId, md::ShaderCacheSessionDesc>,
) -> Result<BTreeMap<ObjectId, ID3D12ShaderCacheSession>, Error> {
    let mut created = BTreeMap::new();
    let device_raw = Interface::as_raw(device);
    for (&id, model) in models {
        if !unsafe { agility::supports_interface(device_raw, &agility::IID_DEVICE16) } {
            return Err(Error::Windows(
                "replay device does not expose ID3D12Device16 for shader cache sessions".to_owned(),
            ));
        }
        let built = BuiltSessionDesc1::build(model);
        let mut raw: *mut c_void = std::ptr::null_mut();
        let result = unsafe {
            agility::create_shader_cache_session1(
                device_raw,
                built.desc(),
                &agility::IID_SHADER_CACHE_SESSION1,
                &mut raw,
            )
        };
        if result.0 < 0 || raw.is_null() {
            return Err(Error::Windows(format!(
                "CreateShaderCacheSession1 for session {} failed: 0x{:08x}",
                id.raw(),
                result.0
            )));
        }
        created.insert(id, unsafe { ID3D12ShaderCacheSession::from_raw(raw) });
    }
    Ok(created)
}

fn apply_default_psdb(
    state: &mut ReplayState,
    binding: Option<md::PsdbBinding>,
) -> Result<(), Error> {
    if state.applied_psdb == binding {
        return Ok(());
    }
    let device_raw = Interface::as_raw(&state.device);
    if !unsafe { agility::supports_interface(device_raw, &agility::IID_DEVICE17) } {
        return Err(Error::Windows(
            "replay device does not expose ID3D12Device17 for explicit PSDB defaults".to_owned(),
        ));
    }
    let (session_raw, flags) = match binding {
        Some(binding) => {
            let session = state
                .shader_cache_sessions
                .get(&binding.session)
                .ok_or_else(|| {
                    Error::Windows(format!(
                        "replay explicit PSDB references missing shader cache session {}",
                        binding.session.raw()
                    ))
                })?;
            (Interface::as_raw(session), binding.flags)
        }
        None => (std::ptr::null_mut(), 0),
    };
    let result = unsafe {
        agility::set_default_precompiled_shader_cache_session(device_raw, session_raw, flags)
    };
    if result.0 < 0 {
        return Err(Error::Windows(format!(
            "SetDefaultPrecompiledShaderCacheSession failed: 0x{:08x}",
            result.0
        )));
    }
    state.applied_psdb = binding;
    Ok(())
}

fn apply_application_identity(
    factory: Option<&agility::DeviceFactory>,
    identity: Option<&md::ApplicationIdentity>,
) -> Result<(), Error> {
    let Some(identity) = identity else {
        return Ok(());
    };
    let mut raw: *mut c_void = std::ptr::null_mut();
    let result = if let Some(factory) = factory {
        match factory.get_configuration_interface(
            &agility::CLSID_APPLICATION_IDENTITY,
            &agility::IID_APPLICATION_IDENTITY,
        ) {
            Ok(value) => {
                raw = value;
                windows::core::HRESULT(0)
            }
            Err(_) => unsafe {
                agility::get_interface(
                    &agility::CLSID_APPLICATION_IDENTITY,
                    &agility::IID_APPLICATION_IDENTITY,
                    &mut raw,
                )
            },
        }
    } else {
        unsafe {
            agility::get_interface(
                &agility::CLSID_APPLICATION_IDENTITY,
                &agility::IID_APPLICATION_IDENTITY,
                &mut raw,
            )
        }
    };
    if result.0 < 0 || raw.is_null() {
        return Err(Error::Windows(format!(
            "D3D12GetInterface for ID3D12ApplicationIdentity failed: 0x{:08x}",
            result.0
        )));
    }
    let built = agility::BuiltApplicationDesc::build(identity);
    let app_id = built.app_id(identity);
    let set_result = unsafe { agility::set_application_identity(raw, built.desc(), &app_id) };
    unsafe { agility::release(raw) };
    if set_result.0 < 0 {
        return Err(Error::Windows(format!(
            "SetApplicationIdentity failed: 0x{:08x}",
            set_result.0
        )));
    }
    Ok(())
}

impl ReplayState {
    fn topology_locked(&self) -> bool {
        self.graphics
            .pipeline
            .or(self.graphics.state_object)
            .is_some_and(|id| self.patch_pipelines.contains(&id))
    }

    fn effective_topology(&self, captured: u32) -> u32 {
        if self.topology_locked() {
            self.graphics.recorded_topology.unwrap_or(captured)
        } else {
            self.state_override
                .topology
                .map_or(captured, |topology| topology.direct3d())
        }
    }

    fn write_profile_timestamp(&self, list: &ID3D12GraphicsCommandList, query: u32) {
        if let Some(profile) = &self.profile {
            unsafe { list.EndQuery(&profile.heap, D3D12_QUERY_TYPE_TIMESTAMP, query) };
        }
    }

    fn multisampler(&mut self) -> Result<&mut Multisampler, Error> {
        if self.multisampler.is_none() {
            let multisampler = Multisampler::create(&self.device).map_err(Error::Windows)?;
            self.multisampler = Some(multisampler);
        }
        Ok(self
            .multisampler
            .as_mut()
            .expect("replay multisampler is initialized"))
    }

    fn create(capture: &Capture, frame: u32, validate: bool) -> Result<Self, Error> {
        Self::create_with_state(
            capture,
            frame,
            validate,
            &godray_model::StateOverride::default(),
        )
    }

    fn create_with_state(
        capture: &Capture,
        frame: u32,
        validate: bool,
        state_override: &godray_model::StateOverride,
    ) -> Result<Self, Error> {
        let runtime = crate::engine::runtime::select(
            capture.runtime.as_ref(),
            capture.info.as_ref().map(|info| info.executable.as_str()),
            validate,
        )
        .map_err(Error::Windows)?;
        if let Some(runtime) = runtime.as_ref() {
            crate::engine::runtime::activate(runtime).map_err(Error::Windows)?;
        }
        let factory = runtime
            .as_ref()
            .map(|runtime| agility::DeviceFactory::create(runtime.sdk_version, &runtime.directory))
            .transpose()
            .map_err(Error::Windows)?;
        let feature = capture
            .info
            .as_ref()
            .map_or(0xc000, |info| info.feature_level);
        let key = DeviceKey::of(capture, runtime.as_ref(), validate, feature);
        let poolable = capture.dump_file.is_none();
        let cached = if poolable {
            take_pooled_device(&key)
        } else {
            None
        };
        let (device, lease) = if let Some(device) = cached {
            reset_default_psdb(&device)?;
            let lease = DeviceLease {
                key,
                device: device.clone(),
            };
            (device, Some(lease))
        } else {
            if validate {
                enable_debug_layer(factory.as_ref(), capture.driver_messages)?;
            }
            apply_application_identity(factory.as_ref(), capture.application_identity.as_ref())?;
            let device = create_replay_device(factory.as_ref(), capture, feature)?;
            let lease = poolable.then(|| DeviceLease {
                key,
                device: device.clone(),
            });
            (device, lease)
        };
        let mut feature_options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
        let feature_ok = unsafe {
            device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS,
                (&mut feature_options as *mut D3D12_FEATURE_DATA_D3D12_OPTIONS).cast(),
                std::mem::size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS>() as u32,
            )
        }
        .is_ok();
        if state_override.logic_op.is_some()
            && (!feature_ok || !feature_options.OutputMergerLogicOp.as_bool())
        {
            return Err(Error::Windows(
                "Direct3D 12 device does not support output merger logic operations".to_owned(),
            ));
        }
        let initial_capabilities = negotiate_replay_capabilities(capture, &device)?;
        apply_annotation_mode(&device, capture.annotation_mode)?;
        apply_dump_file(&device, capture.dump_file.as_ref())?;
        let info_queue = if validate {
            let queue: ID3D12InfoQueue = device
                .cast()
                .map_err(|error| Error::Windows(format!("ID3D12InfoQueue unavailable: {error}")))?;
            unsafe {
                queue
                    .SetMessageCountLimit(100_000)
                    .map_err(windows_error("SetMessageCountLimit"))?;
                queue.ClearStoredMessages();
            }
            Some(queue)
        } else {
            None
        };
        let internal = Internal::new(&device)?;
        let scratch_descriptors = ScratchDescriptors::create();
        let mut state = Self {
            device,
            internal,
            queues: BTreeMap::new(),
            idle: BTreeMap::new(),
            fences: BTreeMap::new(),
            protected_sessions: BTreeMap::new(),
            video: video::VideoState::default(),
            resources: BTreeMap::new(),
            roots: BTreeMap::new(),
            pipelines: BTreeMap::new(),
            patch_pipelines: BTreeSet::new(),
            state_objects: BTreeMap::new(),
            state_object_types: BTreeMap::new(),
            bound_state_object: None,
            bound_program: None,
            graphics: GraphicsState::default(),
            compute: ComputeState::default(),
            mesh: None,
            trace: None,
            trace_batch: None,
            profile: None,
            instrumentation: None,
            relocation: Relocation::default(),
            acceleration_prestate_applied: false,
            restored_acceleration: capture
                .acceleration_contents
                .get(&frame)
                .into_iter()
                .flatten()
                .map(|entry| (entry.resource, entry.offset))
                .collect(),
            prestate: false,
            synthetic_vertex: 0,
            synthetic_instances: 0,
            aliased: BTreeSet::new(),
            discarded: BTreeSet::new(),
            view_resources: view_resources_for_frame(capture, frame),
            needs_synthetic_tlas: false,
            descriptor_heaps: BTreeMap::new(),
            scratch_descriptors,
            bound_heaps: Vec::new(),
            memory_heaps: BTreeMap::new(),
            query_heaps: BTreeMap::new(),
            performed_queries: BTreeMap::new(),
            open_queries: Vec::new(),
            command_signatures: BTreeMap::new(),
            meta_commands: BTreeMap::new(),
            shader_cache_sessions: BTreeMap::new(),
            state_object_databases: BTreeMap::new(),
            applied_psdb: None,
            in_flight: Vec::new(),
            pending_resources: BTreeSet::new(),
            keep_alive: Vec::new(),
            info_queue,
            multisampler: None,
            warnings: Vec::new(),
            capabilities: Vec::new(),
            state_override: state_override.clone(),
            _runtime_factory: factory,
            _device_lease: lease,
        };
        let frame_ref = capture.frames.get(&frame);
        let sessions = create_shader_cache_sessions(&state.device, &capture.shader_cache_sessions)?;
        state.shader_cache_sessions = sessions;
        for (&id, queue) in &capture.queues {
            let list_type = D3D12_COMMAND_LIST_TYPE(queue.desc.queue_type as i32);
            let created: ID3D12CommandQueue = unsafe {
                state.device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: list_type,
                    Priority: queue.desc.priority,
                    Flags: D3D12_COMMAND_QUEUE_FLAGS(queue.desc.flags as i32),
                    NodeMask: queue.desc.node_mask,
                })
            }
            .map_err(windows_error("CreateCommandQueue"))?;
            let idle_fence: ID3D12Fence =
                unsafe { state.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
                    .map_err(windows_error("CreateFence"))?;
            state.queues.insert(
                id,
                ReplayQueue {
                    queue: created,
                    list_type,
                },
            );
            state.idle.insert(
                id,
                IdleFence {
                    fence: idle_fence,
                    value: 0,
                },
            );
        }
        for (&id, fence_desc) in &capture.fences {
            let initial = frame_ref
                .and_then(|entry| entry.fence_values.get(&id).copied())
                .unwrap_or(fence_desc.initial_value);
            let fence: ID3D12Fence = unsafe {
                state
                    .device
                    .CreateFence(initial, D3D12_FENCE_FLAGS(fence_desc.flags as i32))
            }
            .map_err(windows_error("CreateFence"))?;
            state.fences.insert(id, fence);
        }
        for (&id, desc) in &capture.protected_sessions {
            let raw_device = Interface::as_raw(&state.device);
            let mut raw: *mut c_void = std::ptr::null_mut();
            let flags = D3D12_PROTECTED_RESOURCE_SESSION_FLAGS(desc.flags as i32);
            let result = if let Some(protection_type) = desc.protection_type {
                let windows_desc = D3D12_PROTECTED_RESOURCE_SESSION_DESC1 {
                    NodeMask: desc.node_mask,
                    Flags: flags,
                    ProtectionType: windows::core::GUID::from_u128(protection_type),
                };
                let vtable = unsafe { &**(raw_device as *const *const ID3D12Device7_Vtbl) };
                unsafe {
                    (vtable.CreateProtectedResourceSession1)(
                        raw_device,
                        &windows_desc,
                        &ID3D12ProtectedResourceSession::IID,
                        &mut raw,
                    )
                }
            } else {
                let windows_desc = D3D12_PROTECTED_RESOURCE_SESSION_DESC {
                    NodeMask: desc.node_mask,
                    Flags: flags,
                };
                let vtable = unsafe { &**(raw_device as *const *const ID3D12Device4_Vtbl) };
                unsafe {
                    (vtable.CreateProtectedResourceSession)(
                        raw_device,
                        &windows_desc,
                        &ID3D12ProtectedResourceSession::IID,
                        &mut raw,
                    )
                }
            };
            if result.0 < 0 || raw.is_null() {
                return Err(Error::Windows(format!(
                    "CreateProtectedResourceSession failed: 0x{:08x}",
                    result.0
                )));
            }
            state
                .protected_sessions
                .insert(id, unsafe { ID3D12ProtectedResourceSession::from_raw(raw) });
        }
        video::create_objects(&mut state, capture)?;
        for (&id, heap_desc) in &capture.heaps {
            let mut desc = resource::heap_desc_to_windows(heap_desc);
            desc.Flags = D3D12_HEAP_FLAGS(
                desc.Flags.0
                    & !(D3D12_HEAP_FLAG_SHARED.0
                        | D3D12_HEAP_FLAG_SHARED_CROSS_ADAPTER.0
                        | D3D12_HEAP_FLAG_CREATE_NOT_RESIDENT.0),
            );
            let unit = if desc.Alignment == 0 {
                65536
            } else {
                desc.Alignment
            };
            desc.SizeInBytes = desc.SizeInBytes.div_ceil(unit).saturating_mul(unit);
            let raw_device = Interface::as_raw(&state.device);
            let vtable = device_vtable(&state.device);
            let mut raw: *mut c_void = std::ptr::null_mut();
            let protected = capture
                .protected_objects
                .get(&id)
                .and_then(|session| state.protected_sessions.get(session));
            let result = if let Some(session) = protected {
                let vtable = unsafe { &**(raw_device as *const *const ID3D12Device4_Vtbl) };
                unsafe {
                    (vtable.CreateHeap1)(
                        raw_device,
                        &desc,
                        Interface::as_raw(session),
                        &ID3D12Heap::IID,
                        &mut raw,
                    )
                }
            } else {
                unsafe { (vtable.CreateHeap)(raw_device, &desc, &ID3D12Heap::IID, &mut raw) }
            };
            if result.0 < 0 || raw.is_null() {
                return Err(Error::Windows(format!(
                    "CreateHeap failed: 0x{:08x} heap={id} size={} alignment={} flags=0x{:x} type={} pool={} cpu_page=0x{:x} creation_node={} visible_node={}",
                    result.0,
                    heap_desc.size,
                    heap_desc.alignment,
                    heap_desc.flags,
                    heap_desc.heap_type,
                    heap_desc.memory_pool,
                    heap_desc.cpu_page_property,
                    heap_desc.creation_node_mask,
                    heap_desc.visible_node_mask
                )));
            }
            let heap = unsafe { ID3D12Heap::from_raw(raw) };
            state.memory_heaps.insert(id, heap);
        }
        let mut warnings = Vec::new();
        let mut capabilities = initial_capabilities;
        for (&id, resource) in &capture.resources {
            if resource.created > frame {
                continue;
            }
            let protected = capture
                .protected_objects
                .get(&id)
                .and_then(|session| state.protected_sessions.get(session));
            let replay = create_resource(
                &state,
                &resource.resource,
                protected,
                &mut warnings,
                &mut capabilities,
            )?;
            state.resources.insert(id, replay);
        }
        let not_resident_flag = D3D12_HEAP_FLAG_CREATE_NOT_RESIDENT.0 as u32;
        let not_resident = capture
            .heaps
            .values()
            .any(|heap| heap.flags & not_resident_flag != 0)
            || capture.resources.values().any(|resource| {
                resource.created <= frame && resource.resource.heap_flags & not_resident_flag != 0
            });
        if not_resident {
            let message = "Direct3D 12 non-resident heaps and resources were recreated as resident because replay does not replay MakeResident or Evict residency calls";
            if push_warning(&mut warnings, message) {
                capabilities.push(CapabilityDiagnostic::degraded(
                    GraphicsApi::Direct3D12,
                    "residency",
                    "non-resident heaps",
                    CapabilityAction::ClearFeature,
                    message,
                ));
            }
        }
        capabilities.sort();
        capabilities.dedup();
        state.warnings = warnings;
        state.capabilities = capabilities;
        for (&id, root) in &capture.root_signatures {
            let signature = create_root_signature(&state.device, root)?;
            state.roots.insert(id, signature);
        }
        let mut used_state_objects: BTreeSet<ObjectId> =
            if capture.state_object_databases.is_empty() {
                BTreeSet::new()
            } else {
                capture.state_objects.keys().copied().collect()
            };
        for command in frame_ref
            .into_iter()
            .flat_map(|frame| frame.submissions.iter())
            .filter_map(|submission| match submission {
                md::Submission::Execute { commands, .. } => Some(commands.iter()),
                _ => None,
            })
            .flatten()
        {
            match command {
                md::Command::SetStateObject {
                    state_object: Some(id),
                } => {
                    used_state_objects.insert(*id);
                }
                md::Command::SetProgram { program } => {
                    let identifier = match program {
                        md::SetProgram::GenericPipeline { program_identifier }
                        | md::SetProgram::RaytracingPipeline { program_identifier }
                        | md::SetProgram::WorkGraph {
                            program_identifier, ..
                        }
                        | md::SetProgram::MlirProgram {
                            program_identifier, ..
                        } => program_identifier,
                    };
                    let mut bytes = Vec::with_capacity(32);
                    for word in identifier.opaque_data {
                        bytes.extend_from_slice(&word.to_le_bytes());
                    }
                    if let Some(((object, _, _), _)) =
                        capture
                            .state_object_identifiers
                            .iter()
                            .find(|((_, kind, _), data)| {
                                *kind == md::IdentifierKind::Program
                                    && data.as_slice() == bytes.as_slice()
                            })
                    {
                        used_state_objects.insert(*object);
                    }
                }
                _ => {}
            }
        }
        loop {
            let mut changed = false;
            let current: Vec<ObjectId> = used_state_objects.iter().copied().collect();
            for id in current {
                for dependency in state_object_dependencies(capture, id) {
                    changed |= used_state_objects.insert(dependency);
                }
            }
            if !changed {
                break;
            }
        }
        let mut logic_op_applied = state_override.logic_op.is_none();
        for (&id, model) in &capture.state_objects {
            if !used_state_objects.contains(&id) {
                continue;
            }
            apply_default_psdb(
                &mut state,
                capture.psdb_bindings.get(&id).copied().flatten(),
            )?;
            if model.desc.requires_patch_topology() {
                state.patch_pipelines.insert(id);
            }
            let mut desc = model.desc.clone();
            let mut effective = state_override.clone();
            if effective.logic_op.is_some() {
                if state_object_supports_logic_op(&state.device, &model.desc) {
                    logic_op_applied = true;
                } else {
                    effective.logic_op = None;
                }
            }
            desc.apply_state_override(&effective);
            let built = {
                let mut resolve_root = |root: ObjectId| -> *mut c_void {
                    state
                        .roots
                        .get(&root)
                        .map_or(std::ptr::null_mut(), Interface::as_raw)
                };
                let mut resolve_collection = |collection: ObjectId| -> *mut c_void {
                    state
                        .state_objects
                        .get(&collection)
                        .map_or(std::ptr::null_mut(), Interface::as_raw)
                };
                let mut resolve_session = |session: ObjectId| -> *mut c_void {
                    state
                        .shader_cache_sessions
                        .get(&session)
                        .map_or(std::ptr::null_mut(), Interface::as_raw)
                };
                state_object::BuiltStateObject::build(
                    &desc,
                    &mut resolve_root,
                    &mut resolve_collection,
                    &mut resolve_session,
                )
                .map_err(Error::Windows)?
            };
            let raw_device = Interface::as_raw(&state.device);
            let mut raw: *mut c_void = std::ptr::null_mut();
            let result = if let Some(base) = model.base {
                let base_raw = Interface::as_raw(state.state_object(base)?);
                let vtable = unsafe { &**(raw_device as *const *const ID3D12Device7_Vtbl) };
                unsafe {
                    (vtable.AddToStateObject)(
                        raw_device,
                        built.desc(),
                        base_raw,
                        &ID3D12StateObject::IID,
                        &mut raw,
                    )
                }
            } else {
                let vtable = unsafe { &**(raw_device as *const *const ID3D12Device5_Vtbl) };
                unsafe {
                    (vtable.CreateStateObject)(
                        raw_device,
                        built.desc(),
                        &ID3D12StateObject::IID,
                        &mut raw,
                    )
                }
            };
            if result.0 < 0 || raw.is_null() {
                return Err(Error::Windows(format!(
                    "CreateStateObject for state object {} failed: 0x{:08x}",
                    id.raw(),
                    result.0
                )));
            }
            state.state_object_types.insert(id, model.desc.object_type);
            state
                .state_objects
                .insert(id, unsafe { ID3D12StateObject::from_raw(raw) });
        }
        database::create(&mut state, capture)?;
        for (&id, heap) in &capture.descriptor_heaps {
            let descriptor = D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE(heap.heap_type as i32),
                NumDescriptors: heap.num_descriptors,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAGS(heap.flags as i32),
                NodeMask: heap.node_mask,
            };
            let created: ID3D12DescriptorHeap =
                unsafe { state.device.CreateDescriptorHeap(&descriptor) }
                    .map_err(windows_error("CreateDescriptorHeap"))?;
            let cpu_start = unsafe { created.GetCPUDescriptorHandleForHeapStart() };
            let gpu_start = if (heap.flags & 1) != 0 {
                unsafe { created.GetGPUDescriptorHandleForHeapStart() }
            } else {
                D3D12_GPU_DESCRIPTOR_HANDLE { ptr: 0 }
            };
            let increment = unsafe {
                state
                    .device
                    .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE(
                        heap.heap_type as i32,
                    ))
            };
            state.descriptor_heaps.insert(
                id,
                ReplayHeap {
                    heap: created,
                    desc: *heap,
                    cpu_start,
                    gpu_start,
                    increment,
                },
            );
        }
        for (&id, model) in &capture.meta_commands {
            let creation = patch_meta_command_payload(&state, &model.creation)?;
            let command_id = bytes_to_guid(model.command_id);
            let raw_device = Interface::as_raw(&state.device);
            let vtable = unsafe { &**(raw_device as *const *const ID3D12Device5_Vtbl) };
            let mut raw: *mut c_void = std::ptr::null_mut();
            let pointer = if creation.is_empty() {
                std::ptr::null()
            } else {
                creation.as_ptr().cast()
            };
            let result = unsafe {
                (vtable.CreateMetaCommand)(
                    raw_device,
                    &command_id,
                    model.node_mask,
                    pointer,
                    creation.len(),
                    &ID3D12MetaCommand::IID,
                    &mut raw,
                )
            };
            if result.0 < 0 || raw.is_null() {
                return Err(Error::Windows(format!(
                    "CreateMetaCommand for meta command {} failed: 0x{:08x}",
                    id.raw(),
                    result.0
                )));
            }
            state
                .meta_commands
                .insert(id, unsafe { ID3D12MetaCommand::from_raw(raw) });
        }
        let used_pipelines: BTreeSet<ObjectId> = frame_ref
            .into_iter()
            .flat_map(|frame| frame.submissions.iter())
            .filter_map(|submission| match submission {
                md::Submission::Execute { commands, .. } => Some(commands.iter()),
                _ => None,
            })
            .flatten()
            .filter_map(|command| match command {
                md::Command::SetPipelineState { pipeline } => *pipeline,
                md::Command::ClearState { pipeline } => *pipeline,
                _ => None,
            })
            .collect();
        for (&id, desc) in &capture.pipelines {
            let requires_patch = desc.requires_patch_topology();
            let mut desc = desc.clone();
            let mut effective = state_override.clone();
            if effective.logic_op.is_some() {
                if pipeline_supports_logic_op(&state.device, &desc) {
                    logic_op_applied = true;
                } else {
                    effective.logic_op = None;
                }
            }
            if requires_patch {
                state.patch_pipelines.insert(id);
            }
            if !used_pipelines.contains(&id) {
                continue;
            }
            desc.apply_state_override(&effective);
            apply_default_psdb(
                &mut state,
                capture.psdb_bindings.get(&id).copied().flatten(),
            )?;
            let root_raw = desc.root_signature().map_or(std::ptr::null_mut(), |root| {
                state
                    .roots
                    .get(&root)
                    .map_or(std::ptr::null_mut(), Interface::as_raw)
            });
            let pipeline: ID3D12PipelineState = match &desc {
                md::PipelineDesc::Graphics(_) => {
                    let built = pipeline::BuiltGraphicsPipeline::build(&desc, root_raw)
                        .map_err(Error::Windows)?;
                    unsafe { state.device.CreateGraphicsPipelineState(&built.desc) }.map_err(
                        |error| {
                            let formats = match &desc {
                                md::PipelineDesc::Graphics(graphics) => format!(
                                    " rtvs={} rtvFormats={:?}",
                                    graphics.num_render_targets,
                                    &graphics.rtv_formats[..usize::from(
                                        graphics.num_render_targets.min(8) as u8
                                    )]
                                ),
                                _ => String::new(),
                            };
                            Error::Windows(format!(
                                "CreateGraphicsPipelineState for pipeline {} failed:{formats} {error}",
                                id.raw()
                            ))
                        },
                    )?
                }
                md::PipelineDesc::Compute(_) => {
                    let built = pipeline::BuiltComputePipeline::build(&desc, root_raw)
                        .map_err(Error::Windows)?;
                    unsafe { state.device.CreateComputePipelineState(&built.desc) }.map_err(
                        |error| {
                            Error::Windows(format!(
                                "CreateComputePipelineState for pipeline {} failed: {error}",
                                id.raw()
                            ))
                        },
                    )?
                }
                md::PipelineDesc::Stream(_) => {
                    create_stream_pipeline_from_description(&state, &desc)?
                }
            };
            state.pipelines.insert(id, pipeline);
        }
        if !logic_op_applied {
            return Err(Error::Windows(
                "no Direct3D 12 pipeline render target format supports output merger logic operations"
                    .to_owned(),
            ));
        }
        for (&id, heap) in &capture.query_heaps {
            let desc = D3D12_QUERY_HEAP_DESC {
                Type: D3D12_QUERY_HEAP_TYPE(heap.query_type as i32),
                Count: heap.count,
                NodeMask: heap.node_mask,
            };
            let raw_device = Interface::as_raw(&state.device);
            let mut raw: *mut c_void = std::ptr::null_mut();
            let result = if heap.flags == 0 {
                let vtable = device_vtable(&state.device);
                unsafe {
                    (vtable.CreateQueryHeap)(raw_device, &desc, &ID3D12QueryHeap::IID, &mut raw)
                }
            } else {
                if !unsafe { agility::supports_interface(raw_device, &agility::IID_DEVICE15) } {
                    return Err(Error::Windows(format!(
                        "replay device does not expose ID3D12Device15 for query heap {id} flags",
                        id = id.raw()
                    )));
                }
                unsafe {
                    agility::device15_create_query_heap1(
                        raw_device,
                        &desc,
                        heap.flags as i32,
                        &ID3D12QueryHeap::IID,
                        &mut raw,
                    )
                }
            };
            if result.0 < 0 || raw.is_null() {
                return Err(Error::Windows(format!(
                    "CreateQueryHeap failed: 0x{:08x}",
                    result.0
                )));
            }
            state
                .query_heaps
                .insert(id, unsafe { ID3D12QueryHeap::from_raw(raw) });
        }
        for (&id, model) in &capture.command_signatures {
            let built = signature::BuiltCommandSignature::build(model);
            let root_raw = model.root_signature.map_or(std::ptr::null_mut(), |root| {
                state
                    .roots
                    .get(&root)
                    .map_or(std::ptr::null_mut(), Interface::as_raw)
            });
            let raw_device = Interface::as_raw(&state.device);
            let vtable = device_vtable(&state.device);
            let mut raw: *mut c_void = std::ptr::null_mut();
            let result = unsafe {
                (vtable.CreateCommandSignature)(
                    raw_device,
                    &built.desc,
                    root_raw,
                    &ID3D12CommandSignature::IID,
                    &mut raw,
                )
            };
            if result.0 < 0 || raw.is_null() {
                return Err(Error::Windows(format!(
                    "CreateCommandSignature failed: 0x{:08x}",
                    result.0
                )));
            }
            state
                .command_signatures
                .insert(id, unsafe { ID3D12CommandSignature::from_raw(raw) });
        }
        for (reference, descriptor) in capture.descriptors_for_frame(frame) {
            create_descriptor(&state, reference, descriptor)?;
        }
        state.relocation = build_relocation(capture, &state, frame)?;
        state.aliased = aliased_resource_ids(capture, &state.device);
        state.needs_synthetic_tlas = !capture.acceleration_prestate.is_empty();
        if let Some(entry) = capture.frames.get(&frame) {
            for command in entry.commands() {
                if let md::Command::BuildRaytracingAccelerationStructure { build } = command
                    && let md::AccelerationStructureInputs::TopLevel {
                        instance_descs: Some(address),
                        ..
                    } = &build.inputs
                    && state.aliased.contains(&address.resource)
                {
                    state.needs_synthetic_tlas = true;
                }
            }
        }
        Ok(state)
    }

    fn resource_raw(&self, id: ObjectId) -> Result<*mut c_void, Error> {
        self.resources
            .get(&id)
            .map(|entry| Interface::as_raw(&entry.resource))
            .ok_or(Error::MissingResource { resource: id.raw() })
    }

    fn buffer_address(&self, address: md::BufferAddress) -> Result<u64, Error> {
        let entry = self
            .resources
            .get(&address.resource)
            .ok_or(Error::MissingResource {
                resource: address.resource.raw(),
            })?;
        let size = entry.desc.buffer_size().ok_or_else(|| {
            Error::Windows(format!(
                "Direct3D 12 replay address referenced non-buffer resource {}",
                address.resource.raw()
            ))
        })?;
        if (size == 0 && address.offset != 0) || (size != 0 && address.offset >= size) {
            return Err(Error::Windows(format!(
                "Direct3D 12 replay address offset {} exceeds buffer {} size {size}",
                address.offset,
                address.resource.raw()
            )));
        }
        Ok(entry.gpu_base + address.offset)
    }

    fn scratch_descriptor_pair(
        &mut self,
        descriptor: &md::Descriptor,
    ) -> Result<
        (
            ID3D12DescriptorHeap,
            D3D12_GPU_DESCRIPTOR_HANDLE,
            D3D12_CPU_DESCRIPTOR_HANDLE,
        ),
        Error,
    > {
        let (gpu_heap, gpu_cpu, gpu, cpu) =
            self.scratch_descriptors.next_chunk_slot(&self.device)?;
        create_descriptor_at(self, gpu_cpu, descriptor)?;
        create_descriptor_at(self, cpu, descriptor)?;
        Ok((gpu_heap, gpu, cpu))
    }

    fn state_object(&self, id: ObjectId) -> Result<&ID3D12StateObject, Error> {
        self.state_objects
            .get(&id)
            .ok_or(Error::MissingStateObject {
                state_object: id.raw(),
            })
    }

    fn memory_heap_raw(&self, id: ObjectId) -> Result<*mut c_void, Error> {
        self.memory_heaps
            .get(&id)
            .map(Interface::as_raw)
            .ok_or(Error::MissingHeap { heap: id.raw() })
    }

    fn queue(&self, id: ObjectId) -> Result<ID3D12CommandQueue, Error> {
        self.queues
            .get(&id)
            .map(|entry| entry.queue.clone())
            .ok_or(Error::MissingQueue { queue: id.raw() })
    }

    fn fence(&self, id: ObjectId) -> Result<ID3D12Fence, Error> {
        self.fences
            .get(&id)
            .cloned()
            .ok_or(Error::MissingFence { fence: id.raw() })
    }

    fn cpu_handle(
        &self,
        reference: md::DescriptorRef,
    ) -> Result<D3D12_CPU_DESCRIPTOR_HANDLE, Error> {
        let heap =
            self.descriptor_heaps
                .get(&reference.heap)
                .ok_or(Error::MissingDescriptorHeap {
                    heap: reference.heap.raw(),
                })?;
        if reference.index >= heap.desc.num_descriptors {
            return Err(Error::Windows(format!(
                "descriptor index {} exceeds heap {} capacity {}",
                reference.index,
                reference.heap.raw(),
                heap.desc.num_descriptors
            )));
        }
        Ok(D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: heap.cpu_start.ptr + reference.index as usize * heap.increment as usize,
        })
    }

    fn gpu_handle(
        &self,
        reference: md::DescriptorRef,
    ) -> Result<D3D12_GPU_DESCRIPTOR_HANDLE, Error> {
        let heap =
            self.descriptor_heaps
                .get(&reference.heap)
                .ok_or(Error::MissingDescriptorHeap {
                    heap: reference.heap.raw(),
                })?;
        if reference.index >= heap.desc.num_descriptors {
            return Err(Error::Windows(format!(
                "descriptor index {} exceeds heap {} capacity {}",
                reference.index,
                reference.heap.raw(),
                heap.desc.num_descriptors
            )));
        }
        Ok(D3D12_GPU_DESCRIPTOR_HANDLE {
            ptr: heap.gpu_start.ptr + u64::from(reference.index) * u64::from(heap.increment),
        })
    }

    fn wait_queues_idle(&mut self) -> Result<(), Error> {
        let event = self.internal.event.0;
        let ids: Vec<ObjectId> = self.queues.keys().copied().collect();
        for id in ids {
            let queue = self.queue(id)?;
            let idle = self
                .idle
                .get_mut(&id)
                .ok_or(Error::MissingQueue { queue: id.raw() })?;
            idle.value += 1;
            let value = idle.value;
            unsafe {
                queue
                    .Signal(&idle.fence, value)
                    .map_err(windows_error("Signal"))?;
                idle.fence
                    .SetEventOnCompletion(value, event)
                    .map_err(windows_error("SetEventOnCompletion"))?;
            }
            if unsafe { WaitForSingleObject(event, u32::MAX) } != WAIT_OBJECT_0 {
                return Err(Error::Windows(
                    "Direct3D 12 replay queue wait failed".to_owned(),
                ));
            }
        }
        for (_, list) in &self.in_flight {
            match list {
                ReplayCommandList::Graphics(list) => {
                    let _ = Interface::as_raw(list);
                }
                ReplayCommandList::Video(list) => {
                    let _ = list.raw();
                }
            }
        }
        self.in_flight.clear();
        self.pending_resources.clear();
        Ok(())
    }
}

fn object_shader_identifier(object: &ID3D12StateObject, name: &str) -> Result<Vec<u8>, Error> {
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    wide.push(0);
    let wide_name = windows::core::PCWSTR(wide.as_ptr());
    let properties: ID3D12StateObjectProperties = object.cast().map_err(|error| {
        Error::Windows(format!("state object has no shader properties: {error}"))
    })?;
    let pointer = unsafe { properties.GetShaderIdentifier(wide_name) };
    if pointer.is_null() {
        return Err(Error::Windows(format!(
            "state object has no shader identifier for export {name:?}"
        )));
    }
    Ok(unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), 32) }.to_vec())
}

fn state_object_program_identifier(
    object: &ID3D12StateObject,
    name: &str,
) -> Result<Vec<u8>, Error> {
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    wide.push(0);
    let wide_name = windows::core::PCWSTR(wide.as_ptr());
    let properties: ID3D12StateObjectProperties1 = object.cast().map_err(|error| {
        Error::Windows(format!("state object has no program properties: {error}"))
    })?;
    let identifier = unsafe { properties.GetProgramIdentifier(wide_name) };
    let mut data = Vec::with_capacity(32);
    for word in identifier.OpaqueData {
        data.extend_from_slice(&word.to_le_bytes());
    }
    Ok(data)
}

fn replay_identifier(
    state: &ReplayState,
    state_object: ObjectId,
    kind: md::IdentifierKind,
    name: &str,
) -> Result<Vec<u8>, Error> {
    let object = state.state_object(state_object)?;
    match kind {
        md::IdentifierKind::Shader => object_shader_identifier(object, name),
        md::IdentifierKind::Program => state_object_program_identifier(object, name),
    }
}

fn descriptor_resources(descriptor: &md::Descriptor, resources: &mut BTreeSet<ObjectId>) {
    let mut insert = |resource: Option<ObjectId>| {
        if let Some(resource) = resource
            && !resource.is_none()
        {
            resources.insert(resource);
        }
    };
    match descriptor {
        md::Descriptor::ConstantBufferView { buffer, .. } => insert(*buffer),
        md::Descriptor::ShaderResourceView { resource, desc } => {
            insert(*resource);
            if let Some(md::SrvDimension::AccelerationStructure {
                location: Some(location),
            }) = desc.as_ref().map(|desc| &desc.dimension)
            {
                insert(Some(location.resource));
            }
        }
        md::Descriptor::RenderTargetView { resource, .. }
        | md::Descriptor::DepthStencilView { resource, .. } => insert(*resource),
        md::Descriptor::UnorderedAccessView {
            resource,
            counter_resource,
            ..
        } => {
            insert(*resource);
            insert(*counter_resource);
        }
        md::Descriptor::SamplerFeedbackUnorderedAccessView { resource, feedback } => {
            insert(*resource);
            insert(*feedback);
        }
        md::Descriptor::Sampler(_) => {}
    }
}

fn frame_resource_ids(capture: &Capture, frame: u32) -> BTreeSet<ObjectId> {
    let Some(entry) = capture.frames.get(&frame) else {
        return BTreeSet::new();
    };
    let mut resources: BTreeSet<ObjectId> = entry
        .resource_states
        .keys()
        .chain(entry.resource_layouts.keys())
        .copied()
        .collect();
    if let Some(present) = &entry.present {
        resources.insert(present.image);
    }
    let descriptors = capture.descriptors_for_frame(frame);
    for command in entry.commands().chain(capture.acceleration_prestate.iter()) {
        let mut references = md::CommandReferences::default();
        md::collect_command_references(command, &mut references);
        for reference in references.into_references() {
            match reference {
                md::CommandReference::Resource(resource) => {
                    if !resource.is_none() {
                        resources.insert(resource);
                    }
                }
                md::CommandReference::Descriptor(reference) => {
                    if let Some(descriptor) = descriptors.get(&reference) {
                        descriptor_resources(descriptor, &mut resources);
                    }
                }
            }
        }
    }
    resources
}

fn build_relocation(
    capture: &Capture,
    state: &ReplayState,
    frame: u32,
) -> Result<Relocation, Error> {
    let mut relocation = Relocation::default();
    let mut captured_owners: BTreeMap<u64, ObjectId> = BTreeMap::new();
    let mut captured_ranges: BTreeMap<u64, (u64, ObjectId)> = BTreeMap::new();
    let frame_resources = frame_resource_ids(capture, frame);
    for (&resource, &captured_base) in &capture.buffer_addresses {
        if !frame_resources.contains(&resource) {
            continue;
        }
        let Some(entry) = state.resources.get(&resource) else {
            continue;
        };
        let Some(size) = entry.desc.buffer_size() else {
            continue;
        };
        if captured_base != 0
            && let Some(size) = capture
                .resources
                .get(&resource)
                .and_then(|entry| entry.resource.buffer_size())
            && size != 0
        {
            captured_ranges.insert(captured_base, (size, resource));
        }
        if captured_base == 0 || entry.gpu_base == 0 {
            continue;
        }
        if let Some(&previous) = captured_owners.get(&captured_base) {
            let previous_entry = capture.resources.get(&previous).expect("previous resource");
            let entry_capture = capture.resources.get(&resource).expect("resource");
            let previous_state = state.resources.get(&previous).expect("previous replay");
            if previous_state.gpu_base != entry.gpu_base {
                return Err(Error::Windows(format!(
                    "Direct3D 12 replay address conflict at 0x{captured_base:x}: resource {} ({:?}, created {}, placement {:?}, heap {}, replay 0x{:x}, size {}) and resource {} ({:?}, created {}, placement {:?}, heap {}, replay 0x{:x}, size {})",
                    previous.raw(),
                    previous_entry.resource.name,
                    previous_entry.created,
                    previous_entry.resource.placement,
                    previous_entry.resource.heap.name(),
                    previous_state.gpu_base,
                    previous_state.desc.buffer_size().unwrap_or(0),
                    resource.raw(),
                    entry_capture.resource.name,
                    entry_capture.created,
                    entry_capture.resource.placement,
                    entry_capture.resource.heap.name(),
                    entry.gpu_base,
                    entry.desc.buffer_size().unwrap_or(0)
                )));
            }
        } else {
            captured_owners.insert(captured_base, resource);
        }
        relocation.insert_address(captured_base, entry.gpu_base, size)?;
    }
    let mut declared = declare_buffer_patches(capture, frame, &captured_ranges)?;
    propagate_buffer_metadata(&declared.copies, &mut declared.patches, &mut declared.scans);
    relocation.buffer_patches = declared
        .patches
        .into_iter()
        .filter(|(_, positions)| !positions.is_empty())
        .map(|(resource, positions)| (resource, positions.into_iter().collect()))
        .collect();
    relocation.buffer_scan = declared
        .scans
        .into_iter()
        .filter(|(_, ranges)| !ranges.is_empty())
        .map(|(resource, ranges)| (resource, ranges.into_iter().collect()))
        .collect();
    for ((state_object, kind, name), captured) in &capture.state_object_identifiers {
        if !state.state_objects.contains_key(state_object) {
            continue;
        }
        let replay = replay_identifier(state, *state_object, *kind, name)?;
        relocation.insert_identifier(captured, &replay)?;
    }
    for (&id, heap) in &capture.descriptor_heaps {
        let Some(replay) = state.descriptor_heaps.get(&id) else {
            continue;
        };
        if heap.gpu_start == 0
            || heap.increment == 0
            || replay.gpu_start.ptr == 0
            || replay.increment == 0
        {
            continue;
        }
        relocation.descriptor_heaps.push(DescriptorHeapRelocation {
            captured_start: heap.gpu_start,
            captured_increment: heap.increment,
            count: heap.num_descriptors,
            replay_start: replay.gpu_start.ptr,
            replay_increment: replay.increment,
        });
    }
    let mut acceleration_destinations: BTreeSet<(ObjectId, u64)> = BTreeSet::new();
    if let Some(entry) = capture.frames.get(&frame) {
        for command in entry.commands().chain(capture.acceleration_prestate.iter()) {
            match command {
                md::Command::BuildRaytracingAccelerationStructure { build } => {
                    acceleration_destinations
                        .insert((build.destination.resource, build.destination.offset));
                }
                md::Command::CopyRaytracingAccelerationStructure { copy } => {
                    acceleration_destinations
                        .insert((copy.destination.resource, copy.destination.offset));
                }
                _ => {}
            }
        }
    }
    if let Some(entries) = capture.acceleration_contents.get(&frame) {
        for entry in entries {
            acceleration_destinations.insert((entry.resource, entry.offset));
        }
    }
    for (resource, offset) in acceleration_destinations {
        let Some(&captured_base) = capture.buffer_addresses.get(&resource) else {
            continue;
        };
        let Some(entry) = state.resources.get(&resource) else {
            continue;
        };
        if captured_base == 0 || entry.gpu_base == 0 {
            continue;
        }
        let captured = captured_base.saturating_add(offset);
        let replay = entry.gpu_base.saturating_add(offset);
        relocation.acceleration_addresses.insert(captured, replay);
        relocation
            .inverse_acceleration_addresses
            .insert(replay, captured);
    }
    for (&id, entry) in &capture.resources {
        if entry.resource.is_buffer()
            && !entry.resource.is_acceleration_structure_buffer()
            && entry
                .resource
                .buffer_size()
                .is_some_and(|size| size <= 64 * 1024 * 1024)
        {
            relocation.acceleration_scan.insert(id);
        }
    }
    relocation.host_write_patches = declare_host_write_patches(capture, frame, &relocation)?;
    Ok(relocation)
}

#[derive(Clone, Copy)]
struct BufferCopyEdge {
    source: ObjectId,
    destination: ObjectId,
    source_offset: u64,
    destination_offset: u64,
    size: u64,
}

fn buffer_content(capture: &Capture, frame: u32, resource: ObjectId) -> Option<&[u8]> {
    capture
        .content(frame, resource, ContentStage::End)
        .or_else(|| capture.content(frame, resource, ContentStage::Start))
}

fn read_u64_at(data: &[u8], offset: u64) -> Option<u64> {
    let start = usize::try_from(offset).ok()?;
    let end = start.checked_add(8)?;
    Some(u64::from_le_bytes(
        data.get(start..end)?.try_into().expect("eight bytes"),
    ))
}

fn read_u32_at(data: &[u8], offset: u64) -> Option<u32> {
    let start = usize::try_from(offset).ok()?;
    let end = start.checked_add(4)?;
    Some(u32::from_le_bytes(
        data.get(start..end)?.try_into().expect("four bytes"),
    ))
}

fn locate_captured_address(
    ranges: &BTreeMap<u64, (u64, ObjectId)>,
    address: u64,
) -> Option<(ObjectId, u64)> {
    let (&base, &(size, resource)) = ranges.range(..=address).next_back()?;
    (address - base < size).then_some((resource, address - base))
}

fn add_buffer_patch(patches: &mut BufferPatchMap, resource: ObjectId, offset: u64) {
    patches.entry(resource).or_default().insert(offset);
}

fn add_buffer_scan(scans: &mut BufferScanMap, resource: ObjectId, start: u64, end: u64) {
    if end > start {
        scans.entry(resource).or_default().insert((start, end));
    }
}

fn declare_sbt_payload_scans(
    scans: &mut BufferScanMap,
    resource: ObjectId,
    offset: u64,
    size: u64,
    stride: u64,
) {
    if size == 0 {
        return;
    }
    if stride == 0 {
        if size > 32 {
            add_buffer_scan(
                scans,
                resource,
                offset.saturating_add(32),
                offset.saturating_add(size),
            );
        }
        return;
    }
    let count = size / stride;
    for index in 0..count {
        let Some(base) = offset.checked_add(index.saturating_mul(stride)) else {
            break;
        };
        let remaining = size - index.saturating_mul(stride);
        let record_end = base.saturating_add(stride.min(remaining));
        if record_end > base.saturating_add(32) {
            add_buffer_scan(scans, resource, base.saturating_add(32), record_end);
        }
    }
}

fn declare_dispatch_rays_scans(desc: &md::DispatchRaysDesc, scans: &mut BufferScanMap) {
    if let Some(range) = desc.ray_generation {
        declare_sbt_payload_scans(
            scans,
            range.address.resource,
            range.address.offset,
            range.size,
            0,
        );
    }
    for table in [desc.miss, desc.hit_group, desc.callable]
        .into_iter()
        .flatten()
    {
        declare_sbt_payload_scans(
            scans,
            table.address.resource,
            table.address.offset,
            table.size,
            table.stride,
        );
    }
}

fn declare_indirect_dispatch_rays_scans(
    capture: &Capture,
    frame: u32,
    argument_buffer: ObjectId,
    record_offset: u64,
    captured_ranges: &BTreeMap<u64, (u64, ObjectId)>,
    scans: &mut BufferScanMap,
) -> Result<(), Error> {
    let content = buffer_content(capture, frame, argument_buffer).ok_or_else(|| {
        Error::Windows(format!(
            "Direct3D 12 indirect DispatchRays argument buffer #{} has no captured content, so its shader binding tables cannot be relocated",
            argument_buffer.raw()
        ))
    })?;
    let fields = [
        (
            std::mem::offset_of!(D3D12_DISPATCH_RAYS_DESC, RayGenerationShaderRecord) as u64,
            false,
        ),
        (
            std::mem::offset_of!(D3D12_DISPATCH_RAYS_DESC, MissShaderTable) as u64,
            true,
        ),
        (
            std::mem::offset_of!(D3D12_DISPATCH_RAYS_DESC, HitGroupTable) as u64,
            true,
        ),
        (
            std::mem::offset_of!(D3D12_DISPATCH_RAYS_DESC, CallableShaderTable) as u64,
            true,
        ),
    ];
    let range_size_offset =
        std::mem::offset_of!(D3D12_GPU_VIRTUAL_ADDRESS_RANGE, SizeInBytes) as u64;
    let range_stride_offset =
        std::mem::offset_of!(D3D12_GPU_VIRTUAL_ADDRESS_RANGE_AND_STRIDE, StrideInBytes) as u64;
    for (field_offset, strided) in fields {
        let base = record_offset.checked_add(field_offset).ok_or_else(|| {
            Error::Windows("Direct3D 12 indirect DispatchRays argument offset overflows".to_owned())
        })?;
        let address = read_u64_at(content, base).ok_or_else(|| {
            Error::Windows(format!(
                "Direct3D 12 indirect DispatchRays argument in buffer #{} does not cover the shader binding table address at offset {base}",
                argument_buffer.raw()
            ))
        })?;
        let size = read_u64_at(content, base.saturating_add(range_size_offset)).ok_or_else(|| {
            Error::Windows(format!(
                "Direct3D 12 indirect DispatchRays argument in buffer #{} does not cover the shader binding table size at offset {base}",
                argument_buffer.raw()
            ))
        })?;
        let stride = if strided {
            read_u64_at(content, base.saturating_add(range_stride_offset)).ok_or_else(|| {
                Error::Windows(format!(
                    "Direct3D 12 indirect DispatchRays argument in buffer #{} does not cover the shader binding table stride at offset {base}",
                    argument_buffer.raw()
                ))
            })?
        } else {
            0
        };
        if address == 0 || size == 0 {
            continue;
        }
        let (resource, offset) = locate_captured_address(captured_ranges, address).ok_or_else(|| {
            Error::Windows(format!(
                "Direct3D 12 indirect DispatchRays shader binding table address {address:#x} is not owned by any captured frame buffer"
            ))
        })?;
        declare_sbt_payload_scans(scans, resource, offset, size, stride);
    }
    Ok(())
}

fn indirect_pointer_offsets(signature: &md::CommandSignature) -> (Vec<u64>, bool) {
    let mut offsets = Vec::new();
    let mut cursor = 0u64;
    let mut has_dispatch_rays = false;
    for argument in &signature.arguments {
        let bytes = match argument {
            md::IndirectArgument::Draw
            | md::IndirectArgument::Dispatch
            | md::IndirectArgument::DispatchMesh => 12,
            md::IndirectArgument::DrawIndexed => 16,
            md::IndirectArgument::IndexBuffer => {
                offsets.push(cursor);
                16
            }
            md::IndirectArgument::VertexBuffer { .. } => {
                offsets.push(cursor);
                16
            }
            md::IndirectArgument::ConstantBufferView { .. }
            | md::IndirectArgument::ShaderResourceView { .. }
            | md::IndirectArgument::UnorderedAccessView { .. } => {
                offsets.push(cursor);
                8
            }
            md::IndirectArgument::Constant { count, .. } => u64::from(*count).saturating_mul(4),
            md::IndirectArgument::IncrementingConstant { .. } => 4,
            md::IndirectArgument::DispatchRays => {
                has_dispatch_rays = true;
                for offset in [
                    std::mem::offset_of!(D3D12_DISPATCH_RAYS_DESC, RayGenerationShaderRecord),
                    std::mem::offset_of!(D3D12_DISPATCH_RAYS_DESC, MissShaderTable),
                    std::mem::offset_of!(D3D12_DISPATCH_RAYS_DESC, HitGroupTable),
                    std::mem::offset_of!(D3D12_DISPATCH_RAYS_DESC, CallableShaderTable),
                ] {
                    offsets.push(cursor.saturating_add(offset as u64));
                }
                std::mem::size_of::<D3D12_DISPATCH_RAYS_DESC>() as u64
            }
        };
        cursor = cursor.saturating_add(bytes.max(1));
    }
    (offsets, has_dispatch_rays)
}

#[derive(Default)]
struct DeclaredBufferMetadata {
    patches: BufferPatchMap,
    scans: BufferScanMap,
    copies: Vec<BufferCopyEdge>,
}

fn declare_buffer_patches(
    capture: &Capture,
    frame: u32,
    captured_ranges: &BTreeMap<u64, (u64, ObjectId)>,
) -> Result<DeclaredBufferMetadata, Error> {
    let mut patches: BufferPatchMap = BTreeMap::new();
    let mut scans: BufferScanMap = BTreeMap::new();
    let mut copies = Vec::new();
    let Some(entry) = capture.frames.get(&frame) else {
        return Ok(DeclaredBufferMetadata {
            patches,
            scans,
            copies,
        });
    };
    for command in entry.commands().chain(capture.acceleration_prestate.iter()) {
        match command {
            md::Command::BuildRaytracingAccelerationStructure { build } => {
                if let md::AccelerationStructureInputs::TopLevel {
                    descs_layout,
                    num_descs,
                    instance_descs: Some(address),
                    ..
                } = &build.inputs
                {
                    if *num_descs == 0 {
                        continue;
                    }
                    if *descs_layout == 0 {
                        for index in 0..*num_descs {
                            let offset = address
                                .offset
                                .checked_add(u64::from(index).saturating_mul(64))
                                .and_then(|value| value.checked_add(56))
                                .ok_or_else(|| {
                                    Error::Windows(
                                        "Direct3D 12 instance descriptor offset overflows"
                                            .to_owned(),
                                    )
                                })?;
                            add_buffer_patch(&mut patches, address.resource, offset);
                        }
                    } else {
                        let content = buffer_content(capture, frame, address.resource).ok_or_else(
                            || {
                                Error::Windows(format!(
                                    "Direct3D 12 instance pointer buffer #{} has no captured content, so its acceleration structure references cannot be relocated",
                                    address.resource.raw()
                                ))
                            },
                        )?;
                        for index in 0..*num_descs {
                            let slot = address
                                .offset
                                .checked_add(u64::from(index).saturating_mul(8))
                                .ok_or_else(|| {
                                    Error::Windows(
                                        "Direct3D 12 instance pointer offset overflows".to_owned(),
                                    )
                                })?;
                            add_buffer_patch(&mut patches, address.resource, slot);
                            let pointer = read_u64_at(content, slot).ok_or_else(|| {
                                Error::Windows(format!(
                                    "Direct3D 12 instance pointer buffer #{} does not cover offset {slot}",
                                    address.resource.raw()
                                ))
                            })?;
                            if pointer == 0 {
                                continue;
                            }
                            let (target, target_offset) =
                                locate_captured_address(captured_ranges, pointer).ok_or_else(
                                    || {
                                        Error::Windows(format!(
                                            "Direct3D 12 instance pointer {pointer:#x} is not owned by any captured frame buffer"
                                        ))
                                    },
                                )?;
                            let field = target_offset.checked_add(56).ok_or_else(|| {
                                Error::Windows(
                                    "Direct3D 12 instance acceleration structure field overflows"
                                        .to_owned(),
                                )
                            })?;
                            add_buffer_patch(&mut patches, target, field);
                        }
                    }
                }
            }
            md::Command::DispatchRays { desc } => declare_dispatch_rays_scans(desc, &mut scans),
            md::Command::ExecuteIndirect {
                command_signature,
                max_command_count,
                argument_buffer,
                argument_buffer_offset,
                count_buffer,
                count_buffer_offset,
            } => {
                let Some(signature) = capture.command_signatures.get(command_signature) else {
                    continue;
                };
                let (pointer_offsets, has_dispatch_rays) = indirect_pointer_offsets(signature);
                if pointer_offsets.is_empty() && !has_dispatch_rays {
                    continue;
                }
                let stride = u64::from(signature.byte_stride);
                if stride == 0 {
                    continue;
                }
                let count = match count_buffer {
                    Some(buffer) => buffer_content(capture, frame, *buffer)
                        .and_then(|content| read_u32_at(content, *count_buffer_offset))
                        .map_or(*max_command_count, |count| count.min(*max_command_count)),
                    None => *max_command_count,
                };
                let buffer_size = capture
                    .resources
                    .get(argument_buffer)
                    .and_then(|entry| entry.resource.buffer_size());
                for index in 0..u64::from(count) {
                    let Some(record) =
                        argument_buffer_offset.checked_add(index.saturating_mul(stride))
                    else {
                        break;
                    };
                    if let Some(size) = buffer_size
                        && record.saturating_add(stride) > size
                    {
                        break;
                    }
                    for &pointer_offset in &pointer_offsets {
                        add_buffer_patch(
                            &mut patches,
                            *argument_buffer,
                            record.saturating_add(pointer_offset),
                        );
                    }
                    if has_dispatch_rays {
                        declare_indirect_dispatch_rays_scans(
                            capture,
                            frame,
                            *argument_buffer,
                            record,
                            captured_ranges,
                            &mut scans,
                        )?;
                    }
                }
            }
            md::Command::SetGraphicsRootBufferView {
                kind:
                    md::RootBufferViewKind::ShaderResource | md::RootBufferViewKind::UnorderedAccess,
                resource,
                ..
            }
            | md::Command::SetComputeRootBufferView {
                kind:
                    md::RootBufferViewKind::ShaderResource | md::RootBufferViewKind::UnorderedAccess,
                resource,
                ..
            } => {
                let Some(entry) = capture.resources.get(resource) else {
                    continue;
                };
                if !entry.resource.heap.is_cpu_accessible() {
                    continue;
                }
                let Some(size) = entry.resource.buffer_size() else {
                    continue;
                };
                if size > 0 {
                    add_buffer_scan(&mut scans, *resource, 0, size);
                }
            }
            md::Command::SetProgram {
                program:
                    md::SetProgram::WorkGraph {
                        node_local_root_arguments_table: Some(table),
                        ..
                    },
            } => {
                add_buffer_scan(
                    &mut scans,
                    table.address.resource,
                    table.address.offset,
                    table.address.offset.saturating_add(table.size),
                );
            }
            md::Command::CopyBufferRegion {
                destination,
                destination_offset,
                source,
                source_offset,
                size,
            } => {
                if *size > 0 {
                    copies.push(BufferCopyEdge {
                        source: *source,
                        destination: *destination,
                        source_offset: *source_offset,
                        destination_offset: *destination_offset,
                        size: *size,
                    });
                }
            }
            md::Command::CopyBufferRegions { regions } => {
                for region in regions {
                    if region.size > 0 {
                        copies.push(BufferCopyEdge {
                            source: region.source,
                            destination: region.destination,
                            source_offset: region.source_offset,
                            destination_offset: region.destination_offset,
                            size: region.size,
                        });
                    }
                }
            }
            md::Command::CopyResource {
                destination,
                source,
            } => {
                if let Some(size) = copy_resource_size(capture, *source, *destination) {
                    copies.push(BufferCopyEdge {
                        source: *source,
                        destination: *destination,
                        source_offset: 0,
                        destination_offset: 0,
                        size,
                    });
                }
            }
            md::Command::CopyResources { pairs } => {
                for pair in pairs {
                    if let Some(size) = copy_resource_size(capture, pair.source, pair.destination) {
                        copies.push(BufferCopyEdge {
                            source: pair.source,
                            destination: pair.destination,
                            source_offset: 0,
                            destination_offset: 0,
                            size,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    Ok(DeclaredBufferMetadata {
        patches,
        scans,
        copies,
    })
}

fn copy_resource_size(capture: &Capture, source: ObjectId, destination: ObjectId) -> Option<u64> {
    let source_size = capture.resources.get(&source)?.resource.buffer_size()?;
    let destination_size = capture
        .resources
        .get(&destination)?
        .resource
        .buffer_size()?;
    let size = source_size.min(destination_size);
    (size > 0).then_some(size)
}

fn propagate_buffer_metadata(
    copies: &[BufferCopyEdge],
    patches: &mut BufferPatchMap,
    scans: &mut BufferScanMap,
) {
    if copies.is_empty() {
        return;
    }
    let mut by_source: BTreeMap<ObjectId, Vec<usize>> = BTreeMap::new();
    let mut by_destination: BTreeMap<ObjectId, Vec<usize>> = BTreeMap::new();
    for (index, edge) in copies.iter().enumerate() {
        by_source.entry(edge.source).or_default().push(index);
        by_destination
            .entry(edge.destination)
            .or_default()
            .push(index);
    }
    let mut queue: std::collections::VecDeque<ObjectId> = std::collections::VecDeque::new();
    let mut queued: BTreeSet<ObjectId> = BTreeSet::new();
    for &resource in patches.keys().chain(scans.keys()) {
        if queued.insert(resource) {
            queue.push_back(resource);
        }
    }
    while let Some(resource) = queue.pop_front() {
        queued.remove(&resource);
        let resource_patches: Vec<u64> = patches
            .get(&resource)
            .map(|entries| entries.iter().copied().collect())
            .unwrap_or_default();
        let resource_scans: Vec<(u64, u64)> = scans
            .get(&resource)
            .map(|entries| entries.iter().copied().collect())
            .unwrap_or_default();
        for &index in by_source.get(&resource).into_iter().flatten() {
            let edge = copies[index];
            let source_end = edge.source_offset.saturating_add(edge.size);
            let mut changed = false;
            for &position in &resource_patches {
                if position < edge.source_offset || position >= source_end {
                    continue;
                }
                let mapped = edge
                    .destination_offset
                    .saturating_add(position - edge.source_offset);
                if patches.entry(edge.destination).or_default().insert(mapped) {
                    changed = true;
                }
            }
            for &(start, end) in &resource_scans {
                let start = start.max(edge.source_offset);
                let end = end.min(source_end);
                if start >= end {
                    continue;
                }
                let mapped = (
                    edge.destination_offset
                        .saturating_add(start - edge.source_offset),
                    edge.destination_offset
                        .saturating_add(end - edge.source_offset),
                );
                if scans.entry(edge.destination).or_default().insert(mapped) {
                    changed = true;
                }
            }
            if changed && queued.insert(edge.destination) {
                queue.push_back(edge.destination);
            }
        }
        for &index in by_destination.get(&resource).into_iter().flatten() {
            let edge = copies[index];
            let destination_end = edge.destination_offset.saturating_add(edge.size);
            let mut changed = false;
            for &position in &resource_patches {
                if position < edge.destination_offset || position >= destination_end {
                    continue;
                }
                let mapped = edge
                    .source_offset
                    .saturating_add(position - edge.destination_offset);
                if patches.entry(edge.source).or_default().insert(mapped) {
                    changed = true;
                }
            }
            for &(start, end) in &resource_scans {
                let start = start.max(edge.destination_offset);
                let end = end.min(destination_end);
                if start >= end {
                    continue;
                }
                let mapped = (
                    edge.source_offset
                        .saturating_add(start - edge.destination_offset),
                    edge.source_offset
                        .saturating_add(end - edge.destination_offset),
                );
                if scans.entry(edge.source).or_default().insert(mapped) {
                    changed = true;
                }
            }
            if changed && queued.insert(edge.source) {
                queue.push_back(edge.source);
            }
        }
    }
}

fn push_warning(warnings: &mut Vec<String>, message: &str) -> bool {
    if warnings.iter().any(|existing| existing == message) {
        return false;
    }
    warnings.push(message.to_owned());
    true
}

fn heap_is_cross_adapter(state: &ReplayState, heap: ObjectId) -> bool {
    state.memory_heaps.get(&heap).is_some_and(|heap| {
        let desc = unsafe { heap.GetDesc() };
        desc.Flags.0 & D3D12_HEAP_FLAG_SHARED_CROSS_ADAPTER.0 != 0
    })
}

fn standard_swizzle_requires_fallback(
    desc: &md::ResourceDesc,
    device_supports_swizzle: bool,
    cross_adapter_placed: bool,
) -> bool {
    let standard_swizzle = matches!(
        &desc.kind,
        md::ResourceKind::Texture(texture)
            if texture.layout == md::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE
    );
    standard_swizzle && !device_supports_swizzle && !cross_adapter_placed
}

fn apply_standard_swizzle_fallback(desc: &mut md::ResourceDesc) -> bool {
    let md::ResourceKind::Texture(texture) = &mut desc.kind else {
        return false;
    };
    texture.layout = 0;
    let reference_only = desc.flags
        & (D3D12_RESOURCE_FLAG_VIDEO_DECODE_REFERENCE_ONLY.0
            | D3D12_RESOURCE_FLAG_VIDEO_ENCODE_REFERENCE_ONLY.0) as u32
        != 0;
    let deny_shader_resource = D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE.0 as u32;
    if reference_only && desc.flags & deny_shader_resource == 0 {
        desc.flags |= deny_shader_resource;
        return true;
    }
    false
}

fn strip_cross_adapter_resource_flags(desc: &mut md::ResourceDesc) -> bool {
    const SHARED_HEAP_FLAGS: u32 =
        (D3D12_HEAP_FLAG_SHARED.0 | D3D12_HEAP_FLAG_SHARED_CROSS_ADAPTER.0) as u32;
    const ALLOW_CROSS_ADAPTER: u32 = D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER.0 as u32;
    if desc.flags & ALLOW_CROSS_ADAPTER == 0 && desc.heap_flags & SHARED_HEAP_FLAGS == 0 {
        return false;
    }
    desc.flags &= !ALLOW_CROSS_ADAPTER;
    desc.heap_flags &= !SHARED_HEAP_FLAGS;
    if let md::ResourceKind::Texture(texture) = &mut desc.kind
        && texture.layout == 1
    {
        texture.layout = 0;
    }
    true
}

fn create_resource(
    state: &ReplayState,
    desc: &md::ResourceDesc,
    protected: Option<&ID3D12ProtectedResourceSession>,
    warnings: &mut Vec<String>,
    capabilities: &mut Vec<CapabilityDiagnostic>,
) -> Result<ReplayResource, Error> {
    let mut effective = desc.clone();
    effective.heap_flags &= !(D3D12_HEAP_FLAG_CREATE_NOT_RESIDENT.0 as u32);
    let cross_adapter_placed = matches!(
        &desc.placement,
        md::ResourcePlacement::Placed { heap, .. } if heap_is_cross_adapter(state, *heap)
    );
    if !cross_adapter_placed && strip_cross_adapter_resource_flags(&mut effective) {
        let message = "shared or cross-adapter Direct3D 12 resources were recreated locally without cross-adapter sharing flags";
        if push_warning(warnings, message) {
            capabilities.push(CapabilityDiagnostic::degraded(
                GraphicsApi::Direct3D12,
                "cross-adapter-sharing",
                "cross-adapter resource flags",
                CapabilityAction::ClearFeature,
                message,
            ));
        }
    }
    if standard_swizzle_requires_fallback(
        &effective,
        standard_swizzle_supported(&state.device),
        cross_adapter_placed,
    ) {
        let message = if apply_standard_swizzle_fallback(&mut effective) {
            "replay device does not support the Direct3D 12 64KB standard swizzle texture layout, so standard swizzle textures were recreated with layout UNKNOWN and video reference-only resources gained DENY_SHADER_RESOURCE"
        } else {
            "replay device does not support the Direct3D 12 64KB standard swizzle texture layout, so standard swizzle textures were recreated with layout UNKNOWN and their captured content uploaded linearly"
        };
        if push_warning(warnings, message) {
            capabilities.push(CapabilityDiagnostic::degraded(
                GraphicsApi::Direct3D12,
                "standard-swizzle",
                "64KB standard swizzle texture layout",
                CapabilityAction::ClearFeature,
                message,
            ));
        }
    }
    let guid_layout = matches!(
        &effective.kind,
        md::ResourceKind::Texture(texture) if texture.guid_layout().is_some()
    );
    let raw_device = Interface::as_raw(&state.device);
    let use_guid_device =
        guid_layout && unsafe { agility::supports_interface(raw_device, &agility::IID_DEVICE16) };
    if guid_layout && !use_guid_device {
        let message = "replay device does not expose ID3D12Device16, so GUID texture layout resources were recreated with layout UNKNOWN and their captured content";
        if push_warning(warnings, message) {
            capabilities.push(CapabilityDiagnostic::degraded(
                GraphicsApi::Direct3D12,
                "guid-texture-layout",
                "ID3D12Device16",
                CapabilityAction::ClearFeature,
                message,
            ));
        }
        if let md::ResourceKind::Texture(texture) = &mut effective.kind {
            texture.layout = 0;
            texture.layout_guid = None;
        }
        effective.flags &= !0x8;
    }
    let windows_desc = resource::resource_to_windows(&effective);
    let windows_desc1 = resource::resource_to_windows1(&effective);
    let has_mip_region = matches!(
        &effective.kind,
        md::ResourceKind::Texture(texture) if texture.mip_region().is_some()
    );
    let clear = effective.clear.map(resource::clear_to_windows);
    let clear_pointer = clear.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
    let vtable = device_vtable(&state.device);
    let session_pointer = protected.map_or(std::ptr::null_mut(), Interface::as_raw);
    let initial_state = if effective.is_buffer() && !effective.is_acceleration_structure_buffer() {
        D3D12_RESOURCE_STATE_COMMON
    } else {
        D3D12_RESOURCE_STATES(effective.initial_state as i32)
    };
    let mut raw: *mut c_void = std::ptr::null_mut();
    let result = if use_guid_device {
        let layout = desc.initial_layout.ok_or_else(|| {
            Error::Windows(
                "Direct3D 12 GUID texture layout resource was captured without an initial barrier layout"
                    .to_owned(),
            )
        })?;
        let desc2 = resource::resource_to_windows2(desc);
        let castable: Vec<DXGI_FORMAT> = desc
            .castable_formats
            .iter()
            .map(|format| DXGI_FORMAT(*format as i32))
            .collect();
        let castable_count = castable.len() as u32;
        let castable_pointer = if castable.is_empty() {
            std::ptr::null()
        } else {
            castable.as_ptr()
        };
        match desc.placement {
            md::ResourcePlacement::Committed => {
                let properties = resource::heap_properties(desc.heap);
                unsafe {
                    agility::create_committed_resource4(
                        raw_device,
                        &properties,
                        D3D12_HEAP_FLAGS(desc.heap_flags as i32),
                        &desc2,
                        D3D12_BARRIER_LAYOUT(layout as i32),
                        clear_pointer,
                        session_pointer,
                        castable_count,
                        castable_pointer,
                        &ID3D12Resource::IID,
                        &mut raw,
                    )
                }
            }
            md::ResourcePlacement::Placed { heap, offset } => {
                let heap_ref = state
                    .memory_heaps
                    .get(&heap)
                    .ok_or(Error::MissingHeap { heap: heap.raw() })?;
                unsafe {
                    agility::create_placed_resource3(
                        raw_device,
                        Interface::as_raw(heap_ref),
                        offset,
                        &desc2,
                        D3D12_BARRIER_LAYOUT(layout as i32),
                        clear_pointer,
                        castable_count,
                        castable_pointer,
                        &ID3D12Resource::IID,
                        &mut raw,
                    )
                }
            }
            md::ResourcePlacement::Reserved => {
                return Err(Error::Windows(
                    "Direct3D 12 GUID texture layout cannot be recreated as a reserved resource"
                        .to_owned(),
                ));
            }
        }
    } else if let Some(layout) = effective.initial_layout {
        let castable: Vec<DXGI_FORMAT> = effective
            .castable_formats
            .iter()
            .map(|format| DXGI_FORMAT(*format as i32))
            .collect();
        let castable_count = castable.len() as u32;
        let castable_pointer = if castable.is_empty() {
            std::ptr::null()
        } else {
            castable.as_ptr()
        };
        let vtable10 = unsafe { &**(raw_device as *const *const ID3D12Device10_Vtbl) };
        match effective.placement {
            md::ResourcePlacement::Committed => {
                let properties = resource::heap_properties(effective.heap);
                unsafe {
                    (vtable10.CreateCommittedResource3)(
                        raw_device,
                        &properties,
                        D3D12_HEAP_FLAGS(effective.heap_flags as i32),
                        &windows_desc1,
                        D3D12_BARRIER_LAYOUT(layout as i32),
                        clear_pointer,
                        session_pointer,
                        castable_count,
                        castable_pointer,
                        &ID3D12Resource::IID,
                        &mut raw,
                    )
                }
            }
            md::ResourcePlacement::Placed { heap, offset } => {
                let heap_ref = state
                    .memory_heaps
                    .get(&heap)
                    .ok_or(Error::MissingHeap { heap: heap.raw() })?;
                unsafe {
                    (vtable10.CreatePlacedResource2)(
                        raw_device,
                        Interface::as_raw(heap_ref),
                        offset,
                        &windows_desc1,
                        D3D12_BARRIER_LAYOUT(layout as i32),
                        clear_pointer,
                        castable_count,
                        castable_pointer,
                        &ID3D12Resource::IID,
                        &mut raw,
                    )
                }
            }
            md::ResourcePlacement::Reserved => unsafe {
                (vtable10.CreateReservedResource2)(
                    raw_device,
                    &windows_desc,
                    D3D12_BARRIER_LAYOUT(layout as i32),
                    clear_pointer,
                    session_pointer,
                    castable_count,
                    castable_pointer,
                    &ID3D12Resource::IID,
                    &mut raw,
                )
            },
        }
    } else if has_mip_region {
        let vtable8 = unsafe { &**(raw_device as *const *const ID3D12Device8_Vtbl) };
        match effective.placement {
            md::ResourcePlacement::Committed => {
                let properties = resource::heap_properties(effective.heap);
                unsafe {
                    (vtable8.CreateCommittedResource2)(
                        raw_device,
                        &properties,
                        D3D12_HEAP_FLAGS(effective.heap_flags as i32),
                        &windows_desc1,
                        initial_state,
                        clear_pointer,
                        session_pointer,
                        &ID3D12Resource::IID,
                        &mut raw,
                    )
                }
            }
            md::ResourcePlacement::Placed { heap, offset } => {
                let heap_ref = state
                    .memory_heaps
                    .get(&heap)
                    .ok_or(Error::MissingHeap { heap: heap.raw() })?;
                unsafe {
                    (vtable8.CreatePlacedResource1)(
                        raw_device,
                        Interface::as_raw(heap_ref),
                        offset,
                        &windows_desc1,
                        initial_state,
                        clear_pointer,
                        &ID3D12Resource::IID,
                        &mut raw,
                    )
                }
            }
            md::ResourcePlacement::Reserved => {
                return Err(Error::Windows(
                    "Direct3D 12 resource with a sampler feedback mip region cannot be recreated as a reserved resource"
                        .to_owned(),
                ));
            }
        }
    } else {
        match effective.placement {
            md::ResourcePlacement::Committed => {
                let properties = resource::heap_properties(effective.heap);
                if protected.is_some() {
                    let vtable = unsafe { &**(raw_device as *const *const ID3D12Device4_Vtbl) };
                    unsafe {
                        (vtable.CreateCommittedResource1)(
                            raw_device,
                            &properties,
                            D3D12_HEAP_FLAGS(effective.heap_flags as i32),
                            &windows_desc,
                            initial_state,
                            clear_pointer,
                            session_pointer,
                            &ID3D12Resource::IID,
                            &mut raw,
                        )
                    }
                } else {
                    unsafe {
                        (vtable.CreateCommittedResource)(
                            raw_device,
                            &properties,
                            D3D12_HEAP_FLAGS(effective.heap_flags as i32),
                            &windows_desc,
                            initial_state,
                            clear_pointer,
                            &ID3D12Resource::IID,
                            &mut raw,
                        )
                    }
                }
            }
            md::ResourcePlacement::Placed { heap, offset } => {
                let heap_ref = state
                    .memory_heaps
                    .get(&heap)
                    .ok_or(Error::MissingHeap { heap: heap.raw() })?;
                unsafe {
                    (vtable.CreatePlacedResource)(
                        raw_device,
                        Interface::as_raw(heap_ref),
                        offset,
                        &windows_desc,
                        initial_state,
                        clear_pointer,
                        &ID3D12Resource::IID,
                        &mut raw,
                    )
                }
            }
            md::ResourcePlacement::Reserved => {
                if protected.is_some() {
                    let vtable = unsafe { &**(raw_device as *const *const ID3D12Device4_Vtbl) };
                    unsafe {
                        (vtable.CreateReservedResource1)(
                            raw_device,
                            &windows_desc,
                            initial_state,
                            clear_pointer,
                            session_pointer,
                            &ID3D12Resource::IID,
                            &mut raw,
                        )
                    }
                } else {
                    unsafe {
                        (vtable.CreateReservedResource)(
                            raw_device,
                            &windows_desc,
                            initial_state,
                            clear_pointer,
                            &ID3D12Resource::IID,
                            &mut raw,
                        )
                    }
                }
            }
        }
    };
    if result.0 < 0 || raw.is_null() {
        return Err(Error::Windows(format!(
            "resource creation failed: 0x{:08x}",
            result.0
        )));
    }
    let resource = unsafe { ID3D12Resource::from_raw(raw) };
    let gpu_base = if effective.is_buffer() {
        unsafe { resource.GetGPUVirtualAddress() }
    } else {
        0
    };
    let count = effective.subresource_count() as usize;
    Ok(ReplayResource {
        resource,
        desc: effective.clone(),
        gpu_base,
        states: vec![initial_state.0 as u32; count],
        layouts: vec![effective.initial_layout; count],
    })
}

fn clear_descriptor(state: &ReplayState, reference: md::DescriptorRef) -> Result<(), Error> {
    let heap = state
        .descriptor_heaps
        .get(&reference.heap)
        .ok_or(Error::MissingDescriptorHeap {
            heap: reference.heap.raw(),
        })?;
    let handle = state.cpu_handle(reference)?;
    let device_raw = Interface::as_raw(&state.device);
    let vtable = device_vtable(&state.device);
    match heap.desc.heap_type {
        0 => unsafe {
            (vtable.CreateShaderResourceView)(
                device_raw,
                std::ptr::null_mut(),
                std::ptr::null(),
                handle,
            )
        },
        1 => {
            let desc = D3D12_SAMPLER_DESC {
                Filter: D3D12_FILTER_MIN_MAG_MIP_POINT,
                AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                MipLODBias: 0.0,
                MaxAnisotropy: 1,
                ComparisonFunc: D3D12_COMPARISON_FUNC_ALWAYS,
                BorderColor: [0.0; 4],
                MinLOD: 0.0,
                MaxLOD: f32::MAX,
            };
            unsafe { (vtable.CreateSampler)(device_raw, &desc, handle) };
        }
        2 => unsafe {
            (vtable.CreateRenderTargetView)(
                device_raw,
                std::ptr::null_mut(),
                std::ptr::null(),
                handle,
            )
        },
        3 => unsafe {
            (vtable.CreateDepthStencilView)(
                device_raw,
                std::ptr::null_mut(),
                std::ptr::null(),
                handle,
            )
        },
        heap_type => {
            return Err(Error::Windows(format!(
                "descriptor heap {} has unsupported type {heap_type}",
                reference.heap.raw()
            )));
        }
    }
    Ok(())
}

fn prepare_clear_uav(
    state: &mut ReplayState,
    list: &ID3D12GraphicsCommandList,
    descriptor: Option<&md::Descriptor>,
    gpu_view: md::DescriptorRef,
    cpu_view: md::DescriptorRef,
) -> Result<
    (
        D3D12_GPU_DESCRIPTOR_HANDLE,
        D3D12_CPU_DESCRIPTOR_HANDLE,
        Option<Vec<ID3D12DescriptorHeap>>,
    ),
    Error,
> {
    let Some(descriptor) = descriptor else {
        return Ok((
            state.gpu_handle(gpu_view)?,
            state.cpu_handle(cpu_view)?,
            None,
        ));
    };
    let (gpu_heap, gpu, cpu) = state.scratch_descriptor_pair(descriptor)?;
    let restore = state
        .bound_heaps
        .iter()
        .map(|heap| {
            state
                .descriptor_heaps
                .get(heap)
                .map(|entry| entry.heap.clone())
                .ok_or(Error::MissingDescriptorHeap { heap: heap.raw() })
        })
        .collect::<Result<Vec<_>, _>>()?;
    unsafe { list.SetDescriptorHeaps(&[Some(gpu_heap)]) };
    Ok((gpu, cpu, Some(restore)))
}

fn restore_clear_uav_heaps(
    list: &ID3D12GraphicsCommandList,
    restore: Option<Vec<ID3D12DescriptorHeap>>,
) {
    if let Some(restore) = restore {
        let heaps: Vec<Option<ID3D12DescriptorHeap>> = restore.into_iter().map(Some).collect();
        unsafe { list.SetDescriptorHeaps(&heaps) };
    }
}

fn apply_descriptor_writes(
    state: &mut ReplayState,
    writes: &[md::DescriptorWrite],
) -> Result<(), Error> {
    for write in writes {
        match &write.descriptor {
            Some(descriptor) => {
                create_descriptor(state, write.reference, descriptor)?;
                match view_descriptor_resource(descriptor) {
                    Some(resource) => {
                        state.view_resources.insert(write.reference, resource);
                    }
                    None => {
                        state.view_resources.remove(&write.reference);
                    }
                }
            }
            None => {
                clear_descriptor(state, write.reference)?;
                state.view_resources.remove(&write.reference);
            }
        }
    }
    Ok(())
}

fn create_descriptor(
    state: &ReplayState,
    reference: md::DescriptorRef,
    descriptor: &md::Descriptor,
) -> Result<(), Error> {
    create_descriptor_at(state, state.cpu_handle(reference)?, descriptor)
}

fn create_descriptor_at(
    state: &ReplayState,
    handle: D3D12_CPU_DESCRIPTOR_HANDLE,
    descriptor: &md::Descriptor,
) -> Result<(), Error> {
    let device_raw = Interface::as_raw(&state.device);
    let vtable = device_vtable(&state.device);
    match descriptor {
        md::Descriptor::ConstantBufferView {
            buffer,
            offset,
            size,
        } => {
            let desc = match buffer {
                Some(buffer) => {
                    let entry = state.resources.get(buffer).ok_or(Error::MissingResource {
                        resource: buffer.raw(),
                    })?;
                    Some(D3D12_CONSTANT_BUFFER_VIEW_DESC {
                        BufferLocation: entry.gpu_base + *offset,
                        SizeInBytes: *size,
                    })
                }
                None => None,
            };
            let pointer = desc.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
            unsafe { (vtable.CreateConstantBufferView)(device_raw, pointer, handle) };
        }
        md::Descriptor::ShaderResourceView { resource, desc } => {
            let raw = match resource {
                Some(id) => state.resource_raw(*id)?,
                None => std::ptr::null_mut(),
            };
            let acceleration_structure_location = match desc {
                Some(desc) => match desc.dimension {
                    md::SrvDimension::AccelerationStructure {
                        location: Some(location),
                    } => state.buffer_address(location)?,
                    _ => 0,
                },
                None => 0,
            };
            if let Some(byte_offset) = desc.and_then(view::byte_offset_srv_desc) {
                let result = unsafe {
                    agility::device15_try_create_shader_resource_view(
                        device_raw,
                        raw,
                        (&byte_offset as *const view::ByteOffsetSrvDesc)
                            .cast::<D3D12_SHADER_RESOURCE_VIEW_DESC>(),
                        handle,
                    )
                };
                if result.0 < 0 {
                    return Err(Error::Windows(format!(
                        "TryCreateShaderResourceView failed for byte-offset view: 0x{:08x}",
                        result.0
                    )));
                }
            } else {
                let view_desc: Option<D3D12_SHADER_RESOURCE_VIEW_DESC> =
                    desc.map(|desc| view::srv_to_windows(desc, acceleration_structure_location));
                let pointer = view_desc
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref);
                unsafe { (vtable.CreateShaderResourceView)(device_raw, raw, pointer, handle) };
            }
        }
        md::Descriptor::UnorderedAccessView {
            resource,
            counter_resource,
            desc,
        } => {
            let raw = match resource {
                Some(id) => state.resource_raw(*id)?,
                None => std::ptr::null_mut(),
            };
            let counter = match counter_resource {
                Some(id) => state.resource_raw(*id)?,
                None => std::ptr::null_mut(),
            };
            if let Some(byte_offset) = desc.and_then(view::byte_offset_uav_desc) {
                let result = unsafe {
                    agility::device15_try_create_unordered_access_view(
                        device_raw,
                        raw,
                        counter,
                        (&byte_offset as *const view::ByteOffsetUavDesc)
                            .cast::<D3D12_UNORDERED_ACCESS_VIEW_DESC>(),
                        handle,
                    )
                };
                if result.0 < 0 {
                    return Err(Error::Windows(format!(
                        "TryCreateUnorderedAccessView failed for byte-offset view: 0x{:08x}",
                        result.0
                    )));
                }
            } else {
                let view_desc: Option<D3D12_UNORDERED_ACCESS_VIEW_DESC> =
                    desc.map(view::uav_to_windows);
                let pointer = view_desc
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref);
                unsafe {
                    (vtable.CreateUnorderedAccessView)(device_raw, raw, counter, pointer, handle)
                };
            }
        }
        md::Descriptor::RenderTargetView { resource, desc } => {
            let raw = match resource {
                Some(id) => state.resource_raw(*id)?,
                None => std::ptr::null_mut(),
            };
            let view_desc: Option<D3D12_RENDER_TARGET_VIEW_DESC> = desc.map(view::rtv_to_windows);
            let pointer = view_desc
                .as_ref()
                .map_or(std::ptr::null(), std::ptr::from_ref);
            unsafe { (vtable.CreateRenderTargetView)(device_raw, raw, pointer, handle) };
        }
        md::Descriptor::DepthStencilView { resource, desc } => {
            let raw = match resource {
                Some(id) => state.resource_raw(*id)?,
                None => std::ptr::null_mut(),
            };
            let view_desc: Option<D3D12_DEPTH_STENCIL_VIEW_DESC> = desc.map(view::dsv_to_windows);
            let pointer = view_desc
                .as_ref()
                .map_or(std::ptr::null(), std::ptr::from_ref);
            unsafe { (vtable.CreateDepthStencilView)(device_raw, raw, pointer, handle) };
        }
        md::Descriptor::Sampler(desc) => {
            if view::sampler_requires_windows2(desc) {
                let windows_desc = view::sampler_to_windows2(*desc);
                let vtable11 = unsafe { &**(device_raw as *const *const ID3D12Device11_Vtbl) };
                unsafe { (vtable11.CreateSampler2)(device_raw, &windows_desc, handle) };
            } else {
                let windows_desc = view::sampler_to_windows(*desc);
                unsafe { (vtable.CreateSampler)(device_raw, &windows_desc, handle) };
            }
        }
        md::Descriptor::SamplerFeedbackUnorderedAccessView { resource, feedback } => {
            let raw = match resource {
                Some(id) => state.resource_raw(*id)?,
                None => std::ptr::null_mut(),
            };
            let feedback_raw = match feedback {
                Some(id) => state.resource_raw(*id)?,
                None => std::ptr::null_mut(),
            };
            let vtable8 = unsafe { &**(device_raw as *const *const ID3D12Device8_Vtbl) };
            unsafe {
                (vtable8.CreateSamplerFeedbackUnorderedAccessView)(
                    device_raw,
                    raw,
                    feedback_raw,
                    handle,
                )
            };
        }
    }
    Ok(())
}

fn create_buffer(
    device: &ID3D12Device,
    heap: md::HeapType,
    size: u64,
    initial: D3D12_RESOURCE_STATES,
) -> Result<ID3D12Resource, Error> {
    let properties = resource::heap_properties(heap);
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
                initial,
                None,
                &mut resource,
            )
            .map_err(windows_error("CreateCommittedResource"))?;
    }
    resource
        .ok_or_else(|| Error::Windows("CreateCommittedResource returned no resource".to_owned()))
}

fn map_write(resource: &ID3D12Resource, data: &[u8]) -> Result<(), Error> {
    let mut pointer: *mut c_void = std::ptr::null_mut();
    unsafe {
        resource
            .Map(0, None, Some(&mut pointer))
            .map_err(windows_error("Map write"))?;
        if !data.is_empty() {
            std::ptr::copy_nonoverlapping(data.as_ptr(), pointer.cast::<u8>(), data.len());
        }
        resource.Unmap(0, None);
    }
    Ok(())
}

fn create_restore_staging(device: &ID3D12Device, data: &[u8]) -> Result<ID3D12Resource, Error> {
    let size = (data.len() as u64)
        .checked_add(multisample::RESTORE_BUFFER_PADDING)
        .ok_or_else(|| Error::Windows("multisample restore staging size overflow".to_owned()))?;
    let length = usize::try_from(size).map_err(|_| {
        Error::Windows("multisample restore staging size exceeds this host".to_owned())
    })?;
    let mut padded = vec![0u8; length];
    padded[..data.len()].copy_from_slice(data);
    let staging = create_buffer(
        device,
        md::HeapType::Upload,
        size,
        D3D12_RESOURCE_STATE_GENERIC_READ,
    )?;
    map_write(&staging, &padded)?;
    Ok(staging)
}

fn map_write_range(resource: &ID3D12Resource, offset: u64, data: &[u8]) -> Result<(), Error> {
    let mut pointer: *mut c_void = std::ptr::null_mut();
    unsafe {
        resource
            .Map(0, None, Some(&mut pointer))
            .map_err(windows_error("Map host write"))?;
        if !data.is_empty() {
            std::ptr::copy_nonoverlapping(
                data.as_ptr(),
                pointer.cast::<u8>().add(offset as usize),
                data.len(),
            );
        }
        let written = D3D12_RANGE {
            Begin: offset as usize,
            End: offset as usize + data.len(),
        };
        resource.Unmap(0, Some(&written));
    }
    Ok(())
}

fn declare_host_write_patches(
    capture: &Capture,
    frame: u32,
    relocation: &Relocation,
) -> Result<HostWritePatchMap, Error> {
    let mut patches: BTreeMap<(usize, ObjectId), BTreeMap<u64, [u8; 8]>> = BTreeMap::new();
    let mut mirrors: BTreeMap<ObjectId, Option<Vec<u8>>> = BTreeMap::new();
    let Some(frame_entry) = capture.frames.get(&frame) else {
        return Ok(BTreeMap::new());
    };
    for (submission_index, submission) in frame_entry.submissions.iter().enumerate() {
        let md::Submission::HostWrite {
            resource,
            offset,
            data,
        } = submission
        else {
            continue;
        };
        if data.is_empty() {
            continue;
        }
        let positions = relocation
            .buffer_patches
            .get(resource)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let ranges = relocation
            .buffer_scan
            .get(resource)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let accelerated = relocation.acceleration_scan.contains(resource);
        if positions.is_empty() && ranges.is_empty() && !accelerated {
            continue;
        }
        let mirror = mirrors.entry(*resource).or_insert_with(|| {
            capture
                .content(frame, *resource, ContentStage::Start)
                .or_else(|| capture.content(frame, *resource, ContentStage::End))
                .map(<[u8]>::to_vec)
        });
        let write_start = *offset;
        let write_end = offset.saturating_add(data.len() as u64);
        let Some(bytes) = mirror.as_mut() else {
            for &position in positions {
                if position.saturating_add(8) > write_start && position < write_end {
                    let full = position >= write_start && position.saturating_add(8) <= write_end;
                    if !full {
                        return Err(Error::Windows(format!(
                            "Direct3D 12 host write at offset {offset} to buffer #{} partially updates a relocated device address at offset {position} without captured buffer content to reconstruct the field",
                            resource.raw()
                        )));
                    }
                }
            }
            continue;
        };
        let Some(start) = usize::try_from(write_start).ok() else {
            continue;
        };
        let Some(end) = usize::try_from(write_end).ok() else {
            continue;
        };
        if end > bytes.len() {
            continue;
        }
        bytes[start..end].copy_from_slice(data);
        let mut candidates: BTreeMap<u64, bool> = BTreeMap::new();
        for &position in positions {
            if position.saturating_add(8) > write_start
                && position < write_end
                && (position < write_start || position.saturating_add(8) > write_end)
            {
                candidates.insert(position, true);
            }
        }
        let add_word = |candidates: &mut BTreeMap<u64, bool>, offset: u64| {
            if offset.is_multiple_of(8)
                && offset.saturating_add(8) > write_start
                && offset < write_end
                && (offset < write_start || offset.saturating_add(8) > write_end)
                && offset.saturating_add(8) <= bytes.len() as u64
            {
                candidates.entry(offset).or_insert(false);
            }
        };
        if accelerated {
            let first = write_start & !7;
            let last = write_end.saturating_add(7) & !7;
            let mut word = first;
            while word < last {
                add_word(&mut candidates, word);
                word = word.saturating_add(8);
            }
        }
        for &(range_start, range_end) in ranges {
            let first = range_start.max(write_start & !7).div_ceil(8) * 8;
            let last = range_end.min(write_end.saturating_add(7) & !7);
            let mut word = first;
            while word < last && word.saturating_add(8) <= range_end {
                add_word(&mut candidates, word);
                word = word.saturating_add(8);
            }
        }
        for (field_offset, declared) in candidates {
            let Some(field_start) = usize::try_from(field_offset).ok() else {
                continue;
            };
            let Some(field_end) = field_start.checked_add(8) else {
                continue;
            };
            let Some(slice) = bytes.get(field_start..field_end) else {
                continue;
            };
            let mut value = u64::from_le_bytes(slice.try_into().expect("eight byte field"));
            if accelerated
                && field_offset.is_multiple_of(8)
                && let Some(&target) = relocation.acceleration_addresses.get(&value)
            {
                value = target;
            }
            if declared {
                if let Some(target) = lookup_address(&relocation.addresses, value) {
                    value = target;
                }
            } else if ranges.iter().any(|&(range_start, range_end)| {
                field_offset.is_multiple_of(8)
                    && field_offset >= range_start.div_ceil(8) * 8
                    && field_offset.saturating_add(8) <= range_end
            }) && let Some(target) = lookup_address(&relocation.addresses, value)
                .or_else(|| relocate_descriptor_handle(value, &relocation.descriptor_heaps, false))
            {
                value = target;
            }
            patches
                .entry((submission_index, *resource))
                .or_default()
                .insert(field_offset, value.to_le_bytes());
        }
    }
    Ok(patches
        .into_iter()
        .map(|(key, entries)| {
            (
                key,
                entries
                    .into_iter()
                    .map(|(offset, bytes)| (offset, bytes.to_vec()))
                    .collect(),
            )
        })
        .collect())
}

fn map_read(resource: &ID3D12Resource, size: u64) -> Result<Vec<u8>, Error> {
    let length = usize::try_from(size)
        .map_err(|_| Error::Windows(format!("readback size {size} does not fit this host")))?;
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
            .map_err(windows_error("Map read"))?;
        if length != 0 {
            std::ptr::copy_nonoverlapping(pointer.cast::<u8>(), data.as_mut_ptr(), length);
        }
        resource.Unmap(0, Some(&empty));
    }
    Ok(data)
}

fn transition_barrier(
    resource: *mut c_void,
    subresource: u32,
    before: u32,
    after: u32,
    flags: u32,
) -> D3D12_RESOURCE_BARRIER {
    let transition = D3D12_RESOURCE_TRANSITION_BARRIER {
        pResource: unsafe { resource_option(resource) },
        Subresource: subresource,
        StateBefore: D3D12_RESOURCE_STATES(before as i32),
        StateAfter: D3D12_RESOURCE_STATES(after as i32),
    };
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAGS(flags as i32),
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(transition),
        },
    }
}

fn uav_barrier(resource: *mut c_void) -> D3D12_RESOURCE_BARRIER {
    let uav = D3D12_RESOURCE_UAV_BARRIER {
        pResource: unsafe { resource_option(resource) },
    };
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            UAV: ManuallyDrop::new(uav),
        },
    }
}

fn aliasing_barrier(before: *mut c_void, after: *mut c_void) -> D3D12_RESOURCE_BARRIER {
    let aliasing = D3D12_RESOURCE_ALIASING_BARRIER {
        pResourceBefore: unsafe { resource_option(before) },
        pResourceAfter: unsafe { resource_option(after) },
    };
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_ALIASING,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Aliasing: ManuallyDrop::new(aliasing),
        },
    }
}

unsafe fn replay_enhanced_texture_barrier(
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

fn copy_location(
    state: &ReplayState,
    location: &md::TextureCopyLocation,
) -> Result<D3D12_TEXTURE_COPY_LOCATION, Error> {
    match location {
        md::TextureCopyLocation::Resource {
            resource,
            subresource,
        } => {
            let raw = state.resource_raw(*resource)?;
            let mut result = D3D12_TEXTURE_COPY_LOCATION {
                pResource: unsafe { resource_option(raw) },
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                ..Default::default()
            };
            result.Anonymous.SubresourceIndex = *subresource;
            Ok(result)
        }
        md::TextureCopyLocation::PlacedFootprint {
            resource,
            offset,
            footprint,
        } => {
            let raw = state.resource_raw(*resource)?;
            let mut result = D3D12_TEXTURE_COPY_LOCATION {
                pResource: unsafe { resource_option(raw) },
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                ..Default::default()
            };
            let placed = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                Offset: *offset,
                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                    Format: DXGI_FORMAT(footprint.format as i32),
                    Width: footprint.width,
                    Height: footprint.height,
                    Depth: footprint.depth,
                    RowPitch: footprint.row_pitch,
                },
            };
            result.Anonymous.PlacedFootprint = placed;
            Ok(result)
        }
    }
}

fn rects_to_windows(rects: &[md::Rect]) -> Vec<RECT> {
    rects
        .iter()
        .map(|rect| RECT {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        })
        .collect()
}

fn box_to_windows(value: md::Box3D) -> D3D12_BOX {
    D3D12_BOX {
        left: value.left,
        top: value.top,
        front: value.front,
        right: value.right,
        bottom: value.bottom,
        back: value.back,
    }
}

fn subresource_footprint_to_windows(
    footprint: &md::SubresourceFootprint,
) -> D3D12_SUBRESOURCE_FOOTPRINT {
    D3D12_SUBRESOURCE_FOOTPRINT {
        Format: DXGI_FORMAT(footprint.format as i32),
        Width: footprint.width,
        Height: footprint.height,
        Depth: footprint.depth,
        RowPitch: footprint.row_pitch,
    }
}

fn placed_footprint_to_windows(
    offset: u64,
    footprint: &md::SubresourceFootprint,
) -> D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
        Offset: offset,
        Footprint: subresource_footprint_to_windows(footprint),
    }
}

fn mark_resource_state(
    state: &mut ReplayState,
    resource: ObjectId,
    value: u32,
) -> Result<(), Error> {
    let entry = state
        .resources
        .get_mut(&resource)
        .ok_or(Error::MissingResource {
            resource: resource.raw(),
        })?;
    if entry.desc.is_buffer() || entry.layouts.iter().all(Option::is_none) {
        entry.states.fill(value);
    }
    Ok(())
}

fn slice_pointer<T>(values: &[T]) -> *const T {
    if values.is_empty() {
        std::ptr::null()
    } else {
        values.as_ptr()
    }
}

fn list_raw_with_interface(
    list: &ID3D12GraphicsCommandList,
    iid: &GUID,
    what: &str,
) -> Result<*mut c_void, Error> {
    let raw = Interface::as_raw(list);
    if unsafe { agility::supports_interface(raw, iid) } {
        Ok(raw)
    } else {
        Err(Error::Windows(format!(
            "replay device does not expose {what}"
        )))
    }
}

fn windows_tile_coordinate(coordinate: md::TileCoordinate) -> D3D12_TILED_RESOURCE_COORDINATE {
    D3D12_TILED_RESOURCE_COORDINATE {
        X: coordinate.x,
        Y: coordinate.y,
        Z: coordinate.z,
        Subresource: coordinate.subresource,
    }
}

fn windows_tile_region(region: md::TileRegionSize) -> D3D12_TILE_REGION_SIZE {
    D3D12_TILE_REGION_SIZE {
        NumTiles: region.num_tiles,
        UseBox: region.use_box.into(),
        Width: region.width,
        Height: region.height,
        Depth: region.depth,
    }
}

fn apply_tile_operation(
    state: &ReplayState,
    queue: &ID3D12CommandQueue,
    operation: &md::TileMappingOperation,
) -> Result<(), Error> {
    let vtable = queue_vtable(queue);
    let queue_raw = Interface::as_raw(queue);
    match operation {
        md::TileMappingOperation::Update(update) => {
            let resource = state.resource_raw(update.resource)?;
            let heap = match update.heap {
                Some(heap) => state.memory_heap_raw(heap)?,
                None => std::ptr::null_mut(),
            };
            let coordinates: Vec<D3D12_TILED_RESOURCE_COORDINATE> = update
                .regions
                .iter()
                .map(|region| windows_tile_coordinate(region.start))
                .collect();
            let sizes: Vec<D3D12_TILE_REGION_SIZE> = update
                .regions
                .iter()
                .map(|region| windows_tile_region(region.size))
                .collect();
            let flags: Vec<D3D12_TILE_RANGE_FLAGS> = update
                .ranges
                .iter()
                .map(|range| D3D12_TILE_RANGE_FLAGS(range.flags as i32))
                .collect();
            let offsets: Vec<u32> = update
                .ranges
                .iter()
                .map(|range| range.heap_start_offset)
                .collect();
            let counts: Vec<u32> = update.ranges.iter().map(|range| range.tile_count).collect();
            let (coordinate_ptr, size_ptr) = if update.whole_resource {
                (std::ptr::null(), std::ptr::null())
            } else {
                (coordinates.as_ptr(), sizes.as_ptr())
            };
            unsafe {
                (vtable.UpdateTileMappings)(
                    queue_raw,
                    resource,
                    coordinates.len() as u32,
                    coordinate_ptr,
                    size_ptr,
                    heap,
                    flags.len() as u32,
                    flags.as_ptr(),
                    offsets.as_ptr(),
                    counts.as_ptr(),
                    D3D12_TILE_MAPPING_FLAGS(update.flags as i32),
                )
            };
        }
        md::TileMappingOperation::Copy(copy) => {
            let destination = state.resource_raw(copy.destination)?;
            let source = state.resource_raw(copy.source)?;
            let destination_coordinate = windows_tile_coordinate(copy.destination_coordinate);
            let source_coordinate = windows_tile_coordinate(copy.source_coordinate);
            let region = windows_tile_region(copy.region_size);
            unsafe {
                (vtable.CopyTileMappings)(
                    queue_raw,
                    destination,
                    &destination_coordinate,
                    source,
                    &source_coordinate,
                    &region,
                    D3D12_TILE_MAPPING_FLAGS(copy.flags as i32),
                )
            };
        }
    }
    Ok(())
}

fn apply_initial_tile_mappings(
    state: &ReplayState,
    capture: &Capture,
    frame: u32,
) -> Result<(), Error> {
    let queue = state.internal.queue.clone();
    for (record_frame, operation) in &capture.tile_mappings {
        if *record_frame < frame {
            apply_tile_operation(state, &queue, operation)?;
        }
    }
    for (_, entry) in capture.frames.range(..frame) {
        for submission in &entry.submissions {
            match submission {
                md::Submission::UpdateTileMappings { update, .. } => {
                    apply_tile_operation(
                        state,
                        &queue,
                        &md::TileMappingOperation::Update(update.clone()),
                    )?;
                }
                md::Submission::CopyTileMappings { copy, .. } => {
                    apply_tile_operation(state, &queue, &md::TileMappingOperation::Copy(*copy))?;
                }
                _ => {}
            }
        }
    }
    if let Some(entry) = capture.frames.get(&frame) {
        for submission in &entry.submissions {
            match submission {
                md::Submission::UpdateTileMappings { update, .. } => {
                    apply_tile_operation(
                        state,
                        &queue,
                        &md::TileMappingOperation::Update(update.clone()),
                    )?;
                }
                md::Submission::CopyTileMappings { copy, .. } => {
                    apply_tile_operation(state, &queue, &md::TileMappingOperation::Copy(*copy))?;
                }
                md::Submission::Execute { .. } => break,
                _ => {}
            }
        }
    }
    Ok(())
}

fn sync_frame_states(state: &mut ReplayState, capture: &Capture, frame: u32) -> Result<(), Error> {
    enum SyncStep {
        Legacy {
            resource: *mut c_void,
            subresource: u32,
            before: u32,
            after: u32,
        },
        Enhanced {
            resource: *mut c_void,
            subresource: u32,
            before: u32,
            after: u32,
        },
    }
    let Some(entry) = capture.frames.get(&frame) else {
        return Ok(());
    };
    let ids: BTreeSet<ObjectId> = entry
        .resource_states
        .keys()
        .chain(entry.resource_layouts.keys())
        .copied()
        .collect();
    let mut steps = Vec::new();
    for id in ids {
        let Some(resource) = state.resources.get_mut(&id) else {
            continue;
        };
        let count = resource.states.len();
        let target_states = entry.resource_states.get(&id);
        let target_layouts = entry.resource_layouts.get(&id);
        for index in 0..count {
            let current_state = resource.states[index];
            let current_layout = resource.layouts[index];
            let target_layout =
                target_layouts.and_then(|layouts| layouts.get(index).copied().flatten());
            let target_state = target_states
                .and_then(|states| states.get(index).copied())
                .unwrap_or(current_state);
            match target_layout {
                Some(target_layout) => {
                    if let Some(current_layout) = current_layout {
                        if current_layout != target_layout {
                            steps.push(SyncStep::Enhanced {
                                resource: Interface::as_raw(&resource.resource),
                                subresource: index as u32,
                                before: current_layout,
                                after: target_layout,
                            });
                        }
                    } else {
                        if current_state != D3D12_RESOURCE_STATE_COMMON.0 as u32 {
                            steps.push(SyncStep::Legacy {
                                resource: Interface::as_raw(&resource.resource),
                                subresource: index as u32,
                                before: current_state,
                                after: D3D12_RESOURCE_STATE_COMMON.0 as u32,
                            });
                        }
                        if target_layout != 0 {
                            steps.push(SyncStep::Enhanced {
                                resource: Interface::as_raw(&resource.resource),
                                subresource: index as u32,
                                before: 0,
                                after: target_layout,
                            });
                        }
                    }
                    resource.layouts[index] = Some(target_layout);
                    resource.states[index] = barrier_state::layout_to_legacy_state(target_layout)
                        .unwrap_or(D3D12_RESOURCE_STATE_COMMON.0 as u32);
                }
                None => {
                    if let Some(current_layout) = current_layout {
                        if current_layout != 0 {
                            steps.push(SyncStep::Enhanced {
                                resource: Interface::as_raw(&resource.resource),
                                subresource: index as u32,
                                before: current_layout,
                                after: 0,
                            });
                        }
                        resource.layouts[index] = None;
                        resource.states[index] = D3D12_RESOURCE_STATE_COMMON.0 as u32;
                    }
                    let before = resource.states[index];
                    if before != target_state {
                        steps.push(SyncStep::Legacy {
                            resource: Interface::as_raw(&resource.resource),
                            subresource: index as u32,
                            before,
                            after: target_state,
                        });
                        resource.states[index] = target_state;
                    }
                    resource.layouts[index] = None;
                }
            }
        }
    }
    if steps.is_empty() {
        return Ok(());
    }
    let list = state.internal.list.clone();
    let has_enhanced = steps
        .iter()
        .any(|step| matches!(step, SyncStep::Enhanced { .. }));
    let list7: Option<ID3D12GraphicsCommandList7> = if has_enhanced {
        Some(list.cast().map_err(|error| {
            Error::Windows(format!(
                "replay device does not expose ID3D12GraphicsCommandList7 for frame layouts: {error}"
            ))
        })?)
    } else {
        None
    };
    state.internal.begin()?;
    for step in steps {
        match step {
            SyncStep::Legacy {
                resource,
                subresource,
                before,
                after,
            } => {
                let barrier = transition_barrier(resource, subresource, before, after, 0);
                unsafe { list.ResourceBarrier(&[barrier]) };
            }
            SyncStep::Enhanced {
                resource,
                subresource,
                before,
                after,
            } => {
                let list7 = list7.as_ref().expect("enhanced steps require list7");
                let (sync_before, access_before) = layout_sync_access(before);
                let (sync_after, access_after) = layout_sync_access(after);
                unsafe {
                    replay_enhanced_texture_barrier(
                        list7,
                        resource,
                        subresource,
                        before,
                        after,
                        sync_before,
                        sync_after,
                        access_before,
                        access_after,
                    )
                };
            }
        }
    }
    state.internal.close()?;
    state.internal.finish()?;
    Ok(())
}

fn record_resource_transition(
    list: &ID3D12GraphicsCommandList,
    list7: Option<&ID3D12GraphicsCommandList7>,
    resource_raw: *mut c_void,
    desc: &md::ResourceDesc,
    states: &[u32],
    layouts: &[Option<u32>],
    target_state: u32,
    target_layout: u32,
    forward: bool,
) -> Result<(), Error> {
    let count = desc.subresource_count() as usize;
    for index in 0..count {
        if let Some(layout) = layouts.get(index).copied().flatten() {
            if layout != target_layout {
                let Some(list7) = list7 else {
                    return Err(Error::Windows(
                        "replay device does not expose ID3D12GraphicsCommandList7 for multisample barriers"
                            .to_owned(),
                    ));
                };
                if forward {
                    let (sync_before, access_before) = layout_sync_access(layout);
                    let (sync_after, access_after) = layout_sync_access(target_layout);
                    unsafe {
                        replay_enhanced_texture_barrier(
                            list7,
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
                } else {
                    let (sync_before, access_before) = layout_sync_access(target_layout);
                    let (sync_after, access_after) = layout_sync_access(layout);
                    unsafe {
                        replay_enhanced_texture_barrier(
                            list7,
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
            }
        } else {
            let state = states.get(index).copied().unwrap_or(desc.initial_state);
            if state != target_state {
                let barrier = if forward {
                    transition_barrier(resource_raw, index as u32, state, target_state, 0)
                } else {
                    transition_barrier(resource_raw, index as u32, target_state, state, 0)
                };
                unsafe { list.ResourceBarrier(&[barrier]) };
            }
        }
    }
    Ok(())
}

fn restore_acceleration_contents(
    state: &mut ReplayState,
    capture: &Capture,
    frame: u32,
) -> Result<(), Error> {
    let Some(entries) = capture.acceleration_contents.get(&frame) else {
        return Ok(());
    };
    if entries.is_empty() {
        return Ok(());
    }
    let mut jobs = Vec::new();
    for entry in entries {
        let resource = state
            .resources
            .get(&entry.resource)
            .ok_or(Error::MissingResource {
                resource: entry.resource.raw(),
            })?;
        if !resource.desc.is_acceleration_structure_buffer() {
            return Err(Error::Windows(format!(
                "acceleration content targets resource #{}, which is not an acceleration structure buffer",
                entry.resource.raw()
            )));
        }
        let mut data = entry.data.clone();
        for chunk in data.as_chunks_mut::<8>().0 {
            let value = u64::from_le_bytes(*chunk);
            if !value.is_multiple_of(8) {
                continue;
            }
            if let Some(target) = lookup_address(&state.relocation.addresses, value)
                && target != value
            {
                *chunk = target.to_le_bytes();
            }
        }
        let size = resource.desc.buffer_size().unwrap_or(0);
        if entry.offset >= size {
            return Err(Error::Windows(format!(
                "acceleration content offset {} exceeds buffer #{} size {size}",
                entry.offset,
                entry.resource.raw()
            )));
        }
        let destination = resource.gpu_base + entry.offset;
        let length = data.len() as u64;
        let source = create_structured_buffer(
            state,
            length.max(1),
            md::HeapType::Default,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_FLAG_NONE,
            0,
        )?;
        let staging = create_buffer(
            &state.device,
            md::HeapType::Upload,
            length.max(1),
            D3D12_RESOURCE_STATE_GENERIC_READ,
        )?;
        map_write(&staging, &data)?;
        jobs.push((destination, length, source, staging));
    }
    state.internal.begin()?;
    let list = state.internal.list.clone();
    let list4: ID3D12GraphicsCommandList4 = list.cast().map_err(|error| {
        Error::Windows(format!("ID3D12GraphicsCommandList4 unavailable: {error}"))
    })?;
    for (destination, length, source, staging) in &jobs {
        unsafe { list.CopyBufferRegion(source, 0, staging, 0, *length) };
        let source_raw = Interface::as_raw(source);
        let barrier = transition_barrier(
            source_raw,
            0,
            D3D12_RESOURCE_STATE_COPY_DEST.0 as u32,
            D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0 as u32,
            0,
        );
        unsafe { list.ResourceBarrier(&[barrier]) };
        let source_va = unsafe { source.GetGPUVirtualAddress() };
        unsafe {
            list4.CopyRaytracingAccelerationStructure(
                *destination,
                source_va,
                D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE(4),
            );
        }
    }
    state.internal.close()?;
    state.internal.finish()?;
    drop(jobs);
    Ok(())
}

fn upload_start(state: &mut ReplayState, capture: &Capture, frame: u32) -> Result<(), Error> {
    let ids: Vec<ObjectId> = state.resources.keys().copied().collect();
    let contents: Vec<(ObjectId, &[u8])> = ids
        .into_iter()
        .filter_map(|id| {
            capture
                .content(frame, id, ContentStage::Start)
                .map(|data| (id, data))
        })
        .collect();
    upload_contents(state, &contents)?;
    upload_sparse_start(state, capture, frame)?;
    upload_sparse_texture_start(state, capture, frame)?;
    restore_acceleration_contents(state, capture, frame)?;
    if !state.acceleration_prestate_applied {
        state.acceleration_prestate_applied = true;
        if state.needs_synthetic_tlas && state.synthetic_instances == 0 {
            state.internal.begin()?;
            let list = state.internal.list.clone();
            prepare_synthetic_raytracing(state, &list)?;
            state.internal.close()?;
            state.internal.finish()?;
        }
        apply_acceleration_prestate(state, capture)?;
    }
    Ok(())
}

const SPARSE_UPLOAD_BATCH_BYTES: u64 = 128 << 20;

fn upload_sparse_start(
    state: &mut ReplayState,
    capture: &Capture,
    frame: u32,
) -> Result<(), Error> {
    let ids: Vec<ObjectId> = state.resources.keys().copied().collect();
    let entries: Vec<(ObjectId, &[md::SparseContentChunk])> = ids
        .into_iter()
        .filter_map(|id| {
            let entry = state.resources.get(&id)?;
            if entry.desc.placement != md::ResourcePlacement::Reserved || !entry.desc.is_buffer() {
                return None;
            }
            let chunks = capture.sparse_content(frame, id, ContentStage::Start)?;
            (!chunks.is_empty()).then_some((id, chunks))
        })
        .collect();
    if entries.is_empty() {
        return Ok(());
    }
    for (id, chunks) in entries {
        let (resource, current) = {
            let entry = state.resources.get(&id).expect("replay resource exists");
            (
                entry.resource.clone(),
                entry.states.first().copied().unwrap_or(0),
            )
        };
        let raw = Interface::as_raw(&resource);
        let copy_dest = D3D12_RESOURCE_STATE_COPY_DEST.0 as u32;
        let mut start = 0usize;
        while start < chunks.len() {
            let mut end = start;
            let mut total = 0u64;
            while end < chunks.len() {
                let len = chunks[end].data.len() as u64;
                if end > start && total.saturating_add(len) > SPARSE_UPLOAD_BATCH_BYTES {
                    break;
                }
                total = total.saturating_add(len);
                end += 1;
                if total >= SPARSE_UPLOAD_BATCH_BYTES {
                    break;
                }
            }
            if total == 0 {
                start = end.max(start + 1);
                continue;
            }
            let staging = create_buffer(
                &state.device,
                md::HeapType::Upload,
                total,
                D3D12_RESOURCE_STATE_GENERIC_READ,
            )?;
            let mut packed = Vec::with_capacity(total as usize);
            for chunk in &chunks[start..end] {
                packed.extend_from_slice(&chunk.data);
            }
            map_write(&staging, &packed)?;
            state.internal.begin()?;
            let list = state.internal.list.clone();
            if current != copy_dest {
                let barrier = transition_barrier(raw, 0, current, copy_dest, 0);
                unsafe { list.ResourceBarrier(&[barrier]) };
            }
            let mut offset = 0u64;
            for chunk in &chunks[start..end] {
                let len = chunk.data.len() as u64;
                unsafe {
                    list.CopyBufferRegion(&resource, chunk.offset, &staging, offset, len);
                }
                offset += len;
            }
            if current != copy_dest {
                let barrier = transition_barrier(raw, 0, copy_dest, current, 0);
                unsafe { list.ResourceBarrier(&[barrier]) };
            }
            state.internal.close()?;
            state.internal.finish()?;
            drop(staging);
            start = end;
        }
    }
    Ok(())
}

fn upload_sparse_texture_start(
    state: &mut ReplayState,
    capture: &Capture,
    frame: u32,
) -> Result<(), Error> {
    const TILE_BYTES: u64 = 64 * 1024;
    let ids: Vec<ObjectId> = state.resources.keys().copied().collect();
    for id in ids {
        let Some(content) = capture.sparse_texture_content(frame, id, ContentStage::Start) else {
            continue;
        };
        if content.is_empty() {
            continue;
        }
        let (resource, desc, states, layouts) = {
            let entry = state.resources.get(&id).expect("replay resource exists");
            if entry.desc.placement != md::ResourcePlacement::Reserved || entry.desc.is_buffer() {
                return Err(Error::Windows(format!(
                    "sparse texture content targets resource #{}, which is not a reserved texture",
                    id.raw()
                )));
            }
            (
                entry.resource.clone(),
                entry.desc.clone(),
                entry.states.clone(),
                entry.layouts.clone(),
            )
        };
        let raw = Interface::as_raw(&resource);
        let tiling = TextureTileLayout::from_resource(&state.device, &resource, &desc)
            .map_err(Error::Windows)?;
        let copy_dest = D3D12_RESOURCE_STATE_COPY_DEST.0 as u32;
        let copy_dest_layout = 8u32;
        let batch_tiles = usize::try_from(SPARSE_UPLOAD_BATCH_BYTES / TILE_BYTES)
            .unwrap_or(usize::MAX)
            .max(1);
        for batch in content.tiles.chunks(batch_tiles) {
            let total = (batch.len() as u64)
                .checked_mul(TILE_BYTES)
                .ok_or_else(|| Error::Windows("sparse texture upload size overflow".to_owned()))?;
            let staging = create_buffer(
                &state.device,
                md::HeapType::Upload,
                total,
                D3D12_RESOURCE_STATE_GENERIC_READ,
            )?;
            let mut packed = Vec::with_capacity(total as usize);
            for tile in batch {
                if tile.data.len() as u64 != TILE_BYTES {
                    return Err(Error::Windows(format!(
                        "sparse texture tile {} has {} bytes, expected {TILE_BYTES}",
                        tile.tile,
                        tile.data.len()
                    )));
                }
                packed.extend_from_slice(&tile.data);
            }
            map_write(&staging, &packed)?;
            state.internal.begin()?;
            let list = state.internal.list.clone();
            let list7 = list.cast::<ID3D12GraphicsCommandList7>().ok();
            record_resource_transition(
                &list,
                list7.as_ref(),
                raw,
                &desc,
                &states,
                &layouts,
                copy_dest,
                copy_dest_layout,
                true,
            )?;
            for (index, tile) in batch.iter().enumerate() {
                let coordinate = tiling.tile_coordinate(tile.tile).map_err(Error::Windows)?;
                let region = D3D12_TILE_REGION_SIZE {
                    NumTiles: 1,
                    UseBox: windows::core::BOOL(0),
                    Width: 0,
                    Height: 0,
                    Depth: 0,
                };
                unsafe {
                    list.CopyTiles(
                        &resource,
                        &coordinate,
                        &region,
                        &staging,
                        index as u64 * TILE_BYTES,
                        D3D12_TILE_COPY_FLAG_LINEAR_BUFFER_TO_SWIZZLED_TILED_RESOURCE,
                    );
                }
            }
            record_resource_transition(
                &list,
                list7.as_ref(),
                raw,
                &desc,
                &states,
                &layouts,
                copy_dest,
                copy_dest_layout,
                false,
            )?;
            state.internal.close()?;
            state.internal.finish()?;
            drop(staging);
        }
        if !content.subresources.is_empty() {
            let (full_layouts, _) =
                texture_layouts(&state.device, &desc).map_err(Error::Windows)?;
            let selected: Vec<u32> = content
                .subresources
                .iter()
                .map(|entry| entry.subresource)
                .collect();
            let (compact, total) =
                compact_layouts(&full_layouts, &selected).map_err(Error::Windows)?;
            if total > 0 {
                let mut canonical = Vec::new();
                for entry in &content.subresources {
                    canonical.extend_from_slice(&entry.data);
                }
                let image =
                    unpack_canonical(&canonical, &compact, total).map_err(Error::Windows)?;
                let staging = create_buffer(
                    &state.device,
                    md::HeapType::Upload,
                    total,
                    D3D12_RESOURCE_STATE_GENERIC_READ,
                )?;
                map_write(&staging, &image)?;
                state.internal.begin()?;
                let list = state.internal.list.clone();
                let list7 = list.cast::<ID3D12GraphicsCommandList7>().ok();
                record_resource_transition(
                    &list,
                    list7.as_ref(),
                    raw,
                    &desc,
                    &states,
                    &layouts,
                    copy_dest,
                    copy_dest_layout,
                    true,
                )?;
                for (index, entry) in content.subresources.iter().enumerate() {
                    let mut destination = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: unsafe { resource_option(raw) },
                        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                        ..Default::default()
                    };
                    destination.Anonymous.SubresourceIndex = entry.subresource;
                    let mut source = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: unsafe { resource_option(Interface::as_raw(&staging)) },
                        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                        ..Default::default()
                    };
                    source.Anonymous.PlacedFootprint = compact[index].footprint;
                    unsafe { list.CopyTextureRegion(&destination, 0, 0, 0, &source, None) };
                }
                record_resource_transition(
                    &list,
                    list7.as_ref(),
                    raw,
                    &desc,
                    &states,
                    &layouts,
                    copy_dest,
                    copy_dest_layout,
                    false,
                )?;
                state.internal.close()?;
                state.internal.finish()?;
                drop(staging);
            }
        }
    }
    Ok(())
}

fn apply_acceleration_prestate(state: &mut ReplayState, capture: &Capture) -> Result<(), Error> {
    if capture.acceleration_prestate.is_empty() {
        return Ok(());
    }
    let restored = state.restored_acceleration.clone();
    let destination = |command: &md::Command| match command {
        md::Command::BuildRaytracingAccelerationStructure { build } => {
            Some((build.destination.resource, build.destination.offset))
        }
        md::Command::CopyRaytracingAccelerationStructure { copy } => {
            Some((copy.destination.resource, copy.destination.offset))
        }
        _ => None,
    };
    if !capture
        .acceleration_prestate
        .iter()
        .filter_map(destination)
        .any(|key| !restored.contains(&key))
    {
        return Ok(());
    }
    state.prestate = true;
    let outcome = (|| -> Result<(), Error> {
        state.internal.begin()?;
        let list = state.internal.list.clone();
        for command in &capture.acceleration_prestate {
            if destination(command).is_some_and(|key| restored.contains(&key)) {
                continue;
            }
            if let Err(error) = record_command(state, &list, command) {
                let _ = state.internal.close();
                return Err(error);
            }
        }
        state.internal.close()?;
        state.internal.finish()?;
        Ok(())
    })();
    state.prestate = false;
    outcome
}

fn upload_contents(state: &mut ReplayState, contents: &[(ObjectId, &[u8])]) -> Result<(), Error> {
    const BATCH_BYTES: usize = 256 * 1024 * 1024;
    let mut start = 0;
    while start < contents.len() {
        let mut end = start;
        let mut bytes = 0usize;
        while end < contents.len() {
            let len = contents[end].1.len();
            if end > start && bytes.saturating_add(len) > BATCH_BYTES {
                break;
            }
            bytes = bytes.saturating_add(len);
            end += 1;
            if bytes >= BATCH_BYTES {
                break;
            }
        }
        upload_batch(state, &contents[start..end])?;
        start = end;
    }
    Ok(())
}

fn upload_batch(state: &mut ReplayState, contents: &[(ObjectId, &[u8])]) -> Result<(), Error> {
    enum Job {
        Buffer {
            id: ObjectId,
            staging: ID3D12Resource,
            size: u64,
        },
        Texture {
            id: ObjectId,
            staging: ID3D12Resource,
            layouts: Vec<crate::engine::texture::TextureLayout>,
        },
        Msaa {
            id: ObjectId,
            staging: Option<ID3D12Resource>,
            plan: MsaaPlan,
            zero: bool,
        },
    }
    let mut jobs = Vec::new();
    for &(id, data) in contents {
        let entry = state
            .resources
            .get(&id)
            .ok_or(Error::MissingResource { resource: id.raw() })?;
        if entry.desc.is_buffer() {
            let mut data = data.to_vec();
            state.relocation.patch_buffer(id, &mut data, false);
            let size = entry.desc.buffer_size().unwrap_or(0);
            if data.len() as u64 != size {
                return Err(Error::Windows(format!(
                    "start content for resource {} has {} bytes, expected {size}",
                    id.raw(),
                    data.len()
                )));
            }
            if entry.desc.heap.is_cpu_accessible() {
                map_write(&entry.resource, &data)?;
            } else {
                let staging = create_buffer(
                    &state.device,
                    md::HeapType::Upload,
                    size,
                    D3D12_RESOURCE_STATE_GENERIC_READ,
                )?;
                map_write(&staging, &data)?;
                jobs.push(Job::Buffer { id, staging, size });
            }
        } else if entry.desc.sample_count() > 1 {
            let plan = multisample::plan(&entry.desc).map_err(Error::Windows)?;
            let expected = plan.layout.total_bytes;
            if data.len() as u64 != expected {
                return Err(Error::Windows(format!(
                    "start texture content for resource {} has {} bytes, expected {expected}",
                    id.raw(),
                    data.len()
                )));
            }
            let zero = data.iter().all(|byte| *byte == 0);
            let staging = if zero {
                None
            } else {
                Some(create_restore_staging(&state.device, data)?)
            };
            jobs.push(Job::Msaa {
                id,
                staging,
                plan,
                zero,
            });
        } else {
            let (layouts, total) =
                texture_layouts(&state.device, &entry.desc).map_err(Error::Windows)?;
            let expected = canonical_size(&layouts).map_err(Error::Windows)?;
            if data.len() as u64 != expected {
                return Err(Error::Windows(format!(
                    "start texture content for resource {} has {} bytes, expected {expected}",
                    id.raw(),
                    data.len()
                )));
            }
            let physical = unpack_canonical(data, &layouts, total).map_err(Error::Windows)?;
            let staging = create_buffer(
                &state.device,
                md::HeapType::Upload,
                total,
                D3D12_RESOURCE_STATE_GENERIC_READ,
            )?;
            map_write(&staging, &physical)?;
            jobs.push(Job::Texture {
                id,
                staging,
                layouts,
            });
        }
    }
    if jobs.is_empty() {
        return Ok(());
    }
    state.internal.begin()?;
    let list = state.internal.list.clone();
    let device = state.device.clone();
    let enhanced = list.cast::<ID3D12GraphicsCommandList7>().ok();
    let mut keep = Vec::new();
    for job in &jobs {
        match job {
            Job::Buffer { id, staging, size } => {
                let entry = state.resources.get(id).expect("replay resource exists");
                let raw = Interface::as_raw(&entry.resource);
                let current = entry.states.first().copied().unwrap_or(0);
                let copy_dest = D3D12_RESOURCE_STATE_COPY_DEST.0 as u32;
                if current != copy_dest {
                    let barrier = transition_barrier(raw, 0, current, copy_dest, 0);
                    unsafe { list.ResourceBarrier(&[barrier]) };
                }
                unsafe { list.CopyBufferRegion(&entry.resource, 0, staging, 0, *size) };
                if current != copy_dest {
                    let barrier = transition_barrier(raw, 0, copy_dest, current, 0);
                    unsafe { list.ResourceBarrier(&[barrier]) };
                }
            }
            Job::Texture {
                id,
                staging,
                layouts,
            } => {
                let entry = state.resources.get(id).expect("replay resource exists");
                let raw = Interface::as_raw(&entry.resource);
                let staging_raw = Interface::as_raw(staging);
                let reserved_legacy =
                    matches!(entry.desc.placement, md::ResourcePlacement::Reserved)
                        && entry.layouts.iter().all(Option::is_none);
                if reserved_legacy {
                    let current = entry.states.first().copied().unwrap_or(0);
                    let copy_dest = D3D12_RESOURCE_STATE_COPY_DEST.0 as u32;
                    if current != copy_dest {
                        let barrier = transition_barrier(raw, u32::MAX, current, copy_dest, 0);
                        unsafe { list.ResourceBarrier(&[barrier]) };
                    }
                    for (index, layout) in layouts.iter().enumerate() {
                        let mut destination = D3D12_TEXTURE_COPY_LOCATION {
                            pResource: unsafe { resource_option(raw) },
                            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                            ..Default::default()
                        };
                        destination.Anonymous.SubresourceIndex = index as u32;
                        let mut source = D3D12_TEXTURE_COPY_LOCATION {
                            pResource: unsafe { resource_option(staging_raw) },
                            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                            ..Default::default()
                        };
                        source.Anonymous.PlacedFootprint = layout.footprint;
                        unsafe { list.CopyTextureRegion(&destination, 0, 0, 0, &source, None) };
                    }
                    if current != copy_dest {
                        let barrier = transition_barrier(raw, u32::MAX, copy_dest, current, 0);
                        unsafe { list.ResourceBarrier(&[barrier]) };
                    }
                }
                for (index, layout) in layouts.iter().enumerate() {
                    if reserved_legacy {
                        break;
                    }
                    let current = entry.states.get(index).copied().unwrap_or(0);
                    let copy_dest = D3D12_RESOURCE_STATE_COPY_DEST.0 as u32;
                    let enhanced_layout = entry.layouts.get(index).copied().flatten();
                    let copy_dest_layout = matches!(enhanced_layout, Some(8 | 23 | 29));
                    if let Some(enhanced_layout) = enhanced_layout {
                        if !copy_dest_layout {
                            let Some(enhanced) = enhanced.as_ref() else {
                                return Err(Error::Windows(
                                    "replay device does not expose ID3D12GraphicsCommandList7 for start texture uploads"
                                        .to_owned(),
                                ));
                            };
                            let (sync_before, access_before) = layout_sync_access(enhanced_layout);
                            let (sync_after, access_after) = layout_sync_access(8);
                            unsafe {
                                replay_enhanced_texture_barrier(
                                    enhanced,
                                    raw,
                                    index as u32,
                                    enhanced_layout,
                                    8,
                                    sync_before,
                                    sync_after,
                                    access_before,
                                    access_after,
                                )
                            };
                        }
                    } else if current != copy_dest {
                        let barrier = transition_barrier(raw, index as u32, current, copy_dest, 0);
                        unsafe { list.ResourceBarrier(&[barrier]) };
                    }
                    let mut destination = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: unsafe { resource_option(raw) },
                        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                        ..Default::default()
                    };
                    destination.Anonymous.SubresourceIndex = index as u32;
                    let mut source = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: unsafe { resource_option(staging_raw) },
                        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                        ..Default::default()
                    };
                    source.Anonymous.PlacedFootprint = layout.footprint;
                    unsafe { list.CopyTextureRegion(&destination, 0, 0, 0, &source, None) };
                    if let Some(enhanced_layout) = enhanced_layout {
                        if !copy_dest_layout {
                            let Some(enhanced) = enhanced.as_ref() else {
                                return Err(Error::Windows(
                                    "replay device does not expose ID3D12GraphicsCommandList7 for start texture uploads"
                                        .to_owned(),
                                ));
                            };
                            let (sync_before, access_before) = layout_sync_access(8);
                            let (sync_after, access_after) = layout_sync_access(enhanced_layout);
                            unsafe {
                                replay_enhanced_texture_barrier(
                                    enhanced,
                                    raw,
                                    index as u32,
                                    8,
                                    enhanced_layout,
                                    sync_before,
                                    sync_after,
                                    access_before,
                                    access_after,
                                )
                            };
                        }
                    } else if current != copy_dest {
                        let barrier = transition_barrier(raw, index as u32, copy_dest, current, 0);
                        unsafe { list.ResourceBarrier(&[barrier]) };
                    }
                }
            }
            Job::Msaa {
                id,
                staging,
                plan,
                zero,
            } => {
                let entry = state.resources.get(id).expect("replay resource exists");
                let resource_raw = Interface::as_raw(&entry.resource);
                let desc = entry.desc.clone();
                let states = entry.states.clone();
                let layouts = entry.layouts.clone();
                let (target_state, target_layout) = match &plan.kind {
                    multisample::MsaaKind::Color { .. } => {
                        (D3D12_RESOURCE_STATE_RENDER_TARGET.0 as u32, 2u32)
                    }
                    multisample::MsaaKind::Depth { .. } => {
                        (D3D12_RESOURCE_STATE_DEPTH_WRITE.0 as u32, 4u32)
                    }
                };
                record_resource_transition(
                    &list,
                    enhanced.as_ref(),
                    resource_raw,
                    &desc,
                    &states,
                    &layouts,
                    target_state,
                    target_layout,
                    true,
                )?;
                let content_va = staging
                    .as_ref()
                    .map(|staging| unsafe { staging.GetGPUVirtualAddress() });
                let multisampler = state.multisampler()?;
                let heaps = multisampler
                    .record_restore(&device, &list, resource_raw, &desc, plan, content_va, *zero)
                    .map_err(Error::Windows)?;
                keep.extend(heaps);
                record_resource_transition(
                    &list,
                    enhanced.as_ref(),
                    resource_raw,
                    &desc,
                    &states,
                    &layouts,
                    target_state,
                    target_layout,
                    false,
                )?;
            }
        }
    }
    state.internal.close()?;
    state.internal.finish()?;
    drop(keep);
    drop(jobs);
    Ok(())
}

struct ReplayBarrierGroups {
    groups: Vec<agility::BarrierGroup>,
    _globals: Vec<D3D12_GLOBAL_BARRIER>,
    _textures: Vec<D3D12_TEXTURE_BARRIER>,
    _buffers: Vec<D3D12_BUFFER_BARRIER>,
    _descriptor_heaps: Vec<agility::DescriptorHeapBarrier>,
}

fn build_barrier_groups(
    state: &ReplayState,
    barriers: &[md::EnhancedBarrier],
) -> Result<ReplayBarrierGroups, Error> {
    let mut globals = Vec::new();
    let mut textures = Vec::new();
    let mut buffers = Vec::new();
    let mut descriptor_heaps = Vec::new();
    for barrier in barriers {
        match barrier {
            md::EnhancedBarrier::Global {
                sync_before,
                sync_after,
                access_before,
                access_after,
            } => {
                globals.push(D3D12_GLOBAL_BARRIER {
                    SyncBefore: D3D12_BARRIER_SYNC(*sync_before as i32),
                    SyncAfter: D3D12_BARRIER_SYNC(*sync_after as i32),
                    AccessBefore: D3D12_BARRIER_ACCESS(*access_before as i32),
                    AccessAfter: D3D12_BARRIER_ACCESS(*access_after as i32),
                });
            }
            md::EnhancedBarrier::Texture {
                resource,
                range,
                sync_before,
                sync_after,
                access_before,
                access_after,
                layout_before,
                layout_after,
                flags,
            } => {
                let raw = state.resource_raw(*resource)?;
                textures.push(D3D12_TEXTURE_BARRIER {
                    SyncBefore: D3D12_BARRIER_SYNC(*sync_before as i32),
                    SyncAfter: D3D12_BARRIER_SYNC(*sync_after as i32),
                    AccessBefore: D3D12_BARRIER_ACCESS(*access_before as i32),
                    AccessAfter: D3D12_BARRIER_ACCESS(*access_after as i32),
                    LayoutBefore: D3D12_BARRIER_LAYOUT(*layout_before as i32),
                    LayoutAfter: D3D12_BARRIER_LAYOUT(*layout_after as i32),
                    pResource: unsafe { resource_option(raw) },
                    Subresources: D3D12_BARRIER_SUBRESOURCE_RANGE {
                        IndexOrFirstMipLevel: range.index_or_first_mip,
                        NumMipLevels: range.num_mip_levels,
                        FirstArraySlice: range.first_array_slice,
                        NumArraySlices: range.num_array_slices,
                        FirstPlane: range.first_plane,
                        NumPlanes: range.num_planes,
                    },
                    Flags: D3D12_TEXTURE_BARRIER_FLAGS(*flags as i32),
                });
            }
            md::EnhancedBarrier::Buffer {
                resource,
                offset,
                size,
                sync_before,
                sync_after,
                access_before,
                access_after,
            } => {
                let raw = state.resource_raw(*resource)?;
                buffers.push(D3D12_BUFFER_BARRIER {
                    SyncBefore: D3D12_BARRIER_SYNC(*sync_before as i32),
                    SyncAfter: D3D12_BARRIER_SYNC(*sync_after as i32),
                    AccessBefore: D3D12_BARRIER_ACCESS(*access_before as i32),
                    AccessAfter: D3D12_BARRIER_ACCESS(*access_after as i32),
                    pResource: unsafe { resource_option(raw) },
                    Offset: *offset,
                    Size: *size,
                });
            }
            md::EnhancedBarrier::DescriptorHeap {
                descriptor,
                num_descriptors,
                sync_before,
                sync_after,
                access_before,
                access_after,
            } => {
                let handle = state.gpu_handle(*descriptor)?;
                descriptor_heaps.push(agility::DescriptorHeapBarrier {
                    sync_before: *sync_before as i32,
                    sync_after: *sync_after as i32,
                    access_before: *access_before as i32,
                    access_after: *access_after as i32,
                    base_descriptor: agility::GpuDescriptorHandle { ptr: handle.ptr },
                    num_descriptors: *num_descriptors,
                });
            }
        }
    }
    let mut groups = Vec::new();
    if !globals.is_empty() {
        groups.push(agility::BarrierGroup {
            kind: 0,
            num_barriers: globals.len() as u32,
            barriers: globals.as_ptr().cast(),
        });
    }
    if !textures.is_empty() {
        groups.push(agility::BarrierGroup {
            kind: 1,
            num_barriers: textures.len() as u32,
            barriers: textures.as_ptr().cast(),
        });
    }
    if !buffers.is_empty() {
        groups.push(agility::BarrierGroup {
            kind: 2,
            num_barriers: buffers.len() as u32,
            barriers: buffers.as_ptr().cast(),
        });
    }
    if !descriptor_heaps.is_empty() {
        groups.push(agility::BarrierGroup {
            kind: 3,
            num_barriers: descriptor_heaps.len() as u32,
            barriers: descriptor_heaps.as_ptr().cast(),
        });
    }
    Ok(ReplayBarrierGroups {
        groups,
        _globals: globals,
        _textures: textures,
        _buffers: buffers,
        _descriptor_heaps: descriptor_heaps,
    })
}

fn record_barrier_states(
    state: &mut ReplayState,
    barriers: &[md::EnhancedBarrier],
) -> Result<(), Error> {
    for barrier in barriers {
        if let md::EnhancedBarrier::Texture {
            resource,
            range,
            layout_after,
            ..
        } = barrier
        {
            let entry = state
                .resources
                .get_mut(resource)
                .ok_or(Error::MissingResource {
                    resource: resource.raw(),
                })?;
            barrier_state::apply_enhanced_texture_states(
                &entry.desc,
                range,
                *layout_after,
                &mut entry.states,
                &mut entry.layouts,
            );
        }
    }
    Ok(())
}

fn apply_enhanced_barriers(
    list: &ID3D12GraphicsCommandList,
    state: &mut ReplayState,
    barriers: &[md::EnhancedBarrier],
) -> Result<(), Error> {
    let prepared = build_barrier_groups(state, barriers)?;
    let list7: ID3D12GraphicsCommandList7 = list.cast().map_err(|error| {
        Error::Windows(format!(
            "replay device does not expose ID3D12GraphicsCommandList7 for enhanced barriers: {error}"
        ))
    })?;
    unsafe {
        agility::barrier(
            Interface::as_raw(&list7),
            prepared.groups.as_ptr(),
            prepared.groups.len() as u32,
        )
    };
    drop(prepared);
    record_barrier_states(state, barriers)
}

fn call_marker(list: &ID3D12GraphicsCommandList, marker: &md::Marker) {
    if marker.metadata == md::SYNTHETIC_MARKER_METADATA {
        return;
    }
    let data = if marker.data.is_empty() {
        None
    } else {
        Some(marker.data.as_ptr().cast::<c_void>())
    };
    let size = marker.data.len() as u32;
    match marker.kind {
        md::MarkerKind::Set => unsafe { list.SetMarker(marker.metadata, data, size) },
        md::MarkerKind::Begin => unsafe { list.BeginEvent(marker.metadata, data, size) },
        md::MarkerKind::End => unsafe { list.EndEvent() },
    }
}

fn call_queue_marker(queue: &ID3D12CommandQueue, marker: &md::Marker) {
    let data = if marker.data.is_empty() {
        None
    } else {
        Some(marker.data.as_ptr().cast::<c_void>())
    };
    let size = marker.data.len() as u32;
    match marker.kind {
        md::MarkerKind::Set => unsafe { queue.SetMarker(marker.metadata, data, size) },
        md::MarkerKind::Begin => unsafe { queue.BeginEvent(marker.metadata, data, size) },
        md::MarkerKind::End => unsafe { queue.EndEvent() },
    }
}

fn emit_suspended_pass_end(
    state: &ReplayState,
    list: &ID3D12GraphicsCommandList4,
    pass: &RenderPassRecord,
) -> Result<(), Error> {
    let resume_beginning = |ending: &md::RenderPassEndingAccess| match ending {
        md::RenderPassEndingAccess::PreserveLocalRender {
            additional_width,
            additional_height,
        } => md::RenderPassBeginningAccess::PreserveLocalRender {
            additional_width: *additional_width,
            additional_height: *additional_height,
        },
        _ => md::RenderPassBeginningAccess::Preserve,
    };
    let mut targets = Vec::with_capacity(pass.render_targets.len());
    let mut storage = Vec::new();
    for target in &pass.render_targets {
        targets.push(D3D12_RENDER_PASS_RENDER_TARGET_DESC {
            cpuDescriptor: state.cpu_handle(target.view)?,
            BeginningAccess: replay_beginning_access(&resume_beginning(&target.ending)),
            EndingAccess: replay_ending_access(
                state,
                &md::RenderPassEndingAccess::Preserve,
                &mut storage,
            )?,
        });
    }
    let depth = match &pass.depth_stencil {
        Some(depth) => Some(D3D12_RENDER_PASS_DEPTH_STENCIL_DESC {
            cpuDescriptor: state.cpu_handle(depth.view)?,
            DepthBeginningAccess: replay_beginning_access(&resume_beginning(&depth.depth_ending)),
            StencilBeginningAccess: replay_beginning_access(&resume_beginning(
                &depth.stencil_ending,
            )),
            DepthEndingAccess: replay_ending_access(
                state,
                &md::RenderPassEndingAccess::Preserve,
                &mut storage,
            )?,
            StencilEndingAccess: replay_ending_access(
                state,
                &md::RenderPassEndingAccess::Preserve,
                &mut storage,
            )?,
        }),
        None => None,
    };
    let targets_slice = if targets.is_empty() {
        None
    } else {
        Some(targets.as_slice())
    };
    let depth_pointer = depth.as_ref().map(std::ptr::from_ref);
    let flags = (pass.flags & !2) | 4;
    unsafe {
        list.BeginRenderPass(
            targets_slice,
            depth_pointer,
            D3D12_RENDER_PASS_FLAGS(flags as i32),
        );
        list.EndRenderPass();
    }
    Ok(())
}

fn replay_beginning_access(
    access: &md::RenderPassBeginningAccess,
) -> D3D12_RENDER_PASS_BEGINNING_ACCESS {
    let empty = || D3D12_RENDER_PASS_BEGINNING_ACCESS_PRESERVE_LOCAL_PARAMETERS {
        AdditionalWidth: 0,
        AdditionalHeight: 0,
    };
    let (kind, anonymous) = match *access {
        md::RenderPassBeginningAccess::Discard => (
            D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_DISCARD,
            D3D12_RENDER_PASS_BEGINNING_ACCESS_0 {
                PreserveLocal: empty(),
            },
        ),
        md::RenderPassBeginningAccess::Preserve => (
            D3D12_RENDER_PASS_BEGINNING_ACCESS_TYPE_PRESERVE,
            D3D12_RENDER_PASS_BEGINNING_ACCESS_0 {
                PreserveLocal: empty(),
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
                PreserveLocal: empty(),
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

fn replay_ending_access(
    state: &ReplayState,
    access: &md::RenderPassEndingAccess,
    storage: &mut Vec<Vec<D3D12_RENDER_PASS_ENDING_ACCESS_RESOLVE_SUBRESOURCE_PARAMETERS>>,
) -> Result<D3D12_RENDER_PASS_ENDING_ACCESS, Error> {
    let empty = || D3D12_RENDER_PASS_ENDING_ACCESS_PRESERVE_LOCAL_PARAMETERS {
        AdditionalWidth: 0,
        AdditionalHeight: 0,
    };
    let (kind, anonymous) = match access {
        md::RenderPassEndingAccess::Discard => (
            D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_DISCARD,
            D3D12_RENDER_PASS_ENDING_ACCESS_0 {
                PreserveLocal: empty(),
            },
        ),
        md::RenderPassEndingAccess::Preserve => (
            D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_PRESERVE,
            D3D12_RENDER_PASS_ENDING_ACCESS_0 {
                PreserveLocal: empty(),
            },
        ),
        md::RenderPassEndingAccess::NoAccess => (
            D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_NO_ACCESS,
            D3D12_RENDER_PASS_ENDING_ACCESS_0 {
                PreserveLocal: empty(),
            },
        ),
        md::RenderPassEndingAccess::PreserveLocalRender {
            additional_width,
            additional_height,
        } => (
            D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_PRESERVE_LOCAL_RENDER,
            D3D12_RENDER_PASS_ENDING_ACCESS_0 {
                PreserveLocal: D3D12_RENDER_PASS_ENDING_ACCESS_PRESERVE_LOCAL_PARAMETERS {
                    AdditionalWidth: *additional_width,
                    AdditionalHeight: *additional_height,
                },
            },
        ),
        md::RenderPassEndingAccess::PreserveLocalSrv {
            additional_width,
            additional_height,
        } => (
            D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_PRESERVE_LOCAL_SRV,
            D3D12_RENDER_PASS_ENDING_ACCESS_0 {
                PreserveLocal: D3D12_RENDER_PASS_ENDING_ACCESS_PRESERVE_LOCAL_PARAMETERS {
                    AdditionalWidth: *additional_width,
                    AdditionalHeight: *additional_height,
                },
            },
        ),
        md::RenderPassEndingAccess::PreserveLocalUav {
            additional_width,
            additional_height,
        } => (
            D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_PRESERVE_LOCAL_UAV,
            D3D12_RENDER_PASS_ENDING_ACCESS_0 {
                PreserveLocal: D3D12_RENDER_PASS_ENDING_ACCESS_PRESERVE_LOCAL_PARAMETERS {
                    AdditionalWidth: *additional_width,
                    AdditionalHeight: *additional_height,
                },
            },
        ),
        md::RenderPassEndingAccess::Resolve(resolve) => {
            let source_raw = state.resource_raw(resolve.source)?;
            let destination_raw = state.resource_raw(resolve.destination)?;
            let mut subresources = Vec::with_capacity(resolve.subresources.len());
            for item in &resolve.subresources {
                subresources.push(
                    D3D12_RENDER_PASS_ENDING_ACCESS_RESOLVE_SUBRESOURCE_PARAMETERS {
                        SrcSubresource: item.source_subresource,
                        DstSubresource: item.destination_subresource,
                        DstX: item.destination_x,
                        DstY: item.destination_y,
                        SrcRect: RECT {
                            left: item.source_rect.left,
                            top: item.source_rect.top,
                            right: item.source_rect.right,
                            bottom: item.source_rect.bottom,
                        },
                    },
                );
            }
            let pointer = if subresources.is_empty() {
                std::ptr::null()
            } else {
                subresources.as_ptr()
            };
            let count = subresources.len() as u32;
            storage.push(subresources);
            (
                D3D12_RENDER_PASS_ENDING_ACCESS_TYPE_RESOLVE,
                D3D12_RENDER_PASS_ENDING_ACCESS_0 {
                    Resolve: ManuallyDrop::new(
                        D3D12_RENDER_PASS_ENDING_ACCESS_RESOLVE_PARAMETERS {
                            pSrcResource: unsafe { resource_option(source_raw) },
                            pDstResource: unsafe { resource_option(destination_raw) },
                            SubresourceCount: count,
                            pSubresourceParameters: pointer,
                            Format: DXGI_FORMAT(resolve.format as i32),
                            ResolveMode: D3D12_RESOLVE_MODE(resolve.mode as i32),
                            PreserveResolveSource: windows::core::BOOL::from(
                                resolve.preserve_source,
                            ),
                        },
                    ),
                },
            )
        }
    };
    Ok(D3D12_RENDER_PASS_ENDING_ACCESS {
        Type: kind,
        Anonymous: anonymous,
    })
}

fn apply_initial_state_override(
    state: &ReplayState,
    list: &ID3D12GraphicsCommandList,
) -> Result<(), Error> {
    if let Some(viewport) = state.state_override.viewport {
        let converted = [D3D12_VIEWPORT {
            TopLeftX: viewport.x,
            TopLeftY: viewport.y,
            Width: viewport.width,
            Height: viewport.height,
            MinDepth: viewport.min_depth,
            MaxDepth: viewport.max_depth,
        }];
        unsafe { list.RSSetViewports(&converted) };
    }
    if let Some(scissor) = state.state_override.scissor {
        let converted = [RECT {
            left: scissor.left,
            top: scissor.top,
            right: scissor.right,
            bottom: scissor.bottom,
        }];
        unsafe { list.RSSetScissorRects(&converted) };
    }
    if let Some(factor) = state.state_override.blend_constants {
        unsafe { list.OMSetBlendFactor(Some(&factor)) };
    }
    if let Some(value) = state.state_override.stencil_reference {
        unsafe { list.OMSetStencilRef(value) };
    }
    if let Some(bias) = state.state_override.depth_bias {
        let list9: ID3D12GraphicsCommandList9 = list.cast().map_err(|error| {
            Error::Windows(format!("ID3D12GraphicsCommandList9 unavailable: {error}"))
        })?;
        unsafe { list9.RSSetDepthBias(bias.constant, bias.clamp, bias.slope) };
    }
    if state.state_override.topology.is_some() {
        let captured = state
            .graphics
            .recorded_topology
            .or(state.graphics.topology)
            .unwrap_or(0);
        let topology = state.effective_topology(captured);
        unsafe { list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(topology as i32)) };
    }
    if let Some(bounds) = state.state_override.depth_bounds {
        let list1: ID3D12GraphicsCommandList1 = list.cast().map_err(|error| {
            Error::Windows(format!("ID3D12GraphicsCommandList1 unavailable: {error}"))
        })?;
        unsafe { list1.OMSetDepthBounds(bounds[0], bounds[1]) };
    }
    Ok(())
}

fn restore_graphics_state(
    state: &mut ReplayState,
    list: &ID3D12GraphicsCommandList,
) -> Result<(), Error> {
    let graphics = state.graphics.clone();
    if let Some(id) = graphics.state_object
        && state.state_object_types.get(&id).copied() == Some(3)
    {
        let list4: ID3D12GraphicsCommandList4 = list.cast().map_err(|error| {
            Error::Windows(format!("ID3D12GraphicsCommandList4 unavailable: {error}"))
        })?;
        let object = state.state_object(id)?;
        unsafe { list4.SetPipelineState1(object) };
        state.bound_state_object = Some(id);
        state.bound_program = None;
    } else if let Some(id) = graphics.pipeline {
        let pipeline = state
            .pipelines
            .get(&id)
            .ok_or(Error::MissingPipeline { pipeline: id.raw() })?;
        unsafe { list.SetPipelineState(pipeline) };
        state.bound_state_object = None;
        state.bound_program = None;
    }
    if let Some(id) = graphics.root_signature {
        let root = state.roots.get(&id).ok_or(Error::MissingRootSignature {
            root_signature: id.raw(),
        })?;
        unsafe { list.SetGraphicsRootSignature(root) };
    }
    for argument in &graphics.root_arguments {
        match argument {
            RootArgument::Table { parameter, handle } => unsafe {
                list.SetGraphicsRootDescriptorTable(*parameter, *handle);
            },
            RootArgument::Constant {
                parameter,
                value,
                offset,
            } => unsafe {
                list.SetGraphicsRoot32BitConstant(*parameter, *value, *offset);
            },
            RootArgument::Constants {
                parameter,
                values,
                offset,
            } => unsafe {
                list.SetGraphicsRoot32BitConstants(
                    *parameter,
                    values.len() as u32,
                    values.as_ptr().cast(),
                    *offset,
                );
            },
            RootArgument::BufferView {
                parameter,
                kind,
                address,
            } => unsafe {
                match kind {
                    md::RootBufferViewKind::ConstantBuffer => {
                        list.SetGraphicsRootConstantBufferView(*parameter, *address)
                    }
                    md::RootBufferViewKind::ShaderResource => {
                        list.SetGraphicsRootShaderResourceView(*parameter, *address)
                    }
                    md::RootBufferViewKind::UnorderedAccess => {
                        list.SetGraphicsRootUnorderedAccessView(*parameter, *address)
                    }
                }
            },
        }
    }
    if !graphics.viewports.is_empty() || state.state_override.viewport.is_some() {
        let converted: Vec<D3D12_VIEWPORT> = match state.state_override.viewport {
            Some(viewport) => vec![D3D12_VIEWPORT {
                TopLeftX: viewport.x,
                TopLeftY: viewport.y,
                Width: viewport.width,
                Height: viewport.height,
                MinDepth: viewport.min_depth,
                MaxDepth: viewport.max_depth,
            }],
            None => graphics
                .viewports
                .iter()
                .map(|viewport| D3D12_VIEWPORT {
                    TopLeftX: viewport.top_left_x,
                    TopLeftY: viewport.top_left_y,
                    Width: viewport.width,
                    Height: viewport.height,
                    MinDepth: viewport.min_depth,
                    MaxDepth: viewport.max_depth,
                })
                .collect(),
        };
        unsafe { list.RSSetViewports(&converted) };
    }
    if !graphics.scissors.is_empty() || state.state_override.scissor.is_some() {
        let converted = match state.state_override.scissor {
            Some(scissor) => vec![RECT {
                left: scissor.left,
                top: scissor.top,
                right: scissor.right,
                bottom: scissor.bottom,
            }],
            None => rects_to_windows(&graphics.scissors),
        };
        unsafe { list.RSSetScissorRects(&converted) };
    }
    let captured_topology = graphics
        .recorded_topology
        .or(graphics.topology)
        .unwrap_or(0);
    let topology = state.effective_topology(captured_topology);
    state.graphics.topology = Some(topology);
    unsafe { list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(topology as i32)) };
    let mut handles = Vec::with_capacity(graphics.render_targets.len());
    for target in &graphics.render_targets {
        handles.push(state.cpu_handle(*target)?);
    }
    let depth = match graphics.depth_stencil {
        Some(target) => Some(state.cpu_handle(target)?),
        None => None,
    };
    unsafe {
        list.OMSetRenderTargets(
            handles.len() as u32,
            if handles.is_empty() {
                None
            } else {
                Some(handles.as_ptr())
            },
            false,
            depth.as_ref().map(std::ptr::from_ref),
        )
    };
    match state.state_override.stencil_reference {
        Some(value) => unsafe { list.OMSetStencilRef(value) },
        None => match graphics.stencil_ref {
            StencilRef::Single(value) => unsafe { list.OMSetStencilRef(value) },
            StencilRef::FrontBack(front, back) => {
                let list8: ID3D12GraphicsCommandList8 = list.cast().map_err(|error| {
                    Error::Windows(format!("ID3D12GraphicsCommandList8 unavailable: {error}"))
                })?;
                unsafe { list8.OMSetFrontAndBackStencilRef(front, back) };
            }
        },
    }
    if let Some(factor) = state.state_override.blend_constants {
        unsafe { list.OMSetBlendFactor(Some(&factor)) };
    }
    if let Some(bounds) = state.state_override.depth_bounds {
        let list1: ID3D12GraphicsCommandList1 = list.cast().map_err(|error| {
            Error::Windows(format!("ID3D12GraphicsCommandList1 unavailable: {error}"))
        })?;
        unsafe { list1.OMSetDepthBounds(bounds[0], bounds[1]) };
    }
    Ok(())
}

fn restore_command_list_state(
    state: &mut ReplayState,
    list: &ID3D12GraphicsCommandList,
) -> Result<(), Error> {
    if !state.bound_heaps.is_empty() {
        let mut values: Vec<Option<ID3D12DescriptorHeap>> =
            Vec::with_capacity(state.bound_heaps.len());
        for heap in &state.bound_heaps {
            let entry = state
                .descriptor_heaps
                .get(heap)
                .ok_or(Error::MissingDescriptorHeap { heap: heap.raw() })?;
            values.push(Some(entry.heap.clone()));
        }
        unsafe { list.SetDescriptorHeaps(&values) };
    }
    restore_graphics_state(state, list)?;
    if let Some(program) = state.graphics.program.clone() {
        apply_set_program(state, list, &program)?;
    }
    if let Some(id) = state.compute.root_signature {
        let root = state.roots.get(&id).ok_or(Error::MissingRootSignature {
            root_signature: id.raw(),
        })?;
        unsafe { list.SetComputeRootSignature(root) };
        apply_compute_root_arguments(state, list, &state.compute.root_arguments);
    }
    Ok(())
}

fn descriptor_table_bound(state: &ReplayState, handle: D3D12_GPU_DESCRIPTOR_HANDLE) -> bool {
    state.bound_heaps.iter().any(|id| {
        state.descriptor_heaps.get(id).is_some_and(|heap| {
            if heap.increment == 0 || handle.ptr < heap.gpu_start.ptr {
                return false;
            }
            let offset = handle.ptr - heap.gpu_start.ptr;
            if !offset.is_multiple_of(u64::from(heap.increment)) {
                return false;
            }
            offset / u64::from(heap.increment) < u64::from(heap.desc.num_descriptors)
        })
    })
}

fn apply_graphics_root_arguments(
    state: &ReplayState,
    list: &ID3D12GraphicsCommandList,
    arguments: &[RootArgument],
) {
    for argument in arguments {
        match argument {
            RootArgument::Table { parameter, handle } => {
                if descriptor_table_bound(state, *handle) {
                    unsafe { list.SetGraphicsRootDescriptorTable(*parameter, *handle) };
                }
            }
            RootArgument::Constant {
                parameter,
                value,
                offset,
            } => unsafe {
                list.SetGraphicsRoot32BitConstant(*parameter, *value, *offset);
            },
            RootArgument::Constants {
                parameter,
                values,
                offset,
            } => unsafe {
                list.SetGraphicsRoot32BitConstants(
                    *parameter,
                    values.len() as u32,
                    values.as_ptr().cast(),
                    *offset,
                );
            },
            RootArgument::BufferView {
                parameter,
                kind,
                address,
            } => unsafe {
                match kind {
                    md::RootBufferViewKind::ConstantBuffer => {
                        list.SetGraphicsRootConstantBufferView(*parameter, *address)
                    }
                    md::RootBufferViewKind::ShaderResource => {
                        list.SetGraphicsRootShaderResourceView(*parameter, *address)
                    }
                    md::RootBufferViewKind::UnorderedAccess => {
                        list.SetGraphicsRootUnorderedAccessView(*parameter, *address)
                    }
                }
            },
        }
    }
}

fn apply_compute_root_arguments(
    state: &ReplayState,
    list: &ID3D12GraphicsCommandList,
    arguments: &[RootArgument],
) {
    for argument in arguments {
        match argument {
            RootArgument::Table { parameter, handle } => {
                if descriptor_table_bound(state, *handle) {
                    unsafe { list.SetComputeRootDescriptorTable(*parameter, *handle) };
                }
            }
            RootArgument::Constant {
                parameter,
                value,
                offset,
            } => unsafe {
                list.SetComputeRoot32BitConstant(*parameter, *value, *offset);
            },
            RootArgument::Constants {
                parameter,
                values,
                offset,
            } => unsafe {
                list.SetComputeRoot32BitConstants(
                    *parameter,
                    values.len() as u32,
                    values.as_ptr().cast(),
                    *offset,
                );
            },
            RootArgument::BufferView {
                parameter,
                kind,
                address,
            } => unsafe {
                match kind {
                    md::RootBufferViewKind::ConstantBuffer => {
                        list.SetComputeRootConstantBufferView(*parameter, *address)
                    }
                    md::RootBufferViewKind::ShaderResource => {
                        list.SetComputeRootShaderResourceView(*parameter, *address)
                    }
                    md::RootBufferViewKind::UnorderedAccess => {
                        list.SetComputeRootUnorderedAccessView(*parameter, *address)
                    }
                }
            },
        }
    }
}

fn apply_set_program(
    state: &ReplayState,
    list: &ID3D12GraphicsCommandList,
    program: &md::SetProgram,
) -> Result<u8, Error> {
    let list10: ID3D12GraphicsCommandList10 = list.cast().map_err(|error| {
        Error::Windows(format!("ID3D12GraphicsCommandList10 unavailable: {error}"))
    })?;
    let mut native = D3D12_SET_PROGRAM_DESC::default();
    let program_kind = match program {
        md::SetProgram::GenericPipeline { program_identifier } => {
            native.Type = D3D12_PROGRAM_TYPE_GENERIC_PIPELINE;
            native.Anonymous = D3D12_SET_PROGRAM_DESC_0 {
                GenericPipeline: D3D12_SET_GENERIC_PIPELINE_DESC {
                    ProgramIdentifier: state.relocation.program_identifier(program_identifier)?,
                },
            };
            0
        }
        md::SetProgram::RaytracingPipeline { program_identifier } => {
            native.Type = D3D12_PROGRAM_TYPE_RAYTRACING_PIPELINE;
            native.Anonymous = D3D12_SET_PROGRAM_DESC_0 {
                RaytracingPipeline: D3D12_SET_RAYTRACING_PIPELINE_DESC {
                    ProgramIdentifier: state.relocation.program_identifier(program_identifier)?,
                },
            };
            1
        }
        md::SetProgram::WorkGraph {
            program_identifier,
            flags,
            backing_memory,
            node_local_root_arguments_table,
        } => {
            let backing_memory = match backing_memory {
                Some(range) => D3D12_GPU_VIRTUAL_ADDRESS_RANGE {
                    StartAddress: state.buffer_address(range.address)?,
                    SizeInBytes: range.size,
                },
                None => D3D12_GPU_VIRTUAL_ADDRESS_RANGE::default(),
            };
            let node_table = match node_local_root_arguments_table {
                Some(range) => D3D12_GPU_VIRTUAL_ADDRESS_RANGE_AND_STRIDE {
                    StartAddress: state.buffer_address(range.address)?,
                    SizeInBytes: range.size,
                    StrideInBytes: range.stride,
                },
                None => D3D12_GPU_VIRTUAL_ADDRESS_RANGE_AND_STRIDE::default(),
            };
            native.Type = D3D12_PROGRAM_TYPE_WORK_GRAPH;
            native.Anonymous = D3D12_SET_PROGRAM_DESC_0 {
                WorkGraph: D3D12_SET_WORK_GRAPH_DESC {
                    ProgramIdentifier: state.relocation.program_identifier(program_identifier)?,
                    Flags: D3D12_SET_WORK_GRAPH_FLAGS(*flags as i32),
                    BackingMemory: backing_memory,
                    NodeLocalRootArgumentsTable: node_table,
                },
            };
            2
        }
        md::SetProgram::MlirProgram {
            program_identifier,
            flags,
        } => {
            let native = agility::SetProgramDesc {
                kind: 6,
                data: agility::SetProgramDescData {
                    mlir_program: agility::SetMlirProgramDesc {
                        program_identifier: state
                            .relocation
                            .program_identifier(program_identifier)?,
                        flags: *flags as i32,
                    },
                },
            };
            unsafe { agility::set_program_raw(Interface::as_raw(&list10), &native) };
            3
        }
    };
    if !matches!(program, md::SetProgram::MlirProgram { .. }) {
        unsafe { list10.SetProgram(&native) };
    }
    Ok(program_kind)
}

fn restore_trace_state(state: &ReplayState, list: &ID3D12GraphicsCommandList) -> Result<(), Error> {
    if let Some(id) = state.graphics.state_object
        && state.state_object_types.get(&id).copied() == Some(3)
    {
        let list4: ID3D12GraphicsCommandList4 = list.cast().map_err(|error| {
            Error::Windows(format!("ID3D12GraphicsCommandList4 unavailable: {error}"))
        })?;
        let object = state.state_object(id)?;
        unsafe { list4.SetPipelineState1(object) };
    }
    if let Some(id) = state.graphics.pipeline {
        let pipeline = state
            .pipelines
            .get(&id)
            .ok_or(Error::MissingPipeline { pipeline: id.raw() })?;
        unsafe { list.SetPipelineState(pipeline) };
    }
    if let Some(program) = &state.graphics.program {
        apply_set_program(state, list, program)?;
    }
    if state.graphics.state_object.is_none()
        && state.graphics.pipeline.is_none()
        && state.graphics.program.is_none()
    {
        unsafe { list.SetPipelineState(None::<&ID3D12PipelineState>) };
    }
    match state.graphics.root_signature {
        Some(id) => {
            let root = state.roots.get(&id).ok_or(Error::MissingRootSignature {
                root_signature: id.raw(),
            })?;
            unsafe { list.SetGraphicsRootSignature(root) };
            apply_graphics_root_arguments(state, list, &state.graphics.root_arguments);
        }
        None => unsafe { list.SetGraphicsRootSignature(None::<&ID3D12RootSignature>) },
    }
    match state.compute.root_signature {
        Some(id) => {
            let root = state.roots.get(&id).ok_or(Error::MissingRootSignature {
                root_signature: id.raw(),
            })?;
            unsafe { list.SetComputeRootSignature(root) };
            apply_compute_root_arguments(state, list, &state.compute.root_arguments);
        }
        None => unsafe { list.SetComputeRootSignature(None::<&ID3D12RootSignature>) },
    }
    Ok(())
}

fn apply_trace(
    state: &ReplayState,
    list: &ID3D12GraphicsCommandList,
    trace: &TraceState,
) -> Result<(), Error> {
    let address = unsafe { trace.buffer.GetGPUVirtualAddress() }
        .checked_add(trace.address_offset)
        .ok_or_else(|| Error::Windows("Direct3D 12 trace address overflows".to_owned()))?;
    match &trace.binding {
        TraceBinding::Pipeline { pipeline, compute } => {
            unsafe { list.SetPipelineState(pipeline) };
            if *compute {
                unsafe { list.SetComputeRootSignature(&trace.root_signature) };
                apply_compute_root_arguments(state, list, &state.compute.root_arguments);
                unsafe { list.SetComputeRootUnorderedAccessView(trace.root_parameter, address) };
            } else {
                unsafe { list.SetGraphicsRootSignature(&trace.root_signature) };
                apply_graphics_root_arguments(state, list, &state.graphics.root_arguments);
                unsafe { list.SetGraphicsRootUnorderedAccessView(trace.root_parameter, address) };
            }
        }
        TraceBinding::Raytracing { state_object, .. } => {
            let list4: ID3D12GraphicsCommandList4 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList4 unavailable: {error}"))
            })?;
            unsafe {
                list4.SetPipelineState1(state_object);
                list.SetComputeRootSignature(&trace.root_signature);
                apply_compute_root_arguments(state, list, &state.compute.root_arguments);
                list.SetComputeRootUnorderedAccessView(trace.root_parameter, address);
            }
        }
        TraceBinding::WorkGraph { .. } => unsafe {
            list.SetComputeRootSignature(&trace.root_signature);
            apply_compute_root_arguments(state, list, &state.compute.root_arguments);
            list.SetComputeRootUnorderedAccessView(trace.root_parameter, address);
        },
        TraceBinding::GenericProgram {
            program_identifier, ..
        } => {
            let list10: ID3D12GraphicsCommandList10 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList10 unavailable: {error}"))
            })?;
            let native = D3D12_SET_PROGRAM_DESC {
                Type: D3D12_PROGRAM_TYPE_GENERIC_PIPELINE,
                Anonymous: D3D12_SET_PROGRAM_DESC_0 {
                    GenericPipeline: D3D12_SET_GENERIC_PIPELINE_DESC {
                        ProgramIdentifier: D3D12_PROGRAM_IDENTIFIER {
                            OpaqueData: *program_identifier,
                        },
                    },
                },
            };
            unsafe {
                list10.SetProgram(&native);
                list.SetGraphicsRootSignature(&trace.root_signature);
                apply_graphics_root_arguments(state, list, &state.graphics.root_arguments);
                list.SetGraphicsRootUnorderedAccessView(trace.root_parameter, address);
            }
        }
    }
    Ok(())
}

fn state_object_dependencies(capture: &Capture, id: ObjectId) -> Vec<ObjectId> {
    let mut dependencies = Vec::new();
    let Some(object) = capture.state_objects.get(&id) else {
        return dependencies;
    };
    if let Some(base) = object.base {
        dependencies.push(base);
    }
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::ExistingCollection {
            collection: Some(collection),
            ..
        } = subobject
        {
            dependencies.push(*collection);
        }
    }
    dependencies
}

fn affected_state_objects(
    capture: &Capture,
    patches: &BTreeMap<ObjectId, d3d_trace::StateObjectPatch>,
) -> BTreeSet<ObjectId> {
    let mut affected: BTreeSet<ObjectId> = patches.keys().copied().collect();
    loop {
        let mut changed = false;
        for id in capture.state_objects.keys() {
            if affected.contains(id) {
                continue;
            }
            if state_object_dependencies(capture, *id)
                .iter()
                .any(|dependency| affected.contains(dependency))
            {
                affected.insert(*id);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    affected
}

struct TracedStateObjectBuilder<'a> {
    state: &'a ReplayState,
    capture: &'a Capture,
    patches: &'a BTreeMap<ObjectId, d3d_trace::StateObjectPatch>,
    affected: BTreeSet<ObjectId>,
    traced_root: Option<(ObjectId, *mut c_void)>,
    cache: BTreeMap<ObjectId, ID3D12StateObject>,
}

impl TracedStateObjectBuilder<'_> {
    fn build(&mut self, id: ObjectId, depth: usize) -> Result<(), Error> {
        if self.cache.contains_key(&id) {
            return Ok(());
        }
        if depth > 16 {
            return Err(Error::Windows(format!(
                "Direct3D 12 state object {} nests dependencies too deeply for shader trace",
                id.raw()
            )));
        }
        let model = self
            .capture
            .state_objects
            .get(&id)
            .ok_or(Error::MissingStateObject {
                state_object: id.raw(),
            })?
            .clone();
        if let Some(base) = model.base
            && self.affected.contains(&base)
        {
            self.build(base, depth + 1)?;
        }
        for subobject in &model.desc.subobjects {
            if let md::StateSubobject::ExistingCollection {
                collection: Some(collection),
                ..
            } = subobject
                && self.affected.contains(collection)
            {
                self.build(*collection, depth + 1)?;
            }
        }
        let mut desc = model.desc;
        if let Some(patch) = self.patches.get(&id) {
            for library in &patch.libraries {
                let subobject = desc.subobjects.get_mut(library.subobject).ok_or_else(|| {
                    Error::Windows(format!(
                        "Direct3D 12 state object {} has no subobject {} for shader trace",
                        id.raw(),
                        library.subobject
                    ))
                })?;
                match subobject {
                    md::StateSubobject::DxilLibrary { library: bytes, .. } => {
                        *bytes = library.bytes.clone();
                    }
                    _ => {
                        return Err(Error::Windows(format!(
                            "Direct3D 12 state object {} subobject {} is not a DXIL library",
                            id.raw(),
                            library.subobject
                        )));
                    }
                }
            }
            if let Some(patch) = &patch.root {
                match patch {
                    d3d_trace::RootSignaturePatch::Serialized { subobject, blob } => {
                        let target = desc.subobjects.get_mut(*subobject).ok_or_else(|| {
                            Error::Windows(format!(
                                "Direct3D 12 state object {} has no global root signature subobject {}",
                                id.raw(),
                                subobject
                            ))
                        })?;
                        match target {
                            md::StateSubobject::GlobalSerializedRootSignature { blob: current } => {
                                *current = blob.clone();
                            }
                            _ => {
                                return Err(Error::Windows(format!(
                                    "Direct3D 12 state object {} subobject {} is not a serialized global root signature",
                                    id.raw(),
                                    subobject
                                )));
                            }
                        }
                    }
                    d3d_trace::RootSignaturePatch::AppendSerialized { blob } => {
                        desc.subobjects
                            .push(md::StateSubobject::GlobalSerializedRootSignature {
                                blob: blob.clone(),
                            });
                    }
                    d3d_trace::RootSignaturePatch::Reference { .. } => {}
                }
            }
        }
        for subobject in &mut desc.subobjects {
            if let md::StateSubobject::DxilLibrary { library, .. } = subobject
                && root_signature::contains_root_signature(library)
            {
                *library = root_signature::strip_root_signature(library).map_err(Error::Windows)?;
            }
        }
        let base_raw = match model.base {
            Some(base) if self.affected.contains(&base) => self
                .cache
                .get(&base)
                .map_or(std::ptr::null_mut(), Interface::as_raw),
            Some(base) => self
                .state
                .state_objects
                .get(&base)
                .map_or(std::ptr::null_mut(), Interface::as_raw),
            None => std::ptr::null_mut(),
        };
        let built = {
            let mut resolve_root = |root: ObjectId| -> *mut c_void {
                if let Some((traced_id, raw)) = self.traced_root
                    && root == traced_id
                {
                    raw
                } else {
                    self.state
                        .roots
                        .get(&root)
                        .map_or(std::ptr::null_mut(), Interface::as_raw)
                }
            };
            let mut resolve_collection = |collection: ObjectId| -> *mut c_void {
                if self.affected.contains(&collection) {
                    self.cache
                        .get(&collection)
                        .map_or(std::ptr::null_mut(), Interface::as_raw)
                } else {
                    self.state
                        .state_objects
                        .get(&collection)
                        .map_or(std::ptr::null_mut(), Interface::as_raw)
                }
            };
            let mut resolve_session = |session: ObjectId| -> *mut c_void {
                self.state
                    .shader_cache_sessions
                    .get(&session)
                    .map_or(std::ptr::null_mut(), Interface::as_raw)
            };
            state_object::BuiltStateObject::build(
                &desc,
                &mut resolve_root,
                &mut resolve_collection,
                &mut resolve_session,
            )
            .map_err(Error::Windows)?
        };
        let raw_device = Interface::as_raw(&self.state.device);
        let mut raw: *mut c_void = std::ptr::null_mut();
        let result = if base_raw.is_null() {
            let vtable = unsafe { &**(raw_device as *const *const ID3D12Device5_Vtbl) };
            unsafe {
                (vtable.CreateStateObject)(
                    raw_device,
                    built.desc(),
                    &ID3D12StateObject::IID,
                    &mut raw,
                )
            }
        } else {
            let vtable = unsafe { &**(raw_device as *const *const ID3D12Device7_Vtbl) };
            unsafe {
                (vtable.AddToStateObject)(
                    raw_device,
                    built.desc(),
                    base_raw,
                    &ID3D12StateObject::IID,
                    &mut raw,
                )
            }
        };
        if result.0 < 0 || raw.is_null() {
            return Err(Error::Windows(format!(
                "CreateStateObject for traced state object {} failed: 0x{:08x}",
                id.raw(),
                result.0
            )));
        }
        self.cache
            .insert(id, unsafe { ID3D12StateObject::from_raw(raw) });
        Ok(())
    }
}

fn build_traced_state_object(
    state: &ReplayState,
    capture: &Capture,
    state_object: ObjectId,
    patches: &BTreeMap<ObjectId, d3d_trace::StateObjectPatch>,
    root_blob: &[u8],
    root_node_mask: u32,
) -> Result<
    (
        ID3D12StateObject,
        ID3D12RootSignature,
        Vec<ID3D12StateObject>,
    ),
    Error,
> {
    let root_signature =
        d3d_trace::create_root_signature_from_blob(&state.device, root_node_mask, root_blob)?;
    let (bound, keep_alive) = build_traced_state_object_with_signature(
        state,
        capture,
        state_object,
        patches,
        &root_signature,
    )?;
    Ok((bound, root_signature, keep_alive))
}

fn build_traced_state_object_with_signature(
    state: &ReplayState,
    capture: &Capture,
    state_object: ObjectId,
    patches: &BTreeMap<ObjectId, d3d_trace::StateObjectPatch>,
    root_signature: &ID3D12RootSignature,
) -> Result<(ID3D12StateObject, Vec<ID3D12StateObject>), Error> {
    let root_reference = patches.values().find_map(|patch| match &patch.root {
        Some(d3d_trace::RootSignaturePatch::Reference { root_signature }) => Some(*root_signature),
        _ => None,
    });
    let affected = affected_state_objects(capture, patches);
    let mut builder = TracedStateObjectBuilder {
        state,
        capture,
        patches,
        affected,
        traced_root: root_reference.map(|id| (id, Interface::as_raw(root_signature))),
        cache: BTreeMap::new(),
    };
    builder.build(state_object, 0)?;
    let bound = builder.cache.get(&state_object).cloned().ok_or_else(|| {
        Error::Windows(format!(
            "Direct3D 12 traced state object {} was not created",
            state_object.raw()
        ))
    })?;
    let keep_alive = std::mem::take(&mut builder.cache).into_values().collect();
    drop(builder);
    Ok((bound, keep_alive))
}

fn prepare_trace(
    state: &mut ReplayState,
    capture: &Capture,
    plan: &d3d_trace::TracePlan,
) -> Result<(), Error> {
    let trace = build_trace_state(state, capture, plan, None, None)?;
    state.trace = Some(trace);
    Ok(())
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum TraceBuildKey {
    Pipeline {
        pipeline: ObjectId,
        root_signature: ObjectId,
        shader: u64,
    },
    GenericProgram {
        state_object: ObjectId,
        program_name: String,
        shader: u64,
    },
}

struct TracePipelineCache {
    pipelines: BTreeMap<TraceBuildKey, (ID3D12RootSignature, TraceBinding)>,
    root_signatures: BTreeMap<(ObjectId, u32), ID3D12RootSignature>,
}

impl TracePipelineCache {
    fn new() -> Self {
        Self {
            pipelines: BTreeMap::new(),
            root_signatures: BTreeMap::new(),
        }
    }
}

fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

fn state_object_patches_hash(
    patches: &BTreeMap<ObjectId, d3d_trace::StateObjectPatch>,
    root_blob: &[u8],
    root_node_mask: u32,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    for (owner, patch) in patches {
        owner.raw().hash(&mut hasher);
        for library in &patch.libraries {
            library.subobject.hash(&mut hasher);
            library.bytes.hash(&mut hasher);
        }
        match &patch.root {
            None => 0u8.hash(&mut hasher),
            Some(d3d_trace::RootSignaturePatch::Reference { root_signature }) => {
                1u8.hash(&mut hasher);
                root_signature.raw().hash(&mut hasher);
            }
            Some(d3d_trace::RootSignaturePatch::Serialized { subobject, blob }) => {
                2u8.hash(&mut hasher);
                subobject.hash(&mut hasher);
                blob.hash(&mut hasher);
            }
            Some(d3d_trace::RootSignaturePatch::AppendSerialized { blob }) => {
                3u8.hash(&mut hasher);
                blob.hash(&mut hasher);
            }
        }
    }
    root_blob.hash(&mut hasher);
    root_node_mask.hash(&mut hasher);
    hasher.finish()
}

fn build_trace_state(
    state: &mut ReplayState,
    capture: &Capture,
    plan: &d3d_trace::TracePlan,
    batch: Option<TraceBatchPlacement<'_>>,
    mut cache: Option<&mut TracePipelineCache>,
) -> Result<TraceState, Error> {
    match &plan.target {
        d3d_trace::TraceTarget::Pipeline {
            pipeline,
            root_signature: root_signature_id,
            root_parameter,
        } => {
            let cache_key = TraceBuildKey::Pipeline {
                pipeline: *pipeline,
                root_signature: *root_signature_id,
                shader: hash_bytes(&plan.instrumented.bytecode),
            };
            if let Some((root_signature, binding)) = cache
                .as_ref()
                .and_then(|cache| cache.pipelines.get(&cache_key))
            {
                return build_trace_state_finish(
                    state,
                    plan,
                    *root_parameter,
                    root_signature.clone(),
                    binding.clone(),
                    batch,
                );
            }
            let root_key = (*root_signature_id, plan.instrumented.uav_slot);
            let root_signature = match cache
                .as_ref()
                .and_then(|cache| cache.root_signatures.get(&root_key))
            {
                Some(root_signature) => root_signature.clone(),
                None => {
                    let root = capture.root_signatures.get(root_signature_id).ok_or(
                        Error::MissingRootSignature {
                            root_signature: root_signature_id.raw(),
                        },
                    )?;
                    let blob = root_signature::resolve_root_signature_blob(root)
                        .map_err(Error::Windows)?;
                    let extended_blob =
                        d3d_trace::materialize_root_signature(&blob, plan.instrumented.uav_slot)?;
                    let root_signature = d3d_trace::create_root_signature_from_blob(
                        &state.device,
                        root.node_mask,
                        &extended_blob,
                    )?;
                    if let Some(cache) = cache.as_deref_mut() {
                        cache
                            .root_signatures
                            .insert(root_key, root_signature.clone());
                    }
                    root_signature
                }
            };
            apply_default_psdb(
                state,
                capture.psdb_bindings.get(pipeline).copied().flatten(),
            )?;
            let description = capture
                .pipelines
                .get(pipeline)
                .ok_or(Error::MissingPipeline {
                    pipeline: pipeline.raw(),
                })?;
            let (traced, compute) = match (plan.stage, description) {
                (stage, md::PipelineDesc::Graphics(graphics)) if stage != TraceStage::Compute => {
                    let mut traced = graphics.as_ref().clone();
                    match stage {
                        TraceStage::Vertex => traced.vs = plan.instrumented.bytecode.clone(),
                        TraceStage::TessellationControl => {
                            traced.hs = plan.instrumented.bytecode.clone();
                        }
                        TraceStage::TessellationEvaluation => {
                            traced.ds = plan.instrumented.bytecode.clone();
                        }
                        TraceStage::Geometry => traced.gs = plan.instrumented.bytecode.clone(),
                        TraceStage::Fragment => traced.ps = plan.instrumented.bytecode.clone(),
                        _ => unreachable!("validated graphics trace stage"),
                    }
                    traced.cached_pso.clear();
                    (md::PipelineDesc::Graphics(Box::new(traced)), false)
                }
                (TraceStage::Compute, md::PipelineDesc::Compute(compute)) => {
                    let mut traced = compute.as_ref().clone();
                    traced.cs = plan.instrumented.bytecode.clone();
                    traced.cached_pso.clear();
                    (md::PipelineDesc::Compute(Box::new(traced)), true)
                }
                (stage, md::PipelineDesc::Stream(stream)) => {
                    let mut traced = stream.as_ref().clone();
                    let mut replaced = false;
                    let mut has_root = false;
                    traced.subobjects.retain_mut(|subobject| match subobject {
                        md::PipelineSubobject::CachedPso(_) => false,
                        md::PipelineSubobject::RootSignature { .. } => {
                            has_root = true;
                            true
                        }
                        md::PipelineSubobject::VertexShader(bytes)
                            if stage == TraceStage::Vertex =>
                        {
                            *bytes = plan.instrumented.bytecode.clone();
                            replaced = true;
                            true
                        }
                        md::PipelineSubobject::HullShader(bytes)
                            if stage == TraceStage::TessellationControl =>
                        {
                            *bytes = plan.instrumented.bytecode.clone();
                            replaced = true;
                            true
                        }
                        md::PipelineSubobject::DomainShader(bytes)
                            if stage == TraceStage::TessellationEvaluation =>
                        {
                            *bytes = plan.instrumented.bytecode.clone();
                            replaced = true;
                            true
                        }
                        md::PipelineSubobject::GeometryShader(bytes)
                            if stage == TraceStage::Geometry =>
                        {
                            *bytes = plan.instrumented.bytecode.clone();
                            replaced = true;
                            true
                        }
                        md::PipelineSubobject::PixelShader(bytes)
                            if stage == TraceStage::Fragment =>
                        {
                            *bytes = plan.instrumented.bytecode.clone();
                            replaced = true;
                            true
                        }
                        md::PipelineSubobject::ComputeShader(bytes)
                            if stage == TraceStage::Compute =>
                        {
                            *bytes = plan.instrumented.bytecode.clone();
                            replaced = true;
                            true
                        }
                        md::PipelineSubobject::AmplificationShader(bytes)
                            if stage == TraceStage::Task =>
                        {
                            *bytes = plan.instrumented.bytecode.clone();
                            replaced = true;
                            true
                        }
                        md::PipelineSubobject::MeshShader(bytes) if stage == TraceStage::Mesh => {
                            *bytes = plan.instrumented.bytecode.clone();
                            replaced = true;
                            true
                        }
                        _ => true,
                    });
                    if !replaced {
                        return Err(Error::Windows(format!(
                            "Direct3D 12 pipeline state stream {} has no {} shader subobject to replace",
                            pipeline.raw(),
                            stage.name()
                        )));
                    }
                    if !has_root {
                        let serialized = traced.subobjects.iter().position(|subobject| {
                            matches!(subobject, md::PipelineSubobject::SerializedRootSignature(_))
                        });
                        match serialized {
                            Some(index) => {
                                let original = match &traced.subobjects[index] {
                                    md::PipelineSubobject::SerializedRootSignature(blob) => {
                                        blob.clone()
                                    }
                                    _ => unreachable!("serialized root signature index"),
                                };
                                let extended = d3d_trace::materialize_root_signature(
                                    &original,
                                    plan.instrumented.uav_slot,
                                )?;
                                if let Some(md::PipelineSubobject::SerializedRootSignature(blob)) =
                                    traced.subobjects.get_mut(index)
                                {
                                    *blob = extended;
                                }
                            }
                            None => traced
                                .subobjects
                                .push(md::PipelineSubobject::RootSignature {
                                    root_signature: Some(*root_signature_id),
                                }),
                        }
                    }
                    (
                        md::PipelineDesc::Stream(Box::new(traced)),
                        stage == TraceStage::Compute,
                    )
                }
                (stage, _) => {
                    return Err(Error::Windows(format!(
                        "Direct3D 12 pipeline {} cannot run a {} shader trace",
                        pipeline.raw(),
                        stage.name()
                    )));
                }
            };
            let root_raw = Interface::as_raw(&root_signature);
            let pipeline_state = match (&traced, compute) {
                (md::PipelineDesc::Compute(_), true) => {
                    let built = pipeline::BuiltComputePipeline::build(&traced, root_raw)
                        .map_err(Error::Windows)?;
                    unsafe { state.device.CreateComputePipelineState(&built.desc) }
                        .map_err(windows_error("CreateComputePipelineState"))?
                }
                (md::PipelineDesc::Graphics(_), false) => {
                    let built = pipeline::BuiltGraphicsPipeline::build(&traced, root_raw)
                        .map_err(Error::Windows)?;
                    unsafe { state.device.CreateGraphicsPipelineState(&built.desc) }
                        .map_err(windows_error("CreateGraphicsPipelineState"))?
                }
                (md::PipelineDesc::Stream(_), _) => {
                    let mut resolve_root = |root: ObjectId| -> *mut c_void {
                        state
                            .roots
                            .get(&root)
                            .map_or(std::ptr::null_mut(), Interface::as_raw)
                    };
                    let mut resolve_session = |session: ObjectId| -> *mut c_void {
                        state
                            .shader_cache_sessions
                            .get(&session)
                            .map_or(std::ptr::null_mut(), Interface::as_raw)
                    };
                    let built = pipeline::BuiltStreamPipeline::build_with_root(
                        &traced,
                        root_raw,
                        &mut resolve_root,
                        &mut resolve_session,
                    )
                    .map_err(Error::Windows)?;
                    let raw_device = Interface::as_raw(&state.device);
                    let vtable = unsafe { &**(raw_device as *const *const ID3D12Device2_Vtbl) };
                    let mut raw: *mut c_void = std::ptr::null_mut();
                    let result = unsafe {
                        (vtable.CreatePipelineState)(
                            raw_device,
                            &built.desc,
                            &ID3D12PipelineState::IID,
                            &mut raw,
                        )
                    };
                    if result.0 < 0 || raw.is_null() {
                        return Err(Error::Windows(format!(
                            "CreatePipelineState for traced pipeline {} failed: 0x{:08x}",
                            pipeline.raw(),
                            result.0
                        )));
                    }
                    unsafe { ID3D12PipelineState::from_raw(raw) }
                }
                _ => unreachable!("traced pipeline kind matches its trace stage"),
            };
            let binding = TraceBinding::Pipeline {
                pipeline: pipeline_state,
                compute,
            };
            if let Some(cache) = cache {
                cache
                    .pipelines
                    .insert(cache_key, (root_signature.clone(), binding.clone()));
            }
            build_trace_state_finish(state, plan, *root_parameter, root_signature, binding, batch)
        }
        d3d_trace::TraceTarget::Raytracing {
            state_object,
            patches,
            root_blob,
            root_node_mask,
            root_parameter,
            identifiers,
        } => {
            let (bound, root_signature, keep_alive) = build_traced_state_object(
                state,
                capture,
                *state_object,
                patches,
                root_blob,
                *root_node_mask,
            )?;
            for identifier in identifiers {
                let traced_identifier = object_shader_identifier(&bound, &identifier.export)?;
                state
                    .relocation
                    .redirect_identifier(identifier.captured(), &traced_identifier)?;
            }
            build_trace_state_finish(
                state,
                plan,
                *root_parameter,
                root_signature,
                TraceBinding::Raytracing {
                    state_object: bound,
                    _keep_alive: keep_alive,
                },
                batch,
            )
        }
        d3d_trace::TraceTarget::WorkGraph {
            state_object,
            program_name,
            captured_program_identifier,
            patches,
            root_blob,
            root_node_mask,
            root_parameter,
        } => {
            let (bound, root_signature, keep_alive) = build_traced_state_object(
                state,
                capture,
                *state_object,
                patches,
                root_blob,
                *root_node_mask,
            )?;
            let traced_identifier = state_object_program_identifier(&bound, program_name)?;
            state
                .relocation
                .redirect_identifier(captured_program_identifier, &traced_identifier)?;
            build_trace_state_finish(
                state,
                plan,
                *root_parameter,
                root_signature,
                TraceBinding::WorkGraph {
                    _state_object: bound,
                    _keep_alive: keep_alive,
                },
                batch,
            )
        }
        d3d_trace::TraceTarget::GenericProgram {
            state_object,
            program_name,
            patches,
            root_blob,
            root_node_mask,
            root_parameter,
        } => {
            let cache_key = TraceBuildKey::GenericProgram {
                state_object: *state_object,
                program_name: program_name.clone(),
                shader: state_object_patches_hash(patches, root_blob, *root_node_mask),
            };
            if let Some((root_signature, binding)) = cache
                .as_ref()
                .and_then(|cache| cache.pipelines.get(&cache_key))
            {
                return build_trace_state_finish(
                    state,
                    plan,
                    *root_parameter,
                    root_signature.clone(),
                    binding.clone(),
                    batch,
                );
            }
            let (bound, root_signature, keep_alive) = build_traced_state_object(
                state,
                capture,
                *state_object,
                patches,
                root_blob,
                *root_node_mask,
            )?;
            let traced_identifier = state_object_program_identifier(&bound, program_name)?;
            let program_identifier: [u64; 4] = std::array::from_fn(|index| {
                u64::from_le_bytes(
                    traced_identifier[index * 8..(index + 1) * 8]
                        .try_into()
                        .expect("thirty-two byte program identifier"),
                )
            });
            let binding = TraceBinding::GenericProgram {
                program_identifier,
                _keep_alive: keep_alive,
            };
            if let Some(cache) = cache {
                cache
                    .pipelines
                    .insert(cache_key, (root_signature.clone(), binding.clone()));
            }
            build_trace_state_finish(state, plan, *root_parameter, root_signature, binding, batch)
        }
    }
}

fn build_trace_state_finish(
    state: &mut ReplayState,
    plan: &d3d_trace::TracePlan,
    root_parameter: u32,
    root_signature: ID3D12RootSignature,
    binding: TraceBinding,
    batch: Option<TraceBatchPlacement<'_>>,
) -> Result<TraceState, Error> {
    let size = plan.instrumented.buffer_bytes;
    if let Some(placement) = batch {
        if !plan.instrumented.zero_initialized || plan.instrumented.counter_offset.is_some() {
            return Err(Error::Windows(
                "Direct3D 12 batched trace requires a zero-initialized buffer without a counter"
                    .to_owned(),
            ));
        }
        return Ok(TraceState {
            event: plan.event,
            root_parameter,
            root_signature,
            buffer: placement.shared.buffer.clone(),
            size,
            binding,
            address_offset: placement.offset,
        });
    }
    let buffer = create_trace_buffer(&state.device, size)?;
    let upload = create_buffer(
        &state.device,
        md::HeapType::Upload,
        size,
        D3D12_RESOURCE_STATE_GENERIC_READ,
    )?;
    let length = usize::try_from(size).map_err(|_| {
        Error::Windows("Direct3D 12 trace buffer size does not fit this host".to_owned())
    })?;
    let mut initial = if plan.instrumented.zero_initialized {
        vec![0u8; length]
    } else {
        vec![0xffu8; length]
    };
    if let Some(offset) = plan.instrumented.counter_offset {
        let start = usize::try_from(offset).map_err(|_| {
            Error::Windows("Direct3D 12 trace counter offset does not fit this host".to_owned())
        })?;
        let counter = initial.get_mut(start..start + 4).ok_or_else(|| {
            Error::Windows("Direct3D 12 trace counter lies outside the trace buffer".to_owned())
        })?;
        counter.fill(0);
    }
    map_write(&upload, &initial)?;
    prime_trace_buffer(state, &buffer, &upload, size)?;
    Ok(TraceState {
        event: plan.event,
        root_parameter,
        root_signature,
        buffer,
        size,
        binding,
        address_offset: 0,
    })
}

fn prime_trace_buffer(
    state: &mut ReplayState,
    buffer: &ID3D12Resource,
    upload: &ID3D12Resource,
    bytes: u64,
) -> Result<(), Error> {
    state.internal.begin()?;
    let list = state.internal.list.clone();
    unsafe { list.CopyBufferRegion(buffer, 0, upload, 0, bytes) };
    let raw = Interface::as_raw(buffer);
    let barrier = transition_barrier(
        raw,
        0,
        D3D12_RESOURCE_STATE_COPY_DEST.0 as u32,
        D3D12_RESOURCE_STATE_UNORDERED_ACCESS.0 as u32,
        0,
    );
    unsafe { list.ResourceBarrier(&[barrier]) };
    state.internal.close()?;
    state.internal.finish()
}

fn create_mesh_mirror_pipeline(
    state: &ReplayState,
    description: &md::PipelineDesc,
    root_raw: *mut c_void,
    stage: &crate::engine::mesh::MirrorStage,
    vs: Vec<u8>,
    target: &[u8],
) -> Result<ID3D12PipelineState, Error> {
    match description {
        md::PipelineDesc::Graphics(graphics) => {
            let mut traced = graphics.as_ref().clone();
            traced.vs = vs;
            match stage {
                crate::engine::mesh::MirrorStage::Vertex { .. } => {}
                crate::engine::mesh::MirrorStage::Geometry { .. } => traced.gs = target.to_vec(),
                crate::engine::mesh::MirrorStage::Domain { .. } => traced.ds = target.to_vec(),
                crate::engine::mesh::MirrorStage::Hull { .. } => traced.hs = target.to_vec(),
            }
            traced.cached_pso.clear();
            let built = pipeline::BuiltGraphicsPipeline::build(
                &md::PipelineDesc::Graphics(Box::new(traced)),
                root_raw,
            )
            .map_err(Error::Windows)?;
            unsafe { state.device.CreateGraphicsPipelineState(&built.desc) }
                .map_err(windows_error("CreateGraphicsPipelineState"))
        }
        md::PipelineDesc::Stream(stream) => {
            let mut subobjects = stream.subobjects.clone();
            let mut replaced_vs = false;
            let mut replaced_target =
                matches!(stage, crate::engine::mesh::MirrorStage::Vertex { .. });
            for subobject in &mut subobjects {
                match subobject {
                    md::PipelineSubobject::VertexShader(bytes) => {
                        *bytes = vs.clone();
                        replaced_vs = true;
                    }
                    md::PipelineSubobject::GeometryShader(bytes)
                        if matches!(stage, crate::engine::mesh::MirrorStage::Geometry { .. }) =>
                    {
                        *bytes = target.to_vec();
                        replaced_target = true;
                    }
                    md::PipelineSubobject::DomainShader(bytes)
                        if matches!(stage, crate::engine::mesh::MirrorStage::Domain { .. }) =>
                    {
                        *bytes = target.to_vec();
                        replaced_target = true;
                    }
                    md::PipelineSubobject::HullShader(bytes)
                        if matches!(stage, crate::engine::mesh::MirrorStage::Hull { .. }) =>
                    {
                        *bytes = target.to_vec();
                        replaced_target = true;
                    }
                    _ => {}
                }
            }
            if !replaced_vs {
                subobjects.push(md::PipelineSubobject::VertexShader(vs));
            }
            if !replaced_target {
                let target = target.to_vec();
                match stage {
                    crate::engine::mesh::MirrorStage::Geometry { .. } => {
                        subobjects.push(md::PipelineSubobject::GeometryShader(target));
                    }
                    crate::engine::mesh::MirrorStage::Domain { .. } => {
                        subobjects.push(md::PipelineSubobject::DomainShader(target));
                    }
                    crate::engine::mesh::MirrorStage::Hull { .. } => {
                        subobjects.push(md::PipelineSubobject::HullShader(target));
                    }
                    crate::engine::mesh::MirrorStage::Vertex { .. } => {}
                }
            }
            create_stream_pipeline_state(state, subobjects, root_raw)
        }
        md::PipelineDesc::Compute(_) => Err(Error::Windows(
            "Direct3D 12 pipeline is not a graphics pipeline for mesh capture".to_owned(),
        )),
    }
}

fn bind_mirror_generic_program(
    list: &ID3D12GraphicsCommandList,
    program_identifier: [u64; 4],
) -> Result<(), Error> {
    apply_generic_program(
        list,
        D3D12_PROGRAM_IDENTIFIER {
            OpaqueData: program_identifier,
        },
    )
}

fn create_generic_program_mesh_bindings(
    state: &ReplayState,
    capture: &Capture,
    plan: &crate::engine::mesh::MeshPlan,
    state_object: ObjectId,
    program_name: &str,
    target: &crate::engine::mesh::GenericProgramExport,
    vertex: &crate::engine::mesh::GenericProgramExport,
    passes: &[md::Command],
) -> Result<(ID3D12RootSignature, Vec<MirrorBinding>), Error> {
    let target_candidate = d3d_trace::ExportCandidate {
        export_name: target.export_name.clone(),
        original_name: target.original_name.clone(),
        stage: target.stage,
        owner: target.owner,
        subobject: target.subobject,
    };
    let context = d3d_trace::prepare_state_object_context(
        capture,
        state_object,
        target_candidate,
        "mesh capture",
    )?;
    let uav_slot = plan.stage.output().uav_slot;
    let mut root_signature: Option<ID3D12RootSignature> = None;
    let mut template: Option<MirrorBinding> = None;
    let mut bindings = Vec::with_capacity(passes.len());
    for index in 0..passes.len() {
        let mut target_bytes = plan.bytecode.clone();
        let mut extra_library: Option<(ObjectId, usize, Vec<u8>)> = None;
        let mut specialized = false;
        let per_instance = passes.len() > 1 && plan.stage.per_instance_passes();
        if per_instance {
            if vertex.owner == target.owner && vertex.subobject == target.subobject {
                let ir = super::dxc::disassemble_ir(&target_bytes).map_err(|error| {
                    Error::Windows(format!(
                        "Direct3D 12 generic program vertex shader disassembly: {error}"
                    ))
                })?;
                if let Some(ir) = godray_shader::dxil::meshout::specialize_instance_id_library(
                    &ir,
                    &vertex.original_name,
                    index as u32,
                )
                .map_err(|error| {
                    Error::Windows(format!(
                        "Direct3D 12 generic program vertex shader instance specialization: {error}"
                    ))
                })? {
                    target_bytes = super::dxc::assemble_container(&ir).map_err(|error| {
                        Error::Windows(format!(
                            "Direct3D 12 generic program vertex shader assembly: {error}"
                        ))
                    })?;
                    specialized = true;
                }
            } else {
                let vertex_library = capture
                    .state_objects
                    .get(&vertex.owner)
                    .and_then(|object| object.desc.subobjects.get(vertex.subobject))
                    .and_then(|subobject| match subobject {
                        md::StateSubobject::DxilLibrary { library, .. } => Some(library.clone()),
                        _ => None,
                    })
                    .ok_or_else(|| {
                        Error::Windows(format!(
                            "Direct3D 12 state object {} library subobject {} is missing",
                            vertex.owner.raw(),
                            vertex.subobject
                        ))
                    })?;
                let ir = super::dxc::disassemble_ir(&vertex_library).map_err(|error| {
                    Error::Windows(format!(
                        "Direct3D 12 generic program vertex shader disassembly: {error}"
                    ))
                })?;
                if let Some(ir) = godray_shader::dxil::meshout::specialize_instance_id_library(
                    &ir,
                    &vertex.original_name,
                    index as u32,
                )
                .map_err(|error| {
                    Error::Windows(format!(
                        "Direct3D 12 generic program vertex shader instance specialization: {error}"
                    ))
                })? {
                    let bytes = super::dxc::assemble_container(&ir).map_err(|error| {
                        Error::Windows(format!(
                            "Direct3D 12 generic program vertex shader assembly: {error}"
                        ))
                    })?;
                    extra_library = Some((vertex.owner, vertex.subobject, bytes));
                    specialized = true;
                }
            }
        }
        if per_instance
            && !specialized
            && let Some(existing) = &template
        {
            bindings.push(existing.clone());
            continue;
        }
        let mut finalized =
            d3d_trace::finalize_state_object_patches(&context, target_bytes, uav_slot)?;
        if let Some((owner, subobject, bytes)) = extra_library {
            finalized
                .patches
                .entry(owner)
                .or_default()
                .libraries
                .push(d3d_trace::LibraryPatch { subobject, bytes });
        }
        let signature = match &root_signature {
            Some(signature) => signature.clone(),
            None => {
                let signature = d3d_trace::create_root_signature_from_blob(
                    &state.device,
                    finalized.root_node_mask,
                    &finalized.root_blob,
                )?;
                root_signature = Some(signature.clone());
                signature
            }
        };
        let (bound, keep_alive) = build_traced_state_object_with_signature(
            state,
            capture,
            state_object,
            &finalized.patches,
            &signature,
        )?;
        let identifier = state_object_program_identifier(&bound, program_name)?;
        let program_identifier: [u64; 4] = std::array::from_fn(|word| {
            u64::from_le_bytes(
                identifier[word * 8..(word + 1) * 8]
                    .try_into()
                    .expect("thirty-two byte program identifier"),
            )
        });
        let binding = MirrorBinding::GenericProgram {
            program_identifier,
            _keep_alive: keep_alive,
        };
        if per_instance && !specialized && template.is_none() {
            template = Some(binding.clone());
        }
        bindings.push(binding);
    }
    let root_signature = root_signature.ok_or_else(|| {
        Error::Windows("Direct3D 12 generic program mesh capture has no draw pass".to_owned())
    })?;
    Ok((root_signature, bindings))
}

fn prepare_mesh_mirror(
    state: &mut ReplayState,
    capture: &Capture,
    plan: &crate::engine::mesh::MeshPlan,
) -> Result<(), Error> {
    let passes = plan
        .draw
        .passes(plan.stage.per_instance_passes(), plan.instance_count);
    if passes.is_empty() {
        return Err(Error::Windows(
            "Direct3D 12 mesh capture has no draw pass".to_owned(),
        ));
    }
    let (root_parameter, root_signature, bindings) = match &plan.target {
        crate::engine::mesh::MeshTarget::Pipeline {
            pipeline,
            root_signature: root_signature_id,
        } => {
            let root = capture.root_signatures.get(root_signature_id).ok_or(
                Error::MissingRootSignature {
                    root_signature: root_signature_id.raw(),
                },
            )?;
            let blob = root_signature::resolve_root_signature_blob(root).map_err(Error::Windows)?;
            let extended_blob =
                d3d_trace::materialize_root_signature(&blob, plan.stage.output().uav_slot)?;
            let root_signature = d3d_trace::create_root_signature_from_blob(
                &state.device,
                root.node_mask,
                &extended_blob,
            )?;
            let description = capture
                .pipelines
                .get(pipeline)
                .ok_or(Error::MissingPipeline {
                    pipeline: pipeline.raw(),
                })?;
            let Some(graphics) = description.graphics() else {
                return Err(Error::Windows(format!(
                    "Direct3D 12 pipeline {} is not a graphics pipeline for mesh capture",
                    pipeline.raw()
                )));
            };
            let root_raw = Interface::as_raw(&root_signature);
            let mut pipelines = Vec::with_capacity(passes.len());
            if matches!(plan.stage, crate::engine::mesh::MirrorStage::Vertex { .. }) {
                let pipeline = create_mesh_mirror_pipeline(
                    state,
                    description,
                    root_raw,
                    &plan.stage,
                    plan.bytecode.clone(),
                    &plan.bytecode,
                )?;
                pipelines.push(pipeline);
            } else if godray_shader::dxil::is_dxil_container(graphics.vs) {
                let vs_ir = super::dxc::disassemble_ir(graphics.vs).map_err(|error| {
                    Error::Windows(format!("Direct3D 12 vertex shader disassembly: {error}"))
                })?;
                let mut template: Option<ID3D12PipelineState> = None;
                for index in 0..passes.len() {
                    let specialized_ir = if passes.len() > 1 {
                        godray_shader::dxil::meshout::specialize_instance_id_ir(
                            &vs_ir,
                            index as u32,
                        )
                        .map_err(|error| {
                            Error::Windows(format!(
                                "Direct3D 12 vertex shader instance specialization: {error}"
                            ))
                        })?
                    } else {
                        None
                    };
                    if specialized_ir.is_none()
                        && let Some(existing) = &template
                    {
                        pipelines.push(existing.clone());
                        continue;
                    }
                    let vs = match &specialized_ir {
                        Some(ir) => super::dxc::assemble_container(ir).map_err(|error| {
                            Error::Windows(format!("Direct3D 12 vertex shader assembly: {error}"))
                        })?,
                        None => graphics.vs.to_vec(),
                    };
                    let pipeline = create_mesh_mirror_pipeline(
                        state,
                        description,
                        root_raw,
                        &plan.stage,
                        vs,
                        &plan.bytecode,
                    )?;
                    if specialized_ir.is_none() && template.is_none() {
                        template = Some(pipeline.clone());
                    }
                    pipelines.push(pipeline);
                }
            } else if godray_shader::dxbc::is_container(graphics.vs) {
                let mut template: Option<ID3D12PipelineState> = None;
                for index in 0..passes.len() {
                    let specialized = if passes.len() > 1 {
                        godray_shader::dxbc::meshstage::specialize_instance_id(
                            graphics.vs,
                            index as u32,
                        )
                        .map_err(|error| {
                            Error::Windows(format!(
                                "Direct3D 12 vertex shader instance specialization: {error}"
                            ))
                        })?
                    } else {
                        None
                    };
                    if specialized.is_none()
                        && let Some(existing) = &template
                    {
                        pipelines.push(existing.clone());
                        continue;
                    }
                    let is_template = specialized.is_none();
                    let vs = specialized.unwrap_or_else(|| graphics.vs.to_vec());
                    let pipeline = create_mesh_mirror_pipeline(
                        state,
                        description,
                        root_raw,
                        &plan.stage,
                        vs,
                        &plan.bytecode,
                    )?;
                    if is_template && template.is_none() {
                        template = Some(pipeline.clone());
                    }
                    pipelines.push(pipeline);
                }
            } else {
                return Err(Error::Windows(format!(
                    "Direct3D 12 pipeline {} vertex shader is not a DXIL or DXBC container",
                    pipeline.raw()
                )));
            }
            (
                plan.root_parameter,
                root_signature,
                pipelines.into_iter().map(MirrorBinding::Pipeline).collect(),
            )
        }
        crate::engine::mesh::MeshTarget::GenericProgram {
            state_object,
            program_name,
            target,
            vertex,
        } => {
            let (root_signature, bindings) = create_generic_program_mesh_bindings(
                state,
                capture,
                plan,
                *state_object,
                program_name,
                target,
                vertex,
                &passes,
            )?;
            (plan.root_parameter, root_signature, bindings)
        }
    };
    let size = plan.buffer_bytes.max(1);
    let properties = resource::heap_properties(md::HeapType::Default);
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
    };
    let mut buffer: Option<ID3D12Resource> = None;
    unsafe {
        state.device.CreateCommittedResource(
            &properties,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_COPY_DEST,
            None,
            &mut buffer,
        )
    }
    .map_err(windows_error("CreateCommittedResource"))?;
    let buffer = buffer.ok_or_else(|| {
        Error::Windows("Direct3D 12 mesh mirror buffer creation returned no resource".to_owned())
    })?;
    let upload = create_buffer(
        &state.device,
        md::HeapType::Upload,
        size,
        D3D12_RESOURCE_STATE_GENERIC_READ,
    )?;
    let length = usize::try_from(size).map_err(|_| {
        Error::Windows("Direct3D 12 mesh mirror size does not fit this host".to_owned())
    })?;
    map_write(&upload, &vec![0u8; length])?;
    state.mesh = Some(MirrorState {
        event: plan.event,
        root_parameter,
        root_signature,
        bindings,
        buffer,
        upload,
        size,
        passes,
        pass_bytes: plan.pass_bytes,
    });
    Ok(())
}

fn apply_mesh_mirror(
    state: &ReplayState,
    list: &ID3D12GraphicsCommandList,
    mirror: &MirrorState,
) -> Result<(), Error> {
    if let Some(binding) = mirror.bindings.first() {
        match binding {
            MirrorBinding::Pipeline(pipeline) => unsafe { list.SetPipelineState(pipeline) },
            MirrorBinding::GenericProgram {
                program_identifier, ..
            } => bind_mirror_generic_program(list, *program_identifier)?,
        }
    }
    unsafe { list.SetGraphicsRootSignature(&mirror.root_signature) };
    apply_graphics_root_arguments(state, list, &state.graphics.root_arguments);
    let address = unsafe { mirror.buffer.GetGPUVirtualAddress() };
    unsafe { list.SetGraphicsRootUnorderedAccessView(mirror.root_parameter, address) };
    Ok(())
}

fn prime_mesh_mirror(state: &mut ReplayState) -> Result<(), Error> {
    let Some(mirror) = state.mesh.as_ref() else {
        return Ok(());
    };
    let buffer = mirror.buffer.clone();
    let upload = mirror.upload.clone();
    let size = mirror.size;
    prime_trace_buffer(state, &buffer, &upload, size)
}

fn record_mesh_passes(
    state: &mut ReplayState,
    list: &ID3D12GraphicsCommandList,
    mirror: &MirrorState,
) -> Result<(), Error> {
    let base = unsafe { mirror.buffer.GetGPUVirtualAddress() };
    for (index, draw) in mirror.passes.iter().enumerate() {
        match mirror.bindings.get(index) {
            Some(MirrorBinding::Pipeline(pipeline)) => unsafe { list.SetPipelineState(pipeline) },
            Some(MirrorBinding::GenericProgram {
                program_identifier, ..
            }) => bind_mirror_generic_program(list, *program_identifier)?,
            None => {
                return Err(Error::Windows(
                    "Direct3D 12 mesh mirror binding is missing".to_owned(),
                ));
            }
        }
        let offset = u64::try_from(index)
            .unwrap_or(u64::MAX)
            .saturating_mul(mirror.pass_bytes);
        let address = base.checked_add(offset).ok_or_else(|| {
            Error::Windows("Direct3D 12 mesh mirror address overflows".to_owned())
        })?;
        unsafe { list.SetGraphicsRootUnorderedAccessView(mirror.root_parameter, address) };
        record_command(state, list, draw)?;
    }
    Ok(())
}

fn read_mesh_mirror(state: &mut ReplayState) -> Result<Vec<u8>, Error> {
    let mirror = state
        .mesh
        .take()
        .ok_or_else(|| Error::Windows("Direct3D 12 mesh mirror state is missing".to_owned()))?;
    let readback = create_buffer(
        &state.device,
        md::HeapType::Readback,
        mirror.size,
        D3D12_RESOURCE_STATE_COPY_DEST,
    )?;
    state.internal.begin()?;
    let list = state.internal.list.clone();
    let raw = Interface::as_raw(&mirror.buffer);
    let barrier = transition_barrier(
        raw,
        0,
        D3D12_RESOURCE_STATE_UNORDERED_ACCESS.0 as u32,
        D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32,
        0,
    );
    unsafe { list.ResourceBarrier(&[barrier]) };
    unsafe { list.CopyBufferRegion(&readback, 0, &mirror.buffer, 0, mirror.size) };
    state.internal.close()?;
    state.internal.finish()?;
    map_read(&readback, mirror.size)
}

fn create_stream_pipeline_from_description(
    state: &ReplayState,
    desc: &md::PipelineDesc,
) -> Result<ID3D12PipelineState, Error> {
    let mut resolve_root = |root: ObjectId| -> *mut c_void {
        state
            .roots
            .get(&root)
            .map_or(std::ptr::null_mut(), Interface::as_raw)
    };
    let mut resolve_session = |session: ObjectId| -> *mut c_void {
        state
            .shader_cache_sessions
            .get(&session)
            .map_or(std::ptr::null_mut(), Interface::as_raw)
    };
    let built = pipeline::BuiltStreamPipeline::build(desc, &mut resolve_root, &mut resolve_session)
        .map_err(Error::Windows)?;
    let raw_device = Interface::as_raw(&state.device);
    let vtable = unsafe { &**(raw_device as *const *const ID3D12Device2_Vtbl) };
    let mut raw: *mut c_void = std::ptr::null_mut();
    let result = unsafe {
        (vtable.CreatePipelineState)(raw_device, &built.desc, &ID3D12PipelineState::IID, &mut raw)
    };
    if result.0 < 0 || raw.is_null() {
        return Err(Error::Windows(format!(
            "CreatePipelineState failed: 0x{:08x}",
            result.0
        )));
    }
    Ok(unsafe { ID3D12PipelineState::from_raw(raw) })
}

fn create_stream_pipeline_state(
    state: &ReplayState,
    mut subobjects: Vec<md::PipelineSubobject>,
    root_raw: *mut c_void,
) -> Result<ID3D12PipelineState, Error> {
    subobjects.retain(|subobject| {
        !matches!(
            subobject,
            md::PipelineSubobject::CachedPso(_)
                | md::PipelineSubobject::RootSignature { .. }
                | md::PipelineSubobject::SerializedRootSignature(_)
        )
    });
    subobjects.insert(
        0,
        md::PipelineSubobject::RootSignature {
            root_signature: None,
        },
    );
    let desc = md::PipelineDesc::Stream(Box::new(md::StreamPipeline { subobjects }));
    let mut resolve_root = |root: ObjectId| -> *mut c_void {
        state
            .roots
            .get(&root)
            .map_or(std::ptr::null_mut(), Interface::as_raw)
    };
    let mut resolve_session = |session: ObjectId| -> *mut c_void {
        state
            .shader_cache_sessions
            .get(&session)
            .map_or(std::ptr::null_mut(), Interface::as_raw)
    };
    let built = pipeline::BuiltStreamPipeline::build_with_root(
        &desc,
        root_raw,
        &mut resolve_root,
        &mut resolve_session,
    )
    .map_err(Error::Windows)?;
    let raw_device = Interface::as_raw(&state.device);
    let vtable = unsafe { &**(raw_device as *const *const ID3D12Device2_Vtbl) };
    let mut raw: *mut c_void = std::ptr::null_mut();
    let result = unsafe {
        (vtable.CreatePipelineState)(raw_device, &built.desc, &ID3D12PipelineState::IID, &mut raw)
    };
    if result.0 < 0 || raw.is_null() {
        return Err(Error::Windows(format!(
            "CreatePipelineState for mesh capture mirror failed: 0x{:08x}",
            result.0
        )));
    }
    Ok(unsafe { ID3D12PipelineState::from_raw(raw) })
}

fn build_mirror_stream_pipeline(
    state: &ReplayState,
    description: &md::StreamPipeline,
    mesh_bytecode: Option<&[u8]>,
    task_bytecode: Option<&[u8]>,
    root_raw: *mut c_void,
) -> Result<ID3D12PipelineState, Error> {
    let mut subobjects = description.subobjects.clone();
    for subobject in &mut subobjects {
        match subobject {
            md::PipelineSubobject::MeshShader(bytes) if mesh_bytecode.is_some() => {
                *bytes = mesh_bytecode.expect("checked mesh bytecode").to_vec();
            }
            md::PipelineSubobject::AmplificationShader(bytes) if task_bytecode.is_some() => {
                *bytes = task_bytecode.expect("checked task bytecode").to_vec();
            }
            _ => {}
        }
    }
    create_stream_pipeline_state(state, subobjects, root_raw)
}

fn prepare_mesh_shader_mirror(
    state: &mut ReplayState,
    capture: &Capture,
    plan: &crate::engine::mesh::MeshShaderPlan,
    mesh_pass: bool,
    buffer_bytes: u64,
) -> Result<(), Error> {
    let uav_slot = if mesh_pass {
        plan.mesh_instrumented.uav_slot
    } else {
        plan.task_instrumented
            .as_ref()
            .ok_or_else(|| {
                Error::Windows(
                    "Direct3D 12 mesh capture amplification pass has no instrumented shader"
                        .to_owned(),
                )
            })?
            .uav_slot
    };
    let (root_parameter, root_signature, bindings) = match &plan.target {
        crate::engine::mesh::MeshShaderTarget::Pipeline {
            pipeline,
            root_signature,
            root_blob,
            root_parameter,
        } => {
            let description = capture
                .pipelines
                .get(pipeline)
                .ok_or(Error::MissingPipeline {
                    pipeline: pipeline.raw(),
                })?;
            let md::PipelineDesc::Stream(stream) = description else {
                return Err(Error::Windows(format!(
                    "Direct3D 12 pipeline {} is not a pipeline state stream for mesh capture",
                    pipeline.raw()
                )));
            };
            let extended_blob = d3d_trace::materialize_root_signature(root_blob, uav_slot)?;
            let root =
                capture
                    .root_signatures
                    .get(root_signature)
                    .ok_or(Error::MissingRootSignature {
                        root_signature: root_signature.raw(),
                    })?;
            let root_signature = d3d_trace::create_root_signature_from_blob(
                &state.device,
                root.node_mask,
                &extended_blob,
            )?;
            let root_raw = Interface::as_raw(&root_signature);
            let pipeline_state = build_mirror_stream_pipeline(
                state,
                stream,
                mesh_pass.then_some(plan.mesh_bytecode.as_slice()),
                (!mesh_pass)
                    .then_some(plan.task_bytecode.as_deref())
                    .flatten(),
                root_raw,
            )?;
            (
                *root_parameter,
                root_signature,
                vec![MirrorBinding::Pipeline(pipeline_state)],
            )
        }
        crate::engine::mesh::MeshShaderTarget::GenericProgram {
            state_object,
            program_name,
            mesh,
            task,
        } => {
            let pass = if mesh_pass {
                mesh
            } else {
                task.as_ref().ok_or_else(|| {
                    Error::Windows(
                        "Direct3D 12 mesh capture amplification pass has no instrumented shader"
                            .to_owned(),
                    )
                })?
            };
            let (bound, root_signature, keep_alive) = build_traced_state_object(
                state,
                capture,
                *state_object,
                &pass.patches,
                &pass.root_blob,
                pass.root_node_mask,
            )?;
            let traced_identifier = state_object_program_identifier(&bound, program_name)?;
            let program_identifier: [u64; 4] = std::array::from_fn(|index| {
                u64::from_le_bytes(
                    traced_identifier[index * 8..(index + 1) * 8]
                        .try_into()
                        .expect("thirty-two byte program identifier"),
                )
            });
            (
                pass.root_parameter,
                root_signature,
                vec![MirrorBinding::GenericProgram {
                    program_identifier,
                    _keep_alive: keep_alive,
                }],
            )
        }
    };
    let size = buffer_bytes.max(1);
    let properties = resource::heap_properties(md::HeapType::Default);
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
    };
    let mut buffer: Option<ID3D12Resource> = None;
    unsafe {
        state.device.CreateCommittedResource(
            &properties,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_COPY_DEST,
            None,
            &mut buffer,
        )
    }
    .map_err(windows_error("CreateCommittedResource"))?;
    let buffer = buffer.ok_or_else(|| {
        Error::Windows("Direct3D 12 mesh mirror buffer creation returned no resource".to_owned())
    })?;
    let upload = create_buffer(
        &state.device,
        md::HeapType::Upload,
        size,
        D3D12_RESOURCE_STATE_GENERIC_READ,
    )?;
    let length = usize::try_from(size).map_err(|_| {
        Error::Windows("Direct3D 12 mesh mirror size does not fit this host".to_owned())
    })?;
    map_write(&upload, &vec![0u8; length])?;
    state.mesh = Some(MirrorState {
        event: plan.event,
        root_parameter,
        root_signature,
        bindings,
        buffer,
        upload,
        size,
        passes: Vec::new(),
        pass_bytes: 0,
    });
    Ok(())
}

#[cfg(windows)]
pub fn mesh_shader_capture(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
) -> Result<crate::engine::mesh::MeshShaderExtraction, Error> {
    let frame_ref = capture.check_replayable(frame)?;
    let scan = crate::engine::mesh::scan_mesh_shader_draw(capture, frame, event)?;
    let segments = match scan.dispatch {
        crate::engine::mesh::MeshShaderDispatch::Direct { dims } => vec![dims],
        crate::engine::mesh::MeshShaderDispatch::Indirect(indirect) => {
            let mut scan_state = ReplayState::create(capture, frame, validate)?;
            initialize_frame_state(&mut scan_state, capture, frame)?;
            upload_start(&mut scan_state, capture, frame)?;
            run_commands_until(
                &mut scan_state,
                capture,
                frame,
                frame_ref,
                Some(event - 1),
                None,
            )?;
            let mut resources = vec![indirect.argument_buffer];
            if let Some(count_buffer) = indirect.count_buffer {
                resources.push(count_buffer);
            }
            let buffers = read_contents(&mut scan_state, &resources)?;
            let argument_bytes =
                buffers
                    .get(&indirect.argument_buffer)
                    .ok_or(Error::MissingResource {
                        resource: indirect.argument_buffer.raw(),
                    })?;
            let count_value = match indirect.count_buffer {
                Some(count_buffer) => {
                    let bytes = buffers.get(&count_buffer).ok_or(Error::MissingResource {
                        resource: count_buffer.raw(),
                    })?;
                    let start = usize::try_from(indirect.count_buffer_offset).map_err(|_| {
                        Error::Windows(
                            "Direct3D 12 indirect count buffer offset does not fit this host"
                                .to_owned(),
                        )
                    })?;
                    let entry = bytes.get(start..start + 4).ok_or_else(|| {
                        Error::Windows(
                            "Direct3D 12 indirect count buffer readback is empty at mesh capture"
                                .to_owned(),
                        )
                    })?;
                    Some(u32::from_le_bytes(
                        entry[0..4].try_into().expect("four bytes"),
                    ))
                }
                None => None,
            };
            crate::engine::mesh::decode_indirect_mesh_segments(
                argument_bytes,
                &indirect,
                argument_bytes.len() as u64,
                count_value,
            )?
        }
    };
    let plan =
        crate::engine::mesh::plan_mesh_shader_capture(capture, frame, event, &scan, &segments)?;
    let meshlets = if plan.has_task {
        let mut first = ReplayState::create(capture, frame, validate)?;
        initialize_frame_state(&mut first, capture, frame)?;
        prepare_mesh_shader_mirror(&mut first, capture, &plan, false, plan.task_buffer_bytes)?;
        prime_mesh_mirror(&mut first)?;
        upload_start(&mut first, capture, frame)?;
        run_commands_until(&mut first, capture, frame, frame_ref, Some(event), None)?;
        let bytes = read_mesh_mirror(&mut first)?;
        if let Some(info) = &first.info_queue {
            let report = collect_validation(info)?;
            if report.errors > 0 {
                return Err(Error::Windows(format!(
                    "Direct3D 12 amplification mesh capture raised {} validation error(s): {}",
                    report.errors,
                    report.messages.join("\n")
                )));
            }
        }
        let slot_stride = u64::from(
            plan.task_instrumented
                .as_ref()
                .expect("checked amplification plan")
                .slot_stride,
        );
        let mut total = 0u64;
        for slot in 0..plan.task_slots {
            let base = usize::try_from(
                slot.saturating_mul(slot_stride)
                    .saturating_add(u64::from(godray_shader::dxil::msout::TICKET_BYTES)),
            )
            .map_err(|_| Error::Windows("Direct3D 12 amplification slot overflow".to_owned()))?;
            let counts = bytes.get(base..base + 12).ok_or_else(|| {
                Error::Windows("Direct3D 12 amplification mirror output is truncated".to_owned())
            })?;
            let read = |index: usize| {
                u32::from_le_bytes(
                    counts[index * 4..index * 4 + 4]
                        .try_into()
                        .expect("four bytes"),
                )
            };
            total = total.saturating_add(
                u64::from(read(0))
                    .saturating_mul(u64::from(read(1)))
                    .saturating_mul(u64::from(read(2))),
            );
        }
        total
    } else {
        crate::engine::mesh::mesh_segment_meshlets(&segments)
    };
    if meshlets == 0 {
        return Err(Error::Windows(format!(
            "Direct3D 12 mesh capture of event {event} produced no mesh workgroups"
        )));
    }
    let mesh_buffer_bytes = meshlets
        .checked_mul(u64::from(plan.mesh_instrumented.layout.meshlet_stride))
        .and_then(|bytes| {
            bytes.checked_add(u64::from(godray_shader::dxil::msout::TICKET_BYTES) + 256)
        })
        .ok_or_else(|| Error::Windows("Direct3D 12 mesh mirror buffer size overflow".to_owned()))?;
    let mut state = ReplayState::create(capture, frame, validate)?;
    initialize_frame_state(&mut state, capture, frame)?;
    prepare_mesh_shader_mirror(&mut state, capture, &plan, true, mesh_buffer_bytes)?;
    prime_mesh_mirror(&mut state)?;
    upload_start(&mut state, capture, frame)?;
    run_commands_until(&mut state, capture, frame, frame_ref, Some(event), None)?;
    let bytes = read_mesh_mirror(&mut state)?;
    if let Some(info) = &state.info_queue {
        let report = collect_validation(info)?;
        if report.errors > 0 {
            return Err(Error::Windows(format!(
                "Direct3D 12 mesh capture raised {} validation error(s): {}",
                report.errors,
                report.messages.join("\n")
            )));
        }
    }
    let meshlets = if plan.indirect && !plan.has_task {
        let ticket = bytes
            .get(0..4)
            .map(|head| u32::from_le_bytes(head.try_into().expect("four bytes")))
            .ok_or_else(|| {
                Error::Windows("Direct3D 12 mesh mirror ticket readback is truncated".to_owned())
            })?;
        if u64::from(ticket) > meshlets {
            return Err(Error::Windows(format!(
                "Direct3D 12 indirect mesh capture allocated {ticket} meshlets beyond the {meshlets} meshlet mirror capacity"
            )));
        }
        u64::from(ticket)
    } else {
        meshlets
    };
    if meshlets == 0 {
        return Err(Error::Windows(format!(
            "Direct3D 12 mesh capture of event {event} produced no mesh workgroups"
        )));
    }
    Ok(crate::engine::mesh::MeshShaderExtraction {
        plan,
        meshlets,
        bytes,
    })
}

#[cfg(windows)]
fn extract_index_bytes(
    event: u32,
    view: md::IndexBufferView,
    buffers: &BTreeMap<ObjectId, Vec<u8>>,
) -> Result<(Vec<u8>, u32), Error> {
    let contents = buffers.get(&view.resource).ok_or(Error::MissingResource {
        resource: view.resource.raw(),
    })?;
    let start = usize::try_from(view.offset).map_err(|_| {
        Error::Windows("Direct3D 12 index buffer offset does not fit this host".to_owned())
    })?;
    let end = start.saturating_add(view.size as usize).min(contents.len());
    if start >= end {
        return Err(Error::Windows(format!(
            "Direct3D 12 index buffer view of resource {} is empty at mesh capture event {event}",
            view.resource.raw()
        )));
    }
    Ok((contents[start..end].to_vec(), view.format))
}

#[cfg(windows)]
pub fn mesh_capture(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
    stage: Option<godray_shader::reflect::ShaderStage>,
) -> Result<crate::engine::mesh::MeshExtraction, Error> {
    let frame_ref = capture.check_replayable(frame)?;
    let mut index_bytes = Vec::new();
    let mut index_format = 0u32;
    let scan = crate::engine::mesh::scan_draw(capture, frame, event)?;
    let resolved = match scan {
        crate::engine::mesh::DrawEventScan::Direct(draw) => {
            if draw.indexed {
                let view = draw.index_view.ok_or_else(|| {
                    Error::Windows(format!(
                        "Direct3D 12 mesh capture of indexed event {event} has no bound index buffer"
                    ))
                })?;
                let mut first = ReplayState::create(capture, frame, validate)?;
                initialize_frame_state(&mut first, capture, frame)?;
                upload_start(&mut first, capture, frame)?;
                run_commands_until(&mut first, capture, frame, frame_ref, Some(event - 1), None)?;
                let buffers = read_contents(&mut first, &[view.resource])?;
                (index_bytes, index_format) = extract_index_bytes(event, view, &buffers)?;
            }
            draw
        }
        crate::engine::mesh::DrawEventScan::Indirect {
            topology,
            index_view,
            scan: indirect,
        } => {
            let mut first = ReplayState::create(capture, frame, validate)?;
            initialize_frame_state(&mut first, capture, frame)?;
            upload_start(&mut first, capture, frame)?;
            run_commands_until(&mut first, capture, frame, frame_ref, Some(event - 1), None)?;
            let mut resources = vec![indirect.argument_buffer];
            if let Some(count_buffer) = indirect.count_buffer {
                resources.push(count_buffer);
            }
            if indirect.indexed {
                let view = index_view.ok_or_else(|| {
                    Error::Windows(format!(
                        "Direct3D 12 indirect draw event {event} has no bound index buffer"
                    ))
                })?;
                resources.push(view.resource);
            }
            let buffers = read_contents(&mut first, &resources)?;
            let argument_bytes =
                buffers
                    .get(&indirect.argument_buffer)
                    .ok_or(Error::MissingResource {
                        resource: indirect.argument_buffer.raw(),
                    })?;
            let count_value = match indirect.count_buffer {
                Some(count_buffer) => {
                    let bytes = buffers.get(&count_buffer).ok_or(Error::MissingResource {
                        resource: count_buffer.raw(),
                    })?;
                    let start = usize::try_from(indirect.count_buffer_offset).map_err(|_| {
                        Error::Windows(
                            "Direct3D 12 indirect count buffer offset does not fit this host"
                                .to_owned(),
                        )
                    })?;
                    let entry = bytes.get(start..start + 4).ok_or_else(|| {
                        Error::Windows(
                            "Direct3D 12 indirect count buffer readback is empty at mesh capture"
                                .to_owned(),
                        )
                    })?;
                    Some(u32::from_le_bytes(
                        entry[0..4].try_into().expect("four bytes"),
                    ))
                }
                None => None,
            };
            let draw = crate::engine::mesh::decode_indirect_draw(
                argument_bytes,
                &indirect,
                count_value,
                topology,
                index_view,
            )?;
            if draw.indexed {
                let view = draw.index_view.ok_or_else(|| {
                    Error::Windows(format!(
                        "Direct3D 12 indirect draw event {event} has no bound index buffer"
                    ))
                })?;
                (index_bytes, index_format) = extract_index_bytes(event, view, &buffers)?;
            }
            draw
        }
    };
    let plan = crate::engine::mesh::plan_mesh_capture(
        capture,
        frame,
        event,
        validate,
        stage,
        &resolved,
        &index_bytes,
        index_format,
    )?;
    let mut state = ReplayState::create(capture, frame, validate)?;
    initialize_frame_state(&mut state, capture, frame)?;
    prepare_mesh_mirror(&mut state, capture, &plan)?;
    prime_mesh_mirror(&mut state)?;
    upload_start(&mut state, capture, frame)?;
    run_commands_until(&mut state, capture, frame, frame_ref, Some(event), None)?;
    let bytes = read_mesh_mirror(&mut state)?;
    if let Some(info) = &state.info_queue {
        let report = collect_validation(info)?;
        if report.errors > 0 {
            return Err(Error::Windows(format!(
                "Direct3D 12 mesh capture raised {} validation error(s): {}",
                report.errors,
                report.messages.join("\n")
            )));
        }
    }
    Ok(crate::engine::mesh::MeshExtraction { plan, bytes })
}

fn read_trace(state: &mut ReplayState) -> Result<Vec<u8>, Error> {
    let trace = state
        .trace
        .take()
        .ok_or_else(|| Error::Windows("Direct3D 12 shader trace state is missing".to_owned()))?;
    let readback = create_buffer(
        &state.device,
        md::HeapType::Readback,
        trace.size,
        D3D12_RESOURCE_STATE_COPY_DEST,
    )?;
    state.internal.begin()?;
    let list = state.internal.list.clone();
    let raw = Interface::as_raw(&trace.buffer);
    let barrier = transition_barrier(
        raw,
        0,
        D3D12_RESOURCE_STATE_UNORDERED_ACCESS.0 as u32,
        D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32,
        0,
    );
    unsafe { list.ResourceBarrier(&[barrier]) };
    unsafe { list.CopyBufferRegion(&readback, 0, &trace.buffer, 0, trace.size) };
    state.internal.close()?;
    state.internal.finish()?;
    map_read(&readback, trace.size)
}

fn record_event_edit(
    state: &mut ReplayState,
    list: &ID3D12GraphicsCommandList,
    resource: ObjectId,
    data: &[u8],
) -> Result<(), Error> {
    let (desc, states, state_layouts, resource_object) = {
        let entry = state
            .resources
            .get(&resource)
            .ok_or(Error::MissingResource {
                resource: resource.raw(),
            })?;
        (
            entry.desc.clone(),
            entry.states.clone(),
            entry.layouts.clone(),
            entry.resource.clone(),
        )
    };
    let resource_raw = Interface::as_raw(&resource_object);
    if desc.is_buffer() {
        let Some(size) = desc.buffer_size() else {
            return Err(Error::Windows(format!(
                "Direct3D 12 event edit for resource {} is not a sized buffer",
                resource.raw()
            )));
        };
        if data.len() as u64 != size {
            return Err(Error::Windows(format!(
                "event edit for resource {} has {} bytes, expected {size}",
                resource.raw(),
                data.len()
            )));
        }
        let mut payload = data.to_vec();
        state.relocation.patch_buffer(resource, &mut payload, false);
        if desc.heap.is_cpu_write_combine() {
            map_write(&resource_object, &payload)?;
            return Ok(());
        }
        if desc.heap.is_cpu_write_back() {
            let staging = create_buffer(
                &state.device,
                md::HeapType::Upload,
                size,
                D3D12_RESOURCE_STATE_GENERIC_READ,
            )?;
            map_write(&staging, &payload)?;
            unsafe { list.CopyBufferRegion(&resource_object, 0, &staging, 0, size) };
            state.keep_alive.push(Box::new(staging));
            return Ok(());
        }
        let staging = create_buffer(
            &state.device,
            md::HeapType::Upload,
            size,
            D3D12_RESOURCE_STATE_GENERIC_READ,
        )?;
        map_write(&staging, &payload)?;
        let current = states.first().copied().unwrap_or(desc.initial_state);
        let copy_dest = D3D12_RESOURCE_STATE_COPY_DEST.0 as u32;
        if current != copy_dest {
            let barrier = transition_barrier(resource_raw, 0, current, copy_dest, 0);
            unsafe { list.ResourceBarrier(&[barrier]) };
        }
        unsafe { list.CopyBufferRegion(&resource_object, 0, &staging, 0, size) };
        if current != copy_dest {
            let barrier = transition_barrier(resource_raw, 0, copy_dest, current, 0);
            unsafe { list.ResourceBarrier(&[barrier]) };
        }
        state.keep_alive.push(Box::new(staging));
        return Ok(());
    }
    if desc.sample_count() > 1 {
        if state.graphics.in_render_pass {
            return Err(Error::InvalidOverride(format!(
                "event edit for multisampled texture {} cannot run inside a render pass",
                resource.raw()
            )));
        }
        let plan = multisample::plan(&desc).map_err(Error::Windows)?;
        let expected = plan.layout.total_bytes;
        if data.len() as u64 != expected {
            return Err(Error::Windows(format!(
                "event edit for resource {} has {} bytes, expected {expected}",
                resource.raw(),
                data.len()
            )));
        }
        let zero = data.iter().all(|byte| *byte == 0);
        let staging = if zero {
            None
        } else {
            Some(create_restore_staging(&state.device, data)?)
        };
        let content_va = staging
            .as_ref()
            .map(|staging| unsafe { staging.GetGPUVirtualAddress() });
        let (target_state, target_layout) = match &plan.kind {
            multisample::MsaaKind::Color { .. } => {
                (D3D12_RESOURCE_STATE_RENDER_TARGET.0 as u32, 2u32)
            }
            multisample::MsaaKind::Depth { .. } => {
                (D3D12_RESOURCE_STATE_DEPTH_WRITE.0 as u32, 4u32)
            }
        };
        let enhanced = list.cast::<ID3D12GraphicsCommandList7>().ok();
        record_resource_transition(
            list,
            enhanced.as_ref(),
            resource_raw,
            &desc,
            &states,
            &state_layouts,
            target_state,
            target_layout,
            true,
        )?;
        let device = state.device.clone();
        let heaps = state
            .multisampler()?
            .record_restore(&device, list, resource_raw, &desc, &plan, content_va, zero)
            .map_err(Error::Windows)?;
        record_resource_transition(
            list,
            enhanced.as_ref(),
            resource_raw,
            &desc,
            &states,
            &state_layouts,
            target_state,
            target_layout,
            false,
        )?;
        restore_graphics_state(state, list)?;
        if let Some(staging) = staging {
            state.keep_alive.push(Box::new(staging));
        }
        for heap in heaps {
            state.keep_alive.push(Box::new(heap));
        }
        return Ok(());
    }
    let (footprints, total) = texture_layouts(&state.device, &desc).map_err(Error::Windows)?;
    let expected = canonical_size(&footprints).map_err(Error::Windows)?;
    if data.len() as u64 != expected {
        return Err(Error::Windows(format!(
            "event edit for resource {} has {} bytes, expected {expected}",
            resource.raw(),
            data.len()
        )));
    }
    let physical = unpack_canonical(data, &footprints, total).map_err(Error::Windows)?;
    let staging = create_buffer(
        &state.device,
        md::HeapType::Upload,
        total,
        D3D12_RESOURCE_STATE_GENERIC_READ,
    )?;
    map_write(&staging, &physical)?;
    let staging_raw = Interface::as_raw(&staging);
    let enhanced = list.cast::<ID3D12GraphicsCommandList7>().ok();
    for (index, layout) in footprints.iter().enumerate() {
        let current = states.get(index).copied().unwrap_or(desc.initial_state);
        let copy_dest = D3D12_RESOURCE_STATE_COPY_DEST.0 as u32;
        let enhanced_layout = state_layouts.get(index).copied().flatten();
        let copy_dest_layout = matches!(enhanced_layout, Some(8 | 23 | 29));
        if let Some(enhanced_layout) = enhanced_layout {
            if !copy_dest_layout {
                let Some(enhanced) = enhanced.as_ref() else {
                    return Err(Error::Windows(
                        "replay device does not expose ID3D12GraphicsCommandList7 for event texture edits"
                            .to_owned(),
                    ));
                };
                let (sync_before, access_before) = layout_sync_access(enhanced_layout);
                let (sync_after, access_after) = layout_sync_access(8);
                unsafe {
                    replay_enhanced_texture_barrier(
                        enhanced,
                        resource_raw,
                        index as u32,
                        enhanced_layout,
                        8,
                        sync_before,
                        sync_after,
                        access_before,
                        access_after,
                    )
                };
            }
        } else if current != copy_dest {
            let barrier = transition_barrier(resource_raw, index as u32, current, copy_dest, 0);
            unsafe { list.ResourceBarrier(&[barrier]) };
        }
        let mut destination = D3D12_TEXTURE_COPY_LOCATION {
            pResource: unsafe { resource_option(resource_raw) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            ..Default::default()
        };
        destination.Anonymous.SubresourceIndex = index as u32;
        let mut source = D3D12_TEXTURE_COPY_LOCATION {
            pResource: unsafe { resource_option(staging_raw) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            ..Default::default()
        };
        source.Anonymous.PlacedFootprint = layout.footprint;
        unsafe { list.CopyTextureRegion(&destination, 0, 0, 0, &source, None) };
        if let Some(enhanced_layout) = enhanced_layout {
            if !copy_dest_layout {
                let Some(enhanced) = enhanced.as_ref() else {
                    return Err(Error::Windows(
                        "replay device does not expose ID3D12GraphicsCommandList7 for event texture edits"
                            .to_owned(),
                    ));
                };
                let (sync_before, access_before) = layout_sync_access(8);
                let (sync_after, access_after) = layout_sync_access(enhanced_layout);
                unsafe {
                    replay_enhanced_texture_barrier(
                        enhanced,
                        resource_raw,
                        index as u32,
                        8,
                        enhanced_layout,
                        sync_before,
                        sync_after,
                        access_before,
                        access_after,
                    )
                };
            }
        } else if current != copy_dest {
            let barrier = transition_barrier(resource_raw, index as u32, copy_dest, current, 0);
            unsafe { list.ResourceBarrier(&[barrier]) };
        }
    }
    state.keep_alive.push(Box::new(staging));
    Ok(())
}

fn apply_event_edits(
    state: &mut ReplayState,
    capture: &Capture,
    frame: u32,
    event: u32,
    list: &ID3D12GraphicsCommandList,
) -> Result<(), Error> {
    for ((edit_frame, edit_event, resource), data) in capture
        .event_edits
        .range((frame, event, ObjectId::from_raw(0))..)
    {
        if *edit_frame != frame || *edit_event != event {
            break;
        }
        record_event_edit(state, list, *resource, data)?;
    }
    Ok(())
}

fn raytracing_prebuild_info(
    state: &ReplayState,
    windows_inputs: &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS,
) -> Result<D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO, Error> {
    let device5: ID3D12Device5 = state
        .device
        .cast()
        .map_err(|error| Error::Windows(format!("ID3D12Device5 unavailable: {error}")))?;
    let mut info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
    unsafe {
        device5.GetRaytracingAccelerationStructurePrebuildInfo(windows_inputs, &mut info);
    }
    Ok(info)
}

fn create_scratch_buffer(state: &mut ReplayState, size: u64) -> Result<u64, Error> {
    let heap = resource::heap_properties(md::HeapType::Default);
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
    };
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        state.device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            None,
            &mut resource,
        )
    }
    .map_err(windows_error("CreateCommittedResource"))?;
    let resource = resource.ok_or_else(|| {
        Error::Windows("CreateCommittedResource returned no scratch resource".to_owned())
    })?;
    let address = unsafe { resource.GetGPUVirtualAddress() };
    state.keep_alive.push(Box::new(resource));
    Ok(address)
}

fn allocate_scratch_for_windows_inputs(
    state: &mut ReplayState,
    windows_inputs: &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS,
) -> Result<u64, Error> {
    let info = raytracing_prebuild_info(state, windows_inputs)?;
    if info.ScratchDataSizeInBytes == 0 {
        return Ok(0);
    }
    create_scratch_buffer(state, info.ScratchDataSizeInBytes)
}

fn raytracing_scratch(
    state: &mut ReplayState,
    inputs: &agility::RaytracingBuildInputs,
    captured: Option<md::BufferAddress>,
) -> Result<u64, Error> {
    let windows_inputs = unsafe {
        &*(std::ptr::from_ref(inputs)
            .cast::<D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS>())
    };
    let info = raytracing_prebuild_info(state, windows_inputs)?;
    if info.ScratchDataSizeInBytes == 0 {
        return Ok(0);
    }
    if let Some(address) = captured
        && let Some(resource) = state.resources.get(&address.resource)
        && !state.aliased.contains(&address.resource)
        && resource
            .desc
            .buffer_size()
            .is_some_and(|size| size.saturating_sub(address.offset) >= info.ScratchDataSizeInBytes)
    {
        return Ok(resource.gpu_base + address.offset);
    }
    create_scratch_buffer(state, info.ScratchDataSizeInBytes)
}

fn create_structured_buffer(
    state: &mut ReplayState,
    size: u64,
    heap_type: md::HeapType,
    initial: D3D12_RESOURCE_STATES,
    flags: D3D12_RESOURCE_FLAGS,
    alignment: u64,
) -> Result<ID3D12Resource, Error> {
    let heap = resource::heap_properties(heap_type);
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: alignment,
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
        state.device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            initial,
            None,
            &mut resource,
        )
    }
    .map_err(windows_error("CreateCommittedResource"))?;
    resource.ok_or_else(|| {
        Error::Windows("CreateCommittedResource returned no buffer resource".to_owned())
    })
}

fn prepare_synthetic_raytracing(
    state: &mut ReplayState,
    list: &ID3D12GraphicsCommandList,
) -> Result<(), Error> {
    let list4: ID3D12GraphicsCommandList4 = list.cast().map_err(|error| {
        Error::Windows(format!("ID3D12GraphicsCommandList4 unavailable: {error}"))
    })?;
    let vertex_buffer = create_structured_buffer(
        state,
        64,
        md::HeapType::Upload,
        D3D12_RESOURCE_STATE_GENERIC_READ,
        D3D12_RESOURCE_FLAG_NONE,
        0,
    )?;
    let mut vertices = [0u8; 64];
    let values: [f32; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    for (index, value) in values.iter().enumerate() {
        vertices[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    map_write(&vertex_buffer, &vertices)?;
    let vertex_va = unsafe { vertex_buffer.GetGPUVirtualAddress() };
    state.synthetic_vertex = vertex_va;
    let geometry = D3D12_RAYTRACING_GEOMETRY_DESC {
        Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
        Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_NONE,
        Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
            Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                Transform3x4: 0,
                IndexFormat: DXGI_FORMAT_UNKNOWN,
                VertexFormat: DXGI_FORMAT(6),
                IndexCount: 0,
                VertexCount: 3,
                IndexBuffer: 0,
                VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                    StartAddress: vertex_va,
                    StrideInBytes: 12,
                },
            },
        },
    };
    let inputs = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
        Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
        Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(0),
        NumDescs: 1,
        DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
        Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
            pGeometryDescs: &geometry,
        },
    };
    let device5: ID3D12Device5 = state
        .device
        .cast()
        .map_err(|error| Error::Windows(format!("ID3D12Device5 unavailable: {error}")))?;
    let mut info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
    unsafe {
        device5.GetRaytracingAccelerationStructurePrebuildInfo(&inputs, &mut info);
    }
    let blas_size = info
        .ResultDataMaxSizeInBytes
        .max(64 * 1024)
        .div_ceil(64 * 1024)
        * 64
        * 1024;
    let blas = create_structured_buffer(
        state,
        blas_size,
        md::HeapType::Default,
        D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE,
        D3D12_RESOURCE_FLAGS(
            D3D12_RESOURCE_FLAG_RAYTRACING_ACCELERATION_STRUCTURE.0
                | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0,
        ),
        0,
    )?;
    let blas_va = unsafe { blas.GetGPUVirtualAddress() };
    let scratch_va = allocate_scratch_for_windows_inputs(state, &inputs)?;
    let build = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
        DestAccelerationStructureData: blas_va,
        Inputs: inputs,
        SourceAccelerationStructureData: 0,
        ScratchAccelerationStructureData: scratch_va,
    };
    unsafe { list4.BuildRaytracingAccelerationStructure(&build, None) };
    let instance_buffer = create_structured_buffer(
        state,
        64,
        md::HeapType::Upload,
        D3D12_RESOURCE_STATE_GENERIC_READ,
        D3D12_RESOURCE_FLAG_NONE,
        0,
    )?;
    let mut instance = [0u8; 64];
    let transform: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    for (index, value) in transform.iter().enumerate() {
        instance[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    instance[48..52].copy_from_slice(&0xFF00_0000u32.to_le_bytes());
    instance[52..56].copy_from_slice(&0u32.to_le_bytes());
    instance[56..64].copy_from_slice(&blas_va.to_le_bytes());
    map_write(&instance_buffer, &instance)?;
    state.synthetic_instances = unsafe { instance_buffer.GetGPUVirtualAddress() };
    state.keep_alive.push(Box::new(vertex_buffer));
    state.keep_alive.push(Box::new(blas));
    state.keep_alive.push(Box::new(instance_buffer));
    Ok(())
}

fn buffer_address_present(state: &ReplayState, address: Option<md::BufferAddress>) -> bool {
    address.is_none_or(|address| state.resources.contains_key(&address.resource))
}

fn prestate_build_available(state: &ReplayState, inputs: &md::AccelerationStructureInputs) -> bool {
    match inputs {
        md::AccelerationStructureInputs::TopLevel { instance_descs, .. } => instance_descs
            .is_none_or(|address| {
                state.resources.contains_key(&address.resource)
                    && !state.aliased.contains(&address.resource)
            }),
        md::AccelerationStructureInputs::BottomLevel { geometries, .. } => {
            geometries.iter().all(|geometry| match geometry {
                md::AccelerationStructureGeometry::Triangles { triangles, .. } => {
                    buffer_address_present(state, triangles.transform)
                        && buffer_address_present(state, triangles.index_buffer)
                        && triangles.vertex_buffer.is_none_or(|buffer| {
                            state.resources.contains_key(&buffer.address.resource)
                        })
                }
                md::AccelerationStructureGeometry::Aabbs { aabbs, .. } => aabbs
                    .aabbs
                    .is_none_or(|buffer| state.resources.contains_key(&buffer.address.resource)),
                md::AccelerationStructureGeometry::OmmTriangles {
                    triangles, linkage, ..
                } => {
                    buffer_address_present(state, triangles.transform)
                        && buffer_address_present(state, triangles.index_buffer)
                        && triangles.vertex_buffer.is_none_or(|buffer| {
                            state.resources.contains_key(&buffer.address.resource)
                        })
                        && linkage.index_buffer.is_none_or(|buffer| {
                            state.resources.contains_key(&buffer.address.resource)
                        })
                        && buffer_address_present(state, linkage.array)
                }
            })
        }
        md::AccelerationStructureInputs::OpacityMicromapArray {
            input_buffer,
            per_omm_descs,
            ..
        } => {
            buffer_address_present(state, *input_buffer)
                && per_omm_descs
                    .is_none_or(|buffer| state.resources.contains_key(&buffer.address.resource))
        }
    }
}

fn record_prestate_build(
    state: &mut ReplayState,
    list4: &ID3D12GraphicsCommandList4,
    destination: u64,
    inputs: &md::AccelerationStructureInputs,
) -> Result<(), Error> {
    match inputs {
        md::AccelerationStructureInputs::TopLevel { .. } => {
            let instance_inputs = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
                Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL,
                Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(0),
                NumDescs: 1,
                DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
                Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
                    InstanceDescs: state.synthetic_instances,
                },
            };
            let scratch_va = allocate_scratch_for_windows_inputs(state, &instance_inputs)?;
            let build = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                DestAccelerationStructureData: destination,
                Inputs: instance_inputs,
                SourceAccelerationStructureData: 0,
                ScratchAccelerationStructureData: scratch_va,
            };
            unsafe { list4.BuildRaytracingAccelerationStructure(&build, None) };
        }
        md::AccelerationStructureInputs::BottomLevel { .. } => {
            let geometry = D3D12_RAYTRACING_GEOMETRY_DESC {
                Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
                Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_NONE,
                Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
                    Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                        Transform3x4: 0,
                        IndexFormat: DXGI_FORMAT_UNKNOWN,
                        VertexFormat: DXGI_FORMAT(6),
                        IndexCount: 0,
                        VertexCount: 3,
                        IndexBuffer: 0,
                        VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                            StartAddress: state.synthetic_vertex,
                            StrideInBytes: 12,
                        },
                    },
                },
            };
            let blas_inputs = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
                Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
                Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(0),
                NumDescs: 1,
                DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
                Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
                    pGeometryDescs: &geometry,
                },
            };
            let scratch_va = allocate_scratch_for_windows_inputs(state, &blas_inputs)?;
            let build = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                DestAccelerationStructureData: destination,
                Inputs: blas_inputs,
                SourceAccelerationStructureData: 0,
                ScratchAccelerationStructureData: scratch_va,
            };
            unsafe { list4.BuildRaytracingAccelerationStructure(&build, None) };
        }
        md::AccelerationStructureInputs::OpacityMicromapArray { .. } => {}
    }
    Ok(())
}

fn record_command(
    state: &mut ReplayState,
    list: &ID3D12GraphicsCommandList,
    command: &md::Command,
) -> Result<(), Error> {
    match command {
        md::Command::Barrier(md::ResourceBarrier::Transition {
            resource,
            subresource,
            before: captured_before,
            after,
            flags,
        }) => {
            let entry = state
                .resources
                .get_mut(resource)
                .ok_or(Error::MissingResource {
                    resource: resource.raw(),
                })?;
            let raw = Interface::as_raw(&entry.resource);
            let count = entry.states.len();
            let use_captured_before =
                entry.desc.is_buffer() && !entry.desc.is_acceleration_structure_buffer();
            if *subresource == u32::MAX {
                for (index, current) in entry.states.iter_mut().enumerate() {
                    let before = if use_captured_before {
                        *captured_before
                    } else {
                        *current
                    };
                    entry.layouts[index] = None;
                    if before != *after {
                        let barrier = transition_barrier(raw, index as u32, before, *after, *flags);
                        unsafe { list.ResourceBarrier(&[barrier]) };
                    }
                    *current = *after;
                }
            } else {
                let index = *subresource as usize;
                if index >= count {
                    return Err(Error::Windows(format!(
                        "barrier subresource {index} exceeds resource {} subresource count {count}",
                        resource.raw()
                    )));
                }
                let before = if use_captured_before {
                    *captured_before
                } else {
                    entry.states[index]
                };
                entry.layouts[index] = None;
                if before != *after {
                    let barrier = transition_barrier(raw, *subresource, before, *after, *flags);
                    unsafe { list.ResourceBarrier(&[barrier]) };
                }
                entry.states[index] = *after;
            }
        }
        md::Command::Barrier(md::ResourceBarrier::Uav { resource }) => {
            let raw = match resource {
                Some(id) => state.resource_raw(*id)?,
                None => std::ptr::null_mut(),
            };
            let barrier = uav_barrier(raw);
            unsafe { list.ResourceBarrier(&[barrier]) };
        }
        md::Command::Barrier(md::ResourceBarrier::Aliasing { before, after }) => {
            let before = match before {
                Some(id) => state.resource_raw(*id)?,
                None => std::ptr::null_mut(),
            };
            let after = match after {
                Some(id) => state.resource_raw(*id)?,
                None => std::ptr::null_mut(),
            };
            let barrier = aliasing_barrier(before, after);
            unsafe { list.ResourceBarrier(&[barrier]) };
        }
        md::Command::CopyBufferRegion {
            destination,
            destination_offset,
            source,
            source_offset,
            size,
        } => {
            let destination_entry =
                state
                    .resources
                    .get(destination)
                    .ok_or(Error::MissingResource {
                        resource: destination.raw(),
                    })?;
            let source_entry = state.resources.get(source).ok_or(Error::MissingResource {
                resource: source.raw(),
            })?;
            if destination_offset.saturating_add(*size)
                > destination_entry.desc.buffer_size().unwrap_or(0)
                || source_offset.saturating_add(*size)
                    > source_entry.desc.buffer_size().unwrap_or(0)
            {
                return Err(Error::Windows(format!(
                    "copy from resource {} to {} exceeds captured buffer bounds",
                    source.raw(),
                    destination.raw()
                )));
            }
            unsafe {
                list.CopyBufferRegion(
                    &destination_entry.resource,
                    *destination_offset,
                    &source_entry.resource,
                    *source_offset,
                    *size,
                )
            };
        }
        md::Command::CopyTextureRegion {
            destination,
            destination_x,
            destination_y,
            destination_z,
            source,
            source_box,
        } => {
            let destination = copy_location(state, destination)?;
            let source = copy_location(state, source)?;
            let source_box = source_box.map(|box3d| D3D12_BOX {
                left: box3d.left,
                top: box3d.top,
                front: box3d.front,
                right: box3d.right,
                bottom: box3d.bottom,
                back: box3d.back,
            });
            unsafe {
                list.CopyTextureRegion(
                    &destination,
                    *destination_x,
                    *destination_y,
                    *destination_z,
                    &source,
                    source_box.as_ref().map(std::ptr::from_ref),
                )
            };
        }
        md::Command::CopyResource {
            destination,
            source,
        } => {
            let destination = state
                .resources
                .get(destination)
                .ok_or(Error::MissingResource {
                    resource: destination.raw(),
                })?;
            let source = state.resources.get(source).ok_or(Error::MissingResource {
                resource: source.raw(),
            })?;
            unsafe { list.CopyResource(&destination.resource, &source.resource) };
        }
        md::Command::SetPipelineState { pipeline } => {
            state.bound_state_object = None;
            state.bound_program = None;
            state.graphics.state_object = None;
            state.graphics.program = None;
            state.graphics.pipeline = *pipeline;
            match pipeline {
                Some(id) => {
                    let pipeline = state
                        .pipelines
                        .get(id)
                        .ok_or(Error::MissingPipeline { pipeline: id.raw() })?;
                    unsafe { list.SetPipelineState(pipeline) };
                }
                None => unsafe { list.SetPipelineState(None::<&ID3D12PipelineState>) },
            }
            if state.state_override.topology.is_some() {
                let captured = state
                    .graphics
                    .recorded_topology
                    .or(state.graphics.topology)
                    .unwrap_or(0);
                let topology = state.effective_topology(captured);
                state.graphics.topology = Some(topology);
                unsafe { list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(topology as i32)) };
            }
        }
        md::Command::ClearState { pipeline } => {
            state.bound_state_object = None;
            state.bound_program = None;
            state.graphics = GraphicsState {
                pipeline: *pipeline,
                ..GraphicsState::default()
            };
            state.compute = ComputeState::default();
            state.bound_heaps.clear();
            match pipeline {
                Some(id) => {
                    let pipeline = state
                        .pipelines
                        .get(id)
                        .ok_or(Error::MissingPipeline { pipeline: id.raw() })?;
                    unsafe { list.ClearState(pipeline) };
                }
                None => unsafe { list.ClearState(None::<&ID3D12PipelineState>) },
            }
            apply_initial_state_override(state, list)?;
        }
        md::Command::SetDescriptorHeaps { heaps } => {
            let mut values: Vec<Option<ID3D12DescriptorHeap>> = Vec::with_capacity(heaps.len());
            for heap in heaps {
                let entry = state
                    .descriptor_heaps
                    .get(heap)
                    .ok_or(Error::MissingDescriptorHeap { heap: heap.raw() })?;
                values.push(Some(entry.heap.clone()));
            }
            state.bound_heaps = heaps.clone();
            unsafe { list.SetDescriptorHeaps(&values) };
        }
        md::Command::SetGraphicsRootSignature { root_signature } => {
            state.graphics.root_signature = *root_signature;
            state.graphics.root_arguments.clear();
            match root_signature {
                Some(id) => {
                    let root = state.roots.get(id).ok_or(Error::MissingRootSignature {
                        root_signature: id.raw(),
                    })?;
                    unsafe { list.SetGraphicsRootSignature(root) };
                }
                None => unsafe { list.SetGraphicsRootSignature(None::<&ID3D12RootSignature>) },
            }
        }
        md::Command::SetComputeRootSignature { root_signature } => {
            state.compute.root_signature = *root_signature;
            state.compute.root_arguments.clear();
            match root_signature {
                Some(id) => {
                    let root = state.roots.get(id).ok_or(Error::MissingRootSignature {
                        root_signature: id.raw(),
                    })?;
                    unsafe { list.SetComputeRootSignature(root) };
                }
                None => unsafe { list.SetComputeRootSignature(None::<&ID3D12RootSignature>) },
            }
        }
        md::Command::SetGraphicsRootDescriptorTable {
            root_parameter,
            base,
        } => {
            let handle = state.gpu_handle(*base)?;
            state.graphics.root_arguments.push(RootArgument::Table {
                parameter: *root_parameter,
                handle,
            });
            unsafe { list.SetGraphicsRootDescriptorTable(*root_parameter, handle) };
        }
        md::Command::SetComputeRootDescriptorTable {
            root_parameter,
            base,
        } => {
            let handle = state.gpu_handle(*base)?;
            state.compute.root_arguments.push(RootArgument::Table {
                parameter: *root_parameter,
                handle,
            });
            unsafe { list.SetComputeRootDescriptorTable(*root_parameter, handle) };
        }
        md::Command::SetGraphicsRoot32BitConstant {
            root_parameter,
            value,
            offset,
        } => {
            state.graphics.root_arguments.push(RootArgument::Constant {
                parameter: *root_parameter,
                value: *value,
                offset: *offset,
            });
            unsafe { list.SetGraphicsRoot32BitConstant(*root_parameter, *value, *offset) }
        }
        md::Command::SetComputeRoot32BitConstant {
            root_parameter,
            value,
            offset,
        } => {
            state.compute.root_arguments.push(RootArgument::Constant {
                parameter: *root_parameter,
                value: *value,
                offset: *offset,
            });
            unsafe { list.SetComputeRoot32BitConstant(*root_parameter, *value, *offset) }
        }
        md::Command::SetGraphicsRoot32BitConstants {
            root_parameter,
            values,
            offset,
        } => {
            state.graphics.root_arguments.push(RootArgument::Constants {
                parameter: *root_parameter,
                values: values.clone(),
                offset: *offset,
            });
            unsafe {
                list.SetGraphicsRoot32BitConstants(
                    *root_parameter,
                    values.len() as u32,
                    values.as_ptr().cast(),
                    *offset,
                )
            }
        }
        md::Command::SetComputeRoot32BitConstants {
            root_parameter,
            values,
            offset,
        } => {
            state.compute.root_arguments.push(RootArgument::Constants {
                parameter: *root_parameter,
                values: values.clone(),
                offset: *offset,
            });
            unsafe {
                list.SetComputeRoot32BitConstants(
                    *root_parameter,
                    values.len() as u32,
                    values.as_ptr().cast(),
                    *offset,
                )
            }
        }
        md::Command::SetGraphicsRootBufferView {
            root_parameter,
            kind,
            resource,
            offset,
        }
        | md::Command::SetComputeRootBufferView {
            root_parameter,
            kind,
            resource,
            offset,
        } => {
            let graphics = matches!(command, md::Command::SetGraphicsRootBufferView { .. });
            let address = if resource.is_none() {
                0
            } else {
                let entry = state
                    .resources
                    .get(resource)
                    .ok_or(Error::MissingResource {
                        resource: resource.raw(),
                    })?;
                entry.gpu_base + *offset
            };
            if graphics {
                state
                    .graphics
                    .root_arguments
                    .push(RootArgument::BufferView {
                        parameter: *root_parameter,
                        kind: *kind,
                        address,
                    });
            } else {
                state.compute.root_arguments.push(RootArgument::BufferView {
                    parameter: *root_parameter,
                    kind: *kind,
                    address,
                });
            }
            match (graphics, kind) {
                (true, md::RootBufferViewKind::ConstantBuffer) => unsafe {
                    list.SetGraphicsRootConstantBufferView(*root_parameter, address)
                },
                (true, md::RootBufferViewKind::ShaderResource) => unsafe {
                    list.SetGraphicsRootShaderResourceView(*root_parameter, address)
                },
                (true, md::RootBufferViewKind::UnorderedAccess) => unsafe {
                    list.SetGraphicsRootUnorderedAccessView(*root_parameter, address)
                },
                (false, md::RootBufferViewKind::ConstantBuffer) => unsafe {
                    list.SetComputeRootConstantBufferView(*root_parameter, address)
                },
                (false, md::RootBufferViewKind::ShaderResource) => unsafe {
                    list.SetComputeRootShaderResourceView(*root_parameter, address)
                },
                (false, md::RootBufferViewKind::UnorderedAccess) => unsafe {
                    list.SetComputeRootUnorderedAccessView(*root_parameter, address)
                },
            }
        }
        md::Command::IASetPrimitiveTopology { topology } => {
            state.graphics.recorded_topology = Some(*topology);
            let topology = state.effective_topology(*topology);
            state.graphics.topology = Some(topology);
            unsafe { list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(topology as i32)) }
        }
        md::Command::IASetVertexBuffers { start_slot, views } => {
            let mut converted = Vec::with_capacity(views.len());
            for view in views {
                let entry = state
                    .resources
                    .get(&view.resource)
                    .ok_or(Error::MissingResource {
                        resource: view.resource.raw(),
                    })?;
                converted.push(D3D12_VERTEX_BUFFER_VIEW {
                    BufferLocation: entry.gpu_base + view.offset,
                    SizeInBytes: view.size,
                    StrideInBytes: view.stride,
                });
            }
            let slice = if converted.is_empty() {
                None
            } else {
                Some(converted.as_slice())
            };
            unsafe { list.IASetVertexBuffers(*start_slot, slice) };
        }
        md::Command::IASetIndexBuffer { view } => match view {
            Some(view) => {
                let entry = state
                    .resources
                    .get(&view.resource)
                    .ok_or(Error::MissingResource {
                        resource: view.resource.raw(),
                    })?;
                let converted = D3D12_INDEX_BUFFER_VIEW {
                    BufferLocation: entry.gpu_base + view.offset,
                    SizeInBytes: view.size,
                    Format: DXGI_FORMAT(view.format as i32),
                };
                unsafe { list.IASetIndexBuffer(Some(&converted)) };
            }
            None => unsafe { list.IASetIndexBuffer(None) },
        },
        md::Command::SOSetTargets {
            start_slot,
            targets,
        } => {
            let mut converted = Vec::with_capacity(targets.len());
            for target in targets {
                let buffer = state
                    .resources
                    .get(&target.buffer)
                    .ok_or(Error::MissingResource {
                        resource: target.buffer.raw(),
                    })?;
                let filled = state.resources.get(&target.filled_size_buffer).ok_or(
                    Error::MissingResource {
                        resource: target.filled_size_buffer.raw(),
                    },
                )?;
                converted.push(D3D12_STREAM_OUTPUT_BUFFER_VIEW {
                    BufferLocation: buffer.gpu_base + target.offset,
                    SizeInBytes: target.size,
                    BufferFilledSizeLocation: filled.gpu_base + target.filled_size_offset,
                });
            }
            unsafe {
                list.SOSetTargets(
                    *start_slot,
                    if converted.is_empty() {
                        None
                    } else {
                        Some(converted.as_slice())
                    },
                )
            };
        }
        md::Command::RSSetViewports { viewports } => {
            let viewports: Vec<md::Viewport> = match state.state_override.viewport {
                Some(viewport) => vec![md::Viewport {
                    top_left_x: viewport.x,
                    top_left_y: viewport.y,
                    width: viewport.width,
                    height: viewport.height,
                    min_depth: viewport.min_depth,
                    max_depth: viewport.max_depth,
                }],
                None => viewports.clone(),
            };
            let converted: Vec<D3D12_VIEWPORT> = viewports
                .iter()
                .map(|viewport| D3D12_VIEWPORT {
                    TopLeftX: viewport.top_left_x,
                    TopLeftY: viewport.top_left_y,
                    Width: viewport.width,
                    Height: viewport.height,
                    MinDepth: viewport.min_depth,
                    MaxDepth: viewport.max_depth,
                })
                .collect();
            if !converted.is_empty() {
                state.graphics.viewports = viewports;
                unsafe { list.RSSetViewports(&converted) };
            }
        }
        md::Command::RSSetScissorRects { rects } => {
            let rects: Vec<md::Rect> = match state.state_override.scissor {
                Some(scissor) => vec![md::Rect {
                    left: scissor.left,
                    top: scissor.top,
                    right: scissor.right,
                    bottom: scissor.bottom,
                }],
                None => rects.clone(),
            };
            let converted = rects_to_windows(&rects);
            if !converted.is_empty() {
                state.graphics.scissors = rects;
                unsafe { list.RSSetScissorRects(&converted) };
            }
        }
        md::Command::OMSetBlendFactor { factor } => {
            let factor = state
                .state_override
                .blend_constants
                .as_ref()
                .unwrap_or(factor);
            unsafe { list.OMSetBlendFactor(Some(factor)) }
        }
        md::Command::OMSetStencilRef { value } => {
            let value = state.state_override.stencil_reference.unwrap_or(*value);
            state.graphics.stencil_ref = StencilRef::Single(value);
            unsafe { list.OMSetStencilRef(value) }
        }
        md::Command::OMSetRenderTargets {
            render_targets,
            depth_stencil,
        } => {
            state.graphics.render_targets = render_targets.clone();
            state.graphics.depth_stencil = *depth_stencil;
            let mut handles = Vec::with_capacity(render_targets.len());
            for target in render_targets {
                handles.push(state.cpu_handle(*target)?);
            }
            let depth = match depth_stencil {
                Some(target) => Some(state.cpu_handle(*target)?),
                None => None,
            };
            let targets_pointer = if handles.is_empty() {
                None
            } else {
                Some(handles.as_ptr())
            };
            unsafe {
                list.OMSetRenderTargets(
                    handles.len() as u32,
                    targets_pointer,
                    false,
                    depth.as_ref().map(std::ptr::from_ref),
                )
            };
        }
        md::Command::ClearDepthStencilView {
            view,
            flags,
            depth,
            stencil,
            rects,
        } => {
            let handle = state.cpu_handle(*view)?;
            let converted = rects_to_windows(rects);
            unsafe {
                list.ClearDepthStencilView(
                    handle,
                    D3D12_CLEAR_FLAGS(*flags as i32),
                    *depth,
                    *stencil,
                    if converted.is_empty() {
                        None
                    } else {
                        Some(converted.as_slice())
                    },
                )
            };
            if rects.is_empty()
                && let Some(resource) = state.view_resources.get(view).copied()
            {
                state.discarded.remove(&resource);
            }
        }
        md::Command::ClearRenderTargetView { view, color, rects } => {
            let handle = state.cpu_handle(*view)?;
            let converted = rects_to_windows(rects);
            unsafe {
                list.ClearRenderTargetView(
                    handle,
                    color,
                    if converted.is_empty() {
                        None
                    } else {
                        Some(converted.as_slice())
                    },
                )
            };
            if rects.is_empty()
                && let Some(resource) = state.view_resources.get(view).copied()
            {
                state.discarded.remove(&resource);
            }
        }
        md::Command::ClearUnorderedAccessViewUint {
            gpu_view,
            cpu_view,
            descriptor,
            resource,
            values,
            rects,
        } => {
            let (gpu, cpu, restore) =
                prepare_clear_uav(state, list, descriptor.as_deref(), *gpu_view, *cpu_view)?;
            let entry = state
                .resources
                .get(resource)
                .ok_or(Error::MissingResource {
                    resource: resource.raw(),
                })?;
            let converted = rects_to_windows(rects);
            unsafe {
                list.ClearUnorderedAccessViewUint(gpu, cpu, &entry.resource, values, &converted)
            };
            restore_clear_uav_heaps(list, restore);
            if rects.is_empty() {
                state.discarded.remove(resource);
            }
        }
        md::Command::ClearUnorderedAccessViewFloat {
            gpu_view,
            cpu_view,
            descriptor,
            resource,
            values,
            rects,
        } => {
            let (gpu, cpu, restore) =
                prepare_clear_uav(state, list, descriptor.as_deref(), *gpu_view, *cpu_view)?;
            let entry = state
                .resources
                .get(resource)
                .ok_or(Error::MissingResource {
                    resource: resource.raw(),
                })?;
            let converted = rects_to_windows(rects);
            unsafe {
                list.ClearUnorderedAccessViewFloat(gpu, cpu, &entry.resource, values, &converted)
            };
            restore_clear_uav_heaps(list, restore);
            if rects.is_empty() {
                state.discarded.remove(resource);
            }
        }
        md::Command::ResolveSubresource {
            destination,
            destination_subresource,
            source,
            source_subresource,
            format,
        } => {
            let destination = state
                .resources
                .get(destination)
                .ok_or(Error::MissingResource {
                    resource: destination.raw(),
                })?;
            let source = state.resources.get(source).ok_or(Error::MissingResource {
                resource: source.raw(),
            })?;
            unsafe {
                list.ResolveSubresource(
                    &destination.resource,
                    *destination_subresource,
                    &source.resource,
                    *source_subresource,
                    DXGI_FORMAT(*format as i32),
                )
            };
        }
        md::Command::ExecuteIndirect {
            command_signature,
            max_command_count,
            argument_buffer,
            argument_buffer_offset,
            count_buffer,
            count_buffer_offset,
        } => {
            let signature = state.command_signatures.get(command_signature).ok_or(
                Error::MissingCommandSignature {
                    signature: command_signature.raw(),
                },
            )?;
            let argument = state
                .resources
                .get(argument_buffer)
                .ok_or(Error::MissingResource {
                    resource: argument_buffer.raw(),
                })?;
            let count = match count_buffer {
                Some(id) => Some(
                    state
                        .resources
                        .get(id)
                        .ok_or(Error::MissingResource { resource: id.raw() })?,
                ),
                None => None,
            };
            let count_param = count.map(|entry| &entry.resource);
            unsafe {
                list.ExecuteIndirect(
                    signature,
                    *max_command_count,
                    &argument.resource,
                    *argument_buffer_offset,
                    count_param,
                    *count_buffer_offset,
                )
            };
        }
        md::Command::BeginQuery {
            heap,
            query_type,
            index,
        } => {
            let heap = state
                .query_heaps
                .get(heap)
                .ok_or(Error::MissingQueryHeap { heap: heap.raw() })?;
            unsafe { list.BeginQuery(heap, D3D12_QUERY_TYPE(*query_type as i32), *index) };
        }
        md::Command::EndQuery {
            heap,
            query_type,
            index,
        } => {
            let heap_object = state
                .query_heaps
                .get(heap)
                .ok_or(Error::MissingQueryHeap { heap: heap.raw() })?
                .clone();
            unsafe { list.EndQuery(&heap_object, D3D12_QUERY_TYPE(*query_type as i32), *index) };
            state
                .performed_queries
                .entry(*heap)
                .or_default()
                .insert(*index);
        }
        md::Command::ResolveQueryData {
            heap,
            query_type,
            start_index,
            query_count,
            destination,
            destination_offset,
        } => {
            let heap_object = state
                .query_heaps
                .get(heap)
                .ok_or(Error::MissingQueryHeap { heap: heap.raw() })?
                .clone();
            let destination = state
                .resources
                .get(destination)
                .ok_or(Error::MissingResource {
                    resource: destination.raw(),
                })?;
            let runs = performed_query_runs(
                state.performed_queries.get(heap),
                *start_index,
                *query_count,
                *query_type,
            );
            for (run_start, run_count, run_offset) in runs {
                unsafe {
                    list.ResolveQueryData(
                        &heap_object,
                        D3D12_QUERY_TYPE(*query_type as i32),
                        run_start,
                        run_count,
                        &destination.resource,
                        destination_offset.saturating_add(run_offset),
                    )
                };
            }
        }
        md::Command::SetPredication {
            buffer,
            offset,
            operation,
        } => {
            let entry = match buffer {
                Some(id) => Some(
                    state
                        .resources
                        .get(id)
                        .ok_or(Error::MissingResource { resource: id.raw() })?,
                ),
                None => None,
            };
            unsafe {
                list.SetPredication(
                    entry.map(|entry| &entry.resource),
                    *offset,
                    D3D12_PREDICATION_OP(*operation as i32),
                )
            };
        }
        md::Command::Marker(marker) => call_marker(list, marker),
        md::Command::CopyTiles {
            resource,
            start,
            region_size,
            buffer,
            buffer_offset,
            flags,
        } => {
            let resource = state
                .resources
                .get(resource)
                .ok_or(Error::MissingResource {
                    resource: resource.raw(),
                })?;
            let buffer = state.resources.get(buffer).ok_or(Error::MissingResource {
                resource: buffer.raw(),
            })?;
            let coordinate = windows_tile_coordinate(*start);
            let region = windows_tile_region(*region_size);
            unsafe {
                list.CopyTiles(
                    &resource.resource,
                    &coordinate,
                    &region,
                    &buffer.resource,
                    *buffer_offset,
                    D3D12_TILE_COPY_FLAGS(*flags as i32),
                )
            };
        }
        md::Command::DrawInstanced {
            vertex_count_per_instance,
            instance_count,
            start_vertex_location,
            start_instance_location,
        } => unsafe {
            list.DrawInstanced(
                *vertex_count_per_instance,
                *instance_count,
                *start_vertex_location,
                *start_instance_location,
            )
        },
        md::Command::DrawIndexedInstanced {
            index_count_per_instance,
            instance_count,
            start_index_location,
            base_vertex_location,
            start_instance_location,
        } => unsafe {
            list.DrawIndexedInstanced(
                *index_count_per_instance,
                *instance_count,
                *start_index_location,
                *base_vertex_location,
                *start_instance_location,
            )
        },
        md::Command::Dispatch { x, y, z } => unsafe { list.Dispatch(*x, *y, *z) },
        md::Command::EnhancedBarriers { barriers } => {
            apply_enhanced_barriers(list, state, barriers)?;
        }
        md::Command::OMSetDepthBounds {
            min_depth,
            max_depth,
        } => {
            let (min_depth, max_depth) = match state.state_override.depth_bounds {
                Some(bounds) => (bounds[0], bounds[1]),
                None => (*min_depth, *max_depth),
            };
            let list1: ID3D12GraphicsCommandList1 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList1 unavailable: {error}"))
            })?;
            unsafe { list1.OMSetDepthBounds(min_depth, max_depth) };
        }
        md::Command::SetSamplePositions {
            samples_per_pixel,
            pixels,
            positions,
        } => {
            let converted: Vec<D3D12_SAMPLE_POSITION> = positions
                .iter()
                .map(|position| D3D12_SAMPLE_POSITION {
                    X: position.x,
                    Y: position.y,
                })
                .collect();
            let list1: ID3D12GraphicsCommandList1 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList1 unavailable: {error}"))
            })?;
            unsafe {
                list1.SetSamplePositions(
                    *samples_per_pixel,
                    *pixels,
                    if converted.is_empty() {
                        std::ptr::null()
                    } else {
                        converted.as_ptr()
                    },
                )
            };
        }
        md::Command::ResolveSubresourceRegion {
            destination,
            destination_subresource,
            destination_x,
            destination_y,
            source,
            source_subresource,
            source_rect,
            format,
            resolve_mode,
        } => {
            let destination_entry =
                state
                    .resources
                    .get(destination)
                    .ok_or(Error::MissingResource {
                        resource: destination.raw(),
                    })?;
            let source_entry = state.resources.get(source).ok_or(Error::MissingResource {
                resource: source.raw(),
            })?;
            let rect = source_rect.map(|rect| RECT {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            });
            let list1: ID3D12GraphicsCommandList1 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList1 unavailable: {error}"))
            })?;
            unsafe {
                list1.ResolveSubresourceRegion(
                    &destination_entry.resource,
                    *destination_subresource,
                    *destination_x,
                    *destination_y,
                    &source_entry.resource,
                    *source_subresource,
                    rect.as_ref().map(std::ptr::from_ref),
                    DXGI_FORMAT(*format as i32),
                    D3D12_RESOLVE_MODE(*resolve_mode as i32),
                )
            };
        }
        md::Command::SetViewInstanceMask { mask } => {
            let list1: ID3D12GraphicsCommandList1 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList1 unavailable: {error}"))
            })?;
            unsafe { list1.SetViewInstanceMask(*mask) };
        }
        md::Command::WriteBufferImmediate { values, modes } => {
            let mut converted = Vec::with_capacity(values.len());
            for value in values {
                let entry = state
                    .resources
                    .get(&value.resource)
                    .ok_or(Error::MissingResource {
                        resource: value.resource.raw(),
                    })?;
                converted.push(D3D12_WRITEBUFFERIMMEDIATE_PARAMETER {
                    Dest: entry.gpu_base + value.offset,
                    Value: value.value,
                });
            }
            let converted_modes: Vec<D3D12_WRITEBUFFERIMMEDIATE_MODE> = modes
                .iter()
                .map(|mode| D3D12_WRITEBUFFERIMMEDIATE_MODE(*mode as i32))
                .collect();
            let list2: ID3D12GraphicsCommandList2 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList2 unavailable: {error}"))
            })?;
            unsafe {
                list2.WriteBufferImmediate(
                    converted.len() as u32,
                    converted.as_ptr(),
                    if converted_modes.is_empty() {
                        None
                    } else {
                        Some(converted_modes.as_ptr())
                    },
                )
            };
        }
        md::Command::RSSetShadingRate { base, combiners } => {
            let converted = combiners.map(|values| {
                [
                    D3D12_SHADING_RATE_COMBINER(values[0] as i32),
                    D3D12_SHADING_RATE_COMBINER(values[1] as i32),
                ]
            });
            let list5: ID3D12GraphicsCommandList5 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList5 unavailable: {error}"))
            })?;
            unsafe {
                list5.RSSetShadingRate(
                    D3D12_SHADING_RATE(*base as i32),
                    converted.as_ref().map(|values| values.as_ptr()),
                )
            };
        }
        md::Command::RSSetShadingRateImage { resource } => {
            let list5: ID3D12GraphicsCommandList5 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList5 unavailable: {error}"))
            })?;
            match resource {
                Some(id) => {
                    let entry = state
                        .resources
                        .get(id)
                        .ok_or(Error::MissingResource { resource: id.raw() })?;
                    unsafe { list5.RSSetShadingRateImage(&entry.resource) };
                }
                None => unsafe { list5.RSSetShadingRateImage(None::<&ID3D12Resource>) },
            }
        }
        md::Command::DispatchMesh { x, y, z } => {
            let list6: ID3D12GraphicsCommandList6 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList6 unavailable: {error}"))
            })?;
            unsafe { list6.DispatchMesh(*x, *y, *z) };
        }
        md::Command::OMSetFrontAndBackStencilRef { front, back } => {
            let (front, back) = match state.state_override.stencil_reference {
                Some(value) => (value, value),
                None => (*front, *back),
            };
            state.graphics.stencil_ref = StencilRef::FrontBack(front, back);
            let list8: ID3D12GraphicsCommandList8 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList8 unavailable: {error}"))
            })?;
            unsafe { list8.OMSetFrontAndBackStencilRef(front, back) };
        }
        md::Command::RSSetDepthBias {
            depth_bias,
            depth_bias_clamp,
            slope_scaled_depth_bias,
        } => {
            let (constant, clamp, slope) = match state.state_override.depth_bias {
                Some(bias) => (bias.constant, bias.clamp, bias.slope),
                None => (*depth_bias, *depth_bias_clamp, *slope_scaled_depth_bias),
            };
            let list9: ID3D12GraphicsCommandList9 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList9 unavailable: {error}"))
            })?;
            unsafe { list9.RSSetDepthBias(constant, clamp, slope) };
        }
        md::Command::IASetIndexBufferStripCutValue { value } => {
            let list9: ID3D12GraphicsCommandList9 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList9 unavailable: {error}"))
            })?;
            unsafe {
                list9.IASetIndexBufferStripCutValue(D3D12_INDEX_BUFFER_STRIP_CUT_VALUE(
                    *value as i32,
                ))
            };
        }
        md::Command::SetStateObject { state_object } => {
            state.graphics.pipeline = None;
            state.graphics.state_object = *state_object;
            state.graphics.program = None;
            match state_object {
                Some(id) if state.state_object_types.get(id).copied() == Some(3) => {
                    let list4: ID3D12GraphicsCommandList4 = list.cast().map_err(|error| {
                        Error::Windows(format!("ID3D12GraphicsCommandList4 unavailable: {error}"))
                    })?;
                    let object = state.state_object(*id)?;
                    unsafe { list4.SetPipelineState1(object) };
                    state.bound_state_object = Some(*id);
                }
                Some(_) => {
                    state.bound_state_object = None;
                }
                None => {
                    let list4: ID3D12GraphicsCommandList4 = list.cast().map_err(|error| {
                        Error::Windows(format!("ID3D12GraphicsCommandList4 unavailable: {error}"))
                    })?;
                    unsafe { list4.SetPipelineState1(None::<&ID3D12StateObject>) };
                    state.bound_state_object = None;
                }
            }
        }
        md::Command::BuildRaytracingAccelerationStructure { build } => {
            let list4: ID3D12GraphicsCommandList4 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList4 unavailable: {error}"))
            })?;
            let transformed;
            let build = if build.source == Some(build.destination)
                && state
                    .restored_acceleration
                    .contains(&(build.destination.resource, build.destination.offset))
            {
                let mut owned = build.clone();
                owned.source = None;
                match &mut owned.inputs {
                    md::AccelerationStructureInputs::TopLevel { flags, .. }
                    | md::AccelerationStructureInputs::BottomLevel { flags, .. }
                    | md::AccelerationStructureInputs::OpacityMicromapArray { flags, .. } => {
                        *flags &= !32;
                    }
                }
                transformed = owned;
                &transformed
            } else {
                build
            };
            let destination = state.buffer_address(build.destination)?;
            let synthetic = if state.prestate {
                !prestate_build_available(state, &build.inputs)
            } else {
                matches!(
                    &build.inputs,
                    md::AccelerationStructureInputs::TopLevel {
                        instance_descs: Some(address),
                        ..
                    } if state.aliased.contains(&address.resource)
                )
            };
            if synthetic {
                record_prestate_build(state, &list4, destination, &build.inputs)?;
                return Ok(());
            }
            let source = match build.source {
                Some(address) => state.buffer_address(address)?,
                None => 0,
            };
            let postbuild = build
                .postbuild
                .iter()
                .map(|info| {
                    Ok(
                        D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC {
                            DestBuffer: state.buffer_address(info.destination)?,
                            InfoType: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_TYPE(
                                info.info_type as i32,
                            ),
                        },
                    )
                })
                .collect::<Result<Vec<_>, Error>>()?;
            let (inputs, _geometries, _omm) = match &build.inputs {
                md::AccelerationStructureInputs::TopLevel {
                    flags,
                    descs_layout,
                    num_descs,
                    instance_descs,
                } => {
                    let instances = match instance_descs {
                        Some(address) => state.buffer_address(*address)?,
                        None => 0,
                    };
                    (
                        agility::RaytracingBuildInputs {
                            ty: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL,
                            flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(
                                *flags as i32,
                            ),
                            num_descs: *num_descs,
                            descs_layout: D3D12_ELEMENTS_LAYOUT(*descs_layout as i32),
                            anonymous: agility::RaytracingBuildInputs0 {
                                instance_descs: instances,
                            },
                        },
                        ReplayGeometries::new(0),
                        None,
                    )
                }
                md::AccelerationStructureInputs::BottomLevel {
                    flags,
                    geometries: source_geometries,
                    ..
                } => {
                    let mut geometries = ReplayGeometries::new(source_geometries.len());
                    for geometry in source_geometries {
                        geometries.push(state, geometry)?;
                    }
                    let num_descs = u32::try_from(geometries.descs.len()).map_err(|_| {
                        Error::Windows(
                            "Direct3D 12 acceleration structure geometry count exceeds u32"
                                .to_owned(),
                        )
                    })?;
                    let input = agility::RaytracingBuildInputs {
                        ty: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
                        flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(*flags as i32),
                        num_descs,
                        descs_layout: D3D12_ELEMENTS_LAYOUT_ARRAY,
                        anonymous: agility::RaytracingBuildInputs0 {
                            p_geometry_descs: if geometries.descs.is_empty() {
                                std::ptr::null()
                            } else {
                                geometries.descs.as_ptr()
                            },
                        },
                    };
                    (input, geometries, None)
                }
                md::AccelerationStructureInputs::OpacityMicromapArray {
                    flags,
                    histogram,
                    input_buffer,
                    per_omm_descs,
                } => {
                    let histogram = histogram
                        .iter()
                        .map(|entry| agility::RaytracingOpacityMicromapHistogramEntry {
                            count: entry.count,
                            subdivision_level: entry.subdivision_level,
                            format: entry.format as i32,
                        })
                        .collect::<Vec<_>>();
                    let num_histogram_entries = u32::try_from(histogram.len()).map_err(|_| {
                        Error::Windows(
                            "Direct3D 12 opacity micromap histogram count exceeds u32".to_owned(),
                        )
                    })?;
                    let input_buffer = match input_buffer {
                        Some(address) => state.buffer_address(*address)?,
                        None => 0,
                    };
                    let per_omm_descs = match per_omm_descs {
                        Some(buffer) => D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                            StartAddress: state.buffer_address(buffer.address)?,
                            StrideInBytes: buffer.stride,
                        },
                        None => D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE::default(),
                    };
                    let desc = Box::new(agility::RaytracingOpacityMicromapArrayDesc {
                        num_omm_histogram_entries: num_histogram_entries,
                        p_omm_histogram: if histogram.is_empty() {
                            std::ptr::null()
                        } else {
                            histogram.as_ptr()
                        },
                        input_buffer,
                        per_omm_descs,
                    });
                    let input = agility::RaytracingBuildInputs {
                        ty: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE(
                            agility::RAYTRACING_ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_ARRAY,
                        ),
                        flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(*flags as i32),
                        num_descs: 1,
                        descs_layout: D3D12_ELEMENTS_LAYOUT_ARRAY,
                        anonymous: agility::RaytracingBuildInputs0 {
                            p_opacity_micromap_array_desc: desc.as_ref(),
                        },
                    };
                    (
                        input,
                        ReplayGeometries::new(0),
                        Some(ReplayOmmArray {
                            _histogram: histogram,
                            _desc: desc,
                        }),
                    )
                }
            };
            let scratch = raytracing_scratch(state, &inputs, build.scratch)?;
            let desc = agility::RaytracingBuildDesc {
                dest_acceleration_structure_data: destination,
                inputs,
                source_acceleration_structure_data: source,
                scratch_acceleration_structure_data: scratch,
            };
            let windows_desc = unsafe {
                &*(std::ptr::from_ref(&desc)
                    .cast::<D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC>())
            };
            unsafe {
                list4.BuildRaytracingAccelerationStructure(
                    windows_desc,
                    if postbuild.is_empty() {
                        None
                    } else {
                        Some(postbuild.as_slice())
                    },
                )
            };
        }
        md::Command::EmitRaytracingPostbuildInfo { emit } => {
            let list4: ID3D12GraphicsCommandList4 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList4 unavailable: {error}"))
            })?;
            let desc = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC {
                DestBuffer: state.buffer_address(emit.destination)?,
                InfoType: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_TYPE(
                    emit.info_type as i32,
                ),
            };
            let sources = emit
                .sources
                .iter()
                .map(|source| state.buffer_address(*source))
                .collect::<Result<Vec<_>, Error>>()?;
            unsafe { list4.EmitRaytracingAccelerationStructurePostbuildInfo(&desc, &sources) };
        }
        md::Command::CopyRaytracingAccelerationStructure { copy } => {
            let list4: ID3D12GraphicsCommandList4 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList4 unavailable: {error}"))
            })?;
            let destination = state.buffer_address(copy.destination)?;
            let source = state.buffer_address(copy.source)?;
            unsafe {
                list4.CopyRaytracingAccelerationStructure(
                    destination,
                    source,
                    D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE(copy.mode as i32),
                )
            };
        }
        md::Command::DispatchRays { desc } => {
            let bound = state.bound_state_object.ok_or_else(|| {
                Error::Windows(
                    "Direct3D 12 DispatchRays requires a bound raytracing state object".to_owned(),
                )
            })?;
            if state.state_object_types.get(&bound).copied() != Some(3) {
                return Err(Error::Windows(format!(
                    "Direct3D 12 DispatchRays requires a raytracing pipeline state object, got state object {}",
                    bound.raw()
                )));
            }
            let list4: ID3D12GraphicsCommandList4 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList4 unavailable: {error}"))
            })?;
            let ray_generation = replay_range(state, desc.ray_generation)?;
            let miss = replay_range_stride(state, desc.miss)?;
            let hit_group = replay_range_stride(state, desc.hit_group)?;
            let callable = replay_range_stride(state, desc.callable)?;
            let native = D3D12_DISPATCH_RAYS_DESC {
                RayGenerationShaderRecord: ray_generation,
                MissShaderTable: miss,
                HitGroupTable: hit_group,
                CallableShaderTable: callable,
                Width: desc.width,
                Height: desc.height,
                Depth: desc.depth,
            };
            unsafe { list4.DispatchRays(&native) };
        }
        md::Command::SetProgram { program } => {
            let program_kind = apply_set_program(state, list, program)?;
            state.graphics.program = Some(program.clone());
            state.bound_program = Some(program_kind);
        }
        md::Command::DispatchGraph { input } => {
            let is_mlir = matches!(input, md::DispatchGraphInput::MlirProgram(_));
            if is_mlir {
                if state.bound_program != Some(3) {
                    return Err(Error::Windows(
                        "Direct3D 12 DispatchGraph with an MLIR program requires SetProgram with an MLIR program"
                            .to_owned(),
                    ));
                }
            } else if state.bound_program != Some(2) {
                return Err(Error::Windows(
                    "Direct3D 12 DispatchGraph requires SetProgram with a work graph program"
                        .to_owned(),
                ));
            }
            let list10: ID3D12GraphicsCommandList10 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList10 unavailable: {error}"))
            })?;
            if let md::DispatchGraphInput::MlirProgram(bindings) = input {
                let mut converted = Vec::with_capacity(bindings.len());
                for binding in bindings {
                    let (kind, data) = match &binding.value {
                        md::MlirProgramBindingValue::GpuVirtualAddress(range) => (
                            0,
                            agility::MlirProgramBindingData {
                                gpu_virtual_address_binding: D3D12_GPU_VIRTUAL_ADDRESS_RANGE {
                                    StartAddress: state.buffer_address(range.address)?,
                                    SizeInBytes: range.size,
                                },
                            },
                        ),
                        md::MlirProgramBindingValue::GpuDescriptor(reference) => {
                            let handle = state.gpu_handle(*reference)?;
                            (
                                1,
                                agility::MlirProgramBindingData {
                                    gpu_descriptor_binding: agility::GpuDescriptorHandle {
                                        ptr: handle.ptr,
                                    },
                                },
                            )
                        }
                        md::MlirProgramBindingValue::Cpu(data) => (
                            2,
                            agility::MlirProgramBindingData {
                                cpu_binding: agility::MlirProgramCpuBinding {
                                    data: if data.is_empty() {
                                        std::ptr::null()
                                    } else {
                                        data.as_ptr().cast()
                                    },
                                    data_size_in_bytes: data.len() as u64,
                                },
                            },
                        ),
                    };
                    converted.push(agility::MlirProgramBinding {
                        bind_point_index: binding.bind_point_index,
                        flags: binding.flags as i32,
                        kind,
                        data,
                    });
                }
                let native = agility::DispatchGraphDesc {
                    mode: 4,
                    data: agility::DispatchGraphDescData {
                        mlir_program_bindings: agility::MlirProgramBindings {
                            num_bindings: converted.len() as u32,
                            bindings: if converted.is_empty() {
                                std::ptr::null()
                            } else {
                                converted.as_ptr()
                            },
                        },
                    },
                };
                unsafe { agility::dispatch_graph_raw(Interface::as_raw(&list10), &native) };
            } else {
                let mut native = D3D12_DISPATCH_GRAPH_DESC::default();
                let mut converted = Vec::new();
                match input {
                    md::DispatchGraphInput::NodeCpu(node) => {
                        validate_node_cpu(node)?;
                        native.Mode = D3D12_DISPATCH_MODE_NODE_CPU_INPUT;
                        native.Anonymous = D3D12_DISPATCH_GRAPH_DESC_0 {
                            NodeCPUInput: D3D12_NODE_CPU_INPUT {
                                EntrypointIndex: node.entrypoint_index,
                                NumRecords: node.num_records,
                                pRecords: if node.records.is_empty() {
                                    std::ptr::null()
                                } else {
                                    node.records.as_ptr().cast()
                                },
                                RecordStrideInBytes: node.record_stride,
                            },
                        };
                    }
                    md::DispatchGraphInput::NodeGpu(address) => {
                        native.Mode = D3D12_DISPATCH_MODE_NODE_GPU_INPUT;
                        native.Anonymous = D3D12_DISPATCH_GRAPH_DESC_0 {
                            NodeGPUInput: state.buffer_address(*address)?,
                        };
                    }
                    md::DispatchGraphInput::MultiNodeCpu(nodes) => {
                        converted.reserve(nodes.len());
                        for node in nodes {
                            validate_node_cpu(node)?;
                            converted.push(D3D12_NODE_CPU_INPUT {
                                EntrypointIndex: node.entrypoint_index,
                                NumRecords: node.num_records,
                                pRecords: if node.records.is_empty() {
                                    std::ptr::null()
                                } else {
                                    node.records.as_ptr().cast()
                                },
                                RecordStrideInBytes: node.record_stride,
                            });
                        }
                        native.Mode = D3D12_DISPATCH_MODE_MULTI_NODE_CPU_INPUT;
                        native.Anonymous = D3D12_DISPATCH_GRAPH_DESC_0 {
                            MultiNodeCPUInput: D3D12_MULTI_NODE_CPU_INPUT {
                                NumNodeInputs: converted.len() as u32,
                                pNodeInputs: if converted.is_empty() {
                                    std::ptr::null()
                                } else {
                                    converted.as_ptr()
                                },
                                NodeInputStrideInBytes: std::mem::size_of::<D3D12_NODE_CPU_INPUT>()
                                    as u64,
                            },
                        };
                    }
                    md::DispatchGraphInput::MultiNodeGpu(address) => {
                        native.Mode = D3D12_DISPATCH_MODE_MULTI_NODE_GPU_INPUT;
                        native.Anonymous = D3D12_DISPATCH_GRAPH_DESC_0 {
                            MultiNodeGPUInput: state.buffer_address(*address)?,
                        };
                    }
                    md::DispatchGraphInput::MlirProgram(_) => unreachable!("MLIR handled above"),
                }
                unsafe { list10.DispatchGraph(&native) };
            }
        }
        md::Command::DescriptorWrites { writes } => apply_descriptor_writes(state, writes)?,
        md::Command::CopyDescriptors { heap_type, ranges } => {
            let list_raw = Interface::as_raw(list);
            let Some(native) = (unsafe {
                agility::query_interface(list_raw, &agility::IID_COMMAND_LIST_GPU_COPY_DESCRIPTORS)
            }) else {
                return Err(Error::Windows(
                    "replay device does not expose ID3D12CommandListGpuCopyDescriptors for GPU timeline CopyDescriptors"
                        .to_owned(),
                ));
            };
            let mut converted = Vec::with_capacity(ranges.len());
            for range in ranges {
                converted.push(agility::CopyDescriptorsRange {
                    num_descriptors: range.num_descriptors,
                    dest_range_start: state.gpu_handle(range.destination)?.ptr,
                    src_range_start: state.gpu_handle(range.source)?.ptr,
                });
            }
            unsafe {
                agility::command_list_copy_descriptors(
                    native,
                    converted.len() as u32,
                    if converted.is_empty() {
                        std::ptr::null()
                    } else {
                        converted.as_ptr()
                    },
                    *heap_type as i32,
                );
                agility::release(native);
            }
            for range in ranges {
                for offset in 0..range.num_descriptors {
                    let source = md::DescriptorRef {
                        heap: range.source.heap,
                        index: range.source.index.wrapping_add(offset),
                    };
                    let destination = md::DescriptorRef {
                        heap: range.destination.heap,
                        index: range.destination.index.wrapping_add(offset),
                    };
                    match state.view_resources.get(&source).copied() {
                        Some(resource) => {
                            state.view_resources.insert(destination, resource);
                        }
                        None => {
                            state.view_resources.remove(&destination);
                        }
                    }
                }
            }
        }
        md::Command::ExecuteIndirectRtasOperations { operations, flags } => {
            let list_raw = Interface::as_raw(list);
            let Some(native) = (unsafe {
                agility::query_interface(list_raw, &agility::IID_COMMAND_LIST_RAYTRACING2)
            }) else {
                return Err(Error::Windows(
                    "replay device does not expose ID3D12CommandListRaytracing2 for ExecuteIndirectRTASOperations"
                        .to_owned(),
                ));
            };
            let converted = replay_rtas_operations(state, operations)?;
            unsafe {
                agility::execute_indirect_rtas_operations(
                    native,
                    converted.descriptions.len() as u32,
                    if converted.descriptions.is_empty() {
                        std::ptr::null()
                    } else {
                        converted.descriptions.as_ptr()
                    },
                    *flags,
                );
                agility::release(native);
            }
        }
        md::Command::BeginRenderPass {
            render_targets,
            depth_stencil,
            flags,
        } => {
            let list4: ID3D12GraphicsCommandList4 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList4 unavailable: {error}"))
            })?;
            let mut storage = Vec::new();
            let mut targets = Vec::with_capacity(render_targets.len());
            for target in render_targets {
                targets.push(D3D12_RENDER_PASS_RENDER_TARGET_DESC {
                    cpuDescriptor: state.cpu_handle(target.view)?,
                    BeginningAccess: replay_beginning_access(&target.beginning),
                    EndingAccess: replay_ending_access(state, &target.ending, &mut storage)?,
                });
            }
            let depth = match depth_stencil {
                Some(depth) => Some(D3D12_RENDER_PASS_DEPTH_STENCIL_DESC {
                    cpuDescriptor: state.cpu_handle(depth.view)?,
                    DepthBeginningAccess: replay_beginning_access(&depth.depth_beginning),
                    StencilBeginningAccess: replay_beginning_access(&depth.stencil_beginning),
                    DepthEndingAccess: replay_ending_access(
                        state,
                        &depth.depth_ending,
                        &mut storage,
                    )?,
                    StencilEndingAccess: replay_ending_access(
                        state,
                        &depth.stencil_ending,
                        &mut storage,
                    )?,
                }),
                None => None,
            };
            let targets_slice = if targets.is_empty() {
                None
            } else {
                Some(targets.as_slice())
            };
            let depth_pointer = depth.as_ref().map(std::ptr::from_ref);
            unsafe {
                list4.BeginRenderPass(
                    targets_slice,
                    depth_pointer,
                    D3D12_RENDER_PASS_FLAGS(*flags as i32),
                )
            };
            let render_target_resources: Vec<Option<ObjectId>> = render_targets
                .iter()
                .map(|target| state.view_resources.get(&target.view).copied())
                .collect();
            let depth_resource = depth_stencil
                .as_ref()
                .and_then(|depth| state.view_resources.get(&depth.view).copied());
            apply_render_pass_begin(
                state,
                render_targets,
                &render_target_resources,
                depth_stencil.as_ref(),
                depth_resource,
            );
            state.graphics.active_render_pass = Some(RenderPassRecord {
                render_targets: render_targets.clone(),
                render_target_resources,
                depth_stencil: depth_stencil.clone(),
                depth_resource,
                flags: *flags,
            });
            state.graphics.suspended_render_pass = None;
            state.graphics.in_render_pass = true;
        }
        md::Command::EndRenderPass => {
            let list4: ID3D12GraphicsCommandList4 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList4 unavailable: {error}"))
            })?;
            unsafe { list4.EndRenderPass() };
            let record = state.graphics.active_render_pass.take();
            if let Some(record) = &record {
                apply_render_pass_end(state, record);
            }
            state.graphics.suspended_render_pass = record.filter(|record| record.flags & 2 != 0);
            state.graphics.in_render_pass = false;
        }
        md::Command::AtomicCopyBuffer {
            destination,
            destination_offset,
            source,
            source_offset,
            dependencies,
            wide,
        } => {
            let mut dependency_pointers = Vec::with_capacity(dependencies.len());
            let mut ranges = Vec::with_capacity(dependencies.len());
            for dependency in dependencies {
                dependency_pointers.push(state.resource_raw(dependency.resource)?);
                ranges.push(D3D12_SUBRESOURCE_RANGE_UINT64 {
                    Subresource: dependency.subresource,
                    Range: D3D12_RANGE_UINT64 {
                        Begin: dependency.range_begin,
                        End: dependency.range_end,
                    },
                });
            }
            let pointer = if dependency_pointers.is_empty() {
                std::ptr::null()
            } else {
                dependency_pointers.as_ptr()
            };
            let ranges_pointer = if ranges.is_empty() {
                std::ptr::null()
            } else {
                ranges.as_ptr()
            };
            let destination_raw = state.resource_raw(*destination)?;
            let source_raw = state.resource_raw(*source)?;
            let list_raw = Interface::as_raw(list);
            let vtable = unsafe { &**(list_raw as *const *const ID3D12GraphicsCommandList1_Vtbl) };
            unsafe {
                if *wide {
                    (vtable.AtomicCopyBufferUINT64)(
                        list_raw,
                        destination_raw,
                        *destination_offset,
                        source_raw,
                        *source_offset,
                        dependencies.len() as u32,
                        pointer,
                        ranges_pointer,
                    )
                } else {
                    (vtable.AtomicCopyBufferUINT)(
                        list_raw,
                        destination_raw,
                        *destination_offset,
                        source_raw,
                        *source_offset,
                        dependencies.len() as u32,
                        pointer,
                        ranges_pointer,
                    )
                }
            };
        }
        md::Command::DiscardResource { resource, region } => {
            let entry = state
                .resources
                .get(resource)
                .ok_or(Error::MissingResource {
                    resource: resource.raw(),
                })?;
            match region {
                Some(region) => {
                    let rects = rects_to_windows(&region.rects);
                    let native = D3D12_DISCARD_REGION {
                        NumRects: rects.len() as u32,
                        pRects: if rects.is_empty() {
                            std::ptr::null()
                        } else {
                            rects.as_ptr()
                        },
                        FirstSubresource: region.first_subresource,
                        NumSubresources: region.num_subresources,
                    };
                    unsafe { list.DiscardResource(&entry.resource, Some(&native)) };
                }
                None => unsafe { list.DiscardResource(&entry.resource, None) },
            }
            state.discarded.insert(*resource);
        }
        md::Command::InitializeMetaCommand {
            meta_command,
            payload,
        } => {
            let list4: ID3D12GraphicsCommandList4 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList4 unavailable: {error}"))
            })?;
            let meta = state
                .meta_commands
                .get(meta_command)
                .ok_or(Error::MissingMetaCommand {
                    meta_command: meta_command.raw(),
                })?;
            let data = patch_meta_command_payload(state, payload)?;
            let pointer = if data.is_empty() {
                None
            } else {
                Some(data.as_ptr().cast::<c_void>())
            };
            unsafe { list4.InitializeMetaCommand(meta, pointer, data.len()) };
        }
        md::Command::ExecuteMetaCommand {
            meta_command,
            payload,
        } => {
            let list4: ID3D12GraphicsCommandList4 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList4 unavailable: {error}"))
            })?;
            let meta = state
                .meta_commands
                .get(meta_command)
                .ok_or(Error::MissingMetaCommand {
                    meta_command: meta_command.raw(),
                })?;
            let data = patch_meta_command_payload(state, payload)?;
            let pointer = if data.is_empty() {
                None
            } else {
                Some(data.as_ptr().cast::<c_void>())
            };
            unsafe { list4.ExecuteMetaCommand(meta, pointer, data.len()) };
        }
        md::Command::FenceWaitBarrier { barriers, fences } => {
            let raw = list_raw_with_interface(
                list,
                &agility::IID_GRAPHICS_COMMAND_LIST11,
                "ID3D12GraphicsCommandList11 for fence barriers",
            )?;
            let prepared = build_barrier_groups(state, barriers)?;
            let mut fence_pointers = Vec::with_capacity(fences.len());
            let mut values = Vec::with_capacity(fences.len());
            for fence in fences {
                let object = state.fence(fence.fence)?;
                fence_pointers.push(Interface::as_raw(&object));
                values.push(fence.value);
            }
            let groups_pointer = if prepared.groups.is_empty() {
                std::ptr::null()
            } else {
                prepared.groups.as_ptr()
            };
            let fence_pointer = if fence_pointers.is_empty() {
                std::ptr::null()
            } else {
                fence_pointers.as_ptr()
            };
            unsafe {
                agility::wait_barrier(
                    raw,
                    groups_pointer,
                    prepared.groups.len() as u32,
                    fence_pointer,
                    fence_pointers.len() as u32,
                    values.as_ptr(),
                )
            };
            drop(prepared);
            record_barrier_states(state, barriers)?;
        }
        md::Command::FenceSignalBarrier {
            barriers,
            fence,
            value,
        } => {
            let raw = list_raw_with_interface(
                list,
                &agility::IID_GRAPHICS_COMMAND_LIST11,
                "ID3D12GraphicsCommandList11 for fence barriers",
            )?;
            let fence_object = state.fence(*fence)?;
            let prepared = build_barrier_groups(state, barriers)?;
            let groups_pointer = if prepared.groups.is_empty() {
                std::ptr::null()
            } else {
                prepared.groups.as_ptr()
            };
            unsafe {
                agility::signal_barrier(
                    raw,
                    groups_pointer,
                    prepared.groups.len() as u32,
                    Interface::as_raw(&fence_object),
                    *value,
                )
            };
            drop(prepared);
            record_barrier_states(state, barriers)?;
        }
        md::Command::CopyBufferRegions { regions } => {
            let raw = list_raw_with_interface(
                list,
                &agility::IID_GRAPHICS_COMMAND_LIST12,
                "ID3D12GraphicsCommandList12 for async commands",
            )?;
            let mut destinations = Vec::with_capacity(regions.len());
            let mut destination_offsets = Vec::with_capacity(regions.len());
            let mut sources = Vec::with_capacity(regions.len());
            let mut source_offsets = Vec::with_capacity(regions.len());
            let mut sizes = Vec::with_capacity(regions.len());
            for region in regions {
                let destination =
                    state
                        .resources
                        .get(&region.destination)
                        .ok_or(Error::MissingResource {
                            resource: region.destination.raw(),
                        })?;
                let source = state
                    .resources
                    .get(&region.source)
                    .ok_or(Error::MissingResource {
                        resource: region.source.raw(),
                    })?;
                if region.destination_offset.saturating_add(region.size)
                    > destination.desc.buffer_size().unwrap_or(0)
                    || region.source_offset.saturating_add(region.size)
                        > source.desc.buffer_size().unwrap_or(0)
                {
                    return Err(Error::Windows(format!(
                        "async copy from resource {} to {} exceeds captured buffer bounds",
                        region.source.raw(),
                        region.destination.raw()
                    )));
                }
                destinations.push(Interface::as_raw(&destination.resource));
                destination_offsets.push(region.destination_offset);
                sources.push(Interface::as_raw(&source.resource));
                source_offsets.push(region.source_offset);
                sizes.push(region.size);
            }
            let count = regions.len() as u32;
            unsafe {
                agility::copy_buffer_regions(
                    raw,
                    count,
                    slice_pointer(&destinations),
                    slice_pointer(&destination_offsets),
                    slice_pointer(&sources),
                    slice_pointer(&source_offsets),
                    slice_pointer(&sizes),
                )
            };
            for region in regions {
                mark_resource_state(
                    state,
                    region.destination,
                    D3D12_RESOURCE_STATE_COPY_DEST.0 as u32,
                )?;
            }
        }
        md::Command::CopyTextureRegions { copies } => {
            let raw = list_raw_with_interface(
                list,
                &agility::IID_GRAPHICS_COMMAND_LIST12,
                "ID3D12GraphicsCommandList12 for async commands",
            )?;
            let mut boxes = Vec::new();
            let mut region_storage: Vec<Vec<agility::TextureCopyRegion>> =
                Vec::with_capacity(copies.len());
            let mut descs = Vec::with_capacity(copies.len());
            for copy in copies {
                let regions = copy
                    .regions
                    .iter()
                    .map(|region| {
                        let source_box = match region.source_box {
                            Some(source_box) => {
                                let boxed = Box::new(box_to_windows(source_box));
                                let pointer = std::ptr::from_ref(&*boxed);
                                boxes.push(boxed);
                                pointer
                            }
                            None => std::ptr::null(),
                        };
                        agility::TextureCopyRegion {
                            destination_x: region.destination_x,
                            destination_y: region.destination_y,
                            destination_z: region.destination_z,
                            source_box,
                        }
                    })
                    .collect::<Vec<_>>();
                region_storage.push(regions);
                let regions = region_storage.last().expect("region storage holds copy");
                let (num_regions, copy_regions) = if regions.is_empty() {
                    (0, std::ptr::null())
                } else {
                    (regions.len() as u32, regions.as_ptr())
                };
                let (kind, data) = match &copy.desc {
                    md::TextureCopyDesc::TextureToTexture {
                        destination,
                        destination_subresource,
                        source,
                        source_subresource,
                    } => (
                        0,
                        agility::TextureCopyData {
                            texture_to_texture: agility::TextureTextureCopyDesc {
                                destination: state.resource_raw(*destination)?,
                                destination_subresource: *destination_subresource,
                                source: state.resource_raw(*source)?,
                                source_subresource: *source_subresource,
                            },
                        },
                    ),
                    md::TextureCopyDesc::BufferToTexture {
                        buffer,
                        texture,
                        subresource,
                        offset,
                        footprint,
                    } => (
                        1,
                        agility::TextureCopyData {
                            buffer_texture: agility::BufferTextureCopyDesc {
                                buffer: state.resource_raw(*buffer)?,
                                texture: state.resource_raw(*texture)?,
                                subresource: *subresource,
                                placed_footprint: placed_footprint_to_windows(*offset, footprint),
                            },
                        },
                    ),
                    md::TextureCopyDesc::TextureToBuffer {
                        buffer,
                        texture,
                        subresource,
                        offset,
                        footprint,
                    } => (
                        2,
                        agility::TextureCopyData {
                            buffer_texture: agility::BufferTextureCopyDesc {
                                buffer: state.resource_raw(*buffer)?,
                                texture: state.resource_raw(*texture)?,
                                subresource: *subresource,
                                placed_footprint: placed_footprint_to_windows(*offset, footprint),
                            },
                        },
                    ),
                };
                descs.push(agility::TextureCopyDesc {
                    kind,
                    num_regions,
                    copy_regions,
                    data,
                });
            }
            let pointer = if descs.is_empty() {
                std::ptr::null()
            } else {
                descs.as_ptr()
            };
            unsafe { agility::copy_texture_regions(raw, descs.len() as u32, pointer) };
            drop(boxes);
            for copy in copies {
                let destination = match &copy.desc {
                    md::TextureCopyDesc::TextureToTexture { destination, .. } => *destination,
                    md::TextureCopyDesc::BufferToTexture { texture, .. } => *texture,
                    md::TextureCopyDesc::TextureToBuffer { buffer, .. } => *buffer,
                };
                mark_resource_state(state, destination, D3D12_RESOURCE_STATE_COPY_DEST.0 as u32)?;
            }
        }
        md::Command::CopyResources { pairs } => {
            let raw = list_raw_with_interface(
                list,
                &agility::IID_GRAPHICS_COMMAND_LIST12,
                "ID3D12GraphicsCommandList12 for async commands",
            )?;
            let mut destinations = Vec::with_capacity(pairs.len());
            let mut sources = Vec::with_capacity(pairs.len());
            for pair in pairs {
                destinations.push(state.resource_raw(pair.destination)?);
                sources.push(state.resource_raw(pair.source)?);
            }
            unsafe {
                agility::copy_resources(
                    raw,
                    pairs.len() as u32,
                    slice_pointer(&destinations),
                    slice_pointer(&sources),
                )
            };
            for pair in pairs {
                mark_resource_state(
                    state,
                    pair.destination,
                    D3D12_RESOURCE_STATE_COPY_DEST.0 as u32,
                )?;
            }
        }
        md::Command::CopyTilesAsync {
            resource,
            start,
            region_size,
            buffer,
            buffer_offset,
            flags,
        } => {
            let raw = list_raw_with_interface(
                list,
                &agility::IID_GRAPHICS_COMMAND_LIST12,
                "ID3D12GraphicsCommandList12 for async commands",
            )?;
            let resource_raw = state.resource_raw(*resource)?;
            let buffer_raw = state.resource_raw(*buffer)?;
            let coordinate = windows_tile_coordinate(*start);
            let region = windows_tile_region(*region_size);
            unsafe {
                agility::copy_tiles_async(
                    raw,
                    resource_raw,
                    &coordinate,
                    &region,
                    buffer_raw,
                    *buffer_offset,
                    *flags as i32,
                )
            };
        }
        md::Command::ResolveSubresourceRegionAsync {
            destination,
            destination_subresource,
            destination_x,
            destination_y,
            source,
            source_subresource,
            source_rect,
            format,
            resolve_mode,
        } => {
            let raw = list_raw_with_interface(
                list,
                &agility::IID_GRAPHICS_COMMAND_LIST12,
                "ID3D12GraphicsCommandList12 for async commands",
            )?;
            let destination_raw = state.resource_raw(*destination)?;
            let source_raw = state.resource_raw(*source)?;
            let rect = source_rect.map(|rect| RECT {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            });
            let rect_pointer = rect.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
            unsafe {
                agility::resolve_subresource_region_async(
                    raw,
                    destination_raw,
                    *destination_subresource,
                    *destination_x,
                    *destination_y,
                    source_raw,
                    *source_subresource,
                    rect_pointer,
                    *format as i32,
                    *resolve_mode as i32,
                )
            };
        }
        md::Command::ResolveQueryDataAsync {
            heap,
            query_type,
            start_index,
            query_count,
            destination,
            destination_offset,
        } => {
            let raw = list_raw_with_interface(
                list,
                &agility::IID_GRAPHICS_COMMAND_LIST12,
                "ID3D12GraphicsCommandList12 for async commands",
            )?;
            let heap_object = state
                .query_heaps
                .get(heap)
                .ok_or(Error::MissingQueryHeap { heap: heap.raw() })?
                .clone();
            let destination_raw = state.resource_raw(*destination)?;
            let runs = performed_query_runs(
                state.performed_queries.get(heap),
                *start_index,
                *query_count,
                *query_type,
            );
            for (run_start, run_count, run_offset) in runs {
                unsafe {
                    agility::resolve_query_data_async(
                        raw,
                        Interface::as_raw(&heap_object),
                        *query_type as i32,
                        run_start,
                        run_count,
                        destination_raw,
                        destination_offset.saturating_add(run_offset),
                    );
                }
            }
            mark_resource_state(state, *destination, D3D12_RESOURCE_STATE_COPY_DEST.0 as u32)?;
        }
        md::Command::ClearBoundDepthStencilView {
            flags,
            depth,
            stencil,
            regions,
        } => {
            let raw = list_raw_with_interface(
                list,
                &agility::IID_GRAPHICS_COMMAND_LIST12,
                "ID3D12GraphicsCommandList12 for async commands",
            )?;
            let boxes = regions
                .iter()
                .map(|region| box_to_windows(*region))
                .collect::<Vec<_>>();
            let (count, pointer) = if boxes.is_empty() {
                (0, std::ptr::null())
            } else {
                (boxes.len() as u32, boxes.as_ptr())
            };
            unsafe {
                agility::clear_bound_depth_stencil_view(
                    raw,
                    *flags as i32,
                    *depth,
                    *stencil,
                    pointer,
                    count,
                )
            };
        }
        md::Command::ClearBoundRenderTargetViews { targets } => {
            let raw = list_raw_with_interface(
                list,
                &agility::IID_GRAPHICS_COMMAND_LIST12,
                "ID3D12GraphicsCommandList12 for async commands",
            )?;
            let slot_count = targets
                .iter()
                .map(|target| target.slot as usize + 1)
                .max()
                .unwrap_or(0);
            let mut clear_values = vec![agility::ClearData::default(); slot_count];
            let mut mask = 0u32;
            for target in targets {
                clear_values[target.slot as usize] =
                    agility::clear_data_from_model(target.clear_value);
                mask |= 1u32 << target.slot;
            }
            let any_regions = targets.iter().any(|target| target.regions.is_some());
            let mut num_regions = vec![0u32; slot_count];
            let mut region_pointers: Vec<*const D3D12_BOX> = vec![std::ptr::null(); slot_count];
            let mut box_storage: Vec<Box<[D3D12_BOX]>> = Vec::with_capacity(slot_count);
            for target in targets {
                if let Some(regions) = &target.regions {
                    let boxes = regions
                        .iter()
                        .map(|region| box_to_windows(*region))
                        .collect::<Vec<_>>()
                        .into_boxed_slice();
                    box_storage.push(boxes);
                    let boxes = box_storage.last().expect("box storage holds regions");
                    num_regions[target.slot as usize] = boxes.len() as u32;
                    region_pointers[target.slot as usize] = boxes.as_ptr();
                }
            }
            let clear_pointer = if clear_values.is_empty() {
                std::ptr::null()
            } else {
                clear_values.as_ptr()
            };
            let (num_pointer, regions_pointer) = if any_regions {
                (num_regions.as_ptr(), region_pointers.as_ptr())
            } else {
                (std::ptr::null(), std::ptr::null())
            };
            unsafe {
                agility::clear_bound_render_target_views(
                    raw,
                    mask,
                    clear_pointer,
                    num_pointer,
                    regions_pointer,
                )
            };
        }
        md::Command::ClearTextureSubresources { clears } => {
            let raw = list_raw_with_interface(
                list,
                &agility::IID_GRAPHICS_COMMAND_LIST12,
                "ID3D12GraphicsCommandList12 for async commands",
            )?;
            let mut boxes: Vec<Box<D3D12_BOX>> = Vec::new();
            let mut descs = Vec::with_capacity(clears.len());
            for clear in clears {
                let region = match clear.region {
                    Some(region) => {
                        let boxed = Box::new(box_to_windows(region));
                        let pointer = std::ptr::from_ref(&*boxed);
                        boxes.push(boxed);
                        pointer
                    }
                    None => std::ptr::null(),
                };
                descs.push(agility::ClearTextureDesc {
                    texture: state.resource_raw(clear.texture)?,
                    subresource_index: clear.subresource_index,
                    clear_value: agility::clear_data_from_model(clear.clear_value),
                    format: clear.format,
                    region,
                });
            }
            let pointer = if descs.is_empty() {
                std::ptr::null()
            } else {
                descs.as_ptr()
            };
            unsafe { agility::clear_texture_subresources(raw, descs.len() as u32, pointer) };
            drop(boxes);
            for clear in clears {
                mark_resource_state(
                    state,
                    clear.texture,
                    D3D12_RESOURCE_STATE_COPY_DEST.0 as u32,
                )?;
            }
        }
        md::Command::VideoDecodeFrame { .. }
        | md::Command::VideoProcessFrames { .. }
        | md::Command::VideoEstimateMotion { .. }
        | md::Command::VideoResolveMotionVectorHeap { .. }
        | md::Command::VideoEncodeFrame { .. }
        | md::Command::VideoEncodeFrame1 { .. }
        | md::Command::VideoResolveEncoderOutputMetadata { .. }
        | md::Command::VideoResolveEncoderOutputMetadata1 { .. }
        | md::Command::VideoResolveEncoderInputParamLayout { .. }
        | md::Command::VideoInitializeExtensionCommand { .. }
        | md::Command::VideoExecuteExtensionCommand { .. }
        | md::Command::VideoSetProtectedSession { .. } => {
            return Err(Error::Windows(
                "Direct3D 12 replay encountered a video command on a graphics command list"
                    .to_owned(),
            ));
        }
        md::Command::LinearAlgebraMatrixConversion { conversions } => {
            let raw = list_raw_with_interface(
                list,
                &agility::IID_GRAPHICS_COMMAND_LIST13,
                "ID3D12GraphicsCommandList13 for linear algebra matrix conversion",
            )?;
            let mut descs = Vec::with_capacity(conversions.len());
            for conversion in conversions {
                descs.push(agility::LinearAlgebraMatrixConversionInfo {
                    dest_info: agility::LinearAlgebraMatrixConversionDestInfo {
                        dest_size: conversion.dest_size,
                        dest_layout: conversion.dest_layout,
                        dest_stride: conversion.dest_stride,
                        num_rows: conversion.num_rows,
                        num_columns: conversion.num_columns,
                        dest_data_type: conversion.dest_data_type,
                    },
                    src_info: agility::LinearAlgebraMatrixConversionSrcInfo {
                        src_size: conversion.source_size,
                        src_data_type: conversion.source_data_type,
                        src_layout: conversion.source_layout,
                        src_stride: conversion.source_stride,
                    },
                    data: agility::LinearAlgebraMatrixConversionData {
                        dest_va: state.buffer_address(conversion.destination)?,
                        src_va: state.buffer_address(conversion.source)?,
                    },
                });
            }
            let pointer = if descs.is_empty() {
                std::ptr::null()
            } else {
                descs.as_ptr()
            };
            unsafe {
                agility::command_list13_convert_linear_algebra_matrix(
                    raw,
                    pointer,
                    descs.len() as u32,
                )
            };
        }
        md::Command::FillBuffers { fills } => {
            let raw = list_raw_with_interface(
                list,
                &agility::IID_GRAPHICS_COMMAND_LIST12,
                "ID3D12GraphicsCommandList12 for async commands",
            )?;
            let mut descs = Vec::with_capacity(fills.len());
            for fill in fills {
                descs.push(agility::FillBufferDesc {
                    buffer: state.resource_raw(fill.buffer)?,
                    offset: fill.offset,
                    fill_value: agility::clear_data_from_model(fill.fill_value),
                    format: fill.format,
                    raw_pattern_size_in_bytes: fill.raw_pattern_size_in_bytes,
                    repeat_count: fill.repeat_count,
                });
            }
            let pointer = if descs.is_empty() {
                std::ptr::null()
            } else {
                descs.as_ptr()
            };
            unsafe { agility::fill_buffers(raw, descs.len() as u32, pointer) };
            for fill in fills {
                mark_resource_state(state, fill.buffer, D3D12_RESOURCE_STATE_COPY_DEST.0 as u32)?;
            }
        }
    }
    Ok(())
}

fn validate_node_cpu(node: &md::NodeCpuInput) -> Result<(), Error> {
    let needed = u64::from(node.num_records)
        .checked_mul(node.record_stride)
        .ok_or_else(|| Error::Windows("dispatch graph record byte count overflow".to_owned()))?;
    if node.records.len() as u64 != needed {
        return Err(Error::Windows(format!(
            "dispatch graph CPU records have {} bytes, expected {needed}",
            node.records.len()
        )));
    }
    Ok(())
}

fn replay_range(
    state: &ReplayState,
    range: Option<md::BufferRange>,
) -> Result<D3D12_GPU_VIRTUAL_ADDRESS_RANGE, Error> {
    match range {
        Some(range) => Ok(D3D12_GPU_VIRTUAL_ADDRESS_RANGE {
            StartAddress: state.buffer_address(range.address)?,
            SizeInBytes: range.size,
        }),
        None => Ok(D3D12_GPU_VIRTUAL_ADDRESS_RANGE::default()),
    }
}

fn replay_range_stride(
    state: &ReplayState,
    range: Option<md::BufferRangeStride>,
) -> Result<D3D12_GPU_VIRTUAL_ADDRESS_RANGE_AND_STRIDE, Error> {
    match range {
        Some(range) => Ok(D3D12_GPU_VIRTUAL_ADDRESS_RANGE_AND_STRIDE {
            StartAddress: state.buffer_address(range.address)?,
            SizeInBytes: range.size,
            StrideInBytes: range.stride,
        }),
        None => Ok(D3D12_GPU_VIRTUAL_ADDRESS_RANGE_AND_STRIDE::default()),
    }
}

fn alloc_boxed<T: 'static>(storage: &mut Vec<Box<dyn Any>>, value: T) -> *const T {
    let boxed = Box::new(value);
    let pointer = std::ptr::from_ref(boxed.as_ref());
    storage.push(boxed);
    pointer
}

fn raw_cluster_limits(limits: &md::RtAsClusterLimits) -> agility::RtAsClusterLimits {
    agility::RtAsClusterLimits {
        max_arg_count: limits.max_arg_count,
        max_geometry_index_value: limits.max_geometry_index_value,
        max_unique_geometry_index_and_flags_count_per_cluster: limits
            .max_unique_geometry_index_and_flags_count_per_cluster,
        max_triangle_count_per_cluster: limits.max_triangle_count_per_cluster,
        max_unique_vertex_index_count_per_cluster: limits.max_unique_vertex_index_count_per_cluster,
        max_total_triangle_count: limits.max_total_triangle_count,
        max_sum_of_unique_vertex_index_counts: limits.max_sum_of_unique_vertex_index_counts,
        max_opacity_micromap_indices_per_cluster: limits.max_opacity_micromap_indices_per_cluster,
    }
}

struct ReplayRtAsOperations {
    descriptions: Vec<agility::RtAsOperationDesc>,
    _storage: Vec<Box<dyn Any>>,
}

fn replay_rtas_operations(
    state: &ReplayState,
    operations: &[md::RtAsOperationDesc],
) -> Result<ReplayRtAsOperations, Error> {
    let mut storage: Vec<Box<dyn Any>> = Vec::new();
    let mut converted = Vec::with_capacity(operations.len());
    let optional_address = |address: Option<md::BufferAddress>| -> Result<u64, Error> {
        match address {
            Some(address) => state.buffer_address(address),
            None => Ok(0),
        }
    };
    let optional_stride =
        |value: Option<md::BufferStride>| -> Result<agility::GpuVirtualAddressAndStride, Error> {
            match value {
                Some(value) => Ok(agility::GpuVirtualAddressAndStride {
                    start_address: state.buffer_address(value.address)?,
                    stride_in_bytes: value.stride,
                }),
                None => Ok(agility::GpuVirtualAddressAndStride::default()),
            }
        };
    for operation in operations {
        let inputs = match &operation.inputs {
            md::RtAsOperationInputs::MoveClusterObjects {
                flags,
                max_arg_count,
                mode,
                move_type,
                max_bytes_moved,
            } => {
                let pointer = alloc_boxed(
                    &mut storage,
                    agility::RtAsClusterMovesDesc {
                        flags: *flags as i32,
                        max_arg_count: *max_arg_count,
                        mode: *mode as i32,
                        move_type: *move_type as i32,
                        max_bytes_moved: *max_bytes_moved,
                    },
                );
                agility::RtAsOperationInputs {
                    kind: 0,
                    data: agility::RtAsOperationInputsData {
                        cluster_moves_desc: pointer,
                    },
                }
            }
            md::RtAsOperationInputs::BuildBlasFromClas {
                flags,
                max_arg_count,
                mode,
                max_total_clas_count,
                max_clas_count_per_arg,
            } => {
                let pointer = alloc_boxed(
                    &mut storage,
                    agility::RtAsClasInputsDesc {
                        flags: *flags as i32,
                        max_arg_count: *max_arg_count,
                        mode: *mode as i32,
                        max_total_clas_count: *max_total_clas_count,
                        max_clas_count_per_arg: *max_clas_count_per_arg,
                    },
                );
                agility::RtAsOperationInputs {
                    kind: 1,
                    data: agility::RtAsOperationInputsData { clas_desc: pointer },
                }
            }
            md::RtAsOperationInputs::BuildClasFromTriangles {
                cluster_limits,
                flags,
                mode,
                vertex_format,
                index_format,
                geometry_index_and_flags_index_format,
                opacity_micromap_index_format,
                position_parameter,
            } => {
                let pointer = alloc_boxed(
                    &mut storage,
                    agility::RtAsClusterTrianglesInputsDesc {
                        cluster_limits: raw_cluster_limits(cluster_limits),
                        flags: *flags as i32,
                        mode: *mode as i32,
                        vertex_format: *vertex_format as i32,
                        index_format: *index_format as i32,
                        geometry_index_and_flags_index_format:
                            *geometry_index_and_flags_index_format as i32,
                        opacity_micromap_index_format: *opacity_micromap_index_format as i32,
                        position_parameter: *position_parameter,
                    },
                );
                agility::RtAsOperationInputs {
                    kind: 2,
                    data: agility::RtAsOperationInputsData {
                        cluster_triangles_desc: pointer,
                    },
                }
            }
            md::RtAsOperationInputs::BuildClusterTemplatesFromTriangles {
                cluster_limits,
                flags,
                mode,
                vertex_hint_format,
                vertex_instantiation_format,
                index_format,
                geometry_index_and_flags_index_format,
                opacity_micromap_index_format,
            } => {
                let pointer = alloc_boxed(
                    &mut storage,
                    agility::RtAsClusterTemplateTrianglesInputsDesc {
                        cluster_limits: raw_cluster_limits(cluster_limits),
                        flags: *flags as i32,
                        mode: *mode as i32,
                        vertex_hint_format: *vertex_hint_format as i32,
                        vertex_instantiation_format: *vertex_instantiation_format as i32,
                        index_format: *index_format as i32,
                        geometry_index_and_flags_index_format:
                            *geometry_index_and_flags_index_format as i32,
                        opacity_micromap_index_format: *opacity_micromap_index_format as i32,
                    },
                );
                agility::RtAsOperationInputs {
                    kind: 3,
                    data: agility::RtAsOperationInputsData {
                        cluster_template_triangles_desc: pointer,
                    },
                }
            }
            md::RtAsOperationInputs::InstantiateClusterTemplates {
                cluster_limits,
                flags,
                mode,
                vertex_source_format,
            } => {
                let pointer = alloc_boxed(
                    &mut storage,
                    agility::RtAsInstantiateClusterTemplateInputsDesc {
                        cluster_limits: raw_cluster_limits(cluster_limits),
                        flags: *flags as i32,
                        mode: *mode as i32,
                        vertex_source_format: *vertex_source_format as i32,
                    },
                );
                agility::RtAsOperationInputs {
                    kind: 4,
                    data: agility::RtAsOperationInputsData {
                        instantiate_cluster_template_desc: pointer,
                    },
                }
            }
            md::RtAsOperationInputs::PartitionedTlas {
                flags,
                instance_count,
                max_instance_per_partition_count,
                partition_count,
                max_instance_in_global_partition_count,
            } => {
                let pointer = alloc_boxed(
                    &mut storage,
                    agility::RtAsPartitionedTlasInputsDesc {
                        flags: *flags as i32,
                        instance_count: *instance_count,
                        max_instance_per_partition_count: *max_instance_per_partition_count,
                        partition_count: *partition_count,
                        max_instance_in_global_partition_count:
                            *max_instance_in_global_partition_count,
                    },
                );
                agility::RtAsOperationInputs {
                    kind: 8,
                    data: agility::RtAsOperationInputsData {
                        partitioned_tlas_inputs_desc: pointer,
                    },
                }
            }
        };
        let data = match &operation.data {
            md::RtAsOperationData::Batched(data) => {
                let pointer = alloc_boxed(
                    &mut storage,
                    agility::RtAsBatchedOperationData {
                        address_resolution_flags: data.address_resolution_flags as i32,
                        batch_result_data: optional_address(data.batch_result_data)?,
                        batch_scratch_data: optional_address(data.batch_scratch_data)?,
                        result_address_array: optional_stride(data.result_address_array)?,
                        result_size_array: optional_stride(data.result_size_array)?,
                        indirect_argument_array: optional_stride(data.indirect_argument_array)?,
                        indirect_argument_array_size: optional_address(
                            data.indirect_argument_array_size,
                        )?,
                        tools_info: optional_address(data.tools_info)?,
                    },
                );
                agility::RtAsOperationDataUnion {
                    batched_operation_data: pointer,
                }
            }
            md::RtAsOperationData::PartitionedTlas(data) => {
                let pointer = alloc_boxed(
                    &mut storage,
                    agility::RtAsPartitionedTlasOperationData {
                        source_acceleration_structure_data: optional_address(data.source)?,
                        dest_acceleration_structure_data: optional_address(data.destination)?,
                        scratch_acceleration_structure_data: optional_address(data.scratch)?,
                        indirect_partitioned_tlas_op_count: optional_address(
                            data.indirect_operation_count,
                        )?,
                        indirect_partitioned_tlas_ops: optional_address(data.indirect_operations)?,
                    },
                );
                agility::RtAsOperationDataUnion {
                    partitioned_tlas_operation_data: pointer,
                }
            }
        };
        converted.push(agility::RtAsOperationDesc { inputs, data });
    }
    Ok(ReplayRtAsOperations {
        descriptions: converted,
        _storage: storage,
    })
}

struct ReplayOmmArray {
    _histogram: Vec<agility::RaytracingOpacityMicromapHistogramEntry>,
    _desc: Box<agility::RaytracingOpacityMicromapArrayDesc>,
}

struct ReplayGeometries {
    descs: Vec<agility::RaytracingGeometryDesc>,
    triangles: Vec<D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC>,
    linkages: Vec<agility::RaytracingGeometryOmmLinkageDesc>,
}

fn replay_triangles(
    state: &ReplayState,
    triangles: &md::TrianglesGeometry,
) -> Result<D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC, Error> {
    let transform = match triangles.transform {
        Some(address) => state.buffer_address(address)?,
        None => 0,
    };
    let index_buffer = match triangles.index_buffer {
        Some(address) => state.buffer_address(address)?,
        None => 0,
    };
    let vertex_buffer = match triangles.vertex_buffer {
        Some(buffer) => D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
            StartAddress: state.buffer_address(buffer.address)?,
            StrideInBytes: buffer.stride,
        },
        None => D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE::default(),
    };
    Ok(D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
        Transform3x4: transform,
        IndexFormat: DXGI_FORMAT(triangles.index_format as i32),
        VertexFormat: DXGI_FORMAT(triangles.vertex_format as i32),
        IndexCount: triangles.index_count,
        VertexCount: triangles.vertex_count,
        IndexBuffer: index_buffer,
        VertexBuffer: vertex_buffer,
    })
}

impl ReplayGeometries {
    fn new(capacity: usize) -> Self {
        Self {
            descs: Vec::with_capacity(capacity),
            triangles: Vec::with_capacity(capacity),
            linkages: Vec::with_capacity(capacity),
        }
    }

    fn push(
        &mut self,
        state: &ReplayState,
        geometry: &md::AccelerationStructureGeometry,
    ) -> Result<(), Error> {
        let desc = match geometry {
            md::AccelerationStructureGeometry::Triangles { flags, triangles } => {
                agility::RaytracingGeometryDesc {
                    ty: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
                    flags: D3D12_RAYTRACING_GEOMETRY_FLAGS(*flags as i32),
                    anonymous: agility::RaytracingGeometryDesc0 {
                        triangles: replay_triangles(state, triangles)?,
                    },
                }
            }
            md::AccelerationStructureGeometry::Aabbs { flags, aabbs } => {
                let buffer = match aabbs.aabbs {
                    Some(buffer) => D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                        StartAddress: state.buffer_address(buffer.address)?,
                        StrideInBytes: buffer.stride,
                    },
                    None => D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE::default(),
                };
                agility::RaytracingGeometryDesc {
                    ty: D3D12_RAYTRACING_GEOMETRY_TYPE_PROCEDURAL_PRIMITIVE_AABBS,
                    flags: D3D12_RAYTRACING_GEOMETRY_FLAGS(*flags as i32),
                    anonymous: agility::RaytracingGeometryDesc0 {
                        aabbs: D3D12_RAYTRACING_GEOMETRY_AABBS_DESC {
                            AABBCount: aabbs.count,
                            AABBs: buffer,
                        },
                    },
                }
            }
            md::AccelerationStructureGeometry::OmmTriangles {
                flags,
                triangles,
                linkage,
            } => {
                self.triangles.push(replay_triangles(state, triangles)?);
                let p_triangles = self
                    .triangles
                    .last()
                    .expect("replay triangle descriptor was just pushed")
                    as *const D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC;
                let index_buffer = match linkage.index_buffer {
                    Some(buffer) => D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                        StartAddress: state.buffer_address(buffer.address)?,
                        StrideInBytes: buffer.stride,
                    },
                    None => D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE::default(),
                };
                let array = match linkage.array {
                    Some(address) => state.buffer_address(address)?,
                    None => 0,
                };
                self.linkages
                    .push(agility::RaytracingGeometryOmmLinkageDesc {
                        opacity_micromap_index_buffer: index_buffer,
                        opacity_micromap_index_format: DXGI_FORMAT(linkage.index_format as i32),
                        opacity_micromap_base_location: linkage.base_location,
                        opacity_micromap_array: array,
                    });
                let p_omm_linkage = self
                    .linkages
                    .last()
                    .expect("replay OMM linkage was just pushed")
                    as *const agility::RaytracingGeometryOmmLinkageDesc;
                agility::RaytracingGeometryDesc {
                    ty: D3D12_RAYTRACING_GEOMETRY_TYPE(
                        agility::RAYTRACING_GEOMETRY_TYPE_OMM_TRIANGLES,
                    ),
                    flags: D3D12_RAYTRACING_GEOMETRY_FLAGS(*flags as i32),
                    anonymous: agility::RaytracingGeometryDesc0 {
                        omm_triangles: agility::RaytracingGeometryOmmTrianglesDesc {
                            p_triangles,
                            p_omm_linkage,
                        },
                    },
                }
            }
        };
        self.descs.push(desc);
        Ok(())
    }
}

fn query_result_ranges(frame_entry: &Frame) -> BTreeMap<ObjectId, Vec<(usize, usize)>> {
    let mut ranges: BTreeMap<ObjectId, Vec<(usize, usize)>> = BTreeMap::new();
    for command in frame_entry.commands() {
        let (query_type, query_count, destination, destination_offset) = match command {
            md::Command::ResolveQueryData {
                query_type,
                query_count,
                destination,
                destination_offset,
                ..
            }
            | md::Command::ResolveQueryDataAsync {
                query_type,
                query_count,
                destination,
                destination_offset,
                ..
            } => (*query_type, *query_count, *destination, *destination_offset),
            _ => continue,
        };
        if query_count == 0 {
            continue;
        }
        let Some(length) =
            (md::query::counters(query_type) as u64 * 8).checked_mul(u64::from(query_count))
        else {
            continue;
        };
        let start = usize::try_from(destination_offset).unwrap_or(usize::MAX);
        let Some(end) = usize::try_from(destination_offset.saturating_add(length)).ok() else {
            continue;
        };
        if end <= start {
            continue;
        }
        ranges.entry(destination).or_default().push((start, end));
    }
    for spans in ranges.values_mut() {
        spans.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::with_capacity(spans.len());
        for (start, end) in spans.drain(..) {
            if let Some(last) = merged.last_mut()
                && start <= last.1
            {
                last.1 = last.1.max(end);
                continue;
            }
            merged.push((start, end));
        }
        *spans = merged;
    }
    ranges
}

#[derive(Default)]
struct Compared {
    differing: u64,
    compared: u64,
    max_difference: u8,
    first_difference: Option<u64>,
    excluded_bytes: u64,
    excluded_spans: usize,
}

fn compare_segment(
    expected: &[u8],
    actual: &[u8],
    start: usize,
    end: usize,
    result: &mut Compared,
) {
    result.compared += (end - start) as u64;
    for index in start..end {
        let left = expected[index];
        let right = actual[index];
        if left != right {
            result.differing += 1;
            result.max_difference = result.max_difference.max(left.abs_diff(right));
            if result.first_difference.is_none() {
                result.first_difference = Some(index as u64);
            }
        }
    }
}

fn compare_excluding_details(
    actual: &[u8],
    expected: &[u8],
    excluded: &[(usize, usize)],
) -> Compared {
    let common = actual.len().min(expected.len());
    let mut result = Compared::default();
    let mut cursor = 0usize;
    for &(start, end) in excluded {
        let start = start.min(common);
        let end = end.min(common);
        if start > cursor {
            compare_segment(expected, actual, cursor, start, &mut result);
        }
        let segment = start.max(cursor);
        if end > segment {
            result.excluded_bytes += (end - segment) as u64;
            result.excluded_spans += 1;
        }
        cursor = cursor.max(end);
    }
    if cursor < common {
        compare_segment(expected, actual, cursor, common, &mut result);
    }
    if actual.len() < expected.len() {
        let missing = (expected.len() - actual.len()) as u64;
        result.compared += missing;
        result.differing += missing;
        if result.first_difference.is_none() {
            result.first_difference = Some(actual.len() as u64);
        }
    } else if actual.len() > expected.len() {
        let extra = (actual.len() - expected.len()) as u64;
        result.differing += extra;
        if result.first_difference.is_none() {
            result.first_difference = Some(expected.len() as u64);
        }
    }
    result
}

fn run_commands(
    state: &mut ReplayState,
    capture: &Capture,
    frame: u32,
    frame_entry: &Frame,
) -> Result<(), Error> {
    run_commands_until(state, capture, frame, frame_entry, None, None)
}

fn create_variant_state_object(
    state: &ReplayState,
    capture: &Capture,
    state_object: ObjectId,
    desc: &md::StateObjectDesc,
) -> Result<ID3D12StateObject, Error> {
    let model = capture
        .state_objects
        .get(&state_object)
        .ok_or(Error::MissingStateObject {
            state_object: state_object.raw(),
        })?;
    let built = {
        let mut resolve_root = |root: ObjectId| -> *mut c_void {
            state
                .roots
                .get(&root)
                .map_or(std::ptr::null_mut(), Interface::as_raw)
        };
        let mut resolve_collection = |collection: ObjectId| -> *mut c_void {
            state
                .state_objects
                .get(&collection)
                .map_or(std::ptr::null_mut(), Interface::as_raw)
        };
        let mut resolve_session = |session: ObjectId| -> *mut c_void {
            state
                .shader_cache_sessions
                .get(&session)
                .map_or(std::ptr::null_mut(), Interface::as_raw)
        };
        state_object::BuiltStateObject::build(
            desc,
            &mut resolve_root,
            &mut resolve_collection,
            &mut resolve_session,
        )
        .map_err(Error::Windows)?
    };
    let raw_device = Interface::as_raw(&state.device);
    let mut raw: *mut c_void = std::ptr::null_mut();
    let result = if let Some(base) = model.base {
        let base_raw = Interface::as_raw(state.state_object(base)?);
        let vtable = unsafe { &**(raw_device as *const *const ID3D12Device7_Vtbl) };
        unsafe {
            (vtable.AddToStateObject)(
                raw_device,
                built.desc(),
                base_raw,
                &ID3D12StateObject::IID,
                &mut raw,
            )
        }
    } else {
        let vtable = unsafe { &**(raw_device as *const *const ID3D12Device5_Vtbl) };
        unsafe {
            (vtable.CreateStateObject)(raw_device, built.desc(), &ID3D12StateObject::IID, &mut raw)
        }
    };
    if result.0 < 0 || raw.is_null() {
        return Err(Error::Windows(format!(
            "CreateStateObject for variant of state object {} failed: 0x{:08x}",
            state_object.raw(),
            result.0
        )));
    }
    Ok(unsafe { ID3D12StateObject::from_raw(raw) })
}

fn create_variant_graphics_pipeline(
    state: &mut ReplayState,
    capture: &Capture,
    pipeline: ObjectId,
    kind: ReplayVariantKind,
) -> Result<Option<ID3D12PipelineState>, Error> {
    let Some(desc) = capture.pipelines.get(&pipeline) else {
        return Err(Error::MissingPipeline {
            pipeline: pipeline.raw(),
        });
    };
    let Some(variant) = desc.with_graphics_variant(kind) else {
        return Ok(None);
    };
    apply_default_psdb(
        state,
        capture.psdb_bindings.get(&pipeline).copied().flatten(),
    )?;
    let ps = match &variant {
        md::PipelineDesc::Graphics(_) => {
            let root_raw = variant
                .root_signature()
                .map_or(std::ptr::null_mut(), |root| {
                    state
                        .roots
                        .get(&root)
                        .map_or(std::ptr::null_mut(), Interface::as_raw)
                });
            let built = pipeline::BuiltGraphicsPipeline::build(&variant, root_raw)
                .map_err(Error::Windows)?;
            unsafe { state.device.CreateGraphicsPipelineState(&built.desc) }
                .map_err(windows_error("CreateGraphicsPipelineState"))?
        }
        md::PipelineDesc::Stream(_) => create_stream_pipeline_from_description(state, &variant)?,
        md::PipelineDesc::Compute(_) => return Ok(None),
    };
    Ok(Some(ps))
}

fn captured_program_location(
    capture: &Capture,
    identifier: &md::ProgramIdentifier,
) -> Option<(ObjectId, String)> {
    let mut bytes = Vec::with_capacity(32);
    for word in identifier.opaque_data {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    capture
        .state_object_identifiers
        .iter()
        .find_map(|((object, kind, name), data)| {
            (*kind == md::IdentifierKind::Program && data.as_slice() == bytes.as_slice())
                .then(|| (*object, name.clone()))
        })
}

fn native_program_identifier(bytes: &[u8; 32]) -> D3D12_PROGRAM_IDENTIFIER {
    let mut opaque_data = [0u64; 4];
    for (index, word) in opaque_data.iter_mut().enumerate() {
        *word = u64::from_le_bytes(
            bytes[index * 8..(index + 1) * 8]
                .try_into()
                .expect("program identifier word"),
        );
    }
    D3D12_PROGRAM_IDENTIFIER {
        OpaqueData: opaque_data,
    }
}

fn apply_generic_program(
    list: &ID3D12GraphicsCommandList,
    identifier: D3D12_PROGRAM_IDENTIFIER,
) -> Result<(), Error> {
    let list10: ID3D12GraphicsCommandList10 = list.cast().map_err(|error| {
        Error::Windows(format!("ID3D12GraphicsCommandList10 unavailable: {error}"))
    })?;
    let native = D3D12_SET_PROGRAM_DESC {
        Type: D3D12_PROGRAM_TYPE_GENERIC_PIPELINE,
        Anonymous: D3D12_SET_PROGRAM_DESC_0 {
            GenericPipeline: D3D12_SET_GENERIC_PIPELINE_DESC {
                ProgramIdentifier: identifier,
            },
        },
    };
    unsafe { list10.SetProgram(&native) };
    Ok(())
}

fn apply_history_variant(
    state: &mut ReplayState,
    capture: &Capture,
    list: &ID3D12GraphicsCommandList,
    kind: ReplayVariantKind,
    command: &md::Command,
) -> Result<bool, Error> {
    if !matches!(
        command,
        md::Command::DrawInstanced { .. }
            | md::Command::DrawIndexedInstanced { .. }
            | md::Command::DispatchMesh { .. }
    ) {
        return Ok(false);
    }
    if let Some(pipeline) = state.graphics.pipeline {
        let Some(variant) = create_variant_graphics_pipeline(state, capture, pipeline, kind)?
        else {
            return Ok(false);
        };
        unsafe { list.SetPipelineState(&variant) };
        state.keep_alive.push(Box::new(variant));
        return Ok(true);
    }
    let Some(md::SetProgram::GenericPipeline { program_identifier }) =
        state.graphics.program.clone()
    else {
        return Ok(false);
    };
    let Some((state_object, program_name)) =
        captured_program_location(capture, &program_identifier)
    else {
        return Ok(false);
    };
    let Some(model) = capture.state_objects.get(&state_object) else {
        return Ok(false);
    };
    let Some(desc) = model.desc.with_graphics_variant(kind) else {
        return Ok(false);
    };
    let variant = create_variant_state_object(state, capture, state_object, &desc)?;
    let bytes = state_object_program_identifier(&variant, &program_name)?;
    let bytes: [u8; 32] = bytes.as_slice().try_into().map_err(|_| {
        Error::Windows("Direct3D 12 variant program identifier is not 32 bytes".to_owned())
    })?;
    apply_generic_program(list, native_program_identifier(&bytes))?;
    state.keep_alive.push(Box::new(variant));
    Ok(true)
}

fn restore_history_variant(
    state: &ReplayState,
    list: &ID3D12GraphicsCommandList,
) -> Result<(), Error> {
    if let Some(id) = state.graphics.state_object {
        if state.state_object_types.get(&id).copied() == Some(3) {
            let list4: ID3D12GraphicsCommandList4 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList4 unavailable: {error}"))
            })?;
            let object = state.state_object(id)?;
            unsafe { list4.SetPipelineState1(object) };
        }
    } else if let Some(id) = state.graphics.pipeline {
        let pipeline = state
            .pipelines
            .get(&id)
            .ok_or(Error::MissingPipeline { pipeline: id.raw() })?;
        unsafe { list.SetPipelineState(pipeline) };
    } else if state.graphics.program.is_none() {
        unsafe { list.SetPipelineState(None::<&ID3D12PipelineState>) };
    }
    if let Some(md::SetProgram::GenericPipeline { program_identifier }) =
        state.graphics.program.as_ref()
    {
        let identifier = state.relocation.program_identifier(program_identifier)?;
        apply_generic_program(list, identifier)?;
    }
    Ok(())
}

fn apply_host_write(
    state: &mut ReplayState,
    resource: ObjectId,
    offset: u64,
    data: &[u8],
    submission: Option<usize>,
) -> Result<(), Error> {
    let entry = state
        .resources
        .get(&resource)
        .ok_or(Error::MissingResource {
            resource: resource.raw(),
        })?;
    let size = entry.desc.buffer_size().unwrap_or(0);
    if offset.saturating_add(data.len() as u64) > size {
        return Err(Error::Windows(format!(
            "host write to resource {} exceeds its {size}-byte buffer",
            resource.raw()
        )));
    }
    let resource_object = entry.resource.clone();
    let mut data = data.to_vec();
    state
        .relocation
        .patch_host_write(resource, offset, &mut data)?;
    map_write_range(&resource_object, offset, &data)?;
    if let Some(submission) = submission {
        for (field_offset, bytes) in state
            .relocation
            .host_write_patches
            .get(&(submission, resource))
            .into_iter()
            .flatten()
        {
            map_write_range(&resource_object, *field_offset, bytes)?;
        }
    }
    Ok(())
}

fn apply_host_texture_write(
    state: &mut ReplayState,
    resource: ObjectId,
    subresource: u32,
    destination_box: Option<&md::Box3D>,
    row_pitch: u32,
    depth_pitch: u32,
    data: &[u8],
) -> Result<(), Error> {
    let entry = state
        .resources
        .get(&resource)
        .ok_or(Error::MissingResource {
            resource: resource.raw(),
        })?;
    if entry.desc.is_buffer() {
        return Err(Error::Windows(format!(
            "host texture write targets buffer resource {}",
            resource.raw()
        )));
    }
    crate::subresource::validate_write(
        &entry.desc,
        subresource,
        destination_box,
        row_pitch,
        depth_pitch,
        data,
    )
    .map_err(|message| {
        Error::Windows(format!(
            "host texture write to resource {} subresource {subresource} is invalid: {message}",
            resource.raw()
        ))
    })?;
    let bounds = destination_box.map(|bounds| D3D12_BOX {
        left: bounds.left,
        top: bounds.top,
        front: bounds.front,
        right: bounds.right,
        bottom: bounds.bottom,
        back: bounds.back,
    });
    unsafe {
        entry
            .resource
            .Map(subresource, None, None)
            .map_err(|error| {
                Error::Windows(format!(
                    "host texture write to resource {} subresource {subresource} map failed: {error}",
                    resource.raw()
                ))
            })?;
        let result = entry.resource.WriteToSubresource(
            subresource,
            bounds.as_ref().map(std::ptr::from_ref),
            data.as_ptr().cast(),
            row_pitch,
            depth_pitch,
        );
        entry.resource.Unmap(subresource, None);
        result
    }
    .map_err(|error| {
        Error::Windows(format!(
            "host texture write to resource {} subresource {subresource} failed: {error}",
            resource.raw()
        ))
    })
}

fn apply_video_execute(
    state: &mut ReplayState,
    queue: ObjectId,
    commands: &[md::Command],
) -> Result<(), Error> {
    if commands.is_empty() {
        return Ok(());
    }
    let Some(queue_entry) = state.queues.get(&queue) else {
        return Err(Error::MissingQueue { queue: queue.raw() });
    };
    let list_type = queue_entry.list_type;
    if video::list_kind(list_type).is_none() {
        return Ok(());
    }
    let queue_object = queue_entry.queue.clone();
    let allocator: ID3D12CommandAllocator =
        unsafe { state.device.CreateCommandAllocator(list_type) }
            .map_err(windows_error("CreateCommandAllocator"))?;
    let list = video::VideoList::create(&state.device, list_type, Interface::as_raw(&allocator))?;
    for command in commands {
        if matches!(command, md::Command::DescriptorWrites { .. }) {
            continue;
        }
        video::apply_command(state, &list, command)?;
    }
    list.close()?;
    let raw = list.raw();
    unsafe { execute_lists(&queue_object, &[raw]) };
    state
        .in_flight
        .push((allocator, ReplayCommandList::Video(list)));
    Ok(())
}

fn run_video_prefix_commands(state: &mut ReplayState, frame_entry: &Frame) -> Result<(), Error> {
    for submission in &frame_entry.submissions {
        match submission {
            md::Submission::HostWrite {
                resource,
                offset,
                data,
            } => apply_host_write(state, *resource, *offset, data, None)?,
            md::Submission::HostTextureWrite {
                resource,
                subresource,
                destination_box,
                row_pitch,
                depth_pitch,
                data,
            } => apply_host_texture_write(
                state,
                *resource,
                *subresource,
                destination_box.as_ref(),
                *row_pitch,
                *depth_pitch,
                data,
            )?,
            md::Submission::Execute {
                queue, commands, ..
            } => {
                apply_video_execute(state, *queue, commands)?;
            }
            _ => {}
        }
    }
    state.wait_queues_idle()
}

fn initialize_frame_state(
    state: &mut ReplayState,
    capture: &Capture,
    frame: u32,
) -> Result<(), Error> {
    seed_video_reference_frames(state, capture, frame)?;
    apply_initial_tile_mappings(state, capture, frame)?;
    sync_frame_states(state, capture, frame)
}

fn is_video_submission(state: &ReplayState, submission: &md::Submission) -> bool {
    match submission {
        md::Submission::Execute {
            queue, commands, ..
        } => {
            !commands.is_empty()
                && state
                    .queues
                    .get(queue)
                    .is_some_and(|entry| video::list_kind(entry.list_type).is_some())
        }
        _ => false,
    }
}

fn seed_video_reference_frames(
    state: &mut ReplayState,
    capture: &Capture,
    frame: u32,
) -> Result<(), Error> {
    const REFERENCE_FLAGS: u32 = (D3D12_RESOURCE_FLAG_VIDEO_DECODE_REFERENCE_ONLY.0
        | D3D12_RESOURCE_FLAG_VIDEO_ENCODE_REFERENCE_ONLY.0)
        as u32;
    let has_reference = capture.resources.values().any(|resource| {
        resource.created <= frame && resource.resource.flags & REFERENCE_FLAGS != 0
    });
    if !has_reference {
        return Ok(());
    }
    let Some(target) = capture.frames.get(&frame) else {
        return Ok(());
    };
    if !target
        .submissions
        .iter()
        .any(|submission| is_video_submission(state, submission))
    {
        return Ok(());
    }
    for prestate in &capture.video_prestate {
        let contents: Vec<(ObjectId, &[u8])> = prestate
            .contents
            .iter()
            .map(|content| (content.resource, content.data.as_slice()))
            .collect();
        upload_contents(state, &contents)?;
        if let md::Submission::Execute {
            queue, commands, ..
        } = &prestate.submission
        {
            apply_video_execute(state, *queue, commands)?;
            state.wait_queues_idle()?;
        }
    }
    for (&prior, entry) in capture.frames.range(..frame) {
        if !entry
            .submissions
            .iter()
            .any(|submission| is_video_submission(state, submission))
        {
            continue;
        }
        sync_frame_states(state, capture, prior)?;
        upload_start(state, capture, prior)?;
        run_video_prefix_commands(state, entry)?;
    }
    Ok(())
}

fn run_commands_until(
    state: &mut ReplayState,
    capture: &Capture,
    frame: u32,
    frame_entry: &Frame,
    stop_after: Option<u32>,
    variant: Option<crate::engine::ReplayVariant>,
) -> Result<(), Error> {
    run_commands_range(state, capture, frame, frame_entry, 0, stop_after, variant)
}

fn run_commands_range(
    state: &mut ReplayState,
    capture: &Capture,
    frame: u32,
    frame_entry: &Frame,
    from_event: u32,
    stop_after: Option<u32>,
    variant: Option<crate::engine::ReplayVariant>,
) -> Result<(), Error> {
    let submissions = &frame_entry.submissions;
    let mut event = 0u32;
    let mut index = 0usize;
    let signaled = captured_signal_values(frame_entry);
    while index < submissions.len() {
        if stop_after.is_some_and(|limit| event >= limit) {
            break;
        }
        let submission = &submissions[index];
        if let md::Submission::Execute { queue, batch, .. } = submission {
            let mut group_end = index + 1;
            if let Some(batch) = batch {
                while group_end < submissions.len() {
                    match &submissions[group_end] {
                        md::Submission::Execute {
                            queue: next_queue,
                            batch: next_batch,
                            ..
                        } if next_queue == queue && next_batch == &Some(*batch) => group_end += 1,
                        _ => break,
                    }
                }
            }
            let group = &submissions[index..group_end];
            let group_commands: usize = group.iter().map(|entry| entry.commands().len()).sum();
            let group_end_event =
                event.saturating_add(u32::try_from(group_commands).unwrap_or(u32::MAX));
            let truncated = stop_after.is_some_and(|limit| limit < group_end_event);
            let mut plan: Vec<(usize, &[md::Command], u32, usize, usize)> = Vec::new();
            let mut simulated = event;
            for (offset, entry) in group.iter().enumerate() {
                if stop_after.is_some_and(|limit| simulated >= limit) {
                    break;
                }
                let commands = entry.commands();
                let base_event = simulated;
                let start = usize::try_from(from_event.saturating_sub(base_event))
                    .unwrap_or(usize::MAX)
                    .min(commands.len());
                let end = match stop_after {
                    Some(limit) => usize::try_from(limit.saturating_sub(base_event))
                        .unwrap_or(usize::MAX)
                        .min(commands.len()),
                    None => commands.len(),
                };
                if start >= end {
                    simulated = base_event
                        .saturating_add(u32::try_from(commands.len()).unwrap_or(u32::MAX));
                    continue;
                }
                plan.push((offset, commands, base_event, start, end));
                simulated = base_event.saturating_add(u32::try_from(end).unwrap_or(u32::MAX));
                if end < commands.len() {
                    break;
                }
            }
            if plan.is_empty() {
                event = simulated;
                index = group_end;
                continue;
            }
            let (queue_object, list_type) = {
                let entry = state
                    .queues
                    .get(queue)
                    .ok_or(Error::MissingQueue { queue: queue.raw() })?;
                (entry.queue.clone(), entry.list_type)
            };
            let last_offset = plan.last().map(|entry| entry.0);
            let mut recorded = Vec::with_capacity(plan.len());
            for &(offset, commands, base_event, start, end) in &plan {
                if stop_after.is_some_and(|limit| event >= limit) {
                    break;
                }
                let continuing = base_event < from_event;
                let partial = end < commands.len() || (truncated && Some(offset) == last_offset);
                let mut list_event =
                    base_event.saturating_add(u32::try_from(start).unwrap_or(u32::MAX));
                let list = record_execute_list(
                    state,
                    capture,
                    frame,
                    list_type,
                    commands,
                    start,
                    end,
                    continuing,
                    partial,
                    variant,
                    &mut list_event,
                )?;
                event = list_event;
                recorded.push(list);
            }
            if !recorded.is_empty() {
                let raw: Vec<*mut c_void> = recorded.iter().map(|entry| entry.list.raw()).collect();
                unsafe { execute_lists(&queue_object, &raw) };
                state.in_flight.extend(
                    recorded
                        .into_iter()
                        .map(|entry| (entry.allocator, entry.list)),
                );
            }
            event = simulated.max(event);
            index = group_end;
            continue;
        }
        if event >= from_event {
            match submission {
                md::Submission::HostWrite {
                    resource,
                    offset,
                    data,
                } => {
                    if state.pending_resources.contains(resource) {
                        state.wait_queues_idle()?;
                    }
                    apply_host_write(state, *resource, *offset, data, Some(index))?;
                }
                md::Submission::HostTextureWrite {
                    resource,
                    subresource,
                    destination_box,
                    row_pitch,
                    depth_pitch,
                    data,
                } => {
                    if state.pending_resources.contains(resource) {
                        state.wait_queues_idle()?;
                    }
                    apply_host_texture_write(
                        state,
                        *resource,
                        *subresource,
                        destination_box.as_ref(),
                        *row_pitch,
                        *depth_pitch,
                        data,
                    )?;
                }
                md::Submission::Signal {
                    queue,
                    fence,
                    value,
                } => {
                    let queue = state.queue(*queue)?;
                    let fence = state.fence(*fence)?;
                    unsafe { queue.Signal(&fence, *value) }.map_err(windows_error("Signal"))?;
                }
                md::Submission::Wait {
                    queue,
                    fence,
                    value,
                } => {
                    if signaled.get(fence).is_some_and(|max| *max >= *value) {
                        let queue = state.queue(*queue)?;
                        let fence = state.fence(*fence)?;
                        unsafe { queue.Wait(&fence, *value) }.map_err(windows_error("Wait"))?;
                    }
                }
                md::Submission::Marker { queue, marker } => {
                    let queue = state.queue(*queue)?;
                    call_queue_marker(&queue, marker);
                }
                md::Submission::UpdateTileMappings { queue, update } => {
                    let queue_object = state.queue(*queue)?;
                    apply_tile_operation(
                        state,
                        &queue_object,
                        &md::TileMappingOperation::Update(update.clone()),
                    )?;
                }
                md::Submission::CopyTileMappings { queue, copy } => {
                    let queue_object = state.queue(*queue)?;
                    apply_tile_operation(
                        state,
                        &queue_object,
                        &md::TileMappingOperation::Copy(*copy),
                    )?;
                }
                md::Submission::VideoEncoderCpuResolve {
                    encoder,
                    input,
                    output,
                } => {
                    video::apply_encoder_cpu_resolve(state, *encoder, input, output)?;
                }
                md::Submission::VideoDeviceExecuteExtensionCommand {
                    extension_command,
                    parameters,
                    output,
                } => {
                    video::apply_device_extension_command(
                        state,
                        *extension_command,
                        parameters,
                        output,
                    )?;
                }
                md::Submission::Execute { .. } => {}
            }
        }
        index += 1;
    }
    state.wait_queues_idle()?;
    Ok(())
}

fn captured_signal_values(frame_entry: &Frame) -> BTreeMap<ObjectId, u64> {
    let mut values = BTreeMap::new();
    for submission in &frame_entry.submissions {
        if let md::Submission::Signal { fence, value, .. } = submission {
            let current = values.entry(*fence).or_insert(*value);
            if *value > *current {
                *current = *value;
            }
        }
    }
    values
}

struct RecordedExecuteList {
    allocator: ID3D12CommandAllocator,
    list: ReplayCommandList,
}

impl ReplayCommandList {
    fn raw(&self) -> *mut c_void {
        match self {
            Self::Graphics(list) => Interface::as_raw(list),
            Self::Video(list) => list.raw(),
        }
    }
}

fn record_execute_list(
    state: &mut ReplayState,
    capture: &Capture,
    frame: u32,
    list_type: D3D12_COMMAND_LIST_TYPE,
    commands: &[md::Command],
    start: usize,
    end: usize,
    continuing: bool,
    partial: bool,
    variant: Option<crate::engine::ReplayVariant>,
    event: &mut u32,
) -> Result<RecordedExecuteList, Error> {
    let slice = &commands[start..end];
    let mut references = md::CommandReferences::default();
    for command in slice {
        md::collect_command_references(command, &mut references);
    }
    for (reference, _) in references.into_accesses() {
        if let md::CommandReference::Resource(resource) = reference {
            state.pending_resources.insert(resource);
        }
    }
    let allocator: ID3D12CommandAllocator =
        unsafe { state.device.CreateCommandAllocator(list_type) }.map_err(|error| {
            Error::Windows(match device_removed_reason(&state.device) {
                Some(reason) => format!(
                    "CreateCommandAllocator failed at event {}: {error}; device removed: {reason}",
                    *event + 1
                ),
                None => format!(
                    "CreateCommandAllocator failed at event {}: {error}",
                    *event + 1
                ),
            })
        })?;
    if video::list_kind(list_type).is_some() {
        let list =
            video::VideoList::create(&state.device, list_type, Interface::as_raw(&allocator))?;
        for command in slice {
            *event += 1;
            if capture
                .event_edits
                .keys()
                .any(|(edit_frame, edit_event, _)| *edit_frame == frame && *edit_event == *event)
            {
                return Err(Error::Windows(
                    "content edits by event are not supported on Direct3D 12 video command lists"
                        .to_owned(),
                ));
            }
            if state
                .trace
                .as_ref()
                .is_some_and(|trace| trace.event == *event)
            {
                return Err(Error::Windows(
                    "shader trace cannot target a Direct3D 12 video command".to_owned(),
                ));
            }
            video::apply_command(&mut *state, &list, command)?;
        }
        list.close()?;
        return Ok(RecordedExecuteList {
            allocator,
            list: ReplayCommandList::Video(list),
        });
    }
    let list: ID3D12GraphicsCommandList = unsafe {
        state
            .device
            .CreateCommandList(0, list_type, &allocator, None::<&ID3D12PipelineState>)
    }
    .map_err(windows_error("CreateCommandList"))?;
    apply_initial_state_override(state, &list)?;
    if continuing {
        restore_command_list_state(state, &list)?;
        for (heap_id, query_type, index) in state.open_queries.clone() {
            let heap = state
                .query_heaps
                .get(&heap_id)
                .ok_or(Error::MissingQueryHeap {
                    heap: heap_id.raw(),
                })?;
            unsafe { list.BeginQuery(heap, D3D12_QUERY_TYPE(query_type as i32), index) };
        }
    }
    state.graphics.in_render_pass = false;
    state.graphics.active_render_pass = None;
    state.graphics.suspended_render_pass = None;
    for command in slice {
        *event += 1;
        if state
            .trace
            .as_ref()
            .is_some_and(|trace| trace.event == *event)
        {
            let trace = state.trace.take().expect("checked trace event");
            apply_trace(state, &list, &trace)?;
            state.trace = Some(trace);
        }
        let batch_trace = state
            .trace_batch
            .as_mut()
            .and_then(|batch| batch.traces.remove(event));
        if let Some(trace) = &batch_trace {
            apply_trace(state, &list, trace)?;
        }
        let mesh_event = state
            .mesh
            .as_ref()
            .is_some_and(|mirror| mirror.event == *event);
        let mut mesh_handled = false;
        if mesh_event {
            let mirror = state.mesh.take().expect("checked mesh event");
            apply_mesh_mirror(state, &list, &mirror)?;
            if !mirror.passes.is_empty() {
                record_mesh_passes(state, &list, &mirror)?;
                mesh_handled = true;
            }
            state.mesh = Some(mirror);
        }
        apply_event_edits(state, capture, frame, *event, &list)?;
        let mut instrument = None;
        if list_type == D3D12_COMMAND_LIST_TYPE_DIRECT
            && let Some(kind) = instrumentation_kind(command)
            && let Some(instrumentation) = state.instrumentation.as_mut()
        {
            if instrumentation.next >= instrumentation.capacity {
                return Err(Error::Windows(
                    "Direct3D 12 instrumentation query count exceeds the prepared heap".to_owned(),
                ));
            }
            let query = instrumentation.next;
            instrumentation.next += 1;
            unsafe {
                list.BeginQuery(
                    &instrumentation.heap,
                    D3D12_QUERY_TYPE_PIPELINE_STATISTICS,
                    query,
                )
            };
            instrument = Some((query, kind));
        }
        let applied = match variant.filter(|target| target.event == *event) {
            Some(target) => apply_history_variant(state, capture, &list, target.kind, command)?,
            None => false,
        };
        let profile_write = state
            .profile
            .as_ref()
            .and_then(|profile| profile.writes.get(event).copied());
        if let Some(write) = profile_write
            && let Some(query) = write.before
        {
            state.write_profile_timestamp(&list, query);
        }
        let counter_query = state
            .profile
            .as_ref()
            .and_then(|profile| profile.counters.as_ref())
            .and_then(|counters| counters.queries.get(event))
            .map(|slot| slot.query);
        if let Some(query) = counter_query
            && let Some(counters) = state
                .profile
                .as_ref()
                .and_then(|profile| profile.counters.as_ref())
        {
            unsafe { list.BeginQuery(&counters.heap, D3D12_QUERY_TYPE_PIPELINE_STATISTICS, query) };
        }
        if !mesh_handled {
            record_command(state, &list, command)?;
            match command {
                md::Command::BeginQuery {
                    heap,
                    query_type,
                    index,
                } => state.open_queries.push((*heap, *query_type, *index)),
                md::Command::EndQuery {
                    heap,
                    query_type,
                    index,
                } => {
                    if let Some(position) =
                        state
                            .open_queries
                            .iter()
                            .rposition(|(open_heap, open_type, open_index)| {
                                open_heap == heap && open_type == query_type && open_index == index
                            })
                    {
                        state.open_queries.remove(position);
                    }
                }
                _ => {}
            }
        }
        if let Some(query) = counter_query
            && let Some(counters) = state
                .profile
                .as_ref()
                .and_then(|profile| profile.counters.as_ref())
        {
            unsafe { list.EndQuery(&counters.heap, D3D12_QUERY_TYPE_PIPELINE_STATISTICS, query) };
        }
        if let Some((query, kind)) = instrument {
            let instrumentation = state
                .instrumentation
                .as_mut()
                .expect("instrumentation state exists");
            unsafe {
                list.EndQuery(
                    &instrumentation.heap,
                    D3D12_QUERY_TYPE_PIPELINE_STATISTICS,
                    query,
                )
            };
            instrumentation.events.push((*event, kind, query));
        }
        if let Some(write) = profile_write
            && let Some(query) = write.after
        {
            state.write_profile_timestamp(&list, query);
        }
        if applied {
            restore_history_variant(state, &list)?;
        }
        if let Some(trace) = batch_trace {
            if let Some(batch) = state.trace_batch.as_mut() {
                batch.traces.insert(*event, trace);
            }
            restore_trace_state(state, &list)?;
        }
    }
    if partial {
        let active = state.graphics.active_render_pass.take();
        let suspended = state.graphics.suspended_render_pass.take();
        if active.is_some() || suspended.is_some() {
            let list4: ID3D12GraphicsCommandList4 = list.cast().map_err(|error| {
                Error::Windows(format!("ID3D12GraphicsCommandList4 unavailable: {error}"))
            })?;
            if let Some(pass) = active {
                unsafe { list4.EndRenderPass() };
                state.graphics.in_render_pass = false;
                if pass.flags & 2 != 0 {
                    emit_suspended_pass_end(state, &list4, &pass)?;
                }
            } else if let Some(pass) = suspended {
                emit_suspended_pass_end(state, &list4, &pass)?;
            }
        }
        for (heap_id, query_type, index) in state.open_queries.clone().into_iter().rev() {
            let Some(heap) = state.query_heaps.get(&heap_id) else {
                return Err(Error::MissingQueryHeap {
                    heap: heap_id.raw(),
                });
            };
            unsafe { list.EndQuery(heap, D3D12_QUERY_TYPE(query_type as i32), index) };
        }
    }
    unsafe { list.Close() }.map_err(|error| {
        Error::Windows(format!(
            "Close command list failed after event {event} (partial={partial}, render_pass={}): {error}",
            state.graphics.in_render_pass
        ))
    })?;
    Ok(RecordedExecuteList {
        allocator,
        list: ReplayCommandList::Graphics(list),
    })
}

enum PendingRead {
    Buffer {
        id: ObjectId,
        readback: ID3D12Resource,
        size: u64,
    },
    Texture {
        id: ObjectId,
        readback: ID3D12Resource,
        layouts: Vec<crate::engine::texture::TextureLayout>,
        total: u64,
    },
    Msaa {
        id: ObjectId,
        readback: ID3D12Resource,
        output: ID3D12Resource,
        temp: Option<ID3D12Resource>,
        srvs: ExtractSrvSet,
        plan: MsaaPlan,
    },
}

fn invert_readback(
    capture: &Capture,
    state: &ReplayState,
    requested: &BTreeSet<ObjectId>,
    data: &mut BTreeMap<ObjectId, Vec<u8>>,
) {
    for id in requested {
        if capture
            .resources
            .get(id)
            .is_some_and(|resource| resource.resource.is_buffer())
            && let Some(bytes) = data.get_mut(id)
        {
            state.relocation.patch_buffer(*id, bytes, true);
        }
    }
}

const READBACK_CHUNK_BYTES: u64 = 256 << 20;

fn read_contents(
    state: &mut ReplayState,
    ids: &[ObjectId],
) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error> {
    let mut actual = BTreeMap::new();
    let mut pending = Vec::new();
    let mut pending_bytes = 0u64;
    let mut seen = BTreeSet::new();
    for &id in ids {
        if !seen.insert(id) {
            continue;
        }
        if pending_bytes >= READBACK_CHUNK_BYTES && !pending.is_empty() {
            finish_pending(state, std::mem::take(&mut pending), &mut actual)?;
            pending_bytes = 0;
        }
        let entry = state
            .resources
            .get(&id)
            .ok_or(Error::MissingResource { resource: id.raw() })?;
        if entry.desc.is_acceleration_structure_buffer() {
            continue;
        }
        if entry.desc.is_buffer() {
            let size = entry.desc.buffer_size().unwrap_or(0);
            if entry.desc.heap.is_cpu_accessible() {
                let data = map_read(&entry.resource, size)?;
                actual.insert(id, data);
                continue;
            }
            if size == 0 {
                actual.insert(id, Vec::new());
                continue;
            }
            let readback = create_buffer(
                &state.device,
                md::HeapType::Readback,
                size,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )?;
            pending_bytes = pending_bytes.saturating_add(size);
            pending.push(PendingRead::Buffer { id, readback, size });
        } else if entry.desc.sample_count() > 1 {
            let plan = multisample::plan(&entry.desc).map_err(Error::Windows)?;
            let total = plan.layout.total_bytes;
            let temp = multisample::create_shader_readable_temp(&state.device, &entry.desc)
                .map_err(Error::Windows)?;
            let source_raw = match &temp {
                Some(resource) => Interface::as_raw(resource),
                None => Interface::as_raw(&entry.resource),
            };
            let srvs = multisample::create_extract_srvs(&state.device, source_raw, &plan)
                .map_err(Error::Windows)?;
            let output =
                multisample::create_uav_buffer(&state.device, total).map_err(Error::Windows)?;
            let readback = create_buffer(
                &state.device,
                md::HeapType::Readback,
                total,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )?;
            pending_bytes = pending_bytes.saturating_add(total.saturating_mul(3));
            pending.push(PendingRead::Msaa {
                id,
                readback,
                output,
                temp,
                srvs,
                plan,
            });
        } else {
            let (layouts, total) =
                texture_layouts(&state.device, &entry.desc).map_err(Error::Windows)?;
            let readback = create_buffer(
                &state.device,
                md::HeapType::Readback,
                total,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )?;
            pending_bytes = pending_bytes.saturating_add(total);
            pending.push(PendingRead::Texture {
                id,
                readback,
                layouts,
                total,
            });
        }
    }
    finish_pending(state, pending, &mut actual)?;
    Ok(actual)
}

fn compare_sparse_content(
    state: &mut ReplayState,
    capture: &Capture,
    frame: u32,
    comparison: &mut Comparison,
) -> Result<(), Error> {
    let entries: Vec<(ObjectId, &[md::SparseContentChunk])> = capture
        .sparse_contents
        .iter()
        .filter(|((entry_frame, _, stage), chunks)| {
            *entry_frame == frame && *stage == ContentStage::End && !chunks.is_empty()
        })
        .map(|((_, resource, _), chunks)| (*resource, chunks.as_slice()))
        .collect();
    for (resource, chunks) in entries {
        let Some(entry) = state.resources.get(&resource) else {
            continue;
        };
        if state.discarded.contains(&resource) {
            continue;
        }
        let resource_handle = entry.resource.clone();
        let current = entry.states.first().copied().unwrap_or(0);
        let raw = Interface::as_raw(&resource_handle);
        let copy_source = D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32;
        let total: u64 = chunks.iter().map(|chunk| chunk.data.len() as u64).sum();
        if total == 0 {
            continue;
        }
        comparison.resources += 1;
        comparison.bytes += total;
        let mut differing = 0u64;
        let mut max_difference = 0u8;
        let mut first_difference = None;
        let mut compared = 0u64;
        for chunk in chunks {
            let len = chunk.data.len() as u64;
            if len == 0 {
                continue;
            }
            let readback = create_buffer(
                &state.device,
                md::HeapType::Readback,
                len,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )?;
            state.internal.begin()?;
            let list = state.internal.list.clone();
            if current != copy_source {
                let barrier = transition_barrier(raw, 0, current, copy_source, 0);
                unsafe { list.ResourceBarrier(&[barrier]) };
            }
            unsafe {
                list.CopyBufferRegion(&readback, 0, &resource_handle, chunk.offset, len);
            }
            if current != copy_source {
                let barrier = transition_barrier(raw, 0, copy_source, current, 0);
                unsafe { list.ResourceBarrier(&[barrier]) };
            }
            state.internal.close()?;
            state.internal.finish()?;
            let actual = map_read(&readback, len)?;
            compared += len;
            for (index, (left, right)) in actual.iter().zip(chunk.data.iter()).enumerate() {
                if left != right {
                    let index = index as u64;
                    differing += 1;
                    max_difference = max_difference.max(left.abs_diff(*right));
                    if first_difference.is_none() {
                        first_difference = Some(chunk.offset + index);
                    }
                }
            }
        }
        if differing > 0 {
            comparison.differing += differing;
            comparison.differing_resources.push(resource.raw());
            comparison.differences.push(ComparisonDifference {
                resource: resource.raw(),
                differing,
                compared,
                max_difference,
                within_atomic_tolerance: false,
                first_difference: first_difference.unwrap_or(0),
            });
        }
    }
    Ok(())
}

fn compare_sparse_texture_content(
    state: &mut ReplayState,
    capture: &Capture,
    frame: u32,
    comparison: &mut Comparison,
) -> Result<(), Error> {
    const TILE_BYTES: u64 = 64 * 1024;
    const TILE_BATCH: usize = 4096;
    let entries: Vec<(ObjectId, &md::SparseTextureContent)> = capture
        .sparse_texture_contents
        .iter()
        .filter(|((entry_frame, _, stage), content)| {
            *entry_frame == frame && *stage == ContentStage::End && !content.is_empty()
        })
        .map(|((_, resource, _), content)| (*resource, content))
        .collect();
    for (resource, content) in entries {
        let Some(entry) = state.resources.get(&resource) else {
            continue;
        };
        if state.discarded.contains(&resource) {
            continue;
        }
        let resource_handle = entry.resource.clone();
        let desc = entry.desc.clone();
        let states = entry.states.clone();
        let layouts = entry.layouts.clone();
        let raw = Interface::as_raw(&resource_handle);
        let tiling = TextureTileLayout::from_resource(&state.device, &resource_handle, &desc)
            .map_err(Error::Windows)?;
        let copy_source = D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32;
        let copy_source_layout = 7u32;
        let mut compared = 0u64;
        let mut differing = 0u64;
        let mut max_difference = 0u8;
        let mut first_difference = None;
        for batch in content.tiles.chunks(TILE_BATCH) {
            let total = (batch.len() as u64)
                .checked_mul(TILE_BYTES)
                .ok_or_else(|| {
                    Error::Windows("sparse texture comparison size overflow".to_owned())
                })?;
            let readback = create_buffer(
                &state.device,
                md::HeapType::Readback,
                total,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )?;
            state.internal.begin()?;
            let list = state.internal.list.clone();
            let list7 = list.cast::<ID3D12GraphicsCommandList7>().ok();
            record_resource_transition(
                &list,
                list7.as_ref(),
                raw,
                &desc,
                &states,
                &layouts,
                copy_source,
                copy_source_layout,
                true,
            )?;
            for (index, tile) in batch.iter().enumerate() {
                let coordinate = tiling.tile_coordinate(tile.tile).map_err(Error::Windows)?;
                let region = D3D12_TILE_REGION_SIZE {
                    NumTiles: 1,
                    UseBox: windows::core::BOOL(0),
                    Width: 0,
                    Height: 0,
                    Depth: 0,
                };
                unsafe {
                    list.CopyTiles(
                        &resource_handle,
                        &coordinate,
                        &region,
                        &readback,
                        index as u64 * TILE_BYTES,
                        D3D12_TILE_COPY_FLAG_SWIZZLED_TILED_RESOURCE_TO_LINEAR_BUFFER,
                    );
                }
            }
            record_resource_transition(
                &list,
                list7.as_ref(),
                raw,
                &desc,
                &states,
                &layouts,
                copy_source,
                copy_source_layout,
                false,
            )?;
            state.internal.close()?;
            state.internal.finish()?;
            let actual = map_read(&readback, total)?;
            for (index, tile) in batch.iter().enumerate() {
                let start = index * TILE_BYTES as usize;
                let end = start + TILE_BYTES as usize;
                let slice = actual.get(start..end).ok_or_else(|| {
                    Error::Windows("sparse texture readback is truncated".to_owned())
                })?;
                compared = compared.saturating_add(TILE_BYTES);
                for (offset, (left, right)) in slice.iter().zip(tile.data.iter()).enumerate() {
                    if left != right {
                        differing = differing.saturating_add(1);
                        max_difference = max_difference.max(left.abs_diff(*right));
                        if first_difference.is_none() {
                            first_difference =
                                Some(u64::from(tile.tile) * TILE_BYTES + offset as u64);
                        }
                    }
                }
            }
        }
        if !content.subresources.is_empty() {
            let (full_layouts, _) =
                texture_layouts(&state.device, &desc).map_err(Error::Windows)?;
            let selected: Vec<u32> = content
                .subresources
                .iter()
                .map(|entry| entry.subresource)
                .collect();
            let (compact, total) =
                compact_layouts(&full_layouts, &selected).map_err(Error::Windows)?;
            if total > 0 {
                let readback = create_buffer(
                    &state.device,
                    md::HeapType::Readback,
                    total,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                )?;
                let readback_raw = Interface::as_raw(&readback);
                state.internal.begin()?;
                let list = state.internal.list.clone();
                let list7 = list.cast::<ID3D12GraphicsCommandList7>().ok();
                record_resource_transition(
                    &list,
                    list7.as_ref(),
                    raw,
                    &desc,
                    &states,
                    &layouts,
                    copy_source,
                    copy_source_layout,
                    true,
                )?;
                for (index, entry) in content.subresources.iter().enumerate() {
                    let layout = &compact[index];
                    let mut destination = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: unsafe { resource_option(readback_raw) },
                        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                        ..Default::default()
                    };
                    destination.Anonymous.PlacedFootprint = layout.footprint;
                    let mut source = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: unsafe { resource_option(raw) },
                        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                        ..Default::default()
                    };
                    source.Anonymous.SubresourceIndex = entry.subresource;
                    unsafe { list.CopyTextureRegion(&destination, 0, 0, 0, &source, None) };
                }
                record_resource_transition(
                    &list,
                    list7.as_ref(),
                    raw,
                    &desc,
                    &states,
                    &layouts,
                    copy_source,
                    copy_source_layout,
                    false,
                )?;
                state.internal.close()?;
                state.internal.finish()?;
                let actual = map_read(&readback, total)?;
                let packed = pack_canonical(&actual, &compact).map_err(Error::Windows)?;
                let tile_base = content.tiles.len() as u64 * TILE_BYTES;
                let mut cursor = 0usize;
                for entry in &content.subresources {
                    let len = entry.data.len();
                    let end = cursor.checked_add(len).ok_or_else(|| {
                        Error::Windows("sparse texture compare overflow".to_owned())
                    })?;
                    let slice = packed.get(cursor..end).ok_or_else(|| {
                        Error::Windows("sparse texture compare data is truncated".to_owned())
                    })?;
                    compared = compared.saturating_add(len as u64);
                    for (offset, (left, right)) in slice.iter().zip(entry.data.iter()).enumerate() {
                        if left != right {
                            differing = differing.saturating_add(1);
                            max_difference = max_difference.max(left.abs_diff(*right));
                            if first_difference.is_none() {
                                first_difference = Some(tile_base + cursor as u64 + offset as u64);
                            }
                        }
                    }
                    cursor = end;
                }
            }
        }
        comparison.resources += 1;
        comparison.bytes += compared;
        if differing > 0 {
            comparison.differing += differing;
            comparison.differing_resources.push(resource.raw());
            comparison.differences.push(ComparisonDifference {
                resource: resource.raw(),
                differing,
                compared,
                max_difference,
                within_atomic_tolerance: false,
                first_difference: first_difference.unwrap_or(0),
            });
        }
    }
    Ok(())
}

fn finish_pending(
    state: &mut ReplayState,
    pending: Vec<PendingRead>,
    actual: &mut BTreeMap<ObjectId, Vec<u8>>,
) -> Result<(), Error> {
    if pending.is_empty() {
        return Ok(());
    }
    {
        state.internal.begin()?;
        let list = state.internal.list.clone();
        let device = state.device.clone();
        let enhanced = list.cast::<ID3D12GraphicsCommandList7>().ok();
        for item in &pending {
            match item {
                PendingRead::Buffer { id, readback, size } => {
                    let entry = state.resources.get(id).expect("replay resource exists");
                    let raw = Interface::as_raw(&entry.resource);
                    let current = entry.states.first().copied().unwrap_or(0);
                    let copy_source = D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32;
                    if current != copy_source {
                        let barrier = transition_barrier(raw, 0, current, copy_source, 0);
                        unsafe { list.ResourceBarrier(&[barrier]) };
                    }
                    unsafe { list.CopyBufferRegion(readback, 0, &entry.resource, 0, *size) };
                    if current != copy_source {
                        let barrier = transition_barrier(raw, 0, copy_source, current, 0);
                        unsafe { list.ResourceBarrier(&[barrier]) };
                    }
                }
                PendingRead::Texture {
                    id,
                    readback,
                    layouts,
                    ..
                } => {
                    let entry = state.resources.get(id).expect("replay resource exists");
                    let raw = Interface::as_raw(&entry.resource);
                    let readback_raw = Interface::as_raw(readback);
                    for (index, layout) in layouts.iter().enumerate() {
                        let current = entry.states.get(index).copied().unwrap_or(0);
                        let copy_source = D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32;
                        let enhanced_layout = entry.layouts.get(index).copied().flatten();
                        let copy_source_layout = matches!(enhanced_layout, Some(7 | 22 | 28));
                        if let Some(enhanced_layout) = enhanced_layout {
                            if !copy_source_layout {
                                let Some(enhanced) = enhanced.as_ref() else {
                                    return Err(Error::Windows(
                                        "replay device does not expose ID3D12GraphicsCommandList7 for enhanced barrier reads"
                                            .to_owned(),
                                    ));
                                };
                                let (sync_before, access_before) =
                                    layout_sync_access(enhanced_layout);
                                let (sync_after, access_after) = layout_sync_access(7);
                                unsafe {
                                    replay_enhanced_texture_barrier(
                                        enhanced,
                                        raw,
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
                        } else if current != copy_source {
                            let barrier =
                                transition_barrier(raw, index as u32, current, copy_source, 0);
                            unsafe { list.ResourceBarrier(&[barrier]) };
                        }
                        let mut destination = D3D12_TEXTURE_COPY_LOCATION {
                            pResource: unsafe { resource_option(readback_raw) },
                            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                            ..Default::default()
                        };
                        destination.Anonymous.PlacedFootprint = layout.footprint;
                        let mut source = D3D12_TEXTURE_COPY_LOCATION {
                            pResource: unsafe { resource_option(raw) },
                            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                            ..Default::default()
                        };
                        source.Anonymous.SubresourceIndex = index as u32;
                        unsafe { list.CopyTextureRegion(&destination, 0, 0, 0, &source, None) };
                        if let Some(enhanced_layout) = enhanced_layout {
                            if !copy_source_layout {
                                let Some(enhanced) = enhanced.as_ref() else {
                                    return Err(Error::Windows(
                                        "replay device does not expose ID3D12GraphicsCommandList7 for enhanced barrier reads"
                                            .to_owned(),
                                    ));
                                };
                                let (sync_before, access_before) = layout_sync_access(7);
                                let (sync_after, access_after) =
                                    layout_sync_access(enhanced_layout);
                                unsafe {
                                    replay_enhanced_texture_barrier(
                                        enhanced,
                                        raw,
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
                        } else if current != copy_source {
                            let barrier =
                                transition_barrier(raw, index as u32, copy_source, current, 0);
                            unsafe { list.ResourceBarrier(&[barrier]) };
                        }
                    }
                }
                PendingRead::Msaa {
                    id,
                    readback,
                    output,
                    temp,
                    srvs,
                    plan,
                } => {
                    let entry = state.resources.get(id).expect("replay resource exists");
                    let resource_raw = Interface::as_raw(&entry.resource);
                    let desc = entry.desc.clone();
                    let states = entry.states.clone();
                    let layouts = entry.layouts.clone();
                    let read_state = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0 as u32;
                    let read_layout = 6u32;
                    if let Some(temp_resource) = temp.as_ref() {
                        let copy_state = D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32;
                        let copy_layout = 7u32;
                        record_resource_transition(
                            &list,
                            enhanced.as_ref(),
                            resource_raw,
                            &desc,
                            &states,
                            &layouts,
                            copy_state,
                            copy_layout,
                            true,
                        )?;
                        let temp_raw = Interface::as_raw(temp_resource);
                        let to_dest = transition_barrier(
                            temp_raw,
                            u32::MAX,
                            D3D12_RESOURCE_STATE_COMMON.0 as u32,
                            D3D12_RESOURCE_STATE_COPY_DEST.0 as u32,
                            0,
                        );
                        unsafe { list.ResourceBarrier(&[to_dest]) };
                        multisample::record_full_subresource_copy(
                            &list,
                            resource_raw,
                            temp_resource,
                            &desc,
                        );
                        let to_shader = transition_barrier(
                            temp_raw,
                            u32::MAX,
                            D3D12_RESOURCE_STATE_COPY_DEST.0 as u32,
                            read_state,
                            0,
                        );
                        unsafe { list.ResourceBarrier(&[to_shader]) };
                        record_resource_transition(
                            &list,
                            enhanced.as_ref(),
                            resource_raw,
                            &desc,
                            &states,
                            &layouts,
                            copy_state,
                            copy_layout,
                            false,
                        )?;
                    } else {
                        record_resource_transition(
                            &list,
                            enhanced.as_ref(),
                            resource_raw,
                            &desc,
                            &states,
                            &layouts,
                            read_state,
                            read_layout,
                            true,
                        )?;
                    }
                    let output_raw = Interface::as_raw(output);
                    let output_va = unsafe { output.GetGPUVirtualAddress() };
                    let to_uav = transition_barrier(
                        output_raw,
                        0,
                        D3D12_RESOURCE_STATE_COMMON.0 as u32,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS.0 as u32,
                        0,
                    );
                    unsafe { list.ResourceBarrier(&[to_uav]) };
                    let multisampler = state.multisampler()?;
                    multisampler
                        .record_extract(&device, &list, plan, srvs, output_va)
                        .map_err(Error::Windows)?;
                    let barrier = multisample::uav_barrier(output_raw);
                    unsafe { list.ResourceBarrier(&[barrier]) };
                    let to_copy = transition_barrier(
                        output_raw,
                        0,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS.0 as u32,
                        D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32,
                        0,
                    );
                    unsafe { list.ResourceBarrier(&[to_copy]) };
                    let total = plan.layout.total_bytes;
                    unsafe { list.CopyBufferRegion(readback, 0, output, 0, total) };
                    if temp.is_none() {
                        record_resource_transition(
                            &list,
                            enhanced.as_ref(),
                            resource_raw,
                            &desc,
                            &states,
                            &layouts,
                            read_state,
                            read_layout,
                            false,
                        )?;
                    }
                }
            }
        }
        state.internal.close()?;
        state.internal.finish()?;
    }
    for item in pending {
        match item {
            PendingRead::Buffer { id, readback, size } => {
                let data = map_read(&readback, size)?;
                actual.insert(id, data);
            }
            PendingRead::Texture {
                id,
                readback,
                layouts,
                total,
            } => {
                let mapped = map_read(&readback, total)?;
                actual.insert(
                    id,
                    pack_canonical(&mapped, &layouts).map_err(Error::Windows)?,
                );
            }
            PendingRead::Msaa {
                id, readback, plan, ..
            } => {
                actual.insert(id, map_read(&readback, plan.layout.total_bytes)?);
            }
        }
    }
    Ok(())
}

fn aliased_resource_ids(capture: &Capture, device: &ID3D12Device) -> BTreeSet<ObjectId> {
    let mut by_heap: BTreeMap<ObjectId, Vec<(u64, u64, ObjectId)>> = BTreeMap::new();
    for (&id, entry) in &capture.resources {
        let md::ResourcePlacement::Placed { heap, offset } = entry.resource.placement else {
            continue;
        };
        let size = match entry.resource.buffer_size() {
            Some(size) => size,
            None => texture_layouts(device, &entry.resource)
                .map(|(_, total)| total)
                .unwrap_or(0),
        };
        if size == 0 {
            continue;
        }
        by_heap
            .entry(heap)
            .or_default()
            .push((offset, offset.saturating_add(size), id));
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

fn within_atomic_tolerance(
    capture: &Capture,
    id: ObjectId,
    expected: &[u8],
    actual: &[u8],
    differing: u64,
    compared: u64,
    max_difference: u8,
) -> bool {
    let Some(desc) = capture.resources.get(&id).map(|entry| &entry.resource) else {
        return false;
    };
    if desc.is_buffer() {
        if differing.saturating_mul(100) > compared {
            return false;
        }
        return max_difference <= 16;
    }
    if !matches!(desc.kind, md::ResourceKind::Texture(_)) {
        return false;
    }
    let Ok(left) = crate::slices::direct3d12(desc, expected) else {
        return false;
    };
    let Ok(right) = crate::slices::direct3d12(desc, actual) else {
        return false;
    };
    let Ok(tolerance) = godray_image::compare_resource_slices(
        id.raw(),
        expected,
        actual,
        &left,
        &right,
        godray_image::ImageCompareOptions {
            absolute_tolerance: 16.0 / 255.0,
            relative_tolerance: 1.0 / 255.0,
            ignore_alpha: false,
            nan_equal: false,
        },
    ) else {
        return false;
    };
    tolerance.images.iter().all(|record| {
        record.difference.differing_pixels.saturating_mul(100) <= record.difference.pixels
    })
}

fn history_batch_supported(frame_entry: &Frame) -> bool {
    !frame_entry.commands().any(|command| {
        matches!(
            command,
            md::Command::SetProgram { .. } | md::Command::DispatchGraph { .. }
        )
    })
}

fn history_safe_boundaries(frame_entry: &Frame) -> Vec<bool> {
    let mut safe = Vec::with_capacity(frame_entry.commands().count() + 1);
    safe.push(true);
    let mut inside_pass = false;
    for command in frame_entry.commands() {
        match command {
            md::Command::BeginRenderPass { .. } => inside_pass = true,
            md::Command::EndRenderPass => inside_pass = false,
            _ => {}
        }
        safe.push(!inside_pass);
    }
    safe
}

pub fn replay_history_probes(
    capture: &Capture,
    frame: u32,
    probes: &[(u32, Vec<ObjectId>)],
) -> Result<Vec<Option<ReplayReadbacks>>, Error> {
    let mut results: Vec<Option<ReplayReadbacks>> = (0..probes.len()).map(|_| None).collect();
    if capture
        .event_edits
        .keys()
        .any(|(edit_frame, _, _)| *edit_frame == frame)
    {
        return Ok(results);
    }
    let frame_ref = capture.check_replayable(frame)?;
    if !history_batch_supported(frame_ref) {
        return Ok(results);
    }
    let safe = history_safe_boundaries(frame_ref);
    let mut order: Vec<usize> = (0..probes.len())
        .filter(|&index| safe.get(probes[index].0 as usize).copied().unwrap_or(false))
        .collect();
    if order.is_empty() {
        return Ok(results);
    }
    order.sort_by_key(|&index| probes[index].0);
    let mut state = ReplayState::create_with_state(capture, frame, false, &Default::default())?;
    initialize_frame_state(&mut state, capture, frame)?;
    upload_start(&mut state, capture, frame)?;
    let mut current = 0u32;
    let mut position = 0usize;
    while position < order.len() {
        let event = probes[order[position]].0;
        if event > current {
            run_commands_range(
                &mut state,
                capture,
                frame,
                frame_ref,
                current,
                Some(event),
                None,
            )?;
            current = event;
        }
        let group_start = position;
        while position < order.len() && probes[order[position]].0 == event {
            position += 1;
        }
        let mut requested = BTreeSet::new();
        for &index in &order[group_start..position] {
            requested.extend(probes[index].1.iter().copied());
        }
        let ids: Vec<ObjectId> = requested.iter().copied().collect();
        let mut actual = read_contents(&mut state, &ids)?;
        invert_readback(capture, &state, &requested, &mut actual);
        for &index in &order[group_start..position] {
            let mut probe = BTreeMap::new();
            for id in &probes[index].1 {
                if let Some(data) = actual.get(id) {
                    probe.insert(*id, data.clone());
                }
            }
            results[index] = Some(vec![probe]);
        }
    }
    Ok(results)
}

pub fn replay(
    capture: &Capture,
    frame: u32,
    options: &ReplayOptions,
) -> Result<ReplayOutcome, Error> {
    if options.boundary.is_some()
        && capture
            .event_edits
            .keys()
            .any(|(edit_frame, _, _)| *edit_frame == frame)
    {
        return Err(Error::Windows(
            "content edits by event cannot be combined with a replay boundary".to_owned(),
        ));
    }
    if let Some(variant) = options.variant
        && options.boundary != Some(variant.event)
    {
        return Err(Error::Windows(
            "a replay variant requires a replay boundary at the variant event".to_owned(),
        ));
    }
    let frame_ref = capture.check_replayable(frame)?;
    let mut state =
        ReplayState::create_with_state(capture, frame, options.validate, &options.state)?;
    for ((missing_frame, resource, stage), missing) in &capture.sparse_missing {
        if *missing_frame == frame && *missing > 0 {
            state.warnings.push(format!(
                "resource #{} sparse {} content is missing {} byte(s) because capture limits skipped those ranges",
                resource.raw(),
                stage.name(),
                missing
            ));
        }
    }
    for ((missing_frame, resource, stage), content) in &capture.sparse_texture_contents {
        if *missing_frame == frame && content.missing > 0 {
            state.warnings.push(format!(
                "resource #{} sparse texture {} content is missing {} byte(s) because capture limits skipped those ranges",
                resource.raw(),
                stage.name(),
                content.missing
            ));
        }
    }
    initialize_frame_state(&mut state, capture, frame)?;
    upload_start(&mut state, capture, frame)?;
    let aliased = if options.compare {
        state.aliased.clone()
    } else {
        BTreeSet::new()
    };
    let requested: BTreeSet<ObjectId> = options.readback.iter().copied().collect();
    let requested_ids: Vec<ObjectId> = requested.iter().copied().collect();
    let (mut comparison, readback) = if let Some(boundary) = options.boundary {
        run_commands_until(
            &mut state,
            capture,
            frame,
            frame_ref,
            Some(boundary),
            options.variant,
        )?;
        let mut actual = read_contents(&mut state, &requested_ids)?;
        invert_readback(capture, &state, &requested, &mut actual);
        (
            Comparison {
                identical: true,
                ..Default::default()
            },
            actual,
        )
    } else {
        run_commands(&mut state, capture, frame, frame_ref)?;
        let driver_scratch: BTreeSet<ObjectId> = frame_ref
            .commands()
            .filter_map(|command| match command {
                md::Command::SetProgram {
                    program:
                        md::SetProgram::WorkGraph {
                            backing_memory: Some(range),
                            ..
                        },
                } => Some(range.address.resource),
                md::Command::BuildRaytracingAccelerationStructure { build } => {
                    build.scratch.map(|address| address.resource)
                }
                _ => None,
            })
            .collect();
        let mut ids: BTreeSet<ObjectId> = requested.clone();
        if options.compare {
            let start = godray_model::ContentSource::new(frame, ContentStage::Start);
            ids.extend(
                crate::d3d12::content_end_resources(capture, frame)
                    .into_iter()
                    .filter(|id| !driver_scratch.contains(id) && !aliased.contains(id))
                    .filter(|id| {
                        capture.content_reuses.get(&(frame, *id, ContentStage::End)) != Some(&start)
                    }),
            );
        }
        let ids: Vec<ObjectId> = ids.into_iter().collect();
        let actual = read_contents(&mut state, &ids)?;
        let mut comparison = Comparison {
            identical: true,
            ..Default::default()
        };
        if options.compare {
            let query_ranges = query_result_ranges(frame_ref);
            let mut excluded_bytes = 0u64;
            let mut excluded_spans = 0usize;
            let mut aliased_skipped = 0usize;
            let mut aliased_bytes = 0u64;
            let mut discarded_skipped = 0usize;
            let mut discarded_bytes = 0u64;
            for id in ids {
                if driver_scratch.contains(&id) {
                    continue;
                }
                let Some(captured) = capture.content(frame, id, ContentStage::End) else {
                    continue;
                };
                let Some(actual_data) = actual.get(&id) else {
                    continue;
                };
                if state.discarded.contains(&id) {
                    discarded_skipped += 1;
                    discarded_bytes += actual_data.len() as u64;
                    continue;
                }
                if aliased.contains(&id) {
                    aliased_skipped += 1;
                    aliased_bytes += actual_data.len() as u64;
                    continue;
                }
                comparison.resources += 1;
                comparison.bytes += actual_data.len() as u64;
                let mut expected = captured.to_vec();
                if capture
                    .resources
                    .get(&id)
                    .is_some_and(|resource| resource.resource.is_buffer())
                {
                    state.relocation.patch_buffer(id, &mut expected, false);
                }
                let ranges = query_ranges.get(&id).map(Vec::as_slice).unwrap_or(&[]);
                let compared = compare_excluding_details(actual_data, &expected, ranges);
                excluded_bytes += compared.excluded_bytes;
                excluded_spans += compared.excluded_spans;
                let mut tolerance: Option<godray_image::ImageTolerance> = None;
                if let Some(image_options) = options.image_compare
                    && let Some(desc) = capture.resources.get(&id).map(|entry| &entry.resource)
                    && matches!(desc.kind, md::ResourceKind::Texture(_))
                    && ranges.is_empty()
                {
                    match (
                        crate::slices::direct3d12(desc, &expected),
                        crate::slices::direct3d12(desc, actual_data.as_slice()),
                    ) {
                        (Ok(left), Ok(right)) => {
                            match godray_image::compare_resource_slices(
                                id.raw(),
                                &expected,
                                actual_data.as_slice(),
                                &left,
                                &right,
                                image_options,
                            ) {
                                Ok(result) => tolerance = Some(result),
                                Err(error) => state.warnings.push(format!(
                                    "resource #{} image comparison skipped: {error}",
                                    id.raw()
                                )),
                            }
                        }
                        (Err(error), _) | (_, Err(error)) => state.warnings.push(format!(
                            "resource #{} image comparison skipped: {error}",
                            id.raw()
                        )),
                    }
                }
                let raw = godray_image::ByteDifference {
                    differing: compared.differing,
                    max_difference: compared.max_difference,
                    first_difference: compared.first_difference,
                };
                let settled = tolerance.as_ref().map_or(
                    godray_image::ToleranceApply {
                        unresolved: raw,
                        tolerated: 0,
                    },
                    |image| image.settle(&expected, actual_data.as_slice(), raw),
                );
                if let Some(result) = &tolerance {
                    comparison.images.extend(result.images.iter().cloned());
                }
                comparison.tolerated += settled.tolerated;
                if compared.differing > 0 {
                    comparison.differing += compared.differing;
                    if settled.unresolved.differing > 0 {
                        let within_atomic_tolerance = within_atomic_tolerance(
                            capture,
                            id,
                            &expected,
                            actual_data.as_slice(),
                            settled.unresolved.differing,
                            compared.compared,
                            settled.unresolved.max_difference,
                        );
                        comparison.differing_resources.push(id.raw());
                        comparison.differences.push(ComparisonDifference {
                            resource: id.raw(),
                            differing: settled.unresolved.differing,
                            compared: compared.compared,
                            max_difference: settled.unresolved.max_difference,
                            within_atomic_tolerance,
                            first_difference: settled.unresolved.first_difference.unwrap_or(0),
                        });
                    }
                }
            }
            compare_sparse_content(&mut state, capture, frame, &mut comparison)?;
            compare_sparse_texture_content(&mut state, capture, frame, &mut comparison)?;
            comparison.proven = comparison.resources > 0 && comparison.bytes > 0;
            comparison.identical = comparison.proven && comparison.differing == 0;
            if excluded_spans > 0 {
                state.warnings.push(format!(
                    "ignored {excluded_spans} query result span(s) covering {excluded_bytes} byte(s) during content comparison"
                ));
            }
            if aliased_skipped > 0 {
                state.warnings.push(format!(
                    "excluded {aliased_skipped} resource(s) holding {aliased_bytes} byte(s) from content comparison because they are placed in aliased heaps whose shared memory cannot be preserved independently across lifetimes"
                ));
            }
            if discarded_skipped > 0 {
                state.warnings.push(format!(
                    "excluded {discarded_skipped} resource(s) holding {discarded_bytes} byte(s) from content comparison because their content was discarded before the end of the frame"
                ));
            }
        }
        let readback = requested
            .iter()
            .filter_map(|id| {
                let mut data = actual.get(id)?.clone();
                if capture
                    .resources
                    .get(id)
                    .is_some_and(|resource| resource.resource.is_buffer())
                {
                    state.relocation.patch_buffer(*id, &mut data, true);
                }
                Some((*id, data))
            })
            .collect();
        (comparison, readback)
    };
    comparison.warnings = state.warnings.clone();
    comparison.capabilities = state.capabilities.clone();
    if let Some(info) = &state.info_queue {
        comparison.validation = Some(collect_validation(info)?);
    }
    Ok(ReplayOutcome {
        comparison,
        readback,
    })
}

pub fn shader_trace(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage: TraceStage,
    invocation: Invocation,
    export: Option<&str>,
    validate: bool,
    capacity: u32,
) -> Result<godray_shader::trace::Trace, Error> {
    shader_trace_scope(
        capture,
        frame,
        event,
        stage,
        godray_shader::trace::TraceScope::Invocation(invocation),
        export,
        validate,
        capacity,
    )
}

pub fn shader_trace_scope(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage: TraceStage,
    scope: godray_shader::trace::TraceScope,
    export: Option<&str>,
    validate: bool,
    capacity: u32,
) -> Result<godray_shader::trace::Trace, Error> {
    let plan = d3d_trace::plan_trace_scope(capture, frame, event, stage, scope, export, capacity)?;
    let frame_ref = capture.check_replayable(frame)?;
    let mut state = ReplayState::create(capture, frame, validate)?;
    initialize_frame_state(&mut state, capture, frame)?;
    prepare_trace(&mut state, capture, &plan)?;
    upload_start(&mut state, capture, frame)?;
    run_commands_until(&mut state, capture, frame, frame_ref, Some(event), None)?;
    let bytes = read_trace(&mut state)?;
    if let Some(info) = &state.info_queue {
        let report = collect_validation(info)?;
        if report.errors > 0 {
            return Err(Error::Windows(format!(
                "Direct3D 12 shader trace raised {} validation error(s): {}",
                report.errors,
                report.messages.join("\n")
            )));
        }
    }
    d3d_trace::conclude_trace(&plan, &bytes)
}

pub fn shader_overdraw(
    capture: &Capture,
    frame: u32,
    event: u32,
    width: u32,
    height: u32,
    validate: bool,
) -> Result<godray_model::OverdrawSamples, Error> {
    let plan = d3d_trace::plan_overdraw(capture, frame, event, width, height)?;
    let planned = [OverdrawBatchPlan {
        index: 0,
        event,
        width,
        height,
        tag: event,
        plan,
    }];
    match run_overdraw_batch(capture, frame, &planned, validate)? {
        OverdrawBatchOutcome::Results(mut results) => results
            .pop()
            .unwrap_or_else(|| Err("Direct3D 12 overdraw produced no result".to_owned()))
            .map_err(Error::Windows),
        OverdrawBatchOutcome::Overflow => Err(Error::Windows(format!(
            "Direct3D 12 overdraw render target {width}x{height} overflowed the overdraw log capacity {}",
            godray_shader::overdraw::log_capacity()
        ))),
    }
}

fn create_trace_buffer(device: &ID3D12Device, size: u64) -> Result<ID3D12Resource, Error> {
    let properties = resource::heap_properties(md::HeapType::Default);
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
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
    };
    let mut buffer: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &properties,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_COPY_DEST,
            None,
            &mut buffer,
        )
    }
    .map_err(windows_error("CreateCommittedResource"))?;
    buffer.ok_or_else(|| {
        Error::Windows("Direct3D 12 trace buffer creation returned no resource".to_owned())
    })
}

pub fn shader_overdraw_batch(
    capture: &Capture,
    frame: u32,
    requests: &[OverdrawRequest],
    validate: bool,
) -> Vec<Result<godray_model::OverdrawSamples, String>> {
    let mut results: Vec<Option<Result<godray_model::OverdrawSamples, String>>> =
        requests.iter().map(|_| None).collect();
    let mut draw_requests = Vec::new();
    let capacity = godray_shader::overdraw::log_capacity();
    for (index, request) in requests.iter().enumerate() {
        let pixels = u64::from(request.width).saturating_mul(u64::from(request.height));
        if pixels > u64::from(capacity) {
            results[index] = Some(Err(format!(
                "Direct3D 12 overdraw render target {}x{} can cover {pixels} fragments, exceeding the overdraw log capacity {capacity}",
                request.width, request.height
            )));
            continue;
        }
        let draw = usize::try_from(request.event.saturating_sub(1))
            .ok()
            .and_then(|event| capture.frames.get(&frame)?.commands().nth(event))
            .is_some_and(|command| {
                matches!(
                    command,
                    md::Command::DrawInstanced { .. } | md::Command::DrawIndexedInstanced { .. }
                )
            });
        if draw {
            draw_requests.push((index, request.event, request.width, request.height));
        } else {
            results[index] = Some(
                shader_overdraw(
                    capture,
                    frame,
                    request.event,
                    request.width,
                    request.height,
                    validate,
                )
                .map_err(|error| error.to_string()),
            );
        }
    }
    draw_requests.sort_by_key(|entry| (entry.1, entry.0));
    let dimensions: Vec<(u32, u32)> = draw_requests
        .iter()
        .map(|&(_, _, width, height)| (width, height))
        .collect();
    let mut batches: Vec<Vec<usize>> = godray_model::plan_overdraw_log_batches(&dimensions);
    while let Some(chunk) = batches.pop() {
        let inputs: Vec<(u32, u32, u32)> = chunk
            .iter()
            .map(|&local| {
                let (_, event, width, height) = draw_requests[local];
                (event, width, height)
            })
            .collect();
        let mut planned = Vec::new();
        match d3d_trace::plan_overdraw_many(capture, frame, &inputs) {
            Ok(outcomes) => {
                for (position, outcome) in outcomes.into_iter().enumerate() {
                    let local = chunk[position];
                    let (index, event, width, height) = draw_requests[local];
                    match outcome {
                        Ok(plan)
                            if matches!(
                                plan.target,
                                d3d_trace::TraceTarget::Pipeline { .. }
                                    | d3d_trace::TraceTarget::GenericProgram { .. }
                            ) && plan.instrumented.zero_initialized
                                && plan.instrumented.counter_offset.is_none()
                                && plan.instrumented.buffer_bytes > 0 =>
                        {
                            planned.push(OverdrawBatchPlan {
                                index,
                                event,
                                width,
                                height,
                                tag: event,
                                plan,
                            });
                        }
                        Ok(_) => {
                            results[index] = Some(
                                shader_overdraw(capture, frame, event, width, height, validate)
                                    .map_err(|error| error.to_string()),
                            );
                        }
                        Err(error) => results[index] = Some(Err(error.to_string())),
                    }
                }
            }
            Err(error) => {
                let message = error.to_string();
                for &local in &chunk {
                    let (index, ..) = draw_requests[local];
                    results[index] = Some(Err(message.clone()));
                }
            }
        }
        if planned.is_empty() {
            continue;
        }
        planned.sort_by_key(|entry| entry.event);
        match run_overdraw_batch(capture, frame, &planned, validate) {
            Ok(OverdrawBatchOutcome::Results(outcomes)) => {
                for (entry, outcome) in planned.iter().zip(outcomes) {
                    results[entry.index] = Some(outcome);
                }
            }
            Ok(OverdrawBatchOutcome::Overflow) => {
                if chunk.len() == 1 {
                    let entry = &planned[0];
                    results[entry.index] = Some(Err(format!(
                        "Direct3D 12 overdraw render target {}x{} overflowed the overdraw log capacity {capacity}",
                        entry.width, entry.height
                    )));
                } else {
                    let middle = chunk.len() / 2;
                    batches.push(chunk[..middle].to_vec());
                    batches.push(chunk[middle..].to_vec());
                }
            }
            Err(error) => {
                let message = error.to_string();
                for entry in &planned {
                    results[entry.index] = Some(Err(message.clone()));
                }
            }
        }
    }
    results
        .into_iter()
        .map(|result| {
            result.unwrap_or_else(|| Err("Direct3D 12 overdraw produced no result".to_owned()))
        })
        .collect()
}

enum OverdrawBatchOutcome {
    Results(Vec<Result<godray_model::OverdrawSamples, String>>),
    Overflow,
}

fn run_overdraw_batch(
    capture: &Capture,
    frame: u32,
    plans: &[OverdrawBatchPlan],
    validate: bool,
) -> Result<OverdrawBatchOutcome, Error> {
    run_overdraw_batch_inner(capture, frame, plans, validate)
}

fn read_overdraw_log(
    state: &mut ReplayState,
    buffer: &ID3D12Resource,
    capacity: u32,
) -> Result<Vec<u8>, Error> {
    let header_bytes = godray_shader::overdraw::LOG_HEADER_BYTES;
    let record_bytes = godray_shader::overdraw::LOG_RECORD_BYTES;
    let header_readback = create_buffer(
        &state.device,
        md::HeapType::Readback,
        header_bytes,
        D3D12_RESOURCE_STATE_COPY_DEST,
    )?;
    let raw = Interface::as_raw(buffer);
    state.internal.begin()?;
    let list = state.internal.list.clone();
    let barriers = [
        uav_barrier(raw),
        transition_barrier(
            raw,
            0,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS.0 as u32,
            D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32,
            0,
        ),
    ];
    unsafe {
        list.ResourceBarrier(&barriers);
        list.CopyBufferRegion(&header_readback, 0, buffer, 0, header_bytes);
    }
    state.internal.close()?;
    state.internal.finish()?;
    let header = map_read(&header_readback, header_bytes)?;
    let count = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    if count == 0 || count > capacity {
        return Ok(header);
    }
    let length = header_bytes
        .checked_add(u64::from(count).saturating_mul(record_bytes))
        .ok_or_else(|| Error::Windows("Direct3D 12 overdraw log length overflows".to_owned()))?;
    let readback = create_buffer(
        &state.device,
        md::HeapType::Readback,
        length,
        D3D12_RESOURCE_STATE_COPY_DEST,
    )?;
    state.internal.begin()?;
    let list = state.internal.list.clone();
    unsafe { list.CopyBufferRegion(&readback, 0, buffer, 0, length) };
    state.internal.close()?;
    state.internal.finish()?;
    map_read(&readback, length)
}

fn run_overdraw_batch_inner(
    capture: &Capture,
    frame: u32,
    plans: &[OverdrawBatchPlan],
    validate: bool,
) -> Result<OverdrawBatchOutcome, Error> {
    let frame_ref = capture.check_replayable(frame)?;
    let capacity = godray_shader::overdraw::log_capacity();
    let buffer_bytes = godray_shader::overdraw::log_buffer_bytes(capacity)
        .map_err(|error| Error::Windows(format!("Direct3D 12 overdraw log buffer: {error}")))?;
    let header_bytes = godray_shader::overdraw::LOG_HEADER_BYTES;
    let mut state = ReplayState::create(capture, frame, validate)?;
    initialize_frame_state(&mut state, capture, frame)?;
    let buffer = create_trace_buffer(&state.device, buffer_bytes)?;
    let upload = create_buffer(
        &state.device,
        md::HeapType::Upload,
        header_bytes,
        D3D12_RESOURCE_STATE_GENERIC_READ,
    )?;
    map_write(&upload, &vec![0u8; header_bytes as usize])?;
    prime_trace_buffer(&mut state, &buffer, &upload, header_bytes)?;
    let shared = TraceBatchShared {
        buffer: buffer.clone(),
    };
    let mut results: Vec<Result<godray_model::OverdrawSamples, String>> = plans
        .iter()
        .map(|_| Err("Direct3D 12 overdraw batch did not run".to_owned()))
        .collect();
    let mut slots = Vec::new();
    let mut traces = BTreeMap::new();
    let mut pipeline_cache = TracePipelineCache::new();
    for (plan_index, planned) in plans.iter().enumerate() {
        match build_trace_state(
            &mut state,
            capture,
            &planned.plan,
            Some(TraceBatchPlacement {
                shared: &shared,
                offset: 0,
            }),
            Some(&mut pipeline_cache),
        ) {
            Ok(trace) => {
                traces.insert(planned.event, trace);
                slots.push(TraceBatchSlot {
                    plan_index,
                    event: planned.event,
                    tag: planned.tag,
                    width: planned.width,
                    height: planned.height,
                });
            }
            Err(error) => results[plan_index] = Err(error.to_string()),
        }
    }
    if slots.is_empty() {
        return Ok(OverdrawBatchOutcome::Results(results));
    }
    let max_event = slots
        .iter()
        .map(|slot| slot.event)
        .max()
        .expect("slots are not empty");
    state.trace_batch = Some(TraceBatch {
        buffer,
        capacity,
        slots,
        traces,
    });
    upload_start(&mut state, capture, frame)?;
    run_commands_until(&mut state, capture, frame, frame_ref, Some(max_event), None)?;
    if let Some(info) = &state.info_queue {
        let report = collect_validation(info)?;
        if report.errors > 0 {
            return Err(Error::Windows(format!(
                "Direct3D 12 overdraw raised {} validation error(s): {}",
                report.errors,
                report.messages.join("\n")
            )));
        }
    }
    let batch = state
        .trace_batch
        .take()
        .expect("Direct3D 12 overdraw batch state exists");
    let bytes = read_overdraw_log(&mut state, &batch.buffer, batch.capacity)?;
    let slots = batch.slots;
    drop(batch.buffer);
    drop(state);
    let events: Vec<godray_model::OverdrawLogEvent> = slots
        .iter()
        .map(|slot| godray_model::OverdrawLogEvent {
            tag: slot.tag,
            width: slot.width,
            height: slot.height,
        })
        .collect();
    match godray_model::decode_overdraw_log(&bytes, capacity, &events) {
        Ok(decoded) => {
            for (slot, samples) in slots.iter().zip(decoded) {
                results[slot.plan_index] = Ok(samples);
            }
            Ok(OverdrawBatchOutcome::Results(results))
        }
        Err(error) if error == godray_model::OVERDRAW_LOG_OVERFLOW_MESSAGE => {
            Ok(OverdrawBatchOutcome::Overflow)
        }
        Err(error) => {
            for slot in &slots {
                results[slot.plan_index] = Err(format!("Direct3D 12 overdraw decoding: {error}"));
            }
            Ok(OverdrawBatchOutcome::Results(results))
        }
    }
}

pub fn shader_instrumentation(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage: TraceStage,
    export: Option<&str>,
    validate: bool,
) -> Result<ShaderInstrumentationReport, Error> {
    let plan = d3d_trace::plan_counts(capture, frame, event, stage, export)?;
    let frame_ref = capture.check_replayable(frame)?;
    let mut state = ReplayState::create(capture, frame, validate)?;
    initialize_frame_state(&mut state, capture, frame)?;
    prepare_trace(&mut state, capture, &plan)?;
    upload_start(&mut state, capture, frame)?;
    run_commands_until(&mut state, capture, frame, frame_ref, Some(event), None)?;
    let bytes = read_trace(&mut state)?;
    if let Some(info) = &state.info_queue {
        let report = collect_validation(info)?;
        if report.errors > 0 {
            return Err(Error::Windows(format!(
                "Direct3D 12 shader instrumentation raised {} validation error(s): {}",
                report.errors,
                report.messages.join("\n")
            )));
        }
    }
    let counters = d3d_trace::conclude_counts(&plan, &bytes)?;
    let layout = plan.instrumented.counts.clone().ok_or_else(|| {
        Error::Windows("Direct3D 12 instrumentation plan has no layout".to_owned())
    })?;
    Ok(ShaderInstrumentationReport {
        pipeline: plan.pipeline,
        stage,
        layout,
        counters,
    })
}

pub fn messages(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage: Option<TraceStage>,
    export: Option<&str>,
    validate: bool,
    capacity: u32,
) -> Result<crate::engine::ShaderMessages, Error> {
    if capacity == 0 || capacity > godray_shader::message::MAX_CAPACITY {
        return Err(Error::Windows(format!(
            "shader message capacity {capacity} is outside 1..={}",
            godray_shader::message::MAX_CAPACITY
        )));
    }
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(Error::Windows(
            "Direct3D 12 shader messages event ids start at 1".to_owned(),
        ));
    }
    let commands: Vec<&md::Command> = frame_entry.commands().collect();
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < commands.len())
        .ok_or_else(|| Error::Windows(format!("Direct3D 12 frame {frame} has no event {event}")))?;
    let command = commands[index];
    let mut pipeline = ObjectId::NONE;
    let targets: Vec<(TraceStage, Option<String>)> = if matches!(
        command,
        md::Command::DispatchRays { .. }
    ) {
        let (state_object, targets) =
            d3d_trace::raytracing_message_targets(capture, frame, event, stage, export)?;
        pipeline = state_object;
        targets
            .into_iter()
            .map(|target| (target.stage, Some(target.export)))
            .collect()
    } else {
        let stages: Vec<TraceStage> = match stage {
            Some(stage) => {
                if !matches!(
                    stage,
                    TraceStage::Vertex
                        | TraceStage::TessellationControl
                        | TraceStage::TessellationEvaluation
                        | TraceStage::Geometry
                        | TraceStage::Fragment
                        | TraceStage::Compute
                        | TraceStage::Task
                        | TraceStage::Mesh
                ) {
                    return Err(Error::Windows(format!(
                        "Direct3D 12 shader messages support only vertex, tessellation control, tessellation evaluation, geometry, fragment, compute, task and mesh stages, not {}",
                        stage.name()
                    )));
                }
                vec![stage]
            }
            None => match command {
                md::Command::Dispatch { .. } | md::Command::DispatchGraph { .. } => {
                    vec![TraceStage::Compute]
                }
                md::Command::DispatchMesh { .. } => vec![TraceStage::Task, TraceStage::Mesh],
                md::Command::DrawInstanced { .. } | md::Command::DrawIndexedInstanced { .. } => {
                    vec![
                        TraceStage::Vertex,
                        TraceStage::TessellationControl,
                        TraceStage::TessellationEvaluation,
                        TraceStage::Geometry,
                        TraceStage::Fragment,
                    ]
                }
                md::Command::ExecuteIndirect { .. } => vec![
                    TraceStage::Vertex,
                    TraceStage::TessellationControl,
                    TraceStage::TessellationEvaluation,
                    TraceStage::Geometry,
                    TraceStage::Fragment,
                    TraceStage::Compute,
                ],
                _ => {
                    return Err(Error::Windows(format!(
                        "Direct3D 12 shader messages requires a draw or dispatch event, but event {event} is not"
                    )));
                }
            },
        };
        stages
            .into_iter()
            .map(|stage| (stage, export.map(str::to_owned)))
            .collect()
    };
    let mut sites = Vec::new();
    let mut records = Vec::new();
    let mut truncated = false;
    for (stage, export) in targets {
        let message_plan = d3d_trace::plan_messages(
            capture,
            frame,
            event,
            stage,
            export.as_deref(),
            sites.len() as u32,
            capacity,
        )?;
        if pipeline.is_none() {
            pipeline = message_plan.pipeline;
        }
        let Some(plan) = message_plan.trace else {
            continue;
        };
        let frame_ref = capture.check_replayable(frame)?;
        let mut state = ReplayState::create(capture, frame, validate)?;
        initialize_frame_state(&mut state, capture, frame)?;
        prepare_trace(&mut state, capture, &plan)?;
        upload_start(&mut state, capture, frame)?;
        run_commands_until(&mut state, capture, frame, frame_ref, Some(event), None)?;
        let bytes = read_trace(&mut state)?;
        if let Some(info) = &state.info_queue {
            let report = collect_validation(info)?;
            if report.errors > 0 {
                return Err(Error::Windows(format!(
                    "Direct3D 12 shader messages raised {} validation error(s): {}",
                    report.errors,
                    report.messages.join("\n")
                )));
            }
        }
        let (stage_records, stage_truncated) = d3d_trace::conclude_messages(&plan, &bytes)?;
        sites.extend(plan.instrumented.message_sites);
        records.extend(stage_records);
        truncated |= stage_truncated;
    }
    Ok(crate::engine::ShaderMessages {
        event,
        pipeline,
        sites,
        records,
        capacity,
        truncated,
    })
}

fn combine_binding_access(
    left: godray_shader::access::BindingAccess,
    right: godray_shader::access::BindingAccess,
) -> godray_shader::access::BindingAccess {
    godray_shader::access::BindingAccess::from_bools(
        left.read || right.read,
        left.write || right.write,
    )
}

fn merge_stage_access(
    target: &mut godray_shader::access_trace::StageAccess,
    source: godray_shader::access_trace::StageAccess,
) {
    target.unresolved |= source.unresolved;
    target.truncated |= source.truncated;
    for entry in source.bindings {
        if let Some(existing) = target
            .bindings
            .iter_mut()
            .find(|existing| existing.binding == entry.binding && existing.element == entry.element)
        {
            existing.access = combine_binding_access(existing.access, entry.access);
        } else {
            target.bindings.push(entry);
        }
    }
    for entry in source.heaps {
        if let Some(existing) = target
            .heaps
            .iter_mut()
            .find(|existing| existing.index == entry.index)
        {
            existing.access = combine_binding_access(existing.access, entry.access);
        } else {
            target.heaps.push(entry);
        }
    }
    for entry in source.addresses {
        if let Some(existing) = target
            .addresses
            .iter_mut()
            .find(|existing| existing.address == entry.address && existing.size == entry.size)
        {
            existing.access = combine_binding_access(existing.access, entry.access);
        } else {
            target.addresses.push(entry);
        }
    }
    target
        .bindings
        .sort_by_key(|entry| (entry.binding, entry.element));
    target.heaps.sort_by_key(|entry| entry.index);
    target
        .addresses
        .sort_by_key(|entry| (entry.address, entry.size));
}

fn decode_access_trace(
    bytes: &[u8],
    stage: TraceStage,
    capacity: u32,
    unresolved: bool,
    dxbc_access: Option<&[godray_shader::dxbc::access_trace::SiteAccess]>,
    static_access: Option<&godray_shader::access::AccessSet>,
) -> Result<(godray_shader::access_trace::StageAccess, u32, bool), Error> {
    let shader_stage = stage.shader_stage();
    let (mut stage_access, total, truncated) = if let Some(sites) = dxbc_access {
        let decoded = godray_shader::dxbc::access_trace::decode(bytes, sites).map_err(|error| {
            Error::Windows(format!(
                "Direct3D 12 dynamic access trace decoding: {error}"
            ))
        })?;
        let stage_access = godray_shader::access_trace::StageAccess {
            stage: shader_stage,
            bindings: decoded
                .accesses
                .iter()
                .map(|site| godray_shader::access_trace::BindingElementAccess {
                    binding: site.binding,
                    element: 0,
                    access: site.access,
                })
                .collect(),
            heaps: Vec::new(),
            addresses: Vec::new(),
            unresolved: false,
            truncated: false,
        };
        (stage_access, decoded.total, false)
    } else {
        let decoded =
            godray_shader::access_trace::decode_records(bytes, capacity).map_err(|error| {
                Error::Windows(format!(
                    "Direct3D 12 dynamic access trace decoding: {error}"
                ))
            })?;
        let stage_access = decoded
            .stages
            .into_iter()
            .find(|entry| entry.stage == shader_stage)
            .unwrap_or(godray_shader::access_trace::StageAccess {
                stage: shader_stage,
                bindings: Vec::new(),
                heaps: Vec::new(),
                addresses: Vec::new(),
                unresolved: false,
                truncated: false,
            });
        (stage_access, decoded.total, decoded.truncated)
    };
    stage_access.unresolved |= unresolved || truncated;
    stage_access.truncated |= truncated;
    validate_access_stage(&mut stage_access, static_access);
    Ok((stage_access, total, truncated))
}

fn align_access_offset(offset: u64) -> Option<u64> {
    let mask = ACCESS_BATCH_ALIGNMENT - 1;
    offset.checked_add(mask).map(|value| value & !mask)
}

fn read_device_buffer(
    state: &mut ReplayState,
    buffer: &ID3D12Resource,
    size: u64,
) -> Result<Vec<u8>, Error> {
    let readback = create_buffer(
        &state.device,
        md::HeapType::Readback,
        size.max(1),
        D3D12_RESOURCE_STATE_COPY_DEST,
    )?;
    state.internal.begin()?;
    let list = state.internal.list.clone();
    let raw = Interface::as_raw(buffer);
    let barrier = transition_barrier(
        raw,
        0,
        D3D12_RESOURCE_STATE_UNORDERED_ACCESS.0 as u32,
        D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32,
        0,
    );
    unsafe {
        list.ResourceBarrier(&[barrier]);
        list.CopyBufferRegion(&readback, 0, buffer, 0, size);
    }
    state.internal.close()?;
    state.internal.finish()?;
    map_read(&readback, size)
}

fn merge_event_stage(
    results: &mut std::collections::BTreeMap<u32, godray_shader::access_trace::DynamicAccess>,
    event: u32,
    stage: godray_shader::access_trace::StageAccess,
    total: u32,
    truncated: bool,
) {
    let entry = results.entry(event).or_default();
    entry.total = entry.total.saturating_add(total);
    entry.truncated |= truncated;
    if let Some(existing) = entry
        .stages
        .iter_mut()
        .find(|entry| entry.stage == stage.stage)
    {
        merge_stage_access(existing, stage);
    } else {
        entry.stages.push(stage);
    }
}

const ACCESS_BATCH_BUDGET_BYTES: u64 = 128 * 1024 * 1024;
const ACCESS_BATCH_ALIGNMENT: u64 = 256;

struct AccessBatchRequest {
    event: u32,
    stage: TraceStage,
    unresolved: bool,
    capacity: u32,
    static_access: Option<godray_shader::access::AccessSet>,
    plan: d3d_trace::TracePlan,
}

struct AccessBatchSlot {
    event: u32,
    stage: TraceStage,
    offset: u64,
    size: u64,
    capacity: u32,
    unresolved: bool,
    dxbc_access: Option<Vec<godray_shader::dxbc::access_trace::SiteAccess>>,
    static_access: Option<godray_shader::access::AccessSet>,
}

fn run_access_batch(
    capture: &Capture,
    frame: u32,
    requests: &[AccessBatchRequest],
    validate: bool,
) -> Result<Vec<(godray_shader::access_trace::StageAccess, u32, bool)>, Error> {
    let frame_ref = capture.check_replayable(frame)?;
    let mut placements = Vec::with_capacity(requests.len());
    let mut total = 0u64;
    for request in requests {
        let size = request.plan.instrumented.buffer_bytes;
        if size == 0 {
            return Err(Error::Windows(
                "Direct3D 12 dynamic access trace produced an empty buffer".to_owned(),
            ));
        }
        let offset = align_access_offset(total).ok_or_else(|| {
            Error::Windows("Direct3D 12 dynamic access batch size overflows".to_owned())
        })?;
        total = offset.checked_add(size).ok_or_else(|| {
            Error::Windows("Direct3D 12 dynamic access batch size overflows".to_owned())
        })?;
        placements.push((offset, size));
    }
    let mut state = ReplayState::create(capture, frame, validate)?;
    initialize_frame_state(&mut state, capture, frame)?;
    let buffer = create_trace_buffer(&state.device, total)?;
    let upload = create_buffer(
        &state.device,
        md::HeapType::Upload,
        total,
        D3D12_RESOURCE_STATE_GENERIC_READ,
    )?;
    let zero_bytes = usize::try_from(total).map_err(|_| {
        Error::Windows("Direct3D 12 dynamic access batch does not fit this host".to_owned())
    })?;
    map_write(&upload, &vec![0u8; zero_bytes])?;
    prime_trace_buffer(&mut state, &buffer, &upload, total)?;
    drop(upload);
    let shared = TraceBatchShared {
        buffer: buffer.clone(),
    };
    let mut traces = BTreeMap::new();
    let mut slots = Vec::with_capacity(requests.len());
    let mut pipeline_cache = TracePipelineCache::new();
    for (request, &(offset, size)) in requests.iter().zip(&placements) {
        let placement = TraceBatchPlacement {
            shared: &shared,
            offset,
        };
        let trace = build_trace_state(
            &mut state,
            capture,
            &request.plan,
            Some(placement),
            Some(&mut pipeline_cache),
        )?;
        traces.insert(request.event, trace);
        slots.push(AccessBatchSlot {
            event: request.event,
            stage: request.stage,
            offset,
            size,
            capacity: request.capacity,
            unresolved: request.unresolved,
            dxbc_access: request.plan.dxbc_access.clone(),
            static_access: request.static_access.clone(),
        });
    }
    let max_event = slots.iter().map(|slot| slot.event).max().ok_or_else(|| {
        Error::Windows("Direct3D 12 dynamic access batch has no events".to_owned())
    })?;
    state.trace_batch = Some(TraceBatch {
        buffer: buffer.clone(),
        capacity: 0,
        slots: Vec::new(),
        traces,
    });
    upload_start(&mut state, capture, frame)?;
    run_commands_until(&mut state, capture, frame, frame_ref, Some(max_event), None)?;
    if let Some(info) = &state.info_queue {
        let report = collect_validation(info)?;
        if report.errors > 0 {
            return Err(Error::Windows(format!(
                "Direct3D 12 dynamic access trace raised {} validation error(s): {}",
                report.errors,
                report.messages.join("\n")
            )));
        }
    }
    let batch = state
        .trace_batch
        .take()
        .expect("Direct3D 12 access batch state exists");
    let bytes = read_device_buffer(&mut state, &batch.buffer, total)?;
    drop(state);
    drop(batch);
    let mut decoded_stages = Vec::with_capacity(slots.len());
    for slot in slots {
        let start = usize::try_from(slot.offset).map_err(|_| {
            Error::Windows(
                "Direct3D 12 dynamic access trace offset does not fit this host".to_owned(),
            )
        })?;
        let length = usize::try_from(slot.size).map_err(|_| {
            Error::Windows(
                "Direct3D 12 dynamic access trace size does not fit this host".to_owned(),
            )
        })?;
        let end = start.checked_add(length).ok_or_else(|| {
            Error::Windows("Direct3D 12 dynamic access trace range overflows".to_owned())
        })?;
        let slice = bytes.get(start..end).ok_or_else(|| {
            Error::Windows("Direct3D 12 dynamic access trace buffer is truncated".to_owned())
        })?;
        decoded_stages.push(decode_access_trace(
            slice,
            slot.stage,
            slot.capacity,
            slot.unresolved,
            slot.dxbc_access.as_deref(),
            slot.static_access.as_ref(),
        )?);
    }
    Ok(decoded_stages)
}

pub fn dynamic_access(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
    capacity: u32,
) -> Result<godray_shader::access_trace::DynamicAccess, Error> {
    if capacity == 0 || capacity > godray_shader::access_trace::MAX_CAPACITY {
        return Err(Error::Windows(format!(
            "shader access trace capacity {capacity} is outside 1..={}",
            godray_shader::access_trace::MAX_CAPACITY
        )));
    }
    let frame_ref = capture.check_replayable(frame)?;
    let targets = d3d_trace::access_targets(capture, frame, event)?;
    if targets.is_empty() {
        return Ok(godray_shader::access_trace::DynamicAccess::default());
    }
    let mut result = godray_shader::access_trace::DynamicAccess::default();
    for target in targets {
        let stage = target.stage;
        let plan = d3d_trace::plan_access(capture, frame, event, &target, capacity)?;
        let d3d_trace::AccessPlan {
            trace,
            unresolved,
            static_access,
        } = plan;
        let stage_access = match trace {
            None => {
                let mut stage_access = godray_shader::access_trace::StageAccess {
                    stage: stage.shader_stage(),
                    bindings: Vec::new(),
                    heaps: Vec::new(),
                    addresses: Vec::new(),
                    unresolved,
                    truncated: false,
                };
                validate_access_stage(&mut stage_access, static_access.as_ref());
                stage_access
            }
            Some(trace) => {
                let mut state = ReplayState::create(capture, frame, validate)?;
                initialize_frame_state(&mut state, capture, frame)?;
                prepare_trace(&mut state, capture, &trace)?;
                upload_start(&mut state, capture, frame)?;
                run_commands_until(&mut state, capture, frame, frame_ref, Some(event), None)?;
                let bytes = read_trace(&mut state)?;
                if let Some(info) = &state.info_queue {
                    let report = collect_validation(info)?;
                    if report.errors > 0 {
                        return Err(Error::Windows(format!(
                            "Direct3D 12 dynamic access trace raised {} validation error(s): {}",
                            report.errors,
                            report.messages.join("\n")
                        )));
                    }
                }
                let (stage_access, total, truncated) = decode_access_trace(
                    &bytes,
                    stage,
                    capacity,
                    unresolved,
                    trace.dxbc_access.as_deref(),
                    static_access.as_ref(),
                )?;
                result.total = result.total.saturating_add(total);
                result.truncated |= truncated;
                stage_access
            }
        };
        if let Some(existing) = result
            .stages
            .iter_mut()
            .find(|entry| entry.stage == stage_access.stage)
        {
            merge_stage_access(existing, stage_access);
        } else {
            result.stages.push(stage_access);
        }
    }
    result.stages.sort_by_key(|entry| entry.stage.vulkan_flag());
    Ok(result)
}

pub fn dynamic_access_frame(
    capture: &Capture,
    frame: u32,
    validate: bool,
    capacity: u32,
) -> Result<std::collections::BTreeMap<u32, godray_shader::access_trace::DynamicAccess>, Error> {
    dynamic_access_frame_events(capture, frame, None, validate, capacity)
}

pub fn dynamic_access_frame_events(
    capture: &Capture,
    frame: u32,
    events: Option<&[u32]>,
    validate: bool,
    capacity: u32,
) -> Result<std::collections::BTreeMap<u32, godray_shader::access_trace::DynamicAccess>, Error> {
    if capacity == 0 || capacity > godray_shader::access_trace::MAX_CAPACITY {
        return Err(Error::Windows(format!(
            "shader access trace capacity {capacity} is outside 1..={}",
            godray_shader::access_trace::MAX_CAPACITY
        )));
    }
    let selection: Option<std::collections::BTreeSet<u32>> =
        events.map(|events| events.iter().copied().collect());
    let frame_ref = capture.check_replayable(frame)?;
    let events: Vec<u32> = frame_ref
        .commands()
        .enumerate()
        .filter(|(index, command)| {
            matches!(
                command,
                md::Command::DrawInstanced { .. }
                    | md::Command::DrawIndexedInstanced { .. }
                    | md::Command::Dispatch { .. }
                    | md::Command::DispatchMesh { .. }
                    | md::Command::DispatchRays { .. }
                    | md::Command::DispatchGraph { .. }
                    | md::Command::ExecuteIndirect { .. }
            ) && selection
                .as_ref()
                .is_none_or(|selected| selected.contains(&(*index as u32 + 1)))
        })
        .map(|(index, _)| index as u32 + 1)
        .collect();
    let mut results = std::collections::BTreeMap::new();
    let mut passes: Vec<Vec<AccessBatchRequest>> = Vec::new();
    for event in events {
        let targets = d3d_trace::access_targets(capture, frame, event)?;
        if targets.is_empty() {
            continue;
        }
        results
            .entry(event)
            .or_insert_with(godray_shader::access_trace::DynamicAccess::default);
        let mut trace_ordinal = 0usize;
        for target in targets {
            let stage = target.stage;
            let plan = d3d_trace::plan_access(capture, frame, event, &target, capacity)?;
            let d3d_trace::AccessPlan {
                trace,
                unresolved,
                static_access,
            } = plan;
            match trace {
                None => {
                    let mut stage_access = godray_shader::access_trace::StageAccess {
                        stage: stage.shader_stage(),
                        bindings: Vec::new(),
                        heaps: Vec::new(),
                        addresses: Vec::new(),
                        unresolved,
                        truncated: false,
                    };
                    validate_access_stage(&mut stage_access, static_access.as_ref());
                    merge_event_stage(&mut results, event, stage_access, 0, false);
                }
                Some(trace) => {
                    if trace.instrumented.buffer_bytes == 0 {
                        return Err(Error::Windows(format!(
                            "Direct3D 12 dynamic access trace for event {event} produced an empty buffer"
                        )));
                    }
                    while passes.len() <= trace_ordinal {
                        passes.push(Vec::new());
                    }
                    passes[trace_ordinal].push(AccessBatchRequest {
                        event,
                        stage,
                        unresolved,
                        capacity,
                        static_access,
                        plan: trace,
                    });
                    trace_ordinal += 1;
                }
            }
        }
    }
    for pass in passes {
        let mut batch: Vec<AccessBatchRequest> = Vec::new();
        let mut batch_bytes = 0u64;
        for request in pass {
            let size =
                align_access_offset(request.plan.instrumented.buffer_bytes).ok_or_else(|| {
                    Error::Windows("Direct3D 12 dynamic access batch size overflows".to_owned())
                })?;
            if !batch.is_empty() && batch_bytes.saturating_add(size) > ACCESS_BATCH_BUDGET_BYTES {
                let decoded = run_access_batch(capture, frame, &batch, validate)?;
                for (request, (stage_access, total, truncated)) in batch.iter().zip(decoded) {
                    merge_event_stage(&mut results, request.event, stage_access, total, truncated);
                }
                batch.clear();
                batch_bytes = 0;
            }
            batch_bytes = batch_bytes.saturating_add(size);
            batch.push(request);
        }
        if !batch.is_empty() {
            let decoded = run_access_batch(capture, frame, &batch, validate)?;
            for (request, (stage_access, total, truncated)) in batch.iter().zip(decoded) {
                merge_event_stage(&mut results, request.event, stage_access, total, truncated);
            }
        }
    }
    for result in results.values_mut() {
        result.stages.sort_by_key(|entry| entry.stage.vulkan_flag());
    }
    Ok(results)
}

fn plan_profile(
    capture: &Capture,
    frame_entry: &Frame,
    device: &ID3D12Device,
    counters: bool,
) -> Result<Option<D3d12Profiler>, Error> {
    struct PendingPass {
        start: u32,
        frequency: u64,
        suspends: bool,
    }
    let mut writes = BTreeMap::new();
    let mut slots = Vec::new();
    let mut counter_slots = BTreeMap::new();
    let mut next_counters = 0u32;
    let mut pending_passes: BTreeMap<u32, PendingPass> = BTreeMap::new();
    let mut passes: Vec<u32> = Vec::new();
    let mut next = 0u32;
    let mut event = 0u32;
    for submission in &frame_entry.submissions {
        let md::Submission::Execute {
            queue, commands, ..
        } = submission
        else {
            continue;
        };
        let queue_info = capture
            .queues
            .get(queue)
            .ok_or(Error::MissingQueue { queue: queue.raw() })?;
        let measurable =
            matches!(queue_info.desc.queue_type, 0 | 2) && queue_info.timestamp_frequency != 0;
        for command in commands {
            event += 1;
            if !measurable {
                continue;
            }
            let Some(command_kind) = godray_model::profile::direct3d_command(command) else {
                continue;
            };
            match command_kind {
                ProfileCommand::Action(kind) => {
                    let start = next;
                    next = next.checked_add(2).ok_or_else(|| {
                        Error::Windows("Direct3D 12 profile query count exceeds u32".to_owned())
                    })?;
                    writes.insert(
                        event,
                        ProfileWrite {
                            before: Some(start),
                            after: Some(start + 1),
                        },
                    );
                    slots.push(ProfileSlot {
                        event,
                        start,
                        end: start + 1,
                        frequency: queue_info.timestamp_frequency,
                    });
                    if counters
                        && matches!(kind, ProfileKind::Draw | ProfileKind::Dispatch)
                        && queue_info.desc.queue_type == 0
                    {
                        let query = next_counters;
                        next_counters = next_counters.checked_add(1).ok_or_else(|| {
                            Error::Windows(
                                "Direct3D 12 profile counter count exceeds u32".to_owned(),
                            )
                        })?;
                        counter_slots.insert(event, ProfileCounterSlot { query, kind });
                    }
                }
                ProfileCommand::PassBegin => {
                    let flags = if let md::Command::BeginRenderPass { flags, .. } = command {
                        *flags
                    } else {
                        0
                    };
                    if flags & 4 != 0 {
                        let begin = *passes.last().ok_or_else(|| {
                            Error::Windows(
                                "Direct3D 12 profile saw a resuming render pass without a suspended pass"
                                    .to_owned(),
                            )
                        })?;
                        let pending = pending_passes.get_mut(&begin).ok_or_else(|| {
                            Error::Windows(
                                "Direct3D 12 profile is missing suspended render pass state"
                                    .to_owned(),
                            )
                        })?;
                        pending.suspends = flags & 2 != 0;
                        continue;
                    }
                    if !passes.is_empty() {
                        return Err(Error::Windows(
                            "Direct3D 12 profile saw a nested render pass".to_owned(),
                        ));
                    }
                    let start = next;
                    next = next.checked_add(2).ok_or_else(|| {
                        Error::Windows("Direct3D 12 profile query count exceeds u32".to_owned())
                    })?;
                    writes.insert(
                        event,
                        ProfileWrite {
                            before: Some(start),
                            after: None,
                        },
                    );
                    pending_passes.insert(
                        event,
                        PendingPass {
                            start,
                            frequency: queue_info.timestamp_frequency,
                            suspends: flags & 2 != 0,
                        },
                    );
                    passes.push(event);
                }
                ProfileCommand::PassEnd => {
                    let begin = *passes.last().ok_or_else(|| {
                        Error::Windows(
                            "Direct3D 12 profile saw EndRenderPass without BeginRenderPass"
                                .to_owned(),
                        )
                    })?;
                    let suspends = pending_passes
                        .get(&begin)
                        .ok_or_else(|| {
                            Error::Windows(
                                "Direct3D 12 profile is missing render pass begin state".to_owned(),
                            )
                        })?
                        .suspends;
                    if suspends {
                        continue;
                    }
                    passes.pop();
                    let pass = pending_passes.remove(&begin).ok_or_else(|| {
                        Error::Windows(
                            "Direct3D 12 profile is missing render pass begin state".to_owned(),
                        )
                    })?;
                    writes.insert(
                        event,
                        ProfileWrite {
                            before: None,
                            after: Some(pass.start + 1),
                        },
                    );
                    slots.push(ProfileSlot {
                        event: begin,
                        start: pass.start,
                        end: pass.start + 1,
                        frequency: pass.frequency,
                    });
                }
            }
        }
    }
    if !passes.is_empty() {
        return Err(Error::Windows(
            "Direct3D 12 profile frame ends with an unterminated render pass".to_owned(),
        ));
    }
    if slots.is_empty() {
        return Ok(None);
    }
    let desc = D3D12_QUERY_HEAP_DESC {
        Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
        Count: next,
        NodeMask: 0,
    };
    let mut heap: Option<ID3D12QueryHeap> = None;
    unsafe { device.CreateQueryHeap(&desc, &mut heap) }
        .map_err(windows_error("CreateQueryHeap"))?;
    let heap = heap.ok_or_else(|| {
        Error::Windows("Direct3D 12 profile CreateQueryHeap returned no heap".to_owned())
    })?;
    let readback = create_buffer(
        device,
        md::HeapType::Readback,
        u64::from(next) * 8,
        D3D12_RESOURCE_STATE_COPY_DEST,
    )?;
    let counters = if counter_slots.is_empty() {
        None
    } else {
        let desc = D3D12_QUERY_HEAP_DESC {
            Type: D3D12_QUERY_HEAP_TYPE_PIPELINE_STATISTICS,
            Count: next_counters,
            NodeMask: 0,
        };
        let mut heap: Option<ID3D12QueryHeap> = None;
        unsafe { device.CreateQueryHeap(&desc, &mut heap) }
            .map_err(windows_error("CreateQueryHeap"))?;
        let heap = heap.ok_or_else(|| {
            Error::Windows(
                "Direct3D 12 profile CreateQueryHeap returned no counter heap".to_owned(),
            )
        })?;
        let stride = std::mem::size_of::<D3D12_QUERY_DATA_PIPELINE_STATISTICS>() as u64;
        let readback = create_buffer(
            device,
            md::HeapType::Readback,
            u64::from(next_counters) * stride,
            D3D12_RESOURCE_STATE_COPY_DEST,
        )?;
        Some(D3d12ProfileCounters {
            heap,
            readback,
            queries: counter_slots,
            count: next_counters,
        })
    };
    Ok(Some(D3d12Profiler {
        heap,
        readback,
        writes,
        slots,
        counters,
    }))
}

fn finish_profile(state: &mut ReplayState) -> Result<Option<Vec<ProfileSample>>, Error> {
    let Some(profile) = state.profile.take() else {
        return Ok(None);
    };
    let count = profile
        .slots
        .iter()
        .map(|slot| slot.end.max(slot.start) + 1)
        .max()
        .unwrap_or(0);
    state.wait_queues_idle()?;
    let stride = std::mem::size_of::<D3D12_QUERY_DATA_PIPELINE_STATISTICS>() as u64;
    if count != 0
        || profile
            .counters
            .as_ref()
            .is_some_and(|counters| counters.count != 0)
    {
        state.internal.begin()?;
        let list = state.internal.list.clone();
        if count != 0 {
            unsafe {
                list.ResolveQueryData(
                    &profile.heap,
                    D3D12_QUERY_TYPE_TIMESTAMP,
                    0,
                    count,
                    &profile.readback,
                    0,
                )
            };
        }
        if let Some(counters) = &profile.counters
            && counters.count != 0
        {
            unsafe {
                list.ResolveQueryData(
                    &counters.heap,
                    D3D12_QUERY_TYPE_PIPELINE_STATISTICS,
                    0,
                    counters.count,
                    &counters.readback,
                    0,
                )
            };
        }
        state.internal.close()?;
        state.internal.finish()?;
    }
    let data = map_read(&profile.readback, u64::from(count) * 8)?;
    let read = |index: u32| -> Option<u64> {
        let offset = index as usize * 8;
        let bytes = data.get(offset..offset + 8)?;
        Some(u64::from_le_bytes(bytes.try_into().ok()?))
    };
    let counter_data = match &profile.counters {
        Some(counters) if counters.count != 0 => Some(map_read(
            &counters.readback,
            u64::from(counters.count) * stride,
        )?),
        _ => None,
    };
    let mut samples = Vec::with_capacity(profile.slots.len());
    let stride = std::mem::size_of::<D3D12_QUERY_DATA_PIPELINE_STATISTICS>();
    for slot in &profile.slots {
        let nanos = match (read(slot.start), read(slot.end)) {
            (Some(start), Some(end)) if slot.frequency != 0 => {
                Some(end.saturating_sub(start) as f64 * 1_000_000_000.0 / slot.frequency as f64)
            }
            _ => None,
        };
        let counters = match (
            counter_data.as_deref(),
            profile
                .counters
                .as_ref()
                .and_then(|counters| counters.queries.get(&slot.event)),
        ) {
            (Some(bytes), Some(counter)) => {
                let start = counter.query as usize * stride;
                match bytes.get(start..start + stride) {
                    Some(entry) => {
                        let mut values = [0u64; 11];
                        for (index, value) in values.iter_mut().enumerate() {
                            let offset = index * 8;
                            *value = u64::from_le_bytes(
                                entry[offset..offset + 8].try_into().expect("eight bytes"),
                            );
                        }
                        godray_model::profile::pipeline_statistics(&values, counter.kind)
                    }
                    None => Vec::new(),
                }
            }
            _ => Vec::new(),
        };
        samples.push(ProfileSample {
            event: slot.event,
            nanos,
            counters,
        });
    }
    Ok(Some(samples))
}

fn instrumentation_kind(command: &md::Command) -> Option<&'static str> {
    match command {
        md::Command::DrawInstanced { .. } => Some("draw"),
        md::Command::DrawIndexedInstanced { .. } => Some("draw-indexed"),
        md::Command::Dispatch { .. } => Some("dispatch"),
        md::Command::DispatchMesh { .. } => Some("dispatch-mesh"),
        md::Command::ExecuteIndirect { .. } => Some("execute-indirect"),
        _ => None,
    }
}

fn prepare_instrumentation(state: &mut ReplayState, frame_entry: &Frame) -> Result<(), Error> {
    let capacity = u32::try_from(
        frame_entry
            .commands()
            .filter(|command| instrumentation_kind(command).is_some())
            .count(),
    )
    .map_err(|_| {
        Error::Windows("Direct3D 12 instrumentation event count exceeds u32".to_owned())
    })?;
    if capacity == 0 {
        return Ok(());
    }
    let mut heap: Option<ID3D12QueryHeap> = None;
    unsafe {
        state.device.CreateQueryHeap(
            &D3D12_QUERY_HEAP_DESC {
                Type: D3D12_QUERY_HEAP_TYPE_PIPELINE_STATISTICS,
                Count: capacity,
                NodeMask: 0,
            },
            &mut heap,
        )
    }
    .map_err(windows_error("CreateQueryHeap"))?;
    let heap = heap.ok_or_else(|| {
        Error::Windows("Direct3D 12 CreateQueryHeap returned no query heap".to_owned())
    })?;
    let bytes = u64::from(capacity)
        .checked_mul(std::mem::size_of::<D3D12_QUERY_DATA_PIPELINE_STATISTICS>() as u64)
        .ok_or_else(|| {
            Error::Windows("Direct3D 12 instrumentation readback overflow".to_owned())
        })?;
    let readback = create_buffer(
        &state.device,
        md::HeapType::Readback,
        bytes,
        D3D12_RESOURCE_STATE_COPY_DEST,
    )?;
    state.instrumentation = Some(InstrumentationState {
        heap,
        readback,
        capacity,
        next: 0,
        events: Vec::new(),
    });
    Ok(())
}

fn finish_instrumentation(
    state: &mut ReplayState,
    frame: u32,
) -> Result<InstrumentationReport, Error> {
    let Some(instrumentation) = state.instrumentation.take() else {
        return Ok(InstrumentationReport {
            frame,
            events: Vec::new(),
            validation: None,
        });
    };
    let mut events = Vec::with_capacity(instrumentation.events.len());
    if instrumentation.next != 0 {
        state.wait_queues_idle()?;
        state.internal.begin()?;
        let list = state.internal.list.clone();
        unsafe {
            list.ResolveQueryData(
                &instrumentation.heap,
                D3D12_QUERY_TYPE_PIPELINE_STATISTICS,
                0,
                instrumentation.next,
                &instrumentation.readback,
                0,
            )
        };
        state.internal.close()?;
        state.internal.finish()?;
        let stride = std::mem::size_of::<D3D12_QUERY_DATA_PIPELINE_STATISTICS>() as u64;
        let bytes = map_read(
            &instrumentation.readback,
            stride
                .checked_mul(u64::from(instrumentation.next))
                .ok_or_else(|| {
                    Error::Windows("Direct3D 12 instrumentation readback overflow".to_owned())
                })?,
        )?;
        for &(event, kind, query) in &instrumentation.events {
            let start = usize::try_from(u64::from(query) * stride).map_err(|_| {
                Error::Windows("Direct3D 12 instrumentation query offset overflows".to_owned())
            })?;
            let entry = bytes.get(start..start + stride as usize).ok_or_else(|| {
                Error::Windows("Direct3D 12 instrumentation readback is truncated".to_owned())
            })?;
            let read = |index: usize| -> u64 {
                u64::from_le_bytes(
                    entry[index * 8..index * 8 + 8]
                        .try_into()
                        .expect("eight bytes"),
                )
            };
            events.push(InstrumentationEvent {
                event,
                kind,
                metrics: std::array::from_fn(read),
            });
        }
    }
    Ok(InstrumentationReport {
        frame,
        events,
        validation: None,
    })
}

pub fn instrumentation(
    capture: &Capture,
    frame: u32,
    validate: bool,
) -> Result<InstrumentationReport, Error> {
    let frame_ref = capture.check_replayable(frame)?;
    let mut state = ReplayState::create(capture, frame, validate)?;
    initialize_frame_state(&mut state, capture, frame)?;
    prepare_instrumentation(&mut state, frame_ref)?;
    upload_start(&mut state, capture, frame)?;
    run_commands(&mut state, capture, frame, frame_ref)?;
    let mut report = finish_instrumentation(&mut state, frame)?;
    report.validation = match &state.info_queue {
        Some(info) => Some(collect_validation(info)?),
        None => None,
    };
    Ok(report)
}

pub fn profile(
    capture: &Capture,
    frame: u32,
    validate: bool,
    counters: bool,
) -> Result<Profile, Error> {
    let frame_ref = capture.check_replayable(frame)?;
    let total = std::time::Instant::now();
    let phase_start = std::time::Instant::now();
    let mut state = ReplayState::create(capture, frame, validate)?;
    seed_video_reference_frames(&mut state, capture, frame)?;
    let create_nanos = phase_start.elapsed().as_nanos() as u64;
    let phase_start = std::time::Instant::now();
    apply_initial_tile_mappings(&state, capture, frame)?;
    sync_frame_states(&mut state, capture, frame)?;
    let sync_nanos = phase_start.elapsed().as_nanos() as u64;
    let phase_start = std::time::Instant::now();
    upload_start(&mut state, capture, frame)?;
    let upload_nanos = phase_start.elapsed().as_nanos() as u64;
    state.profile = plan_profile(capture, frame_ref, &state.device, counters)?;
    let phase_start = std::time::Instant::now();
    run_commands(&mut state, capture, frame, frame_ref)?;
    let samples = finish_profile(&mut state)?;
    let replay_nanos = phase_start.elapsed().as_nanos() as u64;
    let total_nanos = total.elapsed().as_nanos() as u64;
    let validation = match &state.info_queue {
        Some(info) => Some(collect_validation(info)?),
        None => None,
    };
    let mut diagnostics = Vec::new();
    if counters
        && !samples
            .as_ref()
            .is_some_and(|samples| samples.iter().any(|sample| !sample.counters.is_empty()))
    {
        diagnostics.push(
            "profile --counters found no counters for this frame; the device or queue family may not support the requested counters".to_owned(),
        );
    }
    Ok(Profile {
        frame,
        phases: vec![
            ProfilePhase {
                name: "create",
                nanos: create_nanos,
            },
            ProfilePhase {
                name: "sync",
                nanos: sync_nanos,
            },
            ProfilePhase {
                name: "upload",
                nanos: upload_nanos,
            },
            ProfilePhase {
                name: "replay",
                nanos: replay_nanos,
            },
        ],
        commands: frame_ref.commands().count(),
        resources: capture.resources.len(),
        submissions: frame_ref.submissions.len(),
        total_nanos,
        validation,
        samples,
        diagnostics,
    })
}
