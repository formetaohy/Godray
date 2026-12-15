use std::collections::BTreeMap;
use std::ffi::c_void;

use lampas_core::ObjectId;
use lampas_model::ContentStage;
use lampas_model::direct3d::{BufferHeap, Command, Submission};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC, D3D12_COMMAND_QUEUE_FLAG_NONE,
    D3D12_CPU_PAGE_PROPERTY_UNKNOWN, D3D12_FENCE_FLAG_NONE, D3D12_HEAP_FLAG_NONE,
    D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE, D3D12_HEAP_TYPE_DEFAULT, D3D12_HEAP_TYPE_READBACK,
    D3D12_HEAP_TYPE_UPLOAD, D3D12_MEMORY_POOL_UNKNOWN, D3D12_RANGE, D3D12_RESOURCE_BARRIER,
    D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER,
    D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE,
    D3D12_RESOURCE_STATE_GENERIC_READ, D3D12_RESOURCE_STATES, D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
    D3D12CreateDevice, ID3D12CommandAllocator, ID3D12CommandQueue, ID3D12CommandQueue_Vtbl,
    ID3D12Device, ID3D12Fence, ID3D12GraphicsCommandList, ID3D12GraphicsCommandList_Vtbl,
    ID3D12PipelineState, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::Interface;

use crate::file::{Capture, Error};

