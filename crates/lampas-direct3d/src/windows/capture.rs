use std::collections::BTreeMap;
use std::ffi::{OsStr, c_void};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use lampas_core::ObjectId;
use lampas_model::ContentStage;
use lampas_model::direct3d::{
    BufferHeap, BufferResource, CaptureInfo, Command, DeviceInfo, Record, Submission,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC, D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
    D3D12_FENCE_FLAG_NONE, D3D12_HEAP_FLAG_NONE, D3D12_HEAP_PROPERTIES, D3D12_MEMORY_POOL_UNKNOWN,
    D3D12_RANGE, D3D12_RESOURCE_BARRIER, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER,
    D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE,
    D3D12_RESOURCE_STATES, D3D12_TEXTURE_LAYOUT_ROW_MAJOR, ID3D12CommandAllocator,
    ID3D12CommandQueue, ID3D12CommandQueue_Vtbl, ID3D12Device, ID3D12Device_Vtbl, ID3D12Fence,
    ID3D12Fence_Vtbl, ID3D12GraphicsCommandList, ID3D12GraphicsCommandList_Vtbl,
    ID3D12PipelineState, ID3D12Resource, ID3D12Resource_Vtbl,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{GUID, HRESULT, Interface, w};

const CAPTURE_ACTIVE_ENV: &str = "LAMPAS_CAPTURE";
const CAPTURE_PATH_ENV: &str = "LAMPAS_CAPTURE_PATH";
const CAPTURE_FRAME_ENV: &str = "LAMPAS_CAPTURE_FRAME";

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static FAILURE_PATH: OnceLock<PathBuf> = OnceLock::new();
static ORIGINAL_CREATE_DEVICE: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Device,
    Queue,
    CommandList,
    Resource,
}

impl Kind {
    const fn name(self) -> &'static str {
        match self {
            Self::Device => "device",
            Self::Queue => "queue",
            Self::CommandList => "command list",
            Self::Resource => "resource",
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
    commands: Mutex<Vec<Command>>,
    _storage: Box<[usize]>,
}

struct LiveResource {
    id: ObjectId,
    heap: BufferHeap,
    size: u64,
    inner: usize,
    state: u32,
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
    records: Vec<Record>,
    resources: BTreeMap<u32, LiveResource>,
    internal: Option<Internal>,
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
        kind: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER_TYPE_TRANSITION.0,
        flags: 0,
        resource,
        subresource: 0,
        state_before: before.0,
        state_after: after.0,
        padding: 0,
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
    unsafe { std::ptr::copy_nonoverlapping(pointer, bytes.as_mut_ptr(), 2) };
    unsafe { std::ptr::copy_nonoverlapping(pointer.add(2), bytes[2..].as_mut_ptr(), 2) };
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
            "D3D12CreateDevice requested an interface other than ID3D12Device, which this Direct3D 12 capture slice cannot intercept",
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
    let vtable = unsafe { *(inner as *const *const ID3D12Device_Vtbl) };
    unsafe { ((*vtable).GetAdapterLuid)(inner, &mut luid) };
    let adapter_luid = (u64::from(luid.HighPart as u32) << 32) | u64::from(luid.LowPart);
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    guard.records.push(Record::CaptureInfo(CaptureInfo {
        tool_version: lampas_core::VERSION.to_owned(),
        feature_level: level.0 as u32,
        executable: std::env::current_exe()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        started_unix_seconds: started,
        process_id: std::process::id(),
    }));
    guard.records.push(Record::Device(DeviceInfo {
        name: "Direct3D 12 adapter".to_owned(),
        adapter_luid,
    }));
    drop(guard);
    let mut table = vec![forwarder(0); std::mem::size_of::<ID3D12Device_Vtbl>() / 8];
    for (slot, entry) in table.iter_mut().enumerate() {
        *entry = if allowed_device_slot(slot) {
            forwarder(slot)
        } else {
            blocker(slot)
        };
    }
    set_common(&mut table);
    table[std::mem::offset_of!(ID3D12Device_Vtbl, CreateCommandQueue) / 8] =
        device_create_command_queue as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device_Vtbl, CreateCommandList) / 8] =
        device_create_command_list as *const () as usize;
    table[std::mem::offset_of!(ID3D12Device_Vtbl, CreateCommittedResource) / 8] =
        device_create_committed_resource as *const () as usize;
    unsafe { wrap_object(inner, Kind::Device, 0, table) }
}

