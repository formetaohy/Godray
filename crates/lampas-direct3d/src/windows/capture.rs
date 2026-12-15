use std::collections::BTreeMap;
use std::ffi::{OsStr, c_void};
use std::fs;
use std::mem::ManuallyDrop;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use lampas_core::ObjectId;
use lampas_model::ContentStage;
use lampas_model::direct3d as md;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_CLEAR_VALUE, D3D12_COMMAND_QUEUE_DESC, D3D12_CPU_DESCRIPTOR_HANDLE,
    D3D12_CPU_PAGE_PROPERTY_UNKNOWN, D3D12_DESCRIPTOR_HEAP_DESC, D3D12_FENCE_FLAG_NONE,
    D3D12_GPU_DESCRIPTOR_HANDLE, D3D12_HEAP_FLAG_NONE, D3D12_HEAP_FLAGS, D3D12_HEAP_PROPERTIES,
    D3D12_MEMORY_POOL_UNKNOWN, D3D12_RANGE, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER,
    D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE,
    D3D12_RESOURCE_STATES, D3D12_TEXTURE_COPY_LOCATION, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
    D3D12_TEXTURE_LAYOUT_ROW_MAJOR, ID3D12CommandAllocator, ID3D12CommandQueue,
    ID3D12CommandQueue_Vtbl, ID3D12DescriptorHeap, ID3D12DescriptorHeap_Vtbl, ID3D12Device,
    ID3D12Device_Vtbl, ID3D12Fence, ID3D12Fence_Vtbl, ID3D12GraphicsCommandList,
    ID3D12GraphicsCommandList_Vtbl, ID3D12PipelineState, ID3D12PipelineState_Vtbl, ID3D12Resource,
    ID3D12Resource_Vtbl, ID3D12RootSignature, ID3D12RootSignature_Vtbl,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{GUID, HRESULT, Interface, w};

use crate::windows::texture::{pack_canonical, texture_layouts};
use crate::windows::translate::{pipeline, resource, view};

const CAPTURE_ACTIVE_ENV: &str = "LAMPAS_CAPTURE";
const CAPTURE_PATH_ENV: &str = "LAMPAS_CAPTURE_PATH";
const CAPTURE_FRAME_ENV: &str = "LAMPAS_CAPTURE_FRAME";
const ALL_SUBRESOURCES: u32 = u32::MAX;

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static FAILURE_PATH: OnceLock<PathBuf> = OnceLock::new();
static ORIGINAL_CREATE_DEVICE: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Device,
    Queue,
    CommandList,
    Resource,
    DescriptorHeap,
    RootSignature,
    PipelineState,
}

impl Kind {
    const fn name(self) -> &'static str {
        match self {
            Self::Device => "device",
            Self::Queue => "queue",
            Self::CommandList => "command list",
            Self::Resource => "resource",
            Self::DescriptorHeap => "descriptor heap",
            Self::RootSignature => "root signature",
            Self::PipelineState => "pipeline state",
        }
    }
}

#[repr(C)]
struct Wrapper {
    vtable: *const usize,
    kind: Kind,
    inner: *mut c_void,
    refs: AtomicU32,
    object_id: u32,
    commands: Mutex<Vec<md::Command>>,
    _storage: Box<[usize]>,
}

struct LiveResource {
    id: ObjectId,
    desc: md::ResourceDesc,
    inner: usize,
    gpu_base: u64,
    states: Vec<u32>,
}

struct LiveHeap {
    id: ObjectId,
    desc: md::DescriptorHeapDesc,
    cpu_start: usize,
    gpu_start: u64,
    increment: u32,
}

struct Internal {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    event: Event,
    value: u64,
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
    path: PathBuf,
    first: u32,
    last: u32,
}

struct State {
    settings: Settings,
    device_inner: usize,
    next_id: u32,
    frames: u32,
    finished: bool,
    records: Vec<md::Record>,
    resources: BTreeMap<u32, LiveResource>,
    heaps: BTreeMap<u32, LiveHeap>,
    descriptors: BTreeMap<(u32, u32), md::Descriptor>,
    internal: Option<Internal>,
}

impl State {
    fn resolve_cpu_handle(
        &self,
        handle: D3D12_CPU_DESCRIPTOR_HANDLE,
    ) -> Result<(u32, u32), String> {
        for heap in self.heaps.values() {
            if heap.increment == 0 || handle.ptr < heap.cpu_start {
                continue;
            }
            let offset = handle.ptr - heap.cpu_start;
            if !offset.is_multiple_of(heap.increment as usize) {
                continue;
            }
            let index = offset / heap.increment as usize;
            if index < heap.desc.num_descriptors as usize {
                return Ok((heap.id.raw(), index as u32));
            }
        }
        Err(format!(
            "Direct3D 12 descriptor handle 0x{:x} does not belong to a tracked heap",
            handle.ptr
        ))
    }

    fn resolve_gpu_handle(
        &self,
        handle: D3D12_GPU_DESCRIPTOR_HANDLE,
    ) -> Result<md::DescriptorRef, String> {
        let address = handle.ptr;
        for heap in self.heaps.values() {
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
        Err(format!(
            "Direct3D 12 GPU descriptor handle 0x{address:x} does not belong to a tracked heap"
        ))
    }

    fn resolve_gpu_address(&self, address: u64) -> Result<(ObjectId, u64), String> {
        for resource in self.resources.values() {
            let md::ResourceKind::Buffer { size } = resource.desc.kind else {
                continue;
            };
            if resource.gpu_base == 0 || address < resource.gpu_base {
                continue;
            }
            let offset = address - resource.gpu_base;
            let in_range = if size == 0 {
                offset == 0
            } else {
                offset < size
            };
            if in_range {
                return Ok((resource.id, offset));
            }
        }
        Err(format!(
            "Direct3D 12 GPU virtual address 0x{address:x} does not belong to a captured buffer"
        ))
    }
}

fn state() -> MutexGuard<'static, State> {
    STATE
        .get()
        .expect("direct3d capture state exists")
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn failure_message(message: &str) {
    eprintln!("w {message}");
    let Some(path) = FAILURE_PATH.get() else {
        return;
    };
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".part");
    let temporary = PathBuf::from(temporary);
    let _ = fs::write(&temporary, message);
    let _ = fs::remove_file(path);
    let _ = fs::rename(&temporary, path);
}

fn abort_capture(message: &str) -> ! {
    failure_message(message);
    std::process::abort()
}

fn parse_frame_range(text: &str) -> Option<(u32, u32)> {
    if let Some((first, last)) = text.split_once("..") {
        let first: u32 = first.parse().ok()?;
        let last: u32 = last.parse().ok()?;
        (first > 0 && last >= first).then_some((first, last))
    } else {
        let frame: u32 = text.parse().ok()?;
        (frame > 0).then_some((frame, frame))
    }
}

fn settings_from_environment() -> Option<Settings> {
    if std::env::var_os(CAPTURE_ACTIVE_ENV).as_deref() != Some(OsStr::new("1")) {
        return None;
    }
    let path = std::env::var_os(CAPTURE_PATH_ENV)?;
    let path = PathBuf::from(path);
    let (first, last) = std::env::var(CAPTURE_FRAME_ENV)
        .ok()
        .and_then(|text| parse_frame_range(&text))
        .unwrap_or((1, 1));
    Some(Settings { path, first, last })
}

