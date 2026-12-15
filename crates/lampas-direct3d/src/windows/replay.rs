use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::mem::ManuallyDrop;

use lampas_core::ObjectId;
use lampas_model::ContentStage;
use lampas_model::direct3d as md;
use windows::Win32::Foundation::{CloseHandle, HANDLE, RECT, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::{D3D_FEATURE_LEVEL, D3D_PRIMITIVE_TOPOLOGY};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_BOX, D3D12_CLEAR_FLAGS, D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC,
    D3D12_COMMAND_QUEUE_FLAG_NONE, D3D12_CONSTANT_BUFFER_VIEW_DESC, D3D12_CPU_DESCRIPTOR_HANDLE,
    D3D12_DEPTH_STENCIL_VIEW_DESC, D3D12_DESCRIPTOR_HEAP_DESC, D3D12_DESCRIPTOR_HEAP_TYPE,
    D3D12_FENCE_FLAG_NONE, D3D12_GPU_DESCRIPTOR_HANDLE, D3D12_HEAP_FLAG_NONE, D3D12_HEAP_FLAGS,
    D3D12_INDEX_BUFFER_VIEW, D3D12_PLACED_SUBRESOURCE_FOOTPRINT, D3D12_RANGE,
    D3D12_RENDER_TARGET_VIEW_DESC, D3D12_RESOURCE_BARRIER, D3D12_RESOURCE_BARRIER_FLAG_NONE,
    D3D12_RESOURCE_BARRIER_TYPE_ALIASING, D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
    D3D12_RESOURCE_BARRIER_TYPE_UAV, D3D12_RESOURCE_STATE_COPY_DEST,
    D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_GENERIC_READ, D3D12_RESOURCE_STATES,
    D3D12_SAMPLER_DESC, D3D12_SHADER_RESOURCE_VIEW_DESC, D3D12_SUBRESOURCE_FOOTPRINT,
    D3D12_TEXTURE_COPY_LOCATION, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
    D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_UNORDERED_ACCESS_VIEW_DESC,
    D3D12_VERTEX_BUFFER_VIEW, D3D12_VIEWPORT, D3D12CreateDevice, ID3D12CommandAllocator,
    ID3D12CommandQueue, ID3D12DescriptorHeap, ID3D12Device, ID3D12Device_Vtbl, ID3D12Fence,
    ID3D12GraphicsCommandList, ID3D12PipelineState, ID3D12Resource, ID3D12RootSignature,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::Interface;

use crate::file::{Capture, Error};
use crate::windows::texture::{canonical_size, pack_canonical, texture_layouts, unpack_canonical};
use crate::windows::translate::{pipeline, resource, view};

#[derive(Clone, Debug, Default)]
pub struct Comparison {
    pub resources: usize,
    pub bytes: u64,
    pub differing: u64,
    pub differing_resources: Vec<u32>,
    pub identical: bool,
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

struct Device {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    event: Event,
    fence_value: u64,
}

impl Device {
    fn create(capture: &Capture) -> Result<Self, Error> {
        let feature = capture
            .info
            .as_ref()
            .map_or(0xc000, |info| info.feature_level);
        let mut device: Option<ID3D12Device> = None;
        unsafe {
            D3D12CreateDevice(
                None::<&windows::core::IUnknown>,
                D3D_FEATURE_LEVEL(feature as i32),
                &mut device,
            )
        }
        .map_err(|error| Error::Windows(format!("D3D12CreateDevice failed: {error}")))?;
        let device = device
            .ok_or_else(|| Error::Windows("D3D12CreateDevice returned no device".to_owned()))?;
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
        unsafe { list.Close() }.map_err(windows_error("Close"))?;
        let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
            .map_err(windows_error("CreateFence"))?;
        Ok(Self {
            device,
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
        unsafe { self.list.Close() }.map_err(windows_error("Close"))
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
        Ok(())
    }
}

fn windows_error(operation: &'static str) -> impl Fn(windows::core::Error) -> Error {
    move |error| Error::Windows(format!("{operation} failed: {error}"))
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

unsafe fn resource_option(raw: *mut c_void) -> ManuallyDrop<Option<ID3D12Resource>> {
    ManuallyDrop::new(if raw.is_null() {
        None
    } else {
        Some(unsafe { ID3D12Resource::from_raw(raw) })
    })
}

struct ReplayResource {
    resource: ID3D12Resource,
    desc: md::ResourceDesc,
    gpu_base: u64,
    states: Vec<u32>,
}

struct ReplayHeap {
    heap: ID3D12DescriptorHeap,
    desc: md::DescriptorHeapDesc,
    cpu_start: D3D12_CPU_DESCRIPTOR_HANDLE,
    gpu_start: D3D12_GPU_DESCRIPTOR_HANDLE,
    increment: u32,
}

struct ReplayState {
    device: Device,
    resources: BTreeMap<ObjectId, ReplayResource>,
    roots: BTreeMap<ObjectId, ID3D12RootSignature>,
    pipelines: BTreeMap<ObjectId, ID3D12PipelineState>,
    heaps: BTreeMap<ObjectId, ReplayHeap>,
}

impl ReplayState {
    fn create(capture: &Capture, frame: u32) -> Result<Self, Error> {
        let device = Device::create(capture)?;
        let mut state = Self {
            device,
            resources: BTreeMap::new(),
            roots: BTreeMap::new(),
            pipelines: BTreeMap::new(),
            heaps: BTreeMap::new(),
        };
        for (&id, resource) in &capture.resources {
            let replay = create_resource(&state.device.device, &resource.resource)?;
            state.resources.insert(id, replay);
        }
        for (&id, root) in &capture.root_signatures {
            let signature: ID3D12RootSignature = unsafe {
                state
                    .device
                    .device
                    .CreateRootSignature(root.node_mask, &root.blob)
            }
            .map_err(windows_error("CreateRootSignature"))?;
            state.roots.insert(id, signature);
        }
        for (&id, heap) in &capture.descriptor_heaps {
            let descriptor = D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE(heap.heap_type as i32),
                NumDescriptors: heap.num_descriptors,
                Flags: windows::Win32::Graphics::Direct3D12::D3D12_DESCRIPTOR_HEAP_FLAGS(
                    heap.flags as i32,
                ),
                NodeMask: heap.node_mask,
            };
            let created: ID3D12DescriptorHeap =
                unsafe { state.device.device.CreateDescriptorHeap(&descriptor) }
                    .map_err(windows_error("CreateDescriptorHeap"))?;
            let cpu_start = unsafe { created.GetCPUDescriptorHandleForHeapStart() };
            let gpu_start = unsafe { created.GetGPUDescriptorHandleForHeapStart() };
            let increment =
                unsafe {
                    state.device.device.GetDescriptorHandleIncrementSize(
                        D3D12_DESCRIPTOR_HEAP_TYPE(heap.heap_type as i32),
                    )
                };
            state.heaps.insert(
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
        for (&id, desc) in &capture.pipelines {
            let root_raw = desc.root_signature().map_or(std::ptr::null_mut(), |root| {
                state
                    .roots
                    .get(&root)
                    .map_or(std::ptr::null_mut(), Interface::as_raw)
            });
            let pipeline: ID3D12PipelineState = match desc {
                md::PipelineDesc::Graphics(_) => {
                    let built = pipeline::BuiltGraphicsPipeline::build(desc, root_raw)
                        .map_err(Error::Windows)?;
                    unsafe { state.device.device.CreateGraphicsPipelineState(&built.desc) }
                        .map_err(windows_error("CreateGraphicsPipelineState"))?
                }
                md::PipelineDesc::Compute(_) => {
                    let built = pipeline::BuiltComputePipeline::build(desc, root_raw)
                        .map_err(Error::Windows)?;
                    unsafe { state.device.device.CreateComputePipelineState(&built.desc) }
                        .map_err(windows_error("CreateComputePipelineState"))?
                }
            };
            state.pipelines.insert(id, pipeline);
        }
        for (reference, descriptor) in capture.descriptors_for_frame(frame) {
            create_descriptor(&state, reference, descriptor)?;
        }
        Ok(state)
    }

    fn resource_raw(&self, id: ObjectId) -> Result<*mut c_void, Error> {
        self.resources
            .get(&id)
            .map(|entry| Interface::as_raw(&entry.resource))
            .ok_or(Error::MissingResource { resource: id.raw() })
    }

    fn cpu_handle(
        &self,
        reference: md::DescriptorRef,
    ) -> Result<D3D12_CPU_DESCRIPTOR_HANDLE, Error> {
        let heap = self
            .heaps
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
        let heap = self
            .heaps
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
}

fn create_resource(
    device: &ID3D12Device,
    desc: &md::ResourceDesc,
) -> Result<ReplayResource, Error> {
    let windows_desc = resource::resource_to_windows(desc);
    let properties = resource::heap_properties(desc.heap);
    let clear = desc.clear.map(resource::clear_to_windows);
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        device
            .CreateCommittedResource(
                &properties,
                D3D12_HEAP_FLAGS(desc.heap_flags as i32),
                &windows_desc,
                D3D12_RESOURCE_STATES(desc.initial_state as i32),
                clear.as_ref().map(std::ptr::from_ref),
                &mut resource,
            )
            .map_err(windows_error("CreateCommittedResource"))?;
    }
    let resource = resource
        .ok_or_else(|| Error::Windows("CreateCommittedResource returned no resource".to_owned()))?;
    let gpu_base = if desc.is_buffer() {
        unsafe { resource.GetGPUVirtualAddress() }
    } else {
        0
    };
    Ok(ReplayResource {
        resource,
        desc: desc.clone(),
        gpu_base,
        states: vec![desc.initial_state; desc.subresource_count() as usize],
    })
}

fn create_descriptor(
    state: &ReplayState,
    reference: md::DescriptorRef,
    descriptor: &md::Descriptor,
) -> Result<(), Error> {
    let handle = state.cpu_handle(reference)?;
    let device_raw = Interface::as_raw(&state.device.device);
    let vtable = device_vtable(&state.device.device);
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
            let view_desc: Option<D3D12_SHADER_RESOURCE_VIEW_DESC> = desc.map(view::srv_to_windows);
            let pointer = view_desc
                .as_ref()
                .map_or(std::ptr::null(), std::ptr::from_ref);
            unsafe { (vtable.CreateShaderResourceView)(device_raw, raw, pointer, handle) };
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
            let view_desc: Option<D3D12_UNORDERED_ACCESS_VIEW_DESC> =
                desc.map(view::uav_to_windows);
            let pointer = view_desc
                .as_ref()
                .map_or(std::ptr::null(), std::ptr::from_ref);
            unsafe {
                (vtable.CreateUnorderedAccessView)(device_raw, raw, counter, pointer, handle)
            };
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
            let windows_desc: D3D12_SAMPLER_DESC = view::sampler_to_windows(*desc);
            unsafe { (vtable.CreateSampler)(device_raw, &windows_desc, handle) };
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
    let desc = windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_DESC {
        Dimension: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: size.max(1),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: windows::Win32::Graphics::Direct3D12::D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_FLAG_NONE,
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
    let transition = windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_TRANSITION_BARRIER {
        pResource: unsafe { resource_option(resource) },
        Subresource: subresource,
        StateBefore: D3D12_RESOURCE_STATES(before as i32),
        StateAfter: D3D12_RESOURCE_STATES(after as i32),
    };
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER_FLAGS(flags as i32),
        Anonymous: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(transition),
        },
    }
}

fn uav_barrier(resource: *mut c_void) -> D3D12_RESOURCE_BARRIER {
    let uav = windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_UAV_BARRIER {
        pResource: unsafe { resource_option(resource) },
    };
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER_0 {
            UAV: ManuallyDrop::new(uav),
        },
    }
}

fn aliasing_barrier(before: *mut c_void, after: *mut c_void) -> D3D12_RESOURCE_BARRIER {
    let aliasing = windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_ALIASING_BARRIER {
        pResourceBefore: unsafe { resource_option(before) },
        pResourceAfter: unsafe { resource_option(after) },
    };
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_ALIASING,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER_0 {
            Aliasing: ManuallyDrop::new(aliasing),
        },
    }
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

fn upload_start(state: &mut ReplayState, capture: &Capture, frame: u32) -> Result<(), Error> {
    enum Job {
        Buffer {
            id: ObjectId,
            staging: ID3D12Resource,
            size: u64,
        },
        Texture {
            id: ObjectId,
            staging: ID3D12Resource,
            layouts: Vec<crate::windows::texture::TextureLayout>,
        },
    }
    let ids: Vec<ObjectId> = state.resources.keys().copied().collect();
    let mut jobs = Vec::new();
    for id in ids {
        let Some(data) = capture.content(frame, id, ContentStage::Start) else {
            continue;
        };
        let entry = state
            .resources
            .get_mut(&id)
            .ok_or(Error::MissingResource { resource: id.raw() })?;
        if entry.desc.is_buffer() {
            let size = entry.desc.buffer_size().unwrap_or(0);
            if data.len() as u64 != size {
                return Err(Error::Windows(format!(
                    "start content for resource {} has {} bytes, expected {size}",
                    id.raw(),
                    data.len()
                )));
            }
            match entry.desc.heap {
                md::HeapType::Upload | md::HeapType::Readback => map_write(&entry.resource, data)?,
                md::HeapType::Default => {
                    let staging = create_buffer(
                        &state.device.device,
                        md::HeapType::Upload,
                        size,
                        D3D12_RESOURCE_STATE_GENERIC_READ,
                    )?;
                    map_write(&staging, data)?;
                    jobs.push(Job::Buffer { id, staging, size });
                }
            }
        } else {
            let (layouts, total) =
                texture_layouts(&state.device.device, &entry.desc).map_err(Error::Windows)?;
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
                &state.device.device,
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
    state.device.begin()?;
    {
        let device = &state.device;
        for job in &jobs {
            match job {
                Job::Buffer { id, staging, size } => {
                    let entry = state.resources.get(id).expect("replay resource exists");
                    let raw = Interface::as_raw(&entry.resource);
                    let current = entry.states.first().copied().unwrap_or(0);
                    let copy_dest = D3D12_RESOURCE_STATE_COPY_DEST.0 as u32;
                    if current != copy_dest {
                        let barrier = transition_barrier(raw, 0, current, copy_dest, 0);
                        unsafe { device.list.ResourceBarrier(&[barrier]) };
                    }
                    unsafe {
                        device
                            .list
                            .CopyBufferRegion(&entry.resource, 0, staging, 0, *size)
                    };
                    if current != copy_dest {
                        let barrier = transition_barrier(raw, 0, copy_dest, current, 0);
                        unsafe { device.list.ResourceBarrier(&[barrier]) };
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
                    for (index, layout) in layouts.iter().enumerate() {
                        let current = entry.states.get(index).copied().unwrap_or(0);
                        let copy_dest = D3D12_RESOURCE_STATE_COPY_DEST.0 as u32;
                        if current != copy_dest {
                            let barrier =
                                transition_barrier(raw, index as u32, current, copy_dest, 0);
                            unsafe { device.list.ResourceBarrier(&[barrier]) };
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
                        unsafe {
                            device
                                .list
                                .CopyTextureRegion(&destination, 0, 0, 0, &source, None)
                        };
                        if current != copy_dest {
                            let barrier =
                                transition_barrier(raw, index as u32, copy_dest, current, 0);
                            unsafe { device.list.ResourceBarrier(&[barrier]) };
                        }
                    }
                }
            }
        }
    }
    state.device.close()?;
    state.device.finish()?;
    drop(jobs);
    Ok(())
}

fn run_commands(state: &mut ReplayState, submission: &md::Submission) -> Result<(), Error> {
    if submission.commands.is_empty() {
        return Ok(());
    }
    state.device.begin()?;
    for command in &submission.commands {
        match command {
            md::Command::Barrier(md::ResourceBarrier::Transition {
                resource,
                subresource,
                after,
                flags,
                ..
            }) => {
                let entry = state
                    .resources
                    .get_mut(resource)
                    .ok_or(Error::MissingResource {
                        resource: resource.raw(),
                    })?;
                let raw = Interface::as_raw(&entry.resource);
                let count = entry.states.len();
                if *subresource == u32::MAX {
                    for (index, current) in entry.states.iter_mut().enumerate() {
                        let before = *current;
                        if before == *after {
                            continue;
                        }
                        let barrier = transition_barrier(raw, index as u32, before, *after, *flags);
                        unsafe { state.device.list.ResourceBarrier(&[barrier]) };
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
                    let before = entry.states[index];
                    if before != *after {
                        let barrier = transition_barrier(raw, *subresource, before, *after, *flags);
                        unsafe { state.device.list.ResourceBarrier(&[barrier]) };
                        entry.states[index] = *after;
                    }
                }
            }
            md::Command::Barrier(md::ResourceBarrier::Uav { resource }) => {
                let raw = match resource {
                    Some(id) => state.resource_raw(*id)?,
                    None => std::ptr::null_mut(),
                };
                let barrier = uav_barrier(raw);
                unsafe { state.device.list.ResourceBarrier(&[barrier]) };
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
                unsafe { state.device.list.ResourceBarrier(&[barrier]) };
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
                    state.device.list.CopyBufferRegion(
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
                    state.device.list.CopyTextureRegion(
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
                let destination =
                    state
                        .resources
                        .get(destination)
                        .ok_or(Error::MissingResource {
                            resource: destination.raw(),
                        })?;
                let source = state.resources.get(source).ok_or(Error::MissingResource {
                    resource: source.raw(),
                })?;
                unsafe {
                    state
                        .device
                        .list
                        .CopyResource(&destination.resource, &source.resource)
                };
            }
            md::Command::SetPipelineState { pipeline } => match pipeline {
                Some(id) => {
                    let pipeline = state
                        .pipelines
                        .get(id)
                        .ok_or(Error::MissingPipeline { pipeline: id.raw() })?;
                    unsafe { state.device.list.SetPipelineState(pipeline) };
                }
                None => unsafe {
                    state
                        .device
                        .list
                        .SetPipelineState(None::<&ID3D12PipelineState>)
                },
            },
            md::Command::SetDescriptorHeaps { heaps } => {
                let mut values: Vec<Option<ID3D12DescriptorHeap>> = Vec::with_capacity(heaps.len());
                for heap in heaps {
                    let entry = state
                        .heaps
                        .get(heap)
                        .ok_or(Error::MissingDescriptorHeap { heap: heap.raw() })?;
                    values.push(Some(entry.heap.clone()));
                }
                unsafe { state.device.list.SetDescriptorHeaps(&values) };
            }
            md::Command::SetGraphicsRootSignature { root_signature } => match root_signature {
                Some(id) => {
                    let root = state.roots.get(id).ok_or(Error::MissingRootSignature {
                        root_signature: id.raw(),
                    })?;
                    unsafe { state.device.list.SetGraphicsRootSignature(root) };
                }
                None => unsafe {
                    state
                        .device
                        .list
                        .SetGraphicsRootSignature(None::<&ID3D12RootSignature>)
                },
            },
            md::Command::SetComputeRootSignature { root_signature } => match root_signature {
                Some(id) => {
                    let root = state.roots.get(id).ok_or(Error::MissingRootSignature {
                        root_signature: id.raw(),
                    })?;
                    unsafe { state.device.list.SetComputeRootSignature(root) };
                }
                None => unsafe {
                    state
                        .device
                        .list
                        .SetComputeRootSignature(None::<&ID3D12RootSignature>)
                },
            },
            md::Command::SetGraphicsRootDescriptorTable {
                root_parameter,
                base,
            } => {
                let handle = state.gpu_handle(*base)?;
                unsafe {
                    state
                        .device
                        .list
                        .SetGraphicsRootDescriptorTable(*root_parameter, handle)
                };
            }
            md::Command::SetComputeRootDescriptorTable {
                root_parameter,
                base,
            } => {
                let handle = state.gpu_handle(*base)?;
                unsafe {
                    state
                        .device
                        .list
                        .SetComputeRootDescriptorTable(*root_parameter, handle)
                };
            }
            md::Command::SetGraphicsRoot32BitConstant {
                root_parameter,
                value,
                offset,
            } => unsafe {
                state
                    .device
                    .list
                    .SetGraphicsRoot32BitConstant(*root_parameter, *value, *offset)
            },
            md::Command::SetComputeRoot32BitConstant {
                root_parameter,
                value,
                offset,
            } => unsafe {
                state
                    .device
                    .list
                    .SetComputeRoot32BitConstant(*root_parameter, *value, *offset)
            },
            md::Command::SetGraphicsRoot32BitConstants {
                root_parameter,
                values,
                offset,
            } => unsafe {
                state.device.list.SetGraphicsRoot32BitConstants(
                    *root_parameter,
                    values.len() as u32,
                    values.as_ptr().cast(),
                    *offset,
                )
            },
            md::Command::SetComputeRoot32BitConstants {
                root_parameter,
                values,
                offset,
            } => unsafe {
                state.device.list.SetComputeRoot32BitConstants(
                    *root_parameter,
                    values.len() as u32,
                    values.as_ptr().cast(),
                    *offset,
                )
            },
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
                let entry = state
                    .resources
                    .get(resource)
                    .ok_or(Error::MissingResource {
                        resource: resource.raw(),
                    })?;
                let address = entry.gpu_base + *offset;
                match (graphics, kind) {
                    (true, md::RootBufferViewKind::ConstantBuffer) => unsafe {
                        state
                            .device
                            .list
                            .SetGraphicsRootConstantBufferView(*root_parameter, address)
                    },
                    (true, md::RootBufferViewKind::ShaderResource) => unsafe {
                        state
                            .device
                            .list
                            .SetGraphicsRootShaderResourceView(*root_parameter, address)
                    },
                    (true, md::RootBufferViewKind::UnorderedAccess) => unsafe {
                        state
                            .device
                            .list
                            .SetGraphicsRootUnorderedAccessView(*root_parameter, address)
                    },
                    (false, md::RootBufferViewKind::ConstantBuffer) => unsafe {
                        state
                            .device
                            .list
                            .SetComputeRootConstantBufferView(*root_parameter, address)
                    },
                    (false, md::RootBufferViewKind::ShaderResource) => unsafe {
                        state
                            .device
                            .list
                            .SetComputeRootShaderResourceView(*root_parameter, address)
                    },
                    (false, md::RootBufferViewKind::UnorderedAccess) => unsafe {
                        state
                            .device
                            .list
                            .SetComputeRootUnorderedAccessView(*root_parameter, address)
                    },
                }
            }
            md::Command::IASetPrimitiveTopology { topology } => unsafe {
                state
                    .device
                    .list
                    .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(*topology as i32))
            },
            md::Command::IASetVertexBuffers { start_slot, views } => {
                let mut converted = Vec::with_capacity(views.len());
                for view in views {
                    let entry =
                        state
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
                unsafe { state.device.list.IASetVertexBuffers(*start_slot, slice) };
            }
            md::Command::IASetIndexBuffer { view } => {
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
                unsafe { state.device.list.IASetIndexBuffer(Some(&converted)) };
            }
            md::Command::RSSetViewports { viewports } => {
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
                    unsafe { state.device.list.RSSetViewports(&converted) };
                }
            }
            md::Command::RSSetScissorRects { rects } => {
                let converted = rects_to_windows(rects);
                if !converted.is_empty() {
                    unsafe { state.device.list.RSSetScissorRects(&converted) };
                }
            }
            md::Command::OMSetBlendFactor { factor } => unsafe {
                state.device.list.OMSetBlendFactor(Some(factor))
            },
            md::Command::OMSetStencilRef { value } => unsafe {
                state.device.list.OMSetStencilRef(*value)
            },
            md::Command::OMSetRenderTargets {
                render_targets,
                depth_stencil,
            } => {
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
                    state.device.list.OMSetRenderTargets(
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
                    state.device.list.ClearDepthStencilView(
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
            }
            md::Command::ClearRenderTargetView { view, color, rects } => {
                let handle = state.cpu_handle(*view)?;
                let converted = rects_to_windows(rects);
                unsafe {
                    state.device.list.ClearRenderTargetView(
                        handle,
                        color,
                        if converted.is_empty() {
                            None
                        } else {
                            Some(converted.as_slice())
                        },
                    )
                };
            }
            md::Command::ClearUnorderedAccessViewUint {
                gpu_view,
                cpu_view,
                resource,
                values,
                rects,
            } => {
                let gpu = state.gpu_handle(*gpu_view)?;
                let cpu = state.cpu_handle(*cpu_view)?;
                let entry = state
                    .resources
                    .get(resource)
                    .ok_or(Error::MissingResource {
                        resource: resource.raw(),
                    })?;
                let converted = rects_to_windows(rects);
                unsafe {
                    state.device.list.ClearUnorderedAccessViewUint(
                        gpu,
                        cpu,
                        &entry.resource,
                        values,
                        &converted,
                    )
                };
            }
            md::Command::ClearUnorderedAccessViewFloat {
                gpu_view,
                cpu_view,
                resource,
                values,
                rects,
            } => {
                let gpu = state.gpu_handle(*gpu_view)?;
                let cpu = state.cpu_handle(*cpu_view)?;
                let entry = state
                    .resources
                    .get(resource)
                    .ok_or(Error::MissingResource {
                        resource: resource.raw(),
                    })?;
                let converted = rects_to_windows(rects);
                unsafe {
                    state.device.list.ClearUnorderedAccessViewFloat(
                        gpu,
                        cpu,
                        &entry.resource,
                        values,
                        &converted,
                    )
                };
            }
            md::Command::DrawInstanced {
                vertex_count_per_instance,
                instance_count,
                start_vertex_location,
                start_instance_location,
            } => unsafe {
                state.device.list.DrawInstanced(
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
                state.device.list.DrawIndexedInstanced(
                    *index_count_per_instance,
                    *instance_count,
                    *start_index_location,
                    *base_vertex_location,
                    *start_instance_location,
                )
            },
            md::Command::Dispatch { x, y, z } => unsafe { state.device.list.Dispatch(*x, *y, *z) },
        }
    }
    state.device.close()?;
    state.device.finish()?;
    Ok(())
}

fn compare_end(
    state: &mut ReplayState,
    capture: &Capture,
    frame: u32,
    compare: bool,
) -> Result<Comparison, Error> {
    enum Pending {
        Buffer {
            id: ObjectId,
            readback: ID3D12Resource,
            size: u64,
        },
        Texture {
            id: ObjectId,
            readback: ID3D12Resource,
            layouts: Vec<crate::windows::texture::TextureLayout>,
            total: u64,
        },
    }
    let ids: Vec<ObjectId> = capture
        .contents
        .keys()
        .filter(|(candidate, _, stage)| *candidate == frame && *stage == ContentStage::End)
        .map(|(_, resource, _)| *resource)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut direct = BTreeMap::new();
    let mut pending = Vec::new();
    for id in &ids {
        let entry = state
            .resources
            .get(id)
            .ok_or(Error::MissingResource { resource: id.raw() })?;
        if entry.desc.is_buffer() {
            let size = entry.desc.buffer_size().unwrap_or(0);
            if entry.desc.heap != md::HeapType::Default {
                direct.insert(*id, map_read(&entry.resource, size)?);
                continue;
            }
            if size == 0 {
                direct.insert(*id, Vec::new());
                continue;
            }
            let readback = create_buffer(
                &state.device.device,
                md::HeapType::Readback,
                size,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )?;
            pending.push(Pending::Buffer {
                id: *id,
                readback,
                size,
            });
        } else {
            let (layouts, total) =
                texture_layouts(&state.device.device, &entry.desc).map_err(Error::Windows)?;
            let readback = create_buffer(
                &state.device.device,
                md::HeapType::Readback,
                total,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )?;
            pending.push(Pending::Texture {
                id: *id,
                readback,
                layouts,
                total,
            });
        }
    }
    if !pending.is_empty() {
        state.device.begin()?;
        {
            let device = &state.device;
            for item in &pending {
                match item {
                    Pending::Buffer { id, readback, size } => {
                        let entry = state.resources.get(id).expect("replay resource exists");
                        let raw = Interface::as_raw(&entry.resource);
                        let current = entry.states.first().copied().unwrap_or(0);
                        let copy_source = D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32;
                        if current != copy_source {
                            let barrier = transition_barrier(raw, 0, current, copy_source, 0);
                            unsafe { device.list.ResourceBarrier(&[barrier]) };
                        }
                        unsafe {
                            device
                                .list
                                .CopyBufferRegion(readback, 0, &entry.resource, 0, *size)
                        };
                        if current != copy_source {
                            let barrier = transition_barrier(raw, 0, copy_source, current, 0);
                            unsafe { device.list.ResourceBarrier(&[barrier]) };
                        }
                    }
                    Pending::Texture {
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
                            if current != copy_source {
                                let barrier =
                                    transition_barrier(raw, index as u32, current, copy_source, 0);
                                unsafe { device.list.ResourceBarrier(&[barrier]) };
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
                            unsafe {
                                device
                                    .list
                                    .CopyTextureRegion(&destination, 0, 0, 0, &source, None)
                            };
                            if current != copy_source {
                                let barrier =
                                    transition_barrier(raw, index as u32, copy_source, current, 0);
                                unsafe { device.list.ResourceBarrier(&[barrier]) };
                            }
                        }
                    }
                }
            }
        }
        state.device.close()?;
        state.device.finish()?;
    }
    let mut actual = direct;
    for item in pending {
        match item {
            Pending::Buffer { id, readback, size } => {
                actual.insert(id, map_read(&readback, size)?);
            }
            Pending::Texture {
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
        }
    }
    let mut comparison = Comparison {
        identical: true,
        ..Default::default()
    };
    for id in ids {
        let Some(captured) = capture.content(frame, id, ContentStage::End) else {
            continue;
        };
        let Some(actual) = actual.get(&id) else {
            continue;
        };
        comparison.resources += 1;
        comparison.bytes += actual.len() as u64;
        if actual.as_slice() != captured {
            comparison.identical = false;
            let differing = actual
                .iter()
                .zip(captured.iter())
                .filter(|(left, right)| left != right)
                .count() as u64
                + actual.len().abs_diff(captured.len()) as u64;
            comparison.differing += differing;
            comparison.differing_resources.push(id.raw());
        }
    }
    if !compare {
        comparison.identical = true;
    }
    Ok(comparison)
}

pub fn replay(capture: &Capture, frame: u32, compare: bool) -> Result<Comparison, Error> {
    let submission = capture.check_replayable(frame)?;
    let mut state = ReplayState::create(capture, frame)?;
    upload_start(&mut state, capture, frame)?;
    run_commands(&mut state, submission)?;
    compare_end(&mut state, capture, frame, compare)
}