fn allowed_device_slot(slot: usize) -> bool {
    matches!(
        slot,
        3..=7 | 9 | 13 | 15 | 25 | 26 | 34..=38 | 42 | 43
    )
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
    let supported = matches!(iid, _ if *iid == windows::core::IUnknown::IID)
        || *iid == windows::Win32::Graphics::Direct3D12::ID3D12Object::IID
        || *iid == windows::Win32::Graphics::Direct3D12::ID3D12DeviceChild::IID
        || *iid == windows::Win32::Graphics::Direct3D12::ID3D12Pageable::IID
        || match wrapper.kind {
            Kind::Device => *iid == ID3D12Device::IID,
            Kind::Queue => *iid == ID3D12CommandQueue::IID,
            Kind::CommandList => {
                *iid == ID3D12GraphicsCommandList::IID
                    || *iid == windows::Win32::Graphics::Direct3D12::ID3D12CommandList::IID
            }
            Kind::Resource => *iid == ID3D12Resource::IID,
        };
    if supported {
        wrapper.refs.fetch_add(1, Ordering::AcqRel);
        unsafe { *output = this };
        HRESULT(0)
    } else {
        HRESULT(-2147467262)
    }
}

unsafe extern "system" fn device_create_command_queue(
    this: *mut c_void,
    desc: *const D3D12_COMMAND_QUEUE_DESC,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { *(wrapper.inner as *const *const ID3D12Device_Vtbl) };
    let result = unsafe { ((*vtable).CreateCommandQueue)(wrapper.inner, desc, riid, output) };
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
    let mut table = vec![forwarder(0); std::mem::size_of::<ID3D12CommandQueue_Vtbl>() / 8];
    for (slot, entry) in table.iter_mut().enumerate() {
        *entry = match slot {
            8 | 9 => blocker(slot),
            10 => queue_execute_command_lists as *const () as usize,
            _ => forwarder(slot),
        };
    }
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
    let vtable = unsafe { *(wrapper.inner as *const *const ID3D12Device_Vtbl) };
    let result = unsafe {
        ((*vtable).CreateCommandList)(
            wrapper.inner,
            node_mask,
            list_type,
            allocator,
            initial_state,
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
    let slots = std::mem::size_of::<ID3D12GraphicsCommandList_Vtbl>() / 8;
    let mut table = vec![blocker(0); slots];
    for (slot, entry) in table.iter_mut().enumerate() {
        *entry = match slot {
            0..=9 | 56..=58 => forwarder(slot),
            10 => command_list_reset as *const () as usize,
            15 => command_list_copy_buffer_region as *const () as usize,
            26 => command_list_resource_barrier as *const () as usize,
            47 => command_list_clear_depth_stencil_view as *const () as usize,
            _ => blocker(slot),
        };
    }
    set_common(&mut table);
    drop(guard);
    let wrapped = unsafe { wrap_object(raw, Kind::CommandList, 0, table) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_committed_resource(
    this: *mut c_void,
    heap_properties: *const D3D12_HEAP_PROPERTIES,
    heap_flags: windows::Win32::Graphics::Direct3D12::D3D12_HEAP_FLAGS,
    desc: *const D3D12_RESOURCE_DESC,
    initial_state: D3D12_RESOURCE_STATES,
    clear: *const windows::Win32::Graphics::Direct3D12::D3D12_CLEAR_VALUE,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { *(wrapper.inner as *const *const ID3D12Device_Vtbl) };
    let result = unsafe {
        ((*vtable).CreateCommittedResource)(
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
    let desc = unsafe { &*desc };
    let properties = unsafe { &*heap_properties };
    if desc.Dimension != D3D12_RESOURCE_DIMENSION_BUFFER {
        abort_capture(
            "the captured program created a Direct3D 12 texture resource, which this Direct3D 12 capture slice cannot record yet",
        );
    }
    let heap = match properties.Type.0 {
        1 => BufferHeap::Default,
        2 => BufferHeap::Upload,
        3 => BufferHeap::Readback,
        _ => abort_capture(
            "the captured program used a custom Direct3D 12 heap, which this capture slice cannot record",
        ),
    };
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let id = guard.next_id;
    guard.next_id += 1;
    let object = ObjectId::from_raw(id);
    let buffer = BufferResource {
        size: desc.Width,
        heap,
        initial_state: initial_state.0 as u32,
    };
    guard.records.push(Record::Resource {
        id: object,
        name: String::new(),
        buffer: buffer.clone(),
    });
    guard.resources.insert(
        id,
        LiveResource {
            id: object,
            heap,
            size: desc.Width,
            inner: raw as usize,
            state: initial_state.0 as u32,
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

struct WrappedResource {
    id: ObjectId,
    inner: *mut c_void,
}

unsafe fn resolve_resource(pointer: *mut c_void) -> WrappedResource {
    if pointer.is_null() {
        abort_capture("a Direct3D 12 command referenced a null resource");
    }
    let wrapper = unsafe { &*(pointer as *const Wrapper) };
    if wrapper.kind != Kind::Resource {
        abort_capture("a Direct3D 12 command referenced an untracked resource pointer");
    }
    WrappedResource {
        id: ObjectId::from_raw(wrapper.object_id),
        inner: wrapper.inner,
    }
}

unsafe extern "system" fn command_list_reset(
    this: *mut c_void,
    allocator: *mut c_void,
    initial_state: *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { *(wrapper.inner as *const *const ID3D12GraphicsCommandList_Vtbl) };
    let result = unsafe { ((*vtable).Reset)(wrapper.inner, allocator, initial_state) };
    if result.0 >= 0 {
        wrapper
            .commands
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }
    result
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
    let destination = unsafe { resolve_resource(destination) };
    let source = unsafe { resolve_resource(source) };
    let vtable = unsafe { *(wrapper.inner as *const *const ID3D12GraphicsCommandList_Vtbl) };
    unsafe {
        ((*vtable).CopyBufferRegion)(
            wrapper.inner,
            destination.inner,
            destination_offset,
            source.inner,
            source_offset,
            size,
        )
    };
    let finished = state().finished;
    if !finished {
        wrapper
            .commands
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(Command::CopyBufferRegion {
                destination: destination.id,
                destination_offset,
                source: source.id,
                source_offset,
                size,
            });
    }
}

unsafe extern "system" fn command_list_resource_barrier(
    this: *mut c_void,
    count: u32,
    barriers: *const D3D12_RESOURCE_BARRIER,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if barriers.is_null() || count == 0 {
        return;
    }
    let source =
        unsafe { std::slice::from_raw_parts(barriers.cast::<RawBarrier>(), count as usize) };
    let mut patched = Vec::with_capacity(source.len());
    let mut commands = Vec::new();
    for barrier in source {
        let mut barrier = *barrier;
        if barrier.kind
            != windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER_TYPE_TRANSITION.0
        {
            abort_capture(
                "the captured program recorded a Direct3D 12 aliasing or unordered-access barrier, which this capture slice cannot record yet",
            );
        }
        if barrier.resource.is_null() {
            abort_capture(
                "the captured program recorded a Direct3D 12 global resource barrier, which this capture slice cannot record yet",
            );
        }
        let resource = unsafe { resolve_resource(barrier.resource) };
        if barrier.subresource != 0 {
            abort_capture("the captured program recorded a Direct3D 12 subresource buffer barrier");
        }
        commands.push(Command::BufferBarrier {
            buffer: resource.id,
            before: barrier.state_before as u32,
            after: barrier.state_after as u32,
        });
        barrier.resource = resource.inner;
        patched.push(barrier);
    }
    let vtable = unsafe { *(wrapper.inner as *const *const ID3D12GraphicsCommandList_Vtbl) };
    unsafe {
        ((*vtable).ResourceBarrier)(
            wrapper.inner,
            patched.len() as u32,
            patched.as_ptr().cast::<D3D12_RESOURCE_BARRIER>(),
        )
    };
    let finished = state().finished;
    if !finished {
        wrapper
            .commands
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .extend(commands);
    }
}

unsafe extern "system" fn command_list_clear_depth_stencil_view(
    _this: *mut c_void,
    _view: windows::Win32::Graphics::Direct3D12::D3D12_CPU_DESCRIPTOR_HANDLE,
    _flags: windows::Win32::Graphics::Direct3D12::D3D12_CLEAR_FLAGS,
    _depth: f32,
    _stencil: u8,
    _rects: u32,
    _rect: *const windows::Win32::Foundation::RECT,
) {
    abort_capture(
        "the captured program called ID3D12GraphicsCommandList::ClearDepthStencilView, which this Direct3D 12 capture slice cannot record yet",
    );
}

unsafe extern "system" fn queue_execute_command_lists(
    this: *mut c_void,
    count: u32,
    lists: *const *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    if lists.is_null() {
        return;
    }
    let list_pointers = unsafe { std::slice::from_raw_parts(lists, count as usize) };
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
        guard.internal = None;
        drop(guard);
        if let Err(error) = crate::file::write(&path, &records) {
            failure_message(&format!(
                "Direct3D 12 capture could not be written: {error}"
            ));
        }
    }
}

fn apply_states(guard: &mut State, commands: &[Command]) {
    for command in commands {
        if let Command::BufferBarrier { buffer, after, .. } = command
            && let Some(resource) = guard.resources.get_mut(&buffer.raw())
        {
            resource.state = *after;
        }
    }
}

unsafe fn execute_queue(queue: *mut c_void, lists: &[*mut c_void]) {
    let vtable = unsafe { *(queue as *const *const ID3D12CommandQueue_Vtbl) };
    unsafe { ((*vtable).ExecuteCommandLists)(queue, lists.len() as u32, lists.as_ptr()) };
}

unsafe fn queue_signal(queue: *mut c_void, fence: *mut c_void, value: u64) -> HRESULT {
    let vtable = unsafe { *(queue as *const *const ID3D12CommandQueue_Vtbl) };
    unsafe { ((*vtable).Signal)(queue, fence, value) }
}

unsafe fn fence_wait_event(fence: *mut c_void, value: u64, event: HANDLE) -> HRESULT {
    let vtable = unsafe { *(fence as *const *const ID3D12Fence_Vtbl) };
    unsafe { ((*vtable).SetEventOnCompletion)(fence, value, event) }
}

fn capture_frame(
    guard: &mut State,
    queue: *mut c_void,
    frame: u32,
    real_lists: &[*mut c_void],
    commands: &[Command],
) -> Result<(), String> {
    ensure_internal(guard)?;
    let device_raw = guard.device_inner as *mut c_void;
    let device = std::mem::ManuallyDrop::new(unsafe { ID3D12Device::from_raw(device_raw) });
    wait_idle(queue, guard)?;
    let live: Vec<(u32, *mut c_void, BufferHeap, u64, u32)> = guard
        .resources
        .values()
        .map(|resource| {
            (
                resource.id.raw(),
                resource.inner as *mut c_void,
                resource.heap,
                resource.size,
                resource.state,
            )
        })
        .collect();
    let mut start = BTreeMap::new();
    let mut start_defaults = Vec::new();
    for (id, inner, heap, size, current) in &live {
        match heap {
            BufferHeap::Default => start_defaults.push((*id, *inner, *current, *size)),
            BufferHeap::Upload | BufferHeap::Readback => {
                start.insert(*id, unsafe { map_read(*inner, *size)? });
            }
        }
    }
    let defaults = read_defaults(&device, queue, guard, &start_defaults)?;
    start.extend(defaults);
    let mut final_states = BTreeMap::new();
    for (id, _, _, _, current) in &live {
        final_states.insert(*id, *current);
    }
    for command in commands {
        if let Command::BufferBarrier { buffer, after, .. } = command {
            final_states.insert(buffer.raw(), *after);
        }
    }
    unsafe { execute_queue(queue, real_lists) };
    wait_idle(queue, guard)?;
    let mut end = BTreeMap::new();
    let mut end_defaults = Vec::new();
    for (id, inner, heap, size, _) in &live {
        let current = final_states.get(id).copied().unwrap_or(0);
        match heap {
            BufferHeap::Default => end_defaults.push((*id, *inner, current, *size)),
            BufferHeap::Upload | BufferHeap::Readback => {
                end.insert(*id, unsafe { map_read(*inner, *size)? });
            }
        }
    }
    let defaults = read_defaults(&device, queue, guard, &end_defaults)?;
    end.extend(defaults);
    for (id, state) in final_states {
        if let Some(resource) = guard.resources.get_mut(&id) {
            resource.state = state;
        }
    }
    guard.records.push(Record::FrameBegin(frame));
    guard.records.push(Record::Submission {
        frame,
        submission: Submission {
            queue: 0,
            commands: commands.to_vec(),
        },
    });
    guard.records.push(Record::FrameEnd(frame));
    for (id, _, _, _, _) in &live {
        let resource = ObjectId::from_raw(*id);
        if let Some(data) = start.remove(id) {
            guard.records.push(Record::Content {
                frame,
                stage: ContentStage::Start,
                resource,
                data,
            });
        }
        if let Some(data) = end.remove(id) {
            guard.records.push(Record::Content {
                frame,
                stage: ContentStage::End,
                resource,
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
    let device = std::mem::ManuallyDrop::new(unsafe { ID3D12Device::from_raw(device_raw) });
    let allocator: ID3D12CommandAllocator =
        unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }
            .map_err(|error| format!("CreateCommandAllocator failed: {error}"))?;
    let list: ID3D12GraphicsCommandList = unsafe {
        device.CreateCommandList(
            0,
            D3D12_COMMAND_LIST_TYPE_DIRECT,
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

fn read_defaults(
    device: &ID3D12Device,
    queue: *mut c_void,
    guard: &mut State,
    entries: &[(u32, *mut c_void, u32, u64)],
) -> Result<BTreeMap<u32, Vec<u8>>, String> {
    if entries.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut readbacks = Vec::with_capacity(entries.len());
    for (id, _, _, size) in entries {
        let resource = create_readback(device, *size)?;
        readbacks.push((*id, resource, *size));
    }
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
    for ((id, inner, state, size), (_, readback, _)) in entries.iter().zip(readbacks.iter()) {
        let state_value = *state as i32;
        if state_value != D3D12_RESOURCE_STATE_COPY_SOURCE.0 {
            let barrier = transition(
                *inner,
                D3D12_RESOURCE_STATES(state_value),
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            );
            unsafe { barrier_list(list_raw, &[barrier]) };
        }
        unsafe {
            copy_region(list_raw, Interface::as_raw(readback), 0, *inner, 0, *size);
        }
        if state_value != D3D12_RESOURCE_STATE_COPY_SOURCE.0 {
            let barrier = transition(
                *inner,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
                D3D12_RESOURCE_STATES(state_value),
            );
            unsafe { barrier_list(list_raw, &[barrier]) };
        }
        let _ = id;
    }
    unsafe { internal.list.Close() }
        .map_err(|error| format!("Close internal list failed: {error}"))?;
    unsafe { execute_queue(queue, &[list_raw]) };
    wait_idle(queue, guard)?;
    let mut result = BTreeMap::new();
    for (id, readback, size) in readbacks {
        result.insert(id, unsafe { map_read(Interface::as_raw(&readback), size)? });
    }
    Ok(result)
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

fn create_readback(device: &ID3D12Device, size: u64) -> Result<ID3D12Resource, String> {
    let properties = D3D12_HEAP_PROPERTIES {
        Type: windows::Win32::Graphics::Direct3D12::D3D12_HEAP_TYPE_READBACK,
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
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
                &mut resource,
            )
            .map_err(|error| format!("CreateCommittedResource(readback) failed: {error}"))?;
    }
    resource.ok_or_else(|| "CreateCommittedResource(readback) returned no resource".to_owned())
}

unsafe fn map_read(resource: *mut c_void, size: u64) -> Result<Vec<u8>, String> {
    let resource = std::mem::ManuallyDrop::new(unsafe { ID3D12Resource::from_raw(resource) });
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
        "the captured program called an unsupported Direct3D 12 {} method (vtable slot {slot}), so this capture slice cannot record it",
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
}