#[unsafe(no_mangle)]
pub extern "system" fn lampas_direct3d_attach() -> u32 {
    let Some(settings) = settings_from_environment() else {
        return 0;
    };
    let mut failure = settings.path.as_os_str().to_owned();
    failure.push(".failure");
    let _ = FAILURE_PATH.set(PathBuf::from(failure));
    let initial = State {
        settings,
        device_inner: 0,
        next_id: 1,
        frames: 0,
        finished: false,
        records: Vec::new(),
        resources: BTreeMap::new(),
        heaps: BTreeMap::new(),
        descriptors: BTreeMap::new(),
        internal: None,
    };
    if STATE.set(Mutex::new(initial)).is_err() {
        return 0;
    }
    match unsafe { install_iat_hook() } {
        Ok(_) => 0,
        Err(message) => {
            failure_message(&message);
            1
        }
    }
}

unsafe fn install_iat_hook() -> Result<bool, String> {
    let base = unsafe { GetModuleHandleW(None) }
        .map_err(|error| format!("GetModuleHandleW(main) failed: {error}"))?
        .0 as *const u8;
    let pe_offset = unsafe { read_u32(base.add(0x3c)) } as usize;
    if unsafe { read_bytes(base.add(pe_offset), 4) } != b"PE\0\0" {
        return Err("main module has no PE header".to_owned());
    }
    let optional = unsafe { base.add(pe_offset + 24) };
    let magic = unsafe { read_u16(optional) };
    let directory_offset = match magic {
        0x20b => 112,
        0x10b => 96,
        _ => return Err("main module has no supported PE optional header".to_owned()),
    };
    let import_rva = unsafe { read_u32(optional.add(directory_offset + 8)) } as usize;
    if import_rva == 0 {
        return Ok(false);
    }
    let mut patched = false;
    let mut descriptor = unsafe { base.add(import_rva) };
    loop {
        let original_thunk = unsafe { read_u32(descriptor) } as usize;
        let name_rva = unsafe { read_u32(descriptor.add(12)) } as usize;
        let first_thunk = unsafe { read_u32(descriptor.add(16)) } as usize;
        if original_thunk == 0 && name_rva == 0 && first_thunk == 0 {
            break;
        }
        let mut module_name = Vec::new();
        let mut cursor = unsafe { base.add(name_rva) };
        loop {
            let byte = unsafe { *cursor };
            if byte == 0 {
                break;
            }
            module_name.push(byte.to_ascii_lowercase());
            cursor = unsafe { cursor.add(1) };
        }
        if module_name == b"d3d12.dll" {
            let thunk_table = if original_thunk != 0 {
                original_thunk
            } else {
                first_thunk
            };
            let mut index = 0usize;
            loop {
                let thunk = unsafe { read_u64(base.add(thunk_table).add(index * 8)) };
                if thunk == 0 {
                    break;
                }
                if thunk & (1 << 63) == 0 {
                    let hint = unsafe { base.add(thunk as usize + 2) };
                    let mut name = Vec::new();
                    let mut pointer = hint;
                    loop {
                        let byte = unsafe { *pointer };
                        if byte == 0 {
                            break;
                        }
                        name.push(byte);
                        pointer = unsafe { pointer.add(1) };
                    }
                    if name == b"D3D12CreateDevice" {
                        let entry = unsafe { base.add(first_thunk).add(index * 8) } as *mut usize;
                        let current = unsafe { *entry };
                        let original = if current != 0 {
                            current
                        } else {
                            let module =
                                unsafe { LoadLibraryW(w!("d3d12.dll")) }.map_err(|error| {
                                    format!("LoadLibraryW(d3d12.dll) failed: {error}")
                                })?;
                            let proc = unsafe {
                                GetProcAddress(module, windows::core::s!("D3D12CreateDevice"))
                            }
                            .ok_or_else(|| "d3d12.dll exports no D3D12CreateDevice".to_owned())?;
                            proc as usize
                        };
                        let _ = ORIGINAL_CREATE_DEVICE.compare_exchange(
                            0,
                            original,
                            Ordering::AcqRel,
                            Ordering::Acquire,
                        );
                        let mut protection =
                            windows::Win32::System::Memory::PAGE_PROTECTION_FLAGS(0);
                        let ok = unsafe {
                            VirtualProtect(
                                entry.cast(),
                                std::mem::size_of::<usize>(),
                                PAGE_READWRITE,
                                &mut protection,
                            )
                        };
                        ok.map_err(|error| format!("VirtualProtect failed: {error}"))?;
                        unsafe { *entry = create_device_hook as *const () as usize };
                        let _ = unsafe {
                            VirtualProtect(
                                entry.cast(),
                                std::mem::size_of::<usize>(),
                                protection,
                                &mut protection,
                            )
                        };
                        patched = true;
                    }
                }
                index += 1;
            }
        }
        descriptor = unsafe { descriptor.add(20) };
    }
    Ok(patched)
}

unsafe fn read_u16(pointer: *const u8) -> u16 {
    let mut bytes = [0u8; 2];
    unsafe { std::ptr::copy_nonoverlapping(pointer, bytes.as_mut_ptr(), 2) };
    u16::from_le_bytes(bytes)
}

unsafe fn read_u32(pointer: *const u8) -> u32 {
    let mut bytes = [0u8; 4];
    unsafe { std::ptr::copy_nonoverlapping(pointer, bytes.as_mut_ptr(), 4) };
    u32::from_le_bytes(bytes)
}

unsafe fn read_u64(pointer: *const u8) -> u64 {
    let mut bytes = [0u8; 8];
    unsafe { std::ptr::copy_nonoverlapping(pointer, bytes.as_mut_ptr(), 8) };
    u64::from_le_bytes(bytes)
}

unsafe fn read_bytes(pointer: *const u8, length: usize) -> &'static [u8] {
    unsafe { std::slice::from_raw_parts(pointer, length) }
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
    let result = unsafe { original(adapter, level, riid, out) };
    if result.0 < 0 || out.is_null() {
        return result;
    }
    let raw = unsafe { *out };
    if raw.is_null() || riid.is_null() {
        return result;
    }
    let iid = unsafe { &*riid };
    if *iid != ID3D12Device::IID {
        abort_capture(
            "D3D12CreateDevice requested an interface other than ID3D12Device, which this Direct3D 12 capture cannot intercept",
        );
    }
    let wrapper = unsafe { wrap_device(raw, level) };
    unsafe { *out = wrapper };
    result
}