#[derive(Clone, Debug, Default)]
pub struct Comparison {
    pub resources: usize,
    pub bytes: u64,
    pub differing: u64,
    pub differing_resources: Vec<u32>,
    pub identical: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RawBarrier {
    kind: i32,
    flags: i32,
    resource: *mut c_void,
    subresource: u32,
    state_before: i32,
    state_after: i32,
    padding: u32,
}

fn transition(
    resource: *mut c_void,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> RawBarrier {
    RawBarrier {
        kind: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION.0,
        flags: 0,
        resource,
        subresource: 0,
        state_before: before.0,
        state_after: after.0,
        padding: 0,
    }
}

fn heap_type(heap: BufferHeap) -> D3D12_HEAP_TYPE {
    match heap {
        BufferHeap::Default => D3D12_HEAP_TYPE_DEFAULT,
        BufferHeap::Upload => D3D12_HEAP_TYPE_UPLOAD,
        BufferHeap::Readback => D3D12_HEAP_TYPE_READBACK,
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
        unsafe { execute_lists(&self.queue, &[Interface::as_raw(&self.list)]) };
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

    fn barriers(&self, barriers: &[RawBarrier]) {
        if !barriers.is_empty() {
            unsafe { barrier_list(Interface::as_raw(&self.list), barriers) };
        }
    }

    fn create_buffer(
        &self,
        heap: BufferHeap,
        size: u64,
        initial: D3D12_RESOURCE_STATES,
    ) -> Result<ID3D12Resource, Error> {
        create_buffer(&self.device, heap, size, initial)
    }
}

fn windows_error(operation: &'static str) -> impl Fn(windows::core::Error) -> Error {
    move |error| Error::Windows(format!("{operation} failed: {error}"))
}

unsafe fn execute_lists(queue: &ID3D12CommandQueue, lists: &[*mut c_void]) {
    let raw = Interface::as_raw(queue);
    let vtable = unsafe { *(raw as *const *const ID3D12CommandQueue_Vtbl) };
    unsafe { ((*vtable).ExecuteCommandLists)(raw, lists.len() as u32, lists.as_ptr()) };
}

unsafe fn barrier_list(list: *mut c_void, barriers: &[RawBarrier]) {
    let vtable = unsafe { *(list as *const *const ID3D12GraphicsCommandList_Vtbl) };
    unsafe {
        ((*vtable).ResourceBarrier)(
            list,
            barriers.len() as u32,
            barriers.as_ptr().cast::<D3D12_RESOURCE_BARRIER>(),
        )
    };
}

unsafe fn copy_region(
    list: *mut c_void,
    destination: *mut c_void,
    destination_offset: u64,
    source: *mut c_void,
    source_offset: u64,
    size: u64,
) {
    let vtable = unsafe { *(list as *const *const ID3D12GraphicsCommandList_Vtbl) };
    unsafe {
        ((*vtable).CopyBufferRegion)(
            list,
            destination,
            destination_offset,
            source,
            source_offset,
            size,
        )
    };
}

fn create_buffer(
    device: &ID3D12Device,
    heap: BufferHeap,
    size: u64,
    initial: D3D12_RESOURCE_STATES,
) -> Result<ID3D12Resource, Error> {
    let properties = D3D12_HEAP_PROPERTIES {
        Type: heap_type(heap),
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

pub fn replay(capture: &Capture, frame: u32, compare: bool) -> Result<Comparison, Error> {
    let submission = capture.check_replayable(frame)?;
    let mut device = Device::create(capture)?;
    let mut resources = BTreeMap::new();
    let mut ids = Vec::new();
    for command in &submission.commands {
        match command {
            Command::CopyBufferRegion {
                destination,
                source,
                ..
            } => {
                ids.push(*destination);
                ids.push(*source);
            }
            Command::BufferBarrier { buffer, .. } => ids.push(*buffer),
        }
    }
    ids.sort();
    ids.dedup();
    for id in &ids {
        if resources.contains_key(id) {
            continue;
        }
        let record = capture.resource(*id)?;
        let initial = D3D12_RESOURCE_STATES(record.buffer.initial_state as i32);
        let resource = device.create_buffer(record.buffer.heap, record.buffer.size, initial)?;
        resources.insert(
            *id,
            ReplayResource {
                resource,
                heap: record.buffer.heap,
                size: record.buffer.size,
                state: record.buffer.initial_state,
            },
        );
    }
    upload_start(capture, frame, &mut device, &mut resources, &ids)?;
    run_commands(&mut device, submission, &mut resources)?;
    let end_ids: Vec<ObjectId> = ids
        .iter()
        .copied()
        .filter(|id| capture.content(frame, *id, ContentStage::End).is_some())
        .collect();
    compare_end(capture, frame, &mut device, &resources, &end_ids, compare)
}

struct ReplayResource {
    resource: ID3D12Resource,
    heap: BufferHeap,
    size: u64,
    state: u32,
}

fn upload_start(
    capture: &Capture,
    frame: u32,
    device: &mut Device,
    resources: &mut BTreeMap<ObjectId, ReplayResource>,
    ids: &[ObjectId],
) -> Result<(), Error> {
    let mut staged = Vec::new();
    for id in ids {
        let Some(data) = capture.content(frame, *id, ContentStage::Start) else {
            continue;
        };
        let entry = resources.get_mut(id).expect("replay resource exists");
        if data.len() as u64 != entry.size {
            return Err(Error::Windows(format!(
                "start content for resource {} has {} bytes, expected {}",
                id.raw(),
                data.len(),
                entry.size
            )));
        }
        match entry.heap {
            BufferHeap::Upload | BufferHeap::Readback => map_write(&entry.resource, data)?,
            BufferHeap::Default => {
                let staging = device.create_buffer(
                    BufferHeap::Upload,
                    entry.size,
                    D3D12_RESOURCE_STATE_GENERIC_READ,
                )?;
                map_write(&staging, data)?;
                staged.push((id.raw(), staging));
            }
        }
    }
    if staged.is_empty() {
        return Ok(());
    }
    device.begin()?;
    for (id, staging) in &staged {
        let entry = resources
            .get_mut(&ObjectId::from_raw(*id))
            .expect("replay resource exists");
        let state = D3D12_RESOURCE_STATES(entry.state as i32);
        if state != D3D12_RESOURCE_STATE_COPY_DEST {
            device.barriers(&[transition(
                Interface::as_raw(&entry.resource),
                state,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )]);
        }
        unsafe {
            copy_region(
                Interface::as_raw(&device.list),
                Interface::as_raw(&entry.resource),
                0,
                Interface::as_raw(staging),
                0,
                entry.size,
            );
        }
        if state != D3D12_RESOURCE_STATE_COPY_DEST {
            device.barriers(&[transition(
                Interface::as_raw(&entry.resource),
                D3D12_RESOURCE_STATE_COPY_DEST,
                state,
            )]);
        }
    }
    device.close()?;
    device.finish()?;
    Ok(())
}

fn run_commands(
    device: &mut Device,
    submission: &Submission,
    resources: &mut BTreeMap<ObjectId, ReplayResource>,
) -> Result<(), Error> {
    device.begin()?;
    for command in &submission.commands {
        match command {
            Command::BufferBarrier { buffer, after, .. } => {
                let entry = resources.get_mut(buffer).ok_or(Error::MissingResource {
                    resource: buffer.raw(),
                })?;
                let state = entry.state;
                device.barriers(&[transition(
                    Interface::as_raw(&entry.resource),
                    D3D12_RESOURCE_STATES(state as i32),
                    D3D12_RESOURCE_STATES(*after as i32),
                )]);
                entry.state = *after;
            }
            Command::CopyBufferRegion {
                destination,
                destination_offset,
                source,
                source_offset,
                size,
            } => {
                let destination_entry =
                    resources.get(destination).ok_or(Error::MissingResource {
                        resource: destination.raw(),
                    })?;
                let source_entry = resources.get(source).ok_or(Error::MissingResource {
                    resource: source.raw(),
                })?;
                if destination_offset.saturating_add(*size) > destination_entry.size
                    || source_offset.saturating_add(*size) > source_entry.size
                {
                    return Err(Error::Windows(format!(
                        "copy from resource {} to {} exceeds captured buffer bounds",
                        source.raw(),
                        destination.raw()
                    )));
                }
                unsafe {
                    copy_region(
                        Interface::as_raw(&device.list),
                        Interface::as_raw(&destination_entry.resource),
                        *destination_offset,
                        Interface::as_raw(&source_entry.resource),
                        *source_offset,
                        *size,
                    );
                }
            }
        }
    }
    if !submission.commands.is_empty() {
        device.close()?;
        device.finish()?;
    }
    Ok(())
}

fn compare_end(
    capture: &Capture,
    frame: u32,
    device: &mut Device,
    resources: &BTreeMap<ObjectId, ReplayResource>,
    ids: &[ObjectId],
    compare: bool,
) -> Result<Comparison, Error> {
    device.begin()?;
    let mut readbacks: BTreeMap<ObjectId, (ID3D12Resource, u64)> = BTreeMap::new();
    for id in ids {
        let entry = &resources[id];
        if entry.heap != BufferHeap::Default {
            continue;
        }
        let readback = device.create_buffer(
            BufferHeap::Readback,
            entry.size,
            D3D12_RESOURCE_STATE_COPY_DEST,
        )?;
        let state = D3D12_RESOURCE_STATES(entry.state as i32);
        if state != D3D12_RESOURCE_STATE_COPY_SOURCE {
            device.barriers(&[transition(
                Interface::as_raw(&entry.resource),
                state,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
        }
        unsafe {
            copy_region(
                Interface::as_raw(&device.list),
                Interface::as_raw(&readback),
                0,
                Interface::as_raw(&entry.resource),
                0,
                entry.size,
            );
        }
        if state != D3D12_RESOURCE_STATE_COPY_SOURCE {
            device.barriers(&[transition(
                Interface::as_raw(&entry.resource),
                D3D12_RESOURCE_STATE_COPY_SOURCE,
                state,
            )]);
        }
        readbacks.insert(*id, (readback, entry.size));
    }
    if !readbacks.is_empty() {
        device.close()?;
        device.finish()?;
    }
    let mut comparison = Comparison {
        identical: true,
        ..Default::default()
    };
    for id in ids {
        let Some(captured) = capture.content(frame, *id, ContentStage::End) else {
            continue;
        };
        let entry = &resources[id];
        let actual = if entry.heap == BufferHeap::Default {
            let (readback, size) = &readbacks[id];
            map_read(readback, *size)?
        } else {
            map_read(&entry.resource, entry.size)?
        };
        comparison.resources += 1;
        comparison.bytes += actual.len() as u64;
        if actual != captured {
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