unsafe fn wrap_device(inner: *mut c_void, level: D3D_FEATURE_LEVEL) -> *mut c_void {
    let mut guard = state();
    if guard.device_inner != 0 {
        drop(guard);
        abort_capture("the captured program created more than one Direct3D 12 device");
    }
    guard.device_inner = inner as usize;
    let mut luid = windows::Win32::Foundation::LUID::default();
    let vtable = unsafe { device_vtable(inner) };
    unsafe { (vtable.GetAdapterLuid)(inner, &mut luid) };
    let adapter_luid = (u64::from(luid.HighPart as u32) << 32) | u64::from(luid.LowPart);
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    guard.records.push(md::Record::CaptureInfo(md::CaptureInfo {
        tool_version: lampas_core::VERSION.to_owned(),
        feature_level: level.0 as u32,
        executable: std::env::current_exe()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        started_unix_seconds: started,
        process_id: std::process::id(),
    }));
    guard.records.push(md::Record::Device(md::DeviceInfo {
        name: "Direct3D 12 adapter".to_owned(),
        adapter_luid,
    }));
    drop(guard);
    let slots = std::mem::size_of::<ID3D12Device_Vtbl>() / 8;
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
        Id::GetDeviceRemovedReason,
        Id::MakeResident,
        Id::Evict,
        Id::GetAdapterLuid,
    ] {
        let slot = method.slot();
        table[slot] = forwarder(slot);
    }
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
    set_common(&mut table);
    unsafe { wrap_object(inner, Kind::Device, 0, table) }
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
);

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

unsafe fn wrap_object(
    inner: *mut c_void,
    kind: Kind,
    object_id: u32,
    table: Vec<usize>,
) -> *mut c_void {
    let storage = table.into_boxed_slice();
    let vtable = storage.as_ptr();
    let wrapper = Box::new(Wrapper {
        vtable,
        kind,
        inner,
        refs: AtomicU32::new(1),
        object_id,
        commands: Mutex::new(Vec::new()),
        _storage: storage,
    });
    Box::into_raw(wrapper).cast()
}

fn set_common(table: &mut [usize]) {
    table[0] = wrapper_query_interface as *const () as usize;
    table[1] = wrapper_add_ref as *const () as usize;
    table[2] = wrapper_release as *const () as usize;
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
    let kind = wrapper.kind;
    let inner = wrapper.inner;
    let object_id = wrapper.object_id;
    if kind == Kind::Resource {
        let mut guard = state();
        if guard
            .resources
            .get(&object_id)
            .is_some_and(|resource| resource.inner == inner as usize)
        {
            guard.resources.remove(&object_id);
        }
    } else if kind == Kind::DescriptorHeap {
        let mut guard = state();
        if guard.heaps.remove(&object_id).is_some() {
            guard.descriptors.retain(|(heap, _), _| *heap != object_id);
        }
    }
    let original = unsafe { *(inner as *const *const usize) };
    let release: unsafe extern "system" fn(*mut c_void) -> u32 =
        unsafe { std::mem::transmute(*original.add(2)) };
    let remaining = unsafe { release(inner) };
    drop(unsafe { Box::from_raw(this as *mut Wrapper) });
    remaining
}

unsafe extern "system" fn wrapper_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    if riid.is_null() || output.is_null() {
        return HRESULT(-2147467261);
    }
    let wrapper = unsafe { wrapper_from(this) };
    let iid = unsafe { &*riid };
    let supported = *iid == windows::core::IUnknown::IID
        || *iid == windows::Win32::Graphics::Direct3D12::ID3D12Object::IID
        || *iid == windows::Win32::Graphics::Direct3D12::ID3D12DeviceChild::IID
        || match wrapper.kind {
            Kind::Device => *iid == ID3D12Device::IID,
            Kind::Queue => {
                *iid == windows::Win32::Graphics::Direct3D12::ID3D12Pageable::IID
                    || *iid == ID3D12CommandQueue::IID
            }
            Kind::CommandList => {
                *iid == ID3D12GraphicsCommandList::IID
                    || *iid == windows::Win32::Graphics::Direct3D12::ID3D12CommandList::IID
            }
            Kind::Resource => {
                *iid == windows::Win32::Graphics::Direct3D12::ID3D12Pageable::IID
                    || *iid == ID3D12Resource::IID
            }
            Kind::DescriptorHeap => {
                *iid == windows::Win32::Graphics::Direct3D12::ID3D12Pageable::IID
                    || *iid == ID3D12DescriptorHeap::IID
            }
            Kind::RootSignature => *iid == ID3D12RootSignature::IID,
            Kind::PipelineState => {
                *iid == windows::Win32::Graphics::Direct3D12::ID3D12Pageable::IID
                    || *iid == ID3D12PipelineState::IID
            }
        };
    if supported {
        wrapper.refs.fetch_add(1, Ordering::AcqRel);
        unsafe { *output = this };
        HRESULT(0)
    } else {
        HRESULT(-2147467262)
    }
}

unsafe fn resolve_resource(pointer: *mut c_void) -> (ObjectId, *mut c_void) {
    if pointer.is_null() {
        abort_capture("a Direct3D 12 command referenced a null resource");
    }
    let wrapper = unsafe { &*(pointer as *const Wrapper) };
    if wrapper.kind != Kind::Resource {
        abort_capture("a Direct3D 12 command referenced an untracked resource pointer");
    }
    (ObjectId::from_raw(wrapper.object_id), wrapper.inner)
}

unsafe fn resolve_optional_resource(pointer: *mut c_void) -> Option<ObjectId> {
    if pointer.is_null() {
        return None;
    }
    let wrapper = unsafe { &*(pointer as *const Wrapper) };
    if wrapper.kind != Kind::Resource {
        abort_capture("a Direct3D 12 descriptor referenced an untracked resource pointer");
    }
    Some(ObjectId::from_raw(wrapper.object_id))
}

unsafe fn resolve_pipeline(pointer: *mut c_void) -> (Option<ObjectId>, *mut c_void) {
    if pointer.is_null() {
        return (None, std::ptr::null_mut());
    }
    let wrapper = unsafe { &*(pointer as *const Wrapper) };
    if wrapper.kind != Kind::PipelineState {
        abort_capture("a Direct3D 12 command referenced an untracked pipeline state pointer");
    }
    (Some(ObjectId::from_raw(wrapper.object_id)), wrapper.inner)
}

unsafe fn resolve_root_signature(pointer: *mut c_void) -> (Option<ObjectId>, *mut c_void) {
    if pointer.is_null() {
        return (None, std::ptr::null_mut());
    }
    let wrapper = unsafe { &*(pointer as *const Wrapper) };
    if wrapper.kind != Kind::RootSignature {
        abort_capture("a Direct3D 12 command referenced an untracked root signature pointer");
    }
    (Some(ObjectId::from_raw(wrapper.object_id)), wrapper.inner)
}

unsafe fn resolve_heap(pointer: *mut c_void) -> (ObjectId, *mut c_void) {
    if pointer.is_null() {
        abort_capture("a Direct3D 12 command referenced a null descriptor heap");
    }
    let wrapper = unsafe { &*(pointer as *const Wrapper) };
    if wrapper.kind != Kind::DescriptorHeap {
        abort_capture("a Direct3D 12 command referenced an untracked descriptor heap");
    }
    (ObjectId::from_raw(wrapper.object_id), wrapper.inner)
}

fn record_command(wrapper: &Wrapper, build: impl FnOnce(&State) -> Result<md::Command, String>) {
    let guard = state();
    if guard.finished {
        return;
    }
    match build(&guard) {
        Ok(command) => wrapper
            .commands
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(command),
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    }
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
    let guard = state();
    if guard.finished {
        return result;
    }
    let table_slots = std::mem::size_of::<ID3D12CommandQueue_Vtbl>() / 8;
    let mut table = (0..table_slots).map(blocker).collect::<Vec<_>>();
    forward_base(&mut table, 7);
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, ExecuteCommandLists) / 8] =
        queue_execute_command_lists as *const () as usize;
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, Signal) / 8] =
        blocker(std::mem::offset_of!(ID3D12CommandQueue_Vtbl, Signal) / 8);
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, Wait) / 8] =
        blocker(std::mem::offset_of!(ID3D12CommandQueue_Vtbl, Wait) / 8);
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, SetMarker) / 8] =
        forwarder(std::mem::offset_of!(ID3D12CommandQueue_Vtbl, SetMarker) / 8);
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, BeginEvent) / 8] =
        forwarder(std::mem::offset_of!(ID3D12CommandQueue_Vtbl, BeginEvent) / 8);
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, EndEvent) / 8] =
        forwarder(std::mem::offset_of!(ID3D12CommandQueue_Vtbl, EndEvent) / 8);
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, GetTimestampFrequency) / 8] =
        forwarder(std::mem::offset_of!(ID3D12CommandQueue_Vtbl, GetTimestampFrequency) / 8);
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, GetClockCalibration) / 8] =
        forwarder(std::mem::offset_of!(ID3D12CommandQueue_Vtbl, GetClockCalibration) / 8);
    table[std::mem::offset_of!(ID3D12CommandQueue_Vtbl, GetDesc) / 8] =
        forwarder(std::mem::offset_of!(ID3D12CommandQueue_Vtbl, GetDesc) / 8);
    set_common(&mut table);
    drop(guard);
    let wrapped = unsafe { wrap_object(raw, Kind::Queue, 0, table) };
    unsafe { *output = wrapped };
    result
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
    let guard = state();
    if guard.finished {
        return result;
    }
    drop(guard);
    let slots = std::mem::size_of::<ID3D12GraphicsCommandList_Vtbl>() / 8;
    let mut table = (0..slots).map(blocker).collect::<Vec<_>>();
    forward_base(&mut table, 8);
    table[ListId::Close.slot()] = forwarder(ListId::Close.slot());
    table[ListId::SetMarker.slot()] = forwarder(ListId::SetMarker.slot());
    table[ListId::BeginEvent.slot()] = forwarder(ListId::BeginEvent.slot());
    table[ListId::EndEvent.slot()] = forwarder(ListId::EndEvent.slot());
    table[ListId::Reset.slot()] = command_list_reset as *const () as usize;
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
    set_common(&mut table);
    let wrapped = unsafe { wrap_object(raw, Kind::CommandList, 0, table) };
    if let Some(pipeline) = initial_id {
        let wrapper_ref = unsafe { wrapper_from(wrapped) };
        wrapper_ref
            .commands
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(md::Command::SetPipelineState {
                pipeline: Some(pipeline),
            });
    }
    unsafe { *output = wrapped };
    result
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
    DrawInstanced,
    DrawIndexedInstanced,
    Dispatch,
    CopyBufferRegion,
    CopyTextureRegion,
    CopyResource,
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
    OMSetRenderTargets,
    ClearDepthStencilView,
    ClearRenderTargetView,
    ClearUnorderedAccessViewUint,
    ClearUnorderedAccessViewFloat,
    SetMarker,
    BeginEvent,
    EndEvent,
);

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
        return result;
    }
    let heap = unsafe { ManuallyDrop::new(ID3D12DescriptorHeap::from_raw(raw)) };
    let cpu_start = unsafe { heap.GetCPUDescriptorHandleForHeapStart() }.ptr;
    let gpu_start = unsafe { heap.GetGPUDescriptorHandleForHeapStart() }.ptr;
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
    };
    guard.records.push(md::Record::DescriptorHeap {
        id: object,
        heap: model_desc,
    });
    guard.heaps.insert(
        id,
        LiveHeap {
            id: object,
            desc: model_desc,
            cpu_start,
            gpu_start,
            increment,
        },
    );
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
    guard.records.push(md::Record::RootSignature {
        id: ObjectId::from_raw(id),
        root_signature: md::RootSignature {
            node_mask,
            blob: bytes,
        },
    });
    let slots = std::mem::size_of::<ID3D12RootSignature_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    drop(guard);
    let wrapped = unsafe { wrap_object(raw, Kind::RootSignature, id, table) };
    unsafe { *output = wrapped };
    result
}

unsafe fn wrap_pipeline_state(raw: *mut c_void, id: u32) -> *mut c_void {
    let slots = std::mem::size_of::<ID3D12PipelineState_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    unsafe { wrap_object(raw, Kind::PipelineState, id, table) }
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
        return result;
    }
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
    guard.records.push(md::Record::Pipeline {
        id: ObjectId::from_raw(id),
        pipeline,
    });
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
        return result;
    }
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
    guard.records.push(md::Record::Pipeline {
        id: ObjectId::from_raw(id),
        pipeline,
    });
    drop(guard);
    let wrapped = unsafe { wrap_pipeline_state(raw, id) };
    unsafe { *output = wrapped };
    result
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
    );
    let model_desc = match parsed {
        Ok(desc) => desc,
        Err(message) => {
            drop(guard);
            abort_capture(&message);
        }
    };
    let id = guard.next_id;
    guard.next_id += 1;
    let object = ObjectId::from_raw(id);
    let gpu_base = if model_desc.is_buffer() {
        let resource = unsafe { ManuallyDrop::new(ID3D12Resource::from_raw(raw)) };
        unsafe { resource.GetGPUVirtualAddress() }
    } else {
        0
    };
    let states = vec![initial_state.0 as u32; model_desc.subresource_count() as usize];
    guard.records.push(md::Record::Resource {
        id: object,
        resource: model_desc.clone(),
    });
    guard.resources.insert(
        id,
        LiveResource {
            id: object,
            desc: model_desc,
            inner: raw as usize,
            gpu_base,
            states,
        },
    );
    let slots = std::mem::size_of::<ID3D12Resource_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    drop(guard);
    let wrapped = unsafe { wrap_object(raw, Kind::Resource, id, table) };
    unsafe { *output = wrapped };
    result
}

fn store_descriptor(
    state: &mut State,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
    descriptor: md::Descriptor,
) -> Result<(), String> {
    let (heap, index) = state.resolve_cpu_handle(dest)?;
    state.descriptors.insert((heap, index), descriptor);
    Ok(())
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
            let (buffer, offset) = guard.resolve_gpu_address(desc.BufferLocation)?;
            md::Descriptor::ConstantBufferView {
                buffer: Some(buffer),
                offset,
                size: desc.SizeInBytes,
            }
        };
        store_descriptor(&mut guard, dest, descriptor)
    })();
    if let Err(message) = result {
        drop(guard);
        abort_capture(&message);
    }
}

unsafe extern "system" fn device_create_shader_resource_view(
    this: *mut c_void,
    resource: *mut c_void,
    desc: *const windows::Win32::Graphics::Direct3D12::D3D12_SHADER_RESOURCE_VIEW_DESC,
    dest: D3D12_CPU_DESCRIPTOR_HANDLE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let resource_id = unsafe { resolve_optional_resource(resource) };
    let inner = if resource.is_null() {
        std::ptr::null_mut()
    } else {
        unsafe { resolve_resource(resource) }.1
    };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    unsafe { (vtable.CreateShaderResourceView)(wrapper.inner, inner, desc, dest) };
    let mut guard = state();
    if guard.finished {
        return;
    }
    let result = (|| -> Result<(), String> {
        let view_desc = if desc.is_null() {
            None
        } else {
            Some(view::srv_from_windows(unsafe { &*desc })?)
        };
        store_descriptor(
            &mut guard,
            dest,
            md::Descriptor::ShaderResourceView {
                resource: resource_id,
                desc: view_desc,
            },
        )
    })();
    if let Err(message) = result {
        drop(guard);
        abort_capture(&message);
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
    let resource_id = unsafe { resolve_optional_resource(resource) };
    let counter_id = unsafe { resolve_optional_resource(counter) };
    let inner = if resource.is_null() {
        std::ptr::null_mut()
    } else {
        unsafe { resolve_resource(resource) }.1
    };
    let counter_inner = if counter.is_null() {
        std::ptr::null_mut()
    } else {
        unsafe { resolve_resource(counter) }.1
    };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    unsafe { (vtable.CreateUnorderedAccessView)(wrapper.inner, inner, counter_inner, desc, dest) };
    let mut guard = state();
    if guard.finished {
        return;
    }
    let result = (|| -> Result<(), String> {
        let view_desc = if desc.is_null() {
            None
        } else {
            Some(view::uav_from_windows(unsafe { &*desc })?)
        };
        store_descriptor(
            &mut guard,
            dest,
            md::Descriptor::UnorderedAccessView {
                resource: resource_id,
                counter_resource: counter_id,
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
    let resource_id = unsafe { resolve_optional_resource(resource) };
    let inner = if resource.is_null() {
        std::ptr::null_mut()
    } else {
        unsafe { resolve_resource(resource) }.1
    };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    unsafe { (vtable.CreateRenderTargetView)(wrapper.inner, inner, desc, dest) };
    let mut guard = state();
    if guard.finished {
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
                resource: resource_id,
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
    let resource_id = unsafe { resolve_optional_resource(resource) };
    let inner = if resource.is_null() {
        std::ptr::null_mut()
    } else {
        unsafe { resolve_resource(resource) }.1
    };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    unsafe { (vtable.CreateDepthStencilView)(wrapper.inner, inner, desc, dest) };
    let mut guard = state();
    if guard.finished {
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
                resource: resource_id,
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
    let (heap, index) = state.resolve_cpu_handle(dest_start)?;
    let heap_info = state
        .heaps
        .get(&heap)
        .ok_or_else(|| "Direct3D 12 descriptor target heap is missing".to_owned())?;
    if index.saturating_add(dest_count) > heap_info.desc.num_descriptors {
        return Err("Direct3D 12 descriptor copy exceeds the target heap".to_owned());
    }
    for (offset, value) in source.iter().enumerate() {
        let key = (heap, index + offset as u32);
        match value {
            Some(descriptor) => {
                state.descriptors.insert(key, descriptor.clone());
            }
            None => {
                state.descriptors.remove(&key);
            }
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
            let (heap, index) = guard.resolve_cpu_handle(start)?;
            let heap_info = guard
                .heaps
                .get(&heap)
                .ok_or_else(|| "Direct3D 12 descriptor source heap is missing".to_owned())?;
            let size = if src_sizes.is_null() {
                1
            } else {
                unsafe { *src_sizes.add(range) }
            };
            if index.saturating_add(size) > heap_info.desc.num_descriptors {
                return Err("Direct3D 12 descriptor copy exceeds the source heap".to_owned());
            }
            for offset in 0..size {
                values.push(guard.descriptors.get(&(heap, index + offset)).cloned());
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
    if let Err(message) = result {
        drop(guard);
        abort_capture(&message);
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
        let (source_heap, source_index) = guard.resolve_cpu_handle(src_start)?;
        let source_info = guard
            .heaps
            .get(&source_heap)
            .ok_or_else(|| "Direct3D 12 descriptor source heap is missing".to_owned())?;
        if source_index.saturating_add(count) > source_info.desc.num_descriptors {
            return Err("Direct3D 12 descriptor copy exceeds the source heap".to_owned());
        }
        let mut values = Vec::with_capacity(count as usize);
        for offset in 0..count {
            values.push(
                guard
                    .descriptors
                    .get(&(source_heap, source_index + offset))
                    .cloned(),
            );
        }
        copy_descriptor_range(&mut guard, dest_start, count, &values)
    })();
    if let Err(message) = result {
        drop(guard);
        abort_capture(&message);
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
        let mut commands = wrapper
            .commands
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        commands.clear();
        if let Some(pipeline) = initial_id {
            commands.push(md::Command::SetPipelineState {
                pipeline: Some(pipeline),
            });
        }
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

unsafe extern "system" fn command_list_resource_barrier(
    this: *mut c_void,
    count: u32,
    barriers: *const windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if barriers.is_null() || count == 0 {
        return;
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
            let (resource_id, inner) = unsafe { resolve_resource(raw) };
            model_barriers.push(md::ResourceBarrier::Transition {
                resource: resource_id,
                subresource: original.Subresource,
                before: original.StateBefore.0 as u32,
                after: original.StateAfter.0 as u32,
                flags: barrier.Flags.0 as u32,
            });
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
            let before_id = unsafe { resolve_optional_resource(before_raw) };
            let after_id = unsafe { resolve_optional_resource(after_raw) };
            let before_inner = if before_raw.is_null() {
                std::ptr::null_mut()
            } else {
                unsafe { resolve_resource(before_raw) }.1
            };
            let after_inner = if after_raw.is_null() {
                std::ptr::null_mut()
            } else {
                unsafe { resolve_resource(after_raw) }.1
            };
            model_barriers.push(md::ResourceBarrier::Aliasing {
                before: before_id,
                after: after_id,
            });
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
            let resource_id = unsafe { resolve_optional_resource(raw) };
            let inner = if raw.is_null() {
                std::ptr::null_mut()
            } else {
                unsafe { resolve_resource(raw) }.1
            };
            model_barriers.push(md::ResourceBarrier::Uav {
                resource: resource_id,
            });
            let replacement = windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_UAV_BARRIER {
                pResource: unsafe { resource_option(inner) },
            };
            barrier.Anonymous.UAV = ManuallyDrop::new(replacement);
        } else {
            abort_capture("Direct3D 12 ResourceBarrier received an unknown barrier type");
        }
        patched.push(barrier);
    }
    let vtable = unsafe { list_vtable(wrapper.inner) };
    unsafe { (vtable.ResourceBarrier)(wrapper.inner, patched.len() as u32, patched.as_ptr()) };
    let guard = state();
    if !guard.finished {
        drop(guard);
        let mut commands = wrapper
            .commands
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for barrier in model_barriers {
            commands.push(md::Command::Barrier(barrier));
        }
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
    let values = if count == 0 {
        Vec::new()
    } else {
        if data.is_null() {
            abort_capture("Direct3D 12 SetGraphicsRoot32BitConstants received null data");
        }
        unsafe { std::slice::from_raw_parts(data.cast::<u32>(), count as usize) }.to_vec()
    };
    record_command(wrapper, |_| {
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
    let values = if count == 0 {
        Vec::new()
    } else {
        if data.is_null() {
            abort_capture("Direct3D 12 SetComputeRoot32BitConstants received null data");
        }
        unsafe { std::slice::from_raw_parts(data.cast::<u32>(), count as usize) }.to_vec()
    };
    record_command(wrapper, |_| {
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
        let (resource, offset) = guard.resolve_gpu_address(address)?;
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
    if view.is_null() {
        abort_capture("Direct3D 12 IASetIndexBuffer received a null view");
    }
    let view = unsafe { &*view };
    record_command(wrapper, |guard| {
        let (resource, offset) = guard.resolve_gpu_address(view.BufferLocation)?;
        Ok(md::Command::IASetIndexBuffer {
            view: md::IndexBufferView {
                resource,
                offset,
                size: view.SizeInBytes,
                format: view.Format.0 as u32,
            },
        })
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
    let source = if count == 0 {
        &[][..]
    } else {
        if viewports.is_null() {
            abort_capture("Direct3D 12 RSSetViewports received a null viewport array");
        }
        unsafe { std::slice::from_raw_parts(viewports, count as usize) }
    };
    let model: Vec<md::Viewport> = source
        .iter()
        .map(|viewport| md::Viewport {
            top_left_x: viewport.TopLeftX,
            top_left_y: viewport.TopLeftY,
            width: viewport.Width,
            height: viewport.Height,
            min_depth: viewport.MinDepth,
            max_depth: viewport.MaxDepth,
        })
        .collect();
    record_command(wrapper, |_| {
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
    let source = if count == 0 {
        &[][..]
    } else {
        if rects.is_null() {
            abort_capture("Direct3D 12 RSSetScissorRects received a null rect array");
        }
        unsafe { std::slice::from_raw_parts(rects, count as usize) }
    };
    let model: Vec<md::Rect> = source
        .iter()
        .map(|rect| md::Rect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        })
        .collect();
    record_command(wrapper, |_| {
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
    let handles = if count == 0 {
        Vec::new()
    } else {
        if targets.is_null() {
            abort_capture("Direct3D 12 OMSetRenderTargets received a null target array");
        }
        unsafe { std::slice::from_raw_parts(targets, count as usize) }.to_vec()
    };
    let depth = if depth_stencil.is_null() {
        None
    } else {
        let handle = unsafe { *depth_stencil };
        if handle.ptr == 0 { None } else { Some(handle) }
    };
    record_command(wrapper, |guard| {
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
        let depth_stencil = match depth {
            Some(handle) => {
                let (heap, index) = guard.resolve_cpu_handle(handle)?;
                Some(md::DescriptorRef {
                    heap: ObjectId::from_raw(heap),
                    index,
                })
            }
            None => None,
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
    let source = if count == 0 {
        &[][..]
    } else {
        if rects.is_null() {
            abort_capture("Direct3D 12 ClearDepthStencilView received a null rect array");
        }
        unsafe { std::slice::from_raw_parts(rects, count as usize) }
    };
    let model_rects: Vec<md::Rect> = source
        .iter()
        .map(|rect| md::Rect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        })
        .collect();
    record_command(wrapper, |guard| {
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
    if color.is_null() {
        abort_capture("Direct3D 12 ClearRenderTargetView received a null color");
    }
    let color = unsafe { *(color as *const [f32; 4]) };
    let source = if count == 0 {
        &[][..]
    } else {
        if rects.is_null() {
            abort_capture("Direct3D 12 ClearRenderTargetView received a null rect array");
        }
        unsafe { std::slice::from_raw_parts(rects, count as usize) }
    };
    let model_rects: Vec<md::Rect> = source
        .iter()
        .map(|rect| md::Rect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        })
        .collect();
    record_command(wrapper, |guard| {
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
    let source = if count == 0 {
        &[][..]
    } else {
        if rects.is_null() {
            abort_capture("Direct3D 12 ClearUnorderedAccessView received a null rect array");
        }
        unsafe { std::slice::from_raw_parts(rects, count as usize) }
    };
    let model_rects: Vec<md::Rect> = source
        .iter()
        .map(|rect| md::Rect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        })
        .collect();
    let vtable = unsafe { list_vtable(wrapper.inner) };
    if float {
        let values = unsafe { *(values as *const [f32; 4]) };
        unsafe {
            (vtable.ClearUnorderedAccessViewFloat)(
                wrapper.inner,
                gpu_view,
                cpu_view,
                resource_inner,
                values.as_ptr(),
                count,
                rects,
            )
        };
        record_command(wrapper, |guard| {
            Ok(md::Command::ClearUnorderedAccessViewFloat {
                gpu_view: guard.resolve_gpu_handle(gpu_view)?,
                cpu_view: {
                    let (heap, index) = guard.resolve_cpu_handle(cpu_view)?;
                    md::DescriptorRef {
                        heap: ObjectId::from_raw(heap),
                        index,
                    }
                },
                resource: resource_id,
                values,
                rects: model_rects,
            })
        });
    } else {
        let values = unsafe { *(values as *const [u32; 4]) };
        unsafe {
            (vtable.ClearUnorderedAccessViewUint)(
                wrapper.inner,
                gpu_view,
                cpu_view,
                resource_inner,
                values.as_ptr(),
                count,
                rects,
            )
        };
        record_command(wrapper, |guard| {
            Ok(md::Command::ClearUnorderedAccessViewUint {
                gpu_view: guard.resolve_gpu_handle(gpu_view)?,
                cpu_view: {
                    let (heap, index) = guard.resolve_cpu_handle(cpu_view)?;
                    md::DescriptorRef {
                        heap: ObjectId::from_raw(heap),
                        index,
                    }
                },
                resource: resource_id,
                values,
                rects: model_rects,
            })
        });
    }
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
    let mut commands = Vec::new();
    for pointer in list_pointers {
        if pointer.is_null() {
            real_lists.push(std::ptr::null_mut());
            continue;
        }
        let list = unsafe { &*(*pointer as *const Wrapper) };
        if list.kind != Kind::CommandList {
            abort_capture("ExecuteCommandLists received an untracked Direct3D 12 command list");
        }
        real_lists.push(list.inner);
        let recorded = list
            .commands
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        commands.extend(recorded);
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        unsafe { execute_queue(wrapper.inner, &real_lists) };
        return;
    }
    guard.frames += 1;
    let frame = guard.frames;
    let first = guard.settings.first;
    let last = guard.settings.last;
    if frame < first {
        apply_states(&mut guard, &commands);
        drop(guard);
        unsafe { execute_queue(wrapper.inner, &real_lists) };
        return;
    }
    if frame > last {
        drop(guard);
        unsafe { execute_queue(wrapper.inner, &real_lists) };
        return;
    }
    if let Err(message) = capture_frame(&mut guard, wrapper.inner, frame, &real_lists, &commands) {
        drop(guard);
        abort_capture(&message);
    }
    if frame == last {
        guard.finished = true;
        let path = guard.settings.path.clone();
        let records = std::mem::take(&mut guard.records);
        guard.resources.clear();
        guard.heaps.clear();
        guard.descriptors.clear();
        guard.internal = None;
        drop(guard);
        if let Err(error) = crate::file::write(&path, &records) {
            failure_message(&format!(
                "Direct3D 12 capture could not be written: {error}"
            ));
        }
    }
}

fn apply_barrier_states(states: &mut BTreeMap<u32, Vec<u32>>, commands: &[md::Command]) {
    for command in commands {
        if let md::Command::Barrier(md::ResourceBarrier::Transition {
            resource,
            subresource,
            after,
            ..
        }) = command
            && let Some(current) = states.get_mut(&resource.raw())
        {
            if *subresource == ALL_SUBRESOURCES {
                current.fill(*after);
            } else if let Some(slot) = current.get_mut(*subresource as usize) {
                *slot = *after;
            }
        }
    }
}

fn apply_states(guard: &mut State, commands: &[md::Command]) {
    for command in commands {
        if let md::Command::Barrier(md::ResourceBarrier::Transition {
            resource,
            subresource,
            after,
            ..
        }) = command
            && let Some(live) = guard.resources.get_mut(&resource.raw())
        {
            if *subresource == ALL_SUBRESOURCES {
                live.states.fill(*after);
            } else if let Some(slot) = live.states.get_mut(*subresource as usize) {
                *slot = *after;
            }
        }
    }
}

unsafe fn execute_queue(queue: *mut c_void, lists: &[*mut c_void]) {
    let vtable = unsafe { queue_vtable(queue) };
    unsafe { (vtable.ExecuteCommandLists)(queue, lists.len() as u32, lists.as_ptr()) };
}

unsafe fn queue_signal(queue: *mut c_void, fence: *mut c_void, value: u64) -> HRESULT {
    let vtable = unsafe { queue_vtable(queue) };
    unsafe { (vtable.Signal)(queue, fence, value) }
}

unsafe fn fence_wait_event(fence: *mut c_void, value: u64, event: HANDLE) -> HRESULT {
    let vtable = unsafe { &**(fence as *const *const ID3D12Fence_Vtbl) };
    unsafe { (vtable.SetEventOnCompletion)(fence, value, event) }
}

#[derive(Clone)]
struct LiveSnapshot {
    id: u32,
    inner: *mut c_void,
    desc: md::ResourceDesc,
    states: Vec<u32>,
}

struct ReadRequest {
    id: u32,
    inner: *mut c_void,
    desc: md::ResourceDesc,
    states: Vec<u32>,
}

impl ReadRequest {
    fn new(snapshot: &LiveSnapshot) -> Self {
        Self {
            id: snapshot.id,
            inner: snapshot.inner,
            desc: snapshot.desc.clone(),
            states: snapshot.states.clone(),
        }
    }
}

fn capture_frame(
    guard: &mut State,
    queue: *mut c_void,
    frame: u32,
    real_lists: &[*mut c_void],
    commands: &[md::Command],
) -> Result<(), String> {
    ensure_internal(guard)?;
    let device_raw = guard.device_inner as *mut c_void;
    let device = unsafe { ManuallyDrop::new(ID3D12Device::from_raw(device_raw)) };
    wait_idle(queue, guard)?;
    let live: Vec<LiveSnapshot> = guard
        .resources
        .values()
        .map(|resource| LiveSnapshot {
            id: resource.id.raw(),
            inner: resource.inner as *mut c_void,
            desc: resource.desc.clone(),
            states: resource.states.clone(),
        })
        .collect();
    let start_requests: Vec<ReadRequest> = live.iter().map(ReadRequest::new).collect();
    let start = read_live(&device, queue, guard, &start_requests)?;
    let mut final_states: BTreeMap<u32, Vec<u32>> = live
        .iter()
        .map(|resource| (resource.id, resource.states.clone()))
        .collect();
    apply_barrier_states(&mut final_states, commands);
    let mut end_live = live.clone();
    for resource in &mut end_live {
        if let Some(states) = final_states.get(&resource.id) {
            resource.states = states.clone();
        }
    }
    unsafe { execute_queue(queue, real_lists) };
    wait_idle(queue, guard)?;
    let end_requests: Vec<ReadRequest> = end_live.iter().map(ReadRequest::new).collect();
    let end = read_live(&device, queue, guard, &end_requests)?;
    for (id, states) in &final_states {
        if let Some(resource) = guard.resources.get_mut(id) {
            resource.states = states.clone();
        }
    }
    guard.records.push(md::Record::FrameBegin(frame));
    guard.records.push(md::Record::Submission {
        frame,
        submission: md::Submission {
            queue: 0,
            commands: commands.to_vec(),
        },
    });
    guard.records.push(md::Record::FrameEnd(frame));
    for ((heap, index), descriptor) in &guard.descriptors {
        guard.records.push(md::Record::Descriptor {
            frame,
            heap: ObjectId::from_raw(*heap),
            index: *index,
            descriptor: descriptor.clone(),
        });
    }
    let mut start = start;
    let mut end = end;
    for resource in &live {
        let id = ObjectId::from_raw(resource.id);
        if let Some(data) = start.remove(&resource.id) {
            guard.records.push(md::Record::Content {
                frame,
                stage: ContentStage::Start,
                resource: id,
                data,
            });
        }
        if let Some(data) = end.remove(&resource.id) {
            guard.records.push(md::Record::Content {
                frame,
                stage: ContentStage::End,
                resource: id,
                data,
            });
        }
    }
    Ok(())
}

fn ensure_internal(guard: &mut State) -> Result<(), String> {
    if guard.internal.is_some() {
        return Ok(());
    }
    let device_raw = guard.device_inner as *mut c_void;
    let device = unsafe { ManuallyDrop::new(ID3D12Device::from_raw(device_raw)) };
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
    guard.internal = Some(Internal {
        allocator,
        list,
        fence,
        event: Event::new()?,
        value: 0,
    });
    Ok(())
}

fn wait_idle(queue: *mut c_void, guard: &mut State) -> Result<(), String> {
    let internal = guard
        .internal
        .as_mut()
        .ok_or_else(|| "internal capture state is missing".to_owned())?;
    internal.value += 1;
    let value = internal.value;
    let signal = unsafe { queue_signal(queue, Interface::as_raw(&internal.fence), value) };
    if signal.0 < 0 {
        return Err(format!("internal queue Signal failed: 0x{:08x}", signal.0));
    }
    let waiting = unsafe {
        fence_wait_event(
            Interface::as_raw(&internal.fence),
            value,
            HANDLE(internal.event.0 as *mut c_void),
        )
    };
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

fn read_live(
    device: &ID3D12Device,
    queue: *mut c_void,
    guard: &mut State,
    requests: &[ReadRequest],
) -> Result<BTreeMap<u32, Vec<u8>>, String> {
    let mut results = BTreeMap::new();
    enum Pending {
        Buffer {
            id: u32,
            readback: ID3D12Resource,
            size: u64,
        },
        Texture {
            id: u32,
            readback: ID3D12Resource,
            layouts: Vec<crate::windows::texture::TextureLayout>,
            total: u64,
        },
    }
    let mut pending = Vec::new();
    let mut needs_list = false;
    for request in requests {
        if request.desc.is_buffer() {
            let size = request.desc.buffer_size().unwrap_or(0);
            if request.desc.heap != md::HeapType::Default {
                results.insert(request.id, unsafe { map_read(request.inner, size)? });
                continue;
            }
            if size == 0 {
                results.insert(request.id, Vec::new());
                continue;
            }
            let readback = create_buffer(
                device,
                md::HeapType::Readback,
                size,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )?;
            pending.push(Pending::Buffer {
                id: request.id,
                readback,
                size,
            });
            needs_list = true;
        } else {
            let (layouts, total) = texture_layouts(device, &request.desc)?;
            let readback = create_buffer(
                device,
                md::HeapType::Readback,
                total,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )?;
            pending.push(Pending::Texture {
                id: request.id,
                readback,
                layouts,
                total,
            });
            needs_list = true;
        }
    }
    let mut pending_cursor = 0usize;
    if needs_list {
        let internal = guard
            .internal
            .as_mut()
            .ok_or_else(|| "internal capture state is missing".to_owned())?;
        unsafe { internal.allocator.Reset() }
            .map_err(|error| format!("Reset allocator failed: {error}"))?;
        unsafe {
            internal
                .list
                .Reset(&internal.allocator, None::<&ID3D12PipelineState>)
        }
        .map_err(|error| format!("Reset list failed: {error}"))?;
        let list_raw = Interface::as_raw(&internal.list);
        for request in requests {
            if request.desc.is_buffer() {
                if request.desc.heap != md::HeapType::Default
                    || request.desc.buffer_size().unwrap_or(0) == 0
                {
                    continue;
                }
                let Pending::Buffer { readback, size, .. } = &pending[pending_cursor] else {
                    unreachable!()
                };
                let readback_raw = Interface::as_raw(readback);
                pending_cursor += 1;
                let state = request
                    .states
                    .first()
                    .copied()
                    .unwrap_or(request.desc.initial_state);
                if state != D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32 {
                    let barrier = transition_barrier(
                        request.inner,
                        0,
                        state,
                        D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32,
                    );
                    unsafe { list_barrier(list_raw, &barrier) };
                }
                unsafe {
                    list_copy_buffer(list_raw, readback_raw, 0, request.inner, 0, *size);
                }
                if state != D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32 {
                    let barrier = transition_barrier(
                        request.inner,
                        0,
                        D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32,
                        state,
                    );
                    unsafe { list_barrier(list_raw, &barrier) };
                }
            } else {
                let Pending::Texture {
                    readback, layouts, ..
                } = &pending[pending_cursor]
                else {
                    unreachable!()
                };
                pending_cursor += 1;
                let readback_raw = Interface::as_raw(readback);
                for (index, layout) in layouts.iter().enumerate() {
                    let state = request
                        .states
                        .get(index)
                        .copied()
                        .unwrap_or(request.desc.initial_state);
                    if state != D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32 {
                        let barrier = transition_barrier(
                            request.inner,
                            index as u32,
                            state,
                            D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32,
                        );
                        unsafe { list_barrier(list_raw, &barrier) };
                    }
                    let destination =
                        placed_location(readback_raw, layout.offset, layout.footprint.Footprint);
                    let source = subresource_location(request.inner, index as u32);
                    unsafe { list_copy_texture(list_raw, &destination, &source) };
                    if state != D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32 {
                        let barrier = transition_barrier(
                            request.inner,
                            index as u32,
                            D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32,
                            state,
                        );
                        unsafe { list_barrier(list_raw, &barrier) };
                    }
                }
            }
        }
        unsafe { internal.list.Close() }
            .map_err(|error| format!("Close internal list failed: {error}"))?;
        unsafe { execute_queue(queue, &[list_raw]) };
        wait_idle(queue, guard)?;
    }
    for item in pending {
        match item {
            Pending::Buffer { id, readback, size } => {
                let data = unsafe { map_read(Interface::as_raw(&readback), size)? };
                results.insert(id, data);
            }
            Pending::Texture {
                id,
                readback,
                layouts,
                total,
            } => {
                let mapped = unsafe { map_read(Interface::as_raw(&readback), total)? };
                let data = pack_canonical(&mapped, &layouts)?;
                results.insert(id, data);
            }
        }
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
        Type: crate::windows::translate::resource::heap_to_windows(heap),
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
    forward_0 => blocked_0 => 0, forward_1 => blocked_1 => 1,
    forward_2 => blocked_2 => 2, forward_3 => blocked_3 => 3,
    forward_4 => blocked_4 => 4, forward_5 => blocked_5 => 5,
    forward_6 => blocked_6 => 6, forward_7 => blocked_7 => 7,
    forward_8 => blocked_8 => 8, forward_9 => blocked_9 => 9,
    forward_10 => blocked_10 => 10, forward_11 => blocked_11 => 11,
    forward_12 => blocked_12 => 12, forward_13 => blocked_13 => 13,
    forward_14 => blocked_14 => 14, forward_15 => blocked_15 => 15,
    forward_16 => blocked_16 => 16, forward_17 => blocked_17 => 17,
    forward_18 => blocked_18 => 18, forward_19 => blocked_19 => 19,
    forward_20 => blocked_20 => 20, forward_21 => blocked_21 => 21,
    forward_22 => blocked_22 => 22, forward_23 => blocked_23 => 23,
    forward_24 => blocked_24 => 24, forward_25 => blocked_25 => 25,
    forward_26 => blocked_26 => 26, forward_27 => blocked_27 => 27,
    forward_28 => blocked_28 => 28, forward_29 => blocked_29 => 29,
    forward_30 => blocked_30 => 30, forward_31 => blocked_31 => 31,
    forward_32 => blocked_32 => 32, forward_33 => blocked_33 => 33,
    forward_34 => blocked_34 => 34, forward_35 => blocked_35 => 35,
    forward_36 => blocked_36 => 36, forward_37 => blocked_37 => 37,
    forward_38 => blocked_38 => 38, forward_39 => blocked_39 => 39,
    forward_40 => blocked_40 => 40, forward_41 => blocked_41 => 41,
    forward_42 => blocked_42 => 42, forward_43 => blocked_43 => 43,
    forward_44 => blocked_44 => 44, forward_45 => blocked_45 => 45,
    forward_46 => blocked_46 => 46, forward_47 => blocked_47 => 47,
    forward_48 => blocked_48 => 48, forward_49 => blocked_49 => 49,
    forward_50 => blocked_50 => 50, forward_51 => blocked_51 => 51,
    forward_52 => blocked_52 => 52, forward_53 => blocked_53 => 53,
    forward_54 => blocked_54 => 54, forward_55 => blocked_55 => 55,
    forward_56 => blocked_56 => 56, forward_57 => blocked_57 => 57,
    forward_58 => blocked_58 => 58, forward_59 => blocked_59 => 59,
    forward_60 => blocked_60 => 60, forward_61 => blocked_61 => 61,
    forward_62 => blocked_62 => 62, forward_63 => blocked_63 => 63,
}
