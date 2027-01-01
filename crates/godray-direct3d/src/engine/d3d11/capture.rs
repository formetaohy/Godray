use crate::engine::com::{
    raw_add_ref, raw_query_interface, raw_query_interface_object, raw_release,
};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, c_void};
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use godray_core::{CallStack, ObjectId};
use godray_model::d3d11 as md;
use godray_model::direct3d::{Box3D, Rect, Viewport};
use godray_model::{ContentStage, ResourceAccess};

use windows::Win32::Foundation::{
    CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_FEATURE_LEVEL, D3D_PRIMITIVE_TOPOLOGY,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIDeviceSubObject, IDXGIKeyedMutex, IDXGIKeyedMutex_Vtbl, IDXGIObject,
    IDXGIResource, IDXGIResource_Vtbl, IDXGIResource1, IDXGIResource1_Vtbl, IDXGISwapChain_Vtbl,
    IDXGISwapChain1_Vtbl, IDXGISwapChain3, IDXGISwapChain3_Vtbl,
};

use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, SetEvent, WaitForMultipleObjects,
};
use windows::core::{BOOL, GUID, HRESULT, Interface, PCSTR, PCWSTR};

use super::content;
use super::msaa;
use super::query_capture::{self, LiveQuery, QueryTracker};
use super::reference;
use super::translate;
use crate::d3d11::{planar_layout, resource_layout};

const CAPTURE_ACTIVE_ENV: &str = "GODRAY_CAPTURE";
const MAX_RESOURCE_CONTENT_BYTES: u64 = 1 << 30;
const MAX_FRAME_CONTENT_BYTES: u64 = 4 << 30;

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static FAILURE_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
pub(crate) static ORIGINAL_CREATE_DEVICE: AtomicUsize = AtomicUsize::new(0);
pub(crate) static ORIGINAL_CREATE_DEVICE_AND_SWAP_CHAIN: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy)]
struct WrapperEntry {
    inner: usize,
    object_id: u32,
}

static WRAPPERS: OnceLock<Mutex<BTreeMap<usize, WrapperEntry>>> = OnceLock::new();
static FOREIGN_DEVICES: OnceLock<Mutex<BTreeSet<usize>>> = OnceLock::new();

fn wrapper_registry() -> MutexGuard<'static, BTreeMap<usize, WrapperEntry>> {
    WRAPPERS
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn foreign_devices() -> MutexGuard<'static, BTreeSet<usize>> {
    FOREIGN_DEVICES
        .get_or_init(|| Mutex::new(BTreeSet::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) enum DeviceOwner {
    None,
    Captured,
    Foreign,
}

pub(crate) fn device_owner(pointer: *mut c_void) -> DeviceOwner {
    if pointer.is_null() {
        return DeviceOwner::None;
    }
    if foreign_devices().contains(&(pointer as usize)) {
        return DeviceOwner::Foreign;
    }
    if unwrap_pointer(pointer).is_some() {
        return DeviceOwner::Captured;
    }
    DeviceOwner::None
}

pub(crate) unsafe fn register_foreign_device(pointer: *mut c_void) {
    if !pointer.is_null() {
        foreign_devices().insert(pointer as usize);
    }
}

pub(crate) fn is_foreign_device(pointer: *mut c_void) -> bool {
    !pointer.is_null() && foreign_devices().contains(&(pointer as usize))
}

pub(crate) fn unwrap_pointer(pointer: *mut c_void) -> Option<*mut c_void> {
    if pointer.is_null() {
        return None;
    }
    wrapper_registry()
        .get(&(pointer as usize))
        .map(|entry| entry.inner as *mut c_void)
}

fn unwrap_object_pointer(pointer: *mut c_void) -> *mut c_void {
    unwrap_pointer(pointer).unwrap_or(pointer)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Device,
    Context,
    Buffer,
    Texture1D,
    Texture2D,
    Texture3D,
    RenderTargetView,
    DepthStencilView,
    ShaderResourceView,
    UnorderedAccessView,
    VertexShader,
    GeometryShader,
    HullShader,
    DomainShader,
    PixelShader,
    ComputeShader,
    InputLayout,
    RasterizerState,
    DepthStencilState,
    BlendState,
    SamplerState,
    Query,
    Predicate,
    Counter,
    ContextState,
    Fence,
    CommandList,
    Swapchain,
    DxgiResource,
    DxgiResource1,
    DxgiKeyedMutex,
    ClassLinkage,
    ClassInstance,
    UserDefinedAnnotation,
    VideoDevice,
    VideoContext,
    VideoDecoder,
    VideoProcessor,
    VideoProcessorEnumerator,
    VideoDecoderOutputView,
    VideoProcessorInputView,
    VideoProcessorOutputView,
    VideoCryptoSession,
    VideoAuthenticatedChannel,
}

impl Kind {
    const fn name(self) -> &'static str {
        match self {
            Self::Device => "device",
            Self::Context => "device context",
            Self::Buffer => "buffer",
            Self::Texture1D => "texture1d",
            Self::Texture2D => "texture2d",
            Self::Texture3D => "texture3d",
            Self::RenderTargetView => "render target view",
            Self::DepthStencilView => "depth stencil view",
            Self::ShaderResourceView => "shader resource view",
            Self::UnorderedAccessView => "unordered access view",
            Self::VertexShader => "vertex shader",
            Self::GeometryShader => "geometry shader",
            Self::HullShader => "hull shader",
            Self::DomainShader => "domain shader",
            Self::PixelShader => "pixel shader",
            Self::ComputeShader => "compute shader",
            Self::InputLayout => "input layout",
            Self::RasterizerState => "rasterizer state",
            Self::DepthStencilState => "depth stencil state",
            Self::BlendState => "blend state",
            Self::SamplerState => "sampler state",
            Self::Query => "query",
            Self::Predicate => "predicate",
            Self::Counter => "counter",
            Self::ContextState => "context state",
            Self::Fence => "fence",
            Self::CommandList => "command list",
            Self::Swapchain => "swapchain",
            Self::DxgiResource => "DXGI resource",
            Self::DxgiResource1 => "DXGI resource1",
            Self::DxgiKeyedMutex => "DXGI keyed mutex",
            Self::ClassLinkage => "class linkage",
            Self::ClassInstance => "class instance",
            Self::UserDefinedAnnotation => "user defined annotation",
            Self::VideoDevice => "video device",
            Self::VideoContext => "video context",
            Self::VideoDecoder => "video decoder",
            Self::VideoProcessor => "video processor",
            Self::VideoProcessorEnumerator => "video processor enumerator",
            Self::VideoDecoderOutputView => "video decoder output view",
            Self::VideoProcessorInputView => "video processor input view",
            Self::VideoProcessorOutputView => "video processor output view",
            Self::VideoCryptoSession => "video crypto session",
            Self::VideoAuthenticatedChannel => "video authenticated channel",
        }
    }
}

#[derive(Clone, Copy)]
enum SharedTarget {
    Resource(u32),
    Fence(u32),
}

#[repr(C)]
struct Wrapper {
    vtable: *const usize,
    kind: Kind,
    inner: *mut c_void,
    refs: AtomicU32,
    object_id: u32,
    owner: usize,
    device: usize,
    interfaces: Vec<GUID>,
    _storage: Box<[usize]>,
}

struct LiveResource {
    id: u32,
    desc: md::ResourceDesc,
    inner: usize,
    _owned: ID3D11Resource,
}

struct MappedWrite {
    resource: u32,
    subresource: u32,
    map_type: u32,
    p_data: usize,
    row_pitch: u32,
    depth_pitch: u32,
    inner: usize,
    shadow: Option<Vec<u8>>,
}

struct DeferredContextState {
    id: u32,
    commands: Vec<md::Command>,
    command_stacks: Vec<u32>,
}

#[derive(Clone)]
struct ContentBaseline {
    source: godray_model::ContentSource,
    generation: u64,
    bytes: u64,
    data: Arc<Vec<u8>>,
}

struct ActiveFrame {
    frame: u32,
    start: BTreeMap<u32, Vec<u8>>,
    start_reused: BTreeMap<u32, ContentBaseline>,
    content_skipped: BTreeSet<u32>,
    snapshot_bytes: u64,
    writes: BTreeSet<u32>,
    commands: Vec<md::Command>,
    command_stacks: Vec<u32>,
    queries: QueryTracker,
}

struct LiveSwapchain {
    desc: md::SwapchainDesc,
    buffers: BTreeMap<u32, u32>,
}

struct Settings {
    path: Option<PathBuf>,
    first: u32,
    last: u32,
    capture_id: Option<u64>,
    max_bytes: Option<u64>,
}

struct PendingWrite {
    path: PathBuf,
    records: Vec<md::Record>,
    capture_id: Option<u64>,
    max_bytes: Option<u64>,
}

struct RemovedWatcher {
    stop: usize,
    watcher: usize,
    forward: usize,
    join: Option<std::thread::JoinHandle<()>>,
}

struct State {
    settings: Settings,
    device_inner: usize,
    device_wrapper: usize,
    context_inner: usize,
    next_id: u32,
    frames: u32,
    frame_touched: bool,
    finished: bool,
    records: Vec<md::Record>,
    resources: BTreeMap<u32, LiveResource>,
    view_resources: BTreeMap<u32, u32>,
    objects: BTreeMap<usize, u32>,
    swapchains: BTreeMap<u32, LiveSwapchain>,
    mapped: Vec<MappedWrite>,
    deferred_contexts: BTreeMap<usize, DeferredContextState>,
    active: Option<ActiveFrame>,
    shared_handles: BTreeMap<(u8, usize), SharedTarget>,
    shared_names: BTreeMap<(u8, Vec<u16>), SharedTarget>,
    keyed_mutex_keys: BTreeMap<u32, u64>,
    keyed_mutex_held: BTreeSet<u32>,
    decoder_buffers: BTreeMap<(u32, i32), (usize, u32)>,
    released_decoder_buffers: BTreeMap<(u32, i32), Vec<u8>>,
    queries: BTreeMap<u32, LiveQuery>,
    pool_kinds: BTreeMap<u32, u8>,
    stacks: BTreeMap<CallStack, u32>,
    fault_keys: BTreeSet<(String, i32)>,
    removed_watchers: BTreeMap<u32, RemovedWatcher>,
    info_queue_next: u64,
    info_queue_available: Option<bool>,
    content_generations: BTreeMap<u32, u64>,
    content_baselines: BTreeMap<u32, ContentBaseline>,
}

impl State {
    fn capture_stack(&mut self) -> u32 {
        let stack = godray_core::capture(0);
        if stack.is_empty() {
            return 0;
        }
        if let Some(id) = self.stacks.get(&stack) {
            return *id;
        }
        let id = self.stacks.len() as u32 + 1;
        self.stacks.insert(stack.clone(), id);
        self.records.push(md::Record::CallStack { id, stack });
        id
    }

    fn keyed_mutex_key(&self, resource: u32) -> u64 {
        self.keyed_mutex_keys.get(&resource).copied().unwrap_or(0)
    }

    fn keyed_mutex_acquired(&self, resource: u32) -> bool {
        self.keyed_mutex_held.contains(&resource)
    }

    fn pool_texture_mapped(&self, tile_pool: u32) -> bool {
        self.pool_kinds
            .get(&tile_pool)
            .is_some_and(|kinds| kinds & POOL_TEXTURE_KIND != 0)
    }
}

fn state() -> MutexGuard<'static, State> {
    STATE
        .get()
        .expect("direct3d11 capture state exists")
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn resolve_resource_ids(guard: &State, ids: &[ObjectId]) -> Vec<u32> {
    let mut resources = Vec::new();
    for id in ids {
        let raw = id.raw();
        let resource = if guard.resources.contains_key(&raw) {
            Some(raw)
        } else {
            guard
                .view_resources
                .get(&raw)
                .copied()
                .filter(|resource| guard.resources.contains_key(resource))
        };
        if let Some(resource) = resource
            && !resources.contains(&resource)
        {
            resources.push(resource);
        }
    }
    resources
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
        .map_err(|_| "Direct3D 11 content length does not fit in u64".to_owned())?;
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
                .map_err(|_| "Direct3D 11 content offset does not fit this host".to_owned())?;
            let end =
                start
                    .checked_add(usize::try_from(span.len).map_err(|_| {
                        "Direct3D 11 content length does not fit this host".to_owned()
                    })?)
                    .ok_or_else(|| "Direct3D 11 content span overflow".to_owned())?;
            let bytes = data
                .get(start..end)
                .ok_or_else(|| "Direct3D 11 content span exceeds content".to_owned())?;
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
    let ranges = crate::d3d11::content_ranges(desc)?;
    godray_model::diff_content_spans(baseline, current, &ranges)
}

fn capture_start_resources(guard: &mut State, resources: &[u32]) -> Result<(), String> {
    if guard.finished {
        return Ok(());
    }
    let expected = guard.frames.saturating_add(1);
    if !guard
        .active
        .as_ref()
        .is_some_and(|active| active.frame == expected)
    {
        return Ok(());
    }
    let device =
        ManuallyDrop::new(unsafe { ID3D11Device::from_raw(guard.device_inner as *mut c_void) });
    let context = ManuallyDrop::new(unsafe {
        ID3D11DeviceContext::from_raw(guard.context_inner as *mut c_void)
    });
    for &id in resources {
        let skip = guard.active.as_ref().is_some_and(|active| {
            active.start.contains_key(&id)
                || active.start_reused.contains_key(&id)
                || active.content_skipped.contains(&id)
        });
        if skip {
            continue;
        }
        let Some((inner, desc)) = guard
            .resources
            .get(&id)
            .map(|resource| (resource.inner, resource.desc.clone()))
        else {
            continue;
        };
        if !content::snapshot_supported(&desc) {
            continue;
        }
        if content::is_tile_pool(&desc) && guard.pool_texture_mapped(id) {
            continue;
        }
        let size = crate::d3d11::canonical_size(&desc).unwrap_or(0);
        let used = guard
            .active
            .as_ref()
            .map_or(0, |active| active.snapshot_bytes);
        if size > MAX_RESOURCE_CONTENT_BYTES || used.saturating_add(size) > MAX_FRAME_CONTENT_BYTES
        {
            if let Some(active) = guard.active.as_mut() {
                active.content_skipped.insert(id);
            }
            continue;
        }
        if let Some(active) = guard.active.as_mut() {
            active.snapshot_bytes = active.snapshot_bytes.saturating_add(size);
        }
        if let Some(baseline) = guard.content_baselines.get(&id)
            && baseline.generation == guard.content_generations.get(&id).copied().unwrap_or(0)
        {
            let baseline = baseline.clone();
            if let Some(active) = guard.active.as_mut() {
                active.start_reused.insert(id, baseline);
            }
            continue;
        }
        let mapped = guard
            .mapped
            .iter()
            .find(|mapped| mapped.resource == id && mapped.subresource == 0)
            .map(|mapped| {
                (
                    mapped.subresource,
                    mapped.p_data,
                    mapped.row_pitch,
                    mapped.depth_pitch,
                )
            });
        let data = if content::is_tile_pool(&desc) {
            let md::ResourceKind::Buffer(buffer) = &desc.kind else {
                unreachable!("tile pool is a buffer");
            };
            unsafe {
                content::read_tile_pool(
                    &device,
                    &context,
                    inner as *mut c_void,
                    u64::from(buffer.byte_width),
                )
            }
        } else if let Some((subresource, pointer, row_pitch, depth_pitch)) =
            mapped.filter(|_| mapped_snapshot_supported(&desc))
        {
            unsafe { capture_mapped_data(&desc, subresource, pointer, row_pitch, depth_pitch) }
        } else {
            let key = guard.keyed_mutex_key(id);
            let held = guard.keyed_mutex_acquired(id);
            unsafe {
                content::read_contents_keyed(
                    &device,
                    &context,
                    inner as *mut c_void,
                    &desc,
                    key,
                    held,
                )
            }
        }
        .map_err(|message| {
            format!("Direct3D 11 capture could not read resource {id} start content: {message}")
        })?;
        if let Some(active) = guard.active.as_mut() {
            active.start.insert(id, data);
        }
    }
    Ok(())
}

fn capture_start_ids(guard: &mut State, ids: &[ObjectId]) -> Result<(), String> {
    let resources = resolve_resource_ids(guard, ids);
    capture_start_resources(guard, &resources)
}

fn capture_accesses(
    guard: &mut State,
    accesses: &[(ObjectId, ResourceAccess)],
) -> Result<(), String> {
    let ids: Vec<ObjectId> = accesses.iter().map(|(id, _)| *id).collect();
    let resources = resolve_resource_ids(guard, &ids);
    let mut writes = Vec::new();
    for (id, access) in accesses {
        if !access.writes() {
            continue;
        }
        let raw = id.raw();
        let resource = if guard.resources.contains_key(&raw) {
            Some(raw)
        } else {
            guard
                .view_resources
                .get(&raw)
                .copied()
                .filter(|resource| guard.resources.contains_key(resource))
        };
        if let Some(resource) = resource
            && !writes.contains(&resource)
        {
            writes.push(resource);
        }
    }
    capture_start_resources(guard, &resources)?;
    if let Some(active) = guard.active.as_mut() {
        active.writes.extend(writes);
    }
    Ok(())
}

fn touch_active_resources(ids: &[ObjectId]) {
    if ids.is_empty() {
        return;
    }
    let mut guard = state();
    if let Err(message) = capture_start_ids(&mut guard, ids) {
        drop(guard);
        abort_capture(&message);
    }
}

fn touch_accesses(accesses: &[(ObjectId, ResourceAccess)]) {
    if accesses.is_empty() {
        return;
    }
    let mut guard = state();
    if let Err(message) = capture_accesses(&mut guard, accesses) {
        drop(guard);
        abort_capture(&message);
    }
}

fn touch_immediate_resources(wrapper: &Wrapper, ids: &[ObjectId]) {
    if wrapper.object_id == 0 {
        touch_active_resources(ids);
    }
}

fn touch_command_resources(guard: &mut State, command: &md::Command) -> Result<(), String> {
    let mut accesses = Vec::new();
    reference::command_accesses(command, &mut accesses);
    capture_accesses(guard, &accesses)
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
    let _ = std::fs::write(&temporary, message);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::rename(&temporary, &path);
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
        capture_id: None,
        max_bytes: None,
    })
}

pub(crate) fn attach() -> Result<(), String> {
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
        device_wrapper: 0,
        context_inner: 0,
        next_id: 1,
        frames: 0,
        frame_touched: false,
        finished: false,
        records: Vec::new(),
        resources: BTreeMap::new(),
        view_resources: BTreeMap::new(),
        objects: BTreeMap::new(),
        swapchains: BTreeMap::new(),
        mapped: Vec::new(),
        deferred_contexts: BTreeMap::new(),
        active: None,
        shared_handles: BTreeMap::new(),
        shared_names: BTreeMap::new(),
        keyed_mutex_keys: BTreeMap::new(),
        keyed_mutex_held: BTreeSet::new(),
        decoder_buffers: BTreeMap::new(),
        released_decoder_buffers: BTreeMap::new(),
        queries: BTreeMap::new(),
        pool_kinds: BTreeMap::new(),
        stacks: BTreeMap::new(),
        fault_keys: BTreeSet::new(),
        removed_watchers: BTreeMap::new(),
        info_queue_next: 0,
        info_queue_available: None,
        content_generations: BTreeMap::new(),
        content_baselines: BTreeMap::new(),
    };
    STATE
        .set(Mutex::new(initial))
        .map_err(|_| "Direct3D 11 capture state was already set".to_owned())
}

pub(crate) unsafe extern "system" fn create_device_hook(
    adapter: *mut c_void,
    driver_type: D3D_DRIVER_TYPE,
    software: windows::Win32::Foundation::HMODULE,
    flags: D3D11_CREATE_DEVICE_FLAG,
    feature_levels: *const D3D_FEATURE_LEVEL,
    feature_levels_count: u32,
    sdk_version: u32,
    device: *mut *mut c_void,
    feature_level: *mut D3D_FEATURE_LEVEL,
    immediate_context: *mut *mut c_void,
) -> HRESULT {
    let original = ORIGINAL_CREATE_DEVICE.load(Ordering::Acquire);
    if original == 0 {
        abort_capture("D3D11CreateDevice was called without a captured entry point");
    }
    let original: unsafe extern "system" fn(
        *mut c_void,
        D3D_DRIVER_TYPE,
        windows::Win32::Foundation::HMODULE,
        D3D11_CREATE_DEVICE_FLAG,
        *const D3D_FEATURE_LEVEL,
        u32,
        u32,
        *mut *mut c_void,
        *mut D3D_FEATURE_LEVEL,
        *mut *mut c_void,
    ) -> HRESULT = unsafe { std::mem::transmute(original) };
    let adapter = crate::engine::capture::unwrap_capture_pointer(adapter);
    let requested_flags = flags;
    let flags = if validation_requested() {
        flags | D3D11_CREATE_DEVICE_DEBUG
    } else {
        flags
    };
    let mut result = unsafe {
        original(
            adapter,
            driver_type,
            software,
            flags,
            feature_levels,
            feature_levels_count,
            sdk_version,
            device,
            feature_level,
            immediate_context,
        )
    };
    if result.0 < 0 && flags != requested_flags {
        eprintln!("w Direct3D 11 debug layer is unavailable; retrying without validation");
        result = unsafe {
            original(
                adapter,
                driver_type,
                software,
                requested_flags,
                feature_levels,
                feature_levels_count,
                sdk_version,
                device,
                feature_level,
                immediate_context,
            )
        };
    }
    if result.0 < 0 || device.is_null() {
        return result;
    }
    let raw_device = unsafe { *device };
    if raw_device.is_null() {
        return result;
    }
    let level = if feature_level.is_null() {
        D3D_FEATURE_LEVEL(0)
    } else {
        unsafe { *feature_level }
    };
    let Some(wrapped_device) = (unsafe { wrap_device(raw_device, level) }) else {
        return result;
    };
    unsafe { *device = wrapped_device };
    if !immediate_context.is_null() {
        let raw_context = unsafe { *immediate_context };
        if !raw_context.is_null() {
            let wrapped_context = unsafe { wrap_context(raw_context, raw_device as usize) };
            unsafe { *immediate_context = wrapped_context };
        }
    }
    result
}

pub(crate) unsafe extern "system" fn create_device_and_swap_chain_hook(
    adapter: *mut c_void,
    driver_type: D3D_DRIVER_TYPE,
    software: windows::Win32::Foundation::HMODULE,
    flags: D3D11_CREATE_DEVICE_FLAG,
    feature_levels: *const D3D_FEATURE_LEVEL,
    feature_levels_count: u32,
    sdk_version: u32,
    swapchain_desc: *const windows::Win32::Graphics::Dxgi::DXGI_SWAP_CHAIN_DESC,
    swapchain: *mut *mut c_void,
    device: *mut *mut c_void,
    feature_level: *mut D3D_FEATURE_LEVEL,
    immediate_context: *mut *mut c_void,
) -> HRESULT {
    let original = ORIGINAL_CREATE_DEVICE_AND_SWAP_CHAIN.load(Ordering::Acquire);
    if original == 0 {
        abort_capture("D3D11CreateDeviceAndSwapChain was called without a captured entry point");
    }
    let original: unsafe extern "system" fn(
        *mut c_void,
        D3D_DRIVER_TYPE,
        windows::Win32::Foundation::HMODULE,
        D3D11_CREATE_DEVICE_FLAG,
        *const D3D_FEATURE_LEVEL,
        u32,
        u32,
        *const windows::Win32::Graphics::Dxgi::DXGI_SWAP_CHAIN_DESC,
        *mut *mut c_void,
        *mut *mut c_void,
        *mut D3D_FEATURE_LEVEL,
        *mut *mut c_void,
    ) -> HRESULT = unsafe { std::mem::transmute(original) };
    let adapter = crate::engine::capture::unwrap_capture_pointer(adapter);
    let requested_flags = flags;
    let flags = if validation_requested() {
        flags | D3D11_CREATE_DEVICE_DEBUG
    } else {
        flags
    };
    let mut result = unsafe {
        original(
            adapter,
            driver_type,
            software,
            flags,
            feature_levels,
            feature_levels_count,
            sdk_version,
            swapchain_desc,
            swapchain,
            device,
            feature_level,
            immediate_context,
        )
    };
    if result.0 < 0 && flags != requested_flags {
        eprintln!("w Direct3D 11 debug layer is unavailable; retrying without validation");
        result = unsafe {
            original(
                adapter,
                driver_type,
                software,
                requested_flags,
                feature_levels,
                feature_levels_count,
                sdk_version,
                swapchain_desc,
                swapchain,
                device,
                feature_level,
                immediate_context,
            )
        };
    }
    if result.0 < 0 || device.is_null() {
        return result;
    }
    let raw_device = unsafe { *device };
    if raw_device.is_null() {
        return result;
    }
    let level = if feature_level.is_null() {
        D3D_FEATURE_LEVEL(0)
    } else {
        unsafe { *feature_level }
    };
    let Some(wrapped_device) = (unsafe { wrap_device(raw_device, level) }) else {
        return result;
    };
    unsafe { *device = wrapped_device };
    if !immediate_context.is_null() {
        let raw_context = unsafe { *immediate_context };
        if !raw_context.is_null() {
            let wrapped_context = unsafe { wrap_context(raw_context, raw_device as usize) };
            unsafe { *immediate_context = wrapped_context };
        }
    }
    if !swapchain.is_null() {
        let raw_swapchain = unsafe { *swapchain };
        if !raw_swapchain.is_null() && !swapchain_desc.is_null() {
            let desc = unsafe { *swapchain_desc };
            let model = md::SwapchainDesc {
                width: desc.BufferDesc.Width,
                height: desc.BufferDesc.Height,
                format: desc.BufferDesc.Format.0 as u32,
                stereo: false,
                sample_count: desc.SampleDesc.Count,
                sample_quality: desc.SampleDesc.Quality,
                buffer_usage: desc.BufferUsage.0,
                buffer_count: desc.BufferCount,
                scaling: 0,
                swap_effect: desc.SwapEffect.0 as u32,
                alpha_mode: 0,
                flags: desc.Flags,
            };
            let wrapped = unsafe { wrap_swapchain(raw_swapchain, model) };
            unsafe { *swapchain = wrapped };
        }
    }
    result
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

fn persistent_record(record: &md::Record) -> bool {
    matches!(
        record,
        md::Record::CaptureInfo(_)
            | md::Record::CaptureEnvironment(_)
            | md::Record::Device(_)
            | md::Record::Resource { .. }
            | md::Record::ObjectNamed { .. }
            | md::Record::Shader { .. }
            | md::Record::InputLayout { .. }
            | md::Record::View { .. }
            | md::Record::State { .. }
            | md::Record::ClassLinkage { .. }
            | md::Record::ClassInstance { .. }
            | md::Record::Query { .. }
            | md::Record::Counter { .. }
            | md::Record::ContextState { .. }
            | md::Record::Fence { .. }
            | md::Record::Video { .. }
            | md::Record::CommandList { .. }
            | md::Record::Swapchain { .. }
            | md::Record::SwapchainResized { .. }
            | md::Record::CallStack { .. }
            | md::Record::ResourceStack { .. }
    )
}

fn reset_capture_session(guard: &mut State) {
    guard.settings.path = None;
    guard.settings.first = u32::MAX;
    guard.settings.last = 0;
    guard.settings.capture_id = None;
    guard.settings.max_bytes = None;
    guard.frames = 0;
    guard.frame_touched = false;
    guard.finished = false;
    guard.active = None;
    guard.fault_keys.clear();
    guard.content_generations.clear();
    guard.content_baselines.clear();
}

fn clear_capture_state(guard: &mut State) {
    guard.resources.clear();
    guard.view_resources.clear();
    guard.objects.clear();
    guard.swapchains.clear();
    guard.mapped.clear();
    guard.deferred_contexts.clear();
    guard.shared_handles.clear();
    guard.shared_names.clear();
    guard.keyed_mutex_keys.clear();
    guard.keyed_mutex_held.clear();
    guard.decoder_buffers.clear();
    guard.released_decoder_buffers.clear();
    guard.queries.clear();
    guard.pool_kinds.clear();
    guard.content_generations.clear();
    guard.content_baselines.clear();
}

fn finish_for_fault(guard: &mut State) -> Option<PendingWrite> {
    if guard.finished {
        return None;
    }
    if let Some(active) = guard.active.as_ref() {
        let frame = Some(active.frame);
        let event = (!active.commands.is_empty()).then_some(active.commands.len() as u32);
        let messages = collect_debug_messages(guard, frame, event);
        for message in messages {
            guard
                .records
                .push(md::Record::Diagnostic(diagnostic_from_d3d(message)));
        }
    }
    if let Some(mut active) = guard.active.take() {
        let frame = active.frame;
        if !active.commands.is_empty() {
            guard.records.push(md::Record::Commands {
                frame,
                commands: active.commands,
            });
            if active.command_stacks.iter().any(|stack| *stack != 0) {
                guard.records.push(md::Record::EventStacks {
                    frame,
                    first: 1,
                    stacks: active.command_stacks,
                });
            }
        }
        for result in active.queries.take_captured() {
            guard
                .records
                .push(md::Record::QueryResult { frame, result });
        }
        for (id, data) in active.start {
            guard.records.push(md::Record::Content {
                frame,
                stage: ContentStage::Start,
                resource: ObjectId::from_raw(id),
                data,
            });
        }
        guard.records.push(md::Record::FrameEnd(frame));
    }
    guard.finished = true;
    let Some(path) = guard.settings.path.clone() else {
        let message = "Direct3D 11 capture faulted before a frame was captured".to_owned();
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

fn validation_requested() -> bool {
    std::env::var_os("GODRAY_VALIDATION").as_deref() == Some(OsStr::new("1"))
}

fn diagnostic_from_d3d(
    message: godray_model::direct3d::D3dDebugMessage,
) -> godray_model::DiagnosticMessage {
    godray_model::DiagnosticMessage {
        frame: message.frame,
        event: message.event,
        recording: None,
        command: None,
        severity: godray_model::DiagnosticSeverity::from_d3d(message.severity),
        category: godray_model::d3d_category_name(message.category),
        id: message.id.to_string(),
        message: message.description,
    }
}

fn drain_diagnostics(guard: &mut State, frame: Option<u32>, event: Option<u32>) {
    for message in collect_debug_messages(guard, frame, event) {
        guard
            .records
            .push(md::Record::Diagnostic(diagnostic_from_d3d(message)));
    }
}

fn collect_debug_messages(
    guard: &mut State,
    frame: Option<u32>,
    event: Option<u32>,
) -> Vec<godray_model::direct3d::D3dDebugMessage> {
    if guard.info_queue_available == Some(false) {
        return Vec::new();
    }
    let inner = guard.device_inner as *mut c_void;
    if inner.is_null() {
        return Vec::new();
    }
    let Some(raw) = (unsafe { raw_query_interface_object(inner, &ID3D11InfoQueue::IID) }) else {
        guard.info_queue_available = Some(false);
        return Vec::new();
    };
    guard.info_queue_available = Some(true);
    let queue = unsafe { ID3D11InfoQueue::from_raw(raw) };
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
        let message_pointer = buffer.as_mut_ptr().cast::<D3D11_MESSAGE>();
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
            String::from_utf8_lossy(bytes)
                .trim_end_matches('\0')
                .to_owned()
        };
        messages.push(godray_model::direct3d::D3dDebugMessage {
            frame,
            event,
            severity: message.Severity.0 as u32,
            category: message.Category.0 as u32,
            id: message.ID.0 as u32,
            description,
        });
    }
    guard.info_queue_next = count;
    drop(queue);
    messages
}

fn record_removed_fault(operation: &str, reason: i32) {
    let stack = godray_core::capture(0);
    let mut guard = state();
    let frame = guard
        .active
        .as_ref()
        .map(|active| active.frame)
        .or((guard.frames != 0).then_some(guard.frames));
    let event = guard
        .active
        .as_ref()
        .and_then(|active| (!active.commands.is_empty()).then_some(active.commands.len() as u32));
    let debug_messages = collect_debug_messages(&mut guard, frame, event);
    let report = godray_model::direct3d::D3dFaultReport {
        frame,
        event,
        operation: operation.to_owned(),
        reason,
        debug_messages,
        call_stack: stack,
        ..Default::default()
    };
    let key = (report.operation.clone(), report.reason);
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

fn stop_removed_watchers() {
    let watchers: Vec<RemovedWatcher> = {
        let mut guard = state();
        std::mem::take(&mut guard.removed_watchers)
            .into_values()
            .collect()
    };
    for watcher in watchers {
        let stop = HANDLE(watcher.stop as *mut c_void);
        unsafe {
            let _ = SetEvent(stop);
        }
        if let Some(join) = watcher.join {
            let _ = join.join();
        }
        unsafe {
            let _ = CloseHandle(HANDLE(watcher.watcher as *mut c_void));
            let _ = CloseHandle(HANDLE(watcher.forward as *mut c_void));
            let _ = CloseHandle(stop);
        }
    }
}

fn removed_watcher_thread(
    inner_device: usize,
    watcher_raw: usize,
    stop_raw: usize,
    forward_raw: usize,
) {
    let watcher = HANDLE(watcher_raw as *mut c_void);
    let stop = HANDLE(stop_raw as *mut c_void);
    let wait = unsafe { WaitForMultipleObjects(&[stop, watcher], false, u32::MAX) };
    if wait.0 != WAIT_OBJECT_0.0 + 1 {
        return;
    }
    let vtable = unsafe { device_vtable(inner_device as *mut c_void) };
    let removed = unsafe { (vtable.GetDeviceRemovedReason)(inner_device as *mut c_void) };
    let reason = if removed.0 < 0 {
        removed.0
    } else {
        windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED.0
    };
    unsafe {
        let _ = SetEvent(HANDLE(forward_raw as *mut c_void));
    }
    record_removed_fault("DeviceRemovedEvent", reason);
}

unsafe extern "system" fn device_register_device_removed_event(
    this: *mut c_void,
    event: HANDLE,
    cookie: *mut u32,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device4_Vtbl) };
    let Ok(watcher) = (unsafe { CreateEventW(None, true, false, None) }) else {
        return unsafe { (vtable.RegisterDeviceRemovedEvent)(wrapper.inner, event, cookie) };
    };
    let mut local_cookie = 0u32;
    let result =
        unsafe { (vtable.RegisterDeviceRemovedEvent)(wrapper.inner, watcher, &mut local_cookie) };
    if result.0 < 0 {
        unsafe {
            let _ = CloseHandle(watcher);
        }
        return result;
    }
    let mut forward = HANDLE(std::ptr::null_mut());
    let duplicated = unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            event,
            GetCurrentProcess(),
            &mut forward,
            0,
            false,
            DUPLICATE_SAME_ACCESS,
        )
    };
    let stop = if duplicated.is_ok() && !forward.0.is_null() {
        unsafe { CreateEventW(None, true, false, None) }.ok()
    } else {
        None
    };
    let stop = match stop {
        Some(stop) => stop,
        None => {
            if !forward.0.is_null() {
                unsafe {
                    let _ = CloseHandle(forward);
                }
            }
            unsafe {
                (vtable.UnregisterDeviceRemoved)(wrapper.inner, local_cookie);
                let _ = CloseHandle(watcher);
            }
            return unsafe { (vtable.RegisterDeviceRemovedEvent)(wrapper.inner, event, cookie) };
        }
    };
    let inner_device = wrapper.inner as usize;
    let watcher_raw = watcher.0 as usize;
    let stop_raw = stop.0 as usize;
    let forward_raw = forward.0 as usize;
    let join = std::thread::Builder::new()
        .name("godray-d3d11-removed".to_owned())
        .spawn(move || removed_watcher_thread(inner_device, watcher_raw, stop_raw, forward_raw));
    let Ok(join) = join else {
        unsafe {
            (vtable.UnregisterDeviceRemoved)(wrapper.inner, local_cookie);
            let _ = CloseHandle(stop);
            let _ = CloseHandle(forward);
            let _ = CloseHandle(watcher);
        }
        return unsafe { (vtable.RegisterDeviceRemovedEvent)(wrapper.inner, event, cookie) };
    };
    if !cookie.is_null() {
        unsafe {
            *cookie = local_cookie;
        }
    }
    let mut guard = state();
    guard.removed_watchers.insert(
        local_cookie,
        RemovedWatcher {
            stop: stop_raw,
            watcher: watcher_raw,
            forward: forward_raw,
            join: Some(join),
        },
    );
    result
}

unsafe extern "system" fn device_unregister_device_removed(this: *mut c_void, cookie: u32) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device4_Vtbl) };
    unsafe { (vtable.UnregisterDeviceRemoved)(wrapper.inner, cookie) };
    let watcher = state().removed_watchers.remove(&cookie);
    if let Some(watcher) = watcher {
        let stop = HANDLE(watcher.stop as *mut c_void);
        unsafe {
            let _ = SetEvent(stop);
        }
        if let Some(join) = watcher.join {
            let _ = join.join();
        }
        unsafe {
            let _ = CloseHandle(HANDLE(watcher.watcher as *mut c_void));
            let _ = CloseHandle(HANDLE(watcher.forward as *mut c_void));
            let _ = CloseHandle(stop);
        }
    }
}

unsafe extern "system" fn device_get_resource_tiling(
    this: *mut c_void,
    resource: *mut c_void,
    num_tiles: *mut u32,
    packed_mips: *mut D3D11_PACKED_MIP_DESC,
    tile_shape: *mut D3D11_TILE_SHAPE,
    num_subresource_tilings: *mut u32,
    first_subresource_tiling: u32,
    subresource_tilings: *mut D3D11_SUBRESOURCE_TILING,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device2_Vtbl) };
    unsafe {
        (vtable.GetResourceTiling)(
            wrapper.inner,
            unwrap_object_pointer(resource),
            num_tiles,
            packed_mips,
            tile_shape,
            num_subresource_tilings,
            first_subresource_tiling,
            subresource_tilings,
        );
    }
}

unsafe extern "system" fn device_get_device_removed_reason(this: *mut c_void) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device_Vtbl) };
    let result = unsafe { (vtable.GetDeviceRemovedReason)(wrapper.inner) };
    if result.0 < 0 {
        record_removed_fault("GetDeviceRemovedReason", result.0);
    }
    result
}

fn present_failure_record(
    guard: &mut State,
    result: HRESULT,
    frame: Option<u32>,
) -> Option<md::Record> {
    let device_removed = [
        windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED.0,
        windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_HUNG.0,
        windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_RESET.0,
        windows::Win32::Graphics::Dxgi::DXGI_ERROR_DRIVER_INTERNAL_ERROR.0,
    ];
    if !device_removed.contains(&result.0) {
        return None;
    }
    let inner = guard.device_inner as *mut c_void;
    let frame = frame.or_else(|| {
        guard
            .active
            .as_ref()
            .map(|active| active.frame)
            .or((guard.frames != 0).then_some(guard.frames))
    });
    let event = guard
        .active
        .as_ref()
        .and_then(|active| (!active.commands.is_empty()).then_some(active.commands.len() as u32));
    if inner.is_null() {
        return None;
    }
    let mut reason = result.0;
    if result.0 == windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED.0 {
        let vtable = unsafe { &**(inner as *const *const ID3D11Device_Vtbl) };
        let removed = unsafe { (vtable.GetDeviceRemovedReason)(inner) };
        if removed.0 != 0 {
            reason = removed.0;
        }
    }
    let debug_messages = collect_debug_messages(guard, frame, event);
    Some(md::Record::Fault(godray_model::direct3d::D3dFaultReport {
        frame,
        event,
        operation: "Present".to_owned(),
        reason,
        debug_messages,
        call_stack: godray_core::capture(0),
        ..Default::default()
    }))
}

pub(super) fn record_present_failure(result: HRESULT) {
    let mut guard = state();
    let Some(record) = present_failure_record(&mut guard, result, None) else {
        return;
    };
    let md::Record::Fault(report) = &record else {
        return;
    };
    let key = (report.operation.clone(), report.reason);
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

unsafe fn raw_query_interface_iid(inner: *mut c_void, iid: &GUID) -> *mut c_void {
    unsafe { raw_query_interface_object(inner, iid).unwrap_or(std::ptr::null_mut()) }
}

unsafe fn device_feature_level(inner: *mut c_void) -> u32 {
    let vtable = unsafe { &**(inner as *const *const ID3D11Device_Vtbl) };
    unsafe { (vtable.GetFeatureLevel)(inner).0 as u32 }
}

unsafe fn adapter_information(inner: *mut c_void) -> (String, u64) {
    let dxgi_device_ptr = unsafe { raw_query_interface_iid(inner, &IDXGIDevice::IID) };
    if dxgi_device_ptr.is_null() {
        return ("Direct3D 11 adapter".to_owned(), 0);
    }
    let dxgi_device = unsafe { IDXGIDevice::from_raw(dxgi_device_ptr) };
    let adapter = unsafe { dxgi_device.GetAdapter() };
    let (name, luid) = match adapter {
        Ok(adapter) => match unsafe { adapter.GetDesc() } {
            Ok(desc) => {
                let luid = (u64::from(desc.AdapterLuid.HighPart as u32) << 32)
                    | u64::from(desc.AdapterLuid.LowPart);
                let end = desc
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.Description.len());
                let name = String::from_utf16_lossy(&desc.Description[..end]);
                (name, luid)
            }
            Err(_) => ("Direct3D 11 adapter".to_owned(), 0),
        },
        Err(_) => ("Direct3D 11 adapter".to_owned(), 0),
    };
    (name, luid)
}

unsafe fn wrap_device(inner: *mut c_void, level: D3D_FEATURE_LEVEL) -> Option<*mut c_void> {
    let mut replaced = None;
    {
        let guard = state();
        if guard.device_inner != 0 {
            let previous_alive =
                guard.device_wrapper != 0 && wrapper_registry().contains_key(&guard.device_wrapper);
            if !previous_alive
                && guard.swapchains.is_empty()
                && guard.active.is_none()
                && guard.frames == 0
                && !guard.finished
            {
                replaced = Some((guard.device_inner, guard.device_wrapper));
            } else {
                drop(guard);
                unsafe { register_foreign_device(inner) };
                return None;
            }
        }
    }
    if let Some((previous_inner, previous_wrapper)) = replaced {
        stop_removed_watchers();
        unsafe {
            register_foreign_device(previous_inner as *mut c_void);
            if previous_wrapper != 0 {
                register_foreign_device(previous_wrapper as *mut c_void);
            }
        }
        let mut guard = state();
        clear_capture_state(&mut guard);
        guard.records.clear();
        guard.stacks.clear();
        guard.fault_keys.clear();
        guard.info_queue_next = 0;
        guard.info_queue_available = None;
        guard.context_inner = 0;
        guard.device_wrapper = 0;
        guard.device_inner = 0;
    }
    let mut guard = state();
    guard.device_inner = inner as usize;
    let feature_level = if level.0 != 0 {
        level.0 as u32
    } else {
        unsafe { device_feature_level(inner) }
    };
    let (name, adapter_luid) = unsafe { adapter_information(inner) };
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    guard.records.push(md::Record::CaptureInfo(md::CaptureInfo {
        tool_version: godray_core::VERSION.to_owned(),
        feature_level,
        executable: std::env::current_exe()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        started_unix_seconds: started,
        process_id: std::process::id(),
    }));
    guard.records.push(md::Record::CaptureEnvironment(
        godray_core::CaptureEnvironment::current(),
    ));
    guard.records.push(md::Record::Device(md::DeviceInfo {
        name,
        adapter_luid,
        feature_level,
    }));
    drop(guard);
    let mut table = device_table();
    set_common(&mut table);
    let wrapped = unsafe { wrap_object(inner, Kind::Device, 0, table) };
    state().device_wrapper = wrapped as usize;
    Some(wrapped)
}

unsafe fn wrap_context(inner: *mut c_void, device: usize) -> *mut c_void {
    if device == 0 || device != state().device_inner {
        return inner;
    }
    {
        let mut guard = state();
        guard.context_inner = inner as usize;
    }
    let mut table = context_table();
    set_common(&mut table);
    unsafe { wrap_object_with_owner_and_device(inner, Kind::Context, 0, table, 0, device) }
}

unsafe fn wrap_deferred_context(inner: *mut c_void, device: usize) -> *mut c_void {
    if device == 0 || device != state().device_inner {
        return inner;
    }
    let id = {
        let mut guard = state();
        if guard.finished {
            return inner;
        }
        let id = guard.next_id;
        guard.next_id += 1;
        guard.deferred_contexts.insert(
            inner as usize,
            DeferredContextState {
                id,
                commands: Vec::new(),
                command_stacks: Vec::new(),
            },
        );
        id
    };
    let mut table = context_table();
    set_common(&mut table);
    unsafe { wrap_object_with_owner_and_device(inner, Kind::Context, id, table, 0, device) }
}

unsafe fn wrap_swapchain(inner: *mut c_void, desc: md::SwapchainDesc) -> *mut c_void {
    if state().finished {
        return inner;
    }
    let mut guard = state();
    if guard.finished {
        drop(guard);
        return inner;
    }
    let id = guard.next_id;
    guard.next_id += 1;
    guard.records.push(md::Record::Swapchain {
        id: ObjectId::from_raw(id),
        swapchain: desc,
    });
    guard.swapchains.insert(
        id,
        LiveSwapchain {
            desc,
            buffers: BTreeMap::new(),
        },
    );
    drop(guard);
    let mut table = swapchain_table();
    set_common(&mut table);
    unsafe { wrap_object(inner, Kind::Swapchain, id, table) }
}

pub(crate) unsafe fn wrap_factory_swapchain(
    inner: *mut c_void,
    desc: md::SwapchainDesc,
) -> *mut c_void {
    unsafe { wrap_swapchain(inner, desc) }
}

fn interface_candidates(kind: Kind) -> Vec<GUID> {
    let unknown = windows::core::IUnknown::IID;
    match kind {
        Kind::Device => vec![
            unknown,
            ID3D11Device::IID,
            ID3D11Device1::IID,
            ID3D11Device2::IID,
            ID3D11Device3::IID,
            ID3D11Device4::IID,
            ID3D11Device5::IID,
        ],
        Kind::Context => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11DeviceContext::IID,
            ID3D11DeviceContext1::IID,
            ID3D11DeviceContext2::IID,
            ID3D11DeviceContext3::IID,
            ID3D11DeviceContext4::IID,
        ],
        Kind::Buffer => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11Resource::IID,
            ID3D11Buffer::IID,
        ],
        Kind::Texture1D => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11Resource::IID,
            ID3D11Texture1D::IID,
        ],
        Kind::Texture2D => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11Resource::IID,
            ID3D11Texture2D::IID,
            ID3D11Texture2D1::IID,
        ],
        Kind::Texture3D => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11Resource::IID,
            ID3D11Texture3D::IID,
            ID3D11Texture3D1::IID,
        ],
        Kind::RenderTargetView => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11View::IID,
            ID3D11RenderTargetView::IID,
            ID3D11RenderTargetView1::IID,
        ],
        Kind::DepthStencilView => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11View::IID,
            ID3D11DepthStencilView::IID,
        ],
        Kind::ShaderResourceView => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11View::IID,
            ID3D11ShaderResourceView::IID,
            ID3D11ShaderResourceView1::IID,
        ],
        Kind::UnorderedAccessView => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11View::IID,
            ID3D11UnorderedAccessView::IID,
            ID3D11UnorderedAccessView1::IID,
        ],
        Kind::VertexShader => vec![unknown, ID3D11DeviceChild::IID, ID3D11VertexShader::IID],
        Kind::GeometryShader => vec![unknown, ID3D11DeviceChild::IID, ID3D11GeometryShader::IID],
        Kind::HullShader => vec![unknown, ID3D11DeviceChild::IID, ID3D11HullShader::IID],
        Kind::DomainShader => vec![unknown, ID3D11DeviceChild::IID, ID3D11DomainShader::IID],
        Kind::PixelShader => vec![unknown, ID3D11DeviceChild::IID, ID3D11PixelShader::IID],
        Kind::ComputeShader => vec![unknown, ID3D11DeviceChild::IID, ID3D11ComputeShader::IID],
        Kind::InputLayout => vec![unknown, ID3D11DeviceChild::IID, ID3D11InputLayout::IID],
        Kind::RasterizerState => vec![unknown, ID3D11DeviceChild::IID, ID3D11RasterizerState::IID],
        Kind::DepthStencilState => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11DepthStencilState::IID,
        ],
        Kind::BlendState => vec![unknown, ID3D11DeviceChild::IID, ID3D11BlendState::IID],
        Kind::SamplerState => vec![unknown, ID3D11DeviceChild::IID, ID3D11SamplerState::IID],
        Kind::Query => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11Asynchronous::IID,
            ID3D11Query::IID,
            ID3D11Query1::IID,
        ],
        Kind::Predicate => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11Asynchronous::IID,
            ID3D11Query::IID,
            ID3D11Predicate::IID,
        ],
        Kind::Counter => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11Asynchronous::IID,
            ID3D11Counter::IID,
        ],
        Kind::ContextState => vec![unknown, ID3D11DeviceChild::IID, ID3DDeviceContextState::IID],
        Kind::Fence => vec![unknown, ID3D11DeviceChild::IID, ID3D11Fence::IID],
        Kind::CommandList => vec![unknown, ID3D11DeviceChild::IID, ID3D11CommandList::IID],
        Kind::DxgiResource => vec![
            unknown,
            IDXGIObject::IID,
            IDXGIDeviceSubObject::IID,
            IDXGIResource::IID,
        ],
        Kind::DxgiResource1 => vec![
            unknown,
            IDXGIObject::IID,
            IDXGIDeviceSubObject::IID,
            IDXGIResource::IID,
            IDXGIResource1::IID,
        ],
        Kind::DxgiKeyedMutex => vec![
            unknown,
            IDXGIObject::IID,
            IDXGIDeviceSubObject::IID,
            IDXGIKeyedMutex::IID,
        ],
        Kind::ClassLinkage => vec![unknown, ID3D11DeviceChild::IID, ID3D11ClassLinkage::IID],
        Kind::ClassInstance => vec![unknown, ID3D11DeviceChild::IID, ID3D11ClassInstance::IID],
        Kind::UserDefinedAnnotation => vec![unknown, ID3DUserDefinedAnnotation::IID],
        Kind::VideoDevice => vec![
            unknown,
            ID3D11VideoDevice::IID,
            ID3D11VideoDevice1::IID,
            ID3D11VideoDevice2::IID,
        ],
        Kind::VideoContext => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11VideoContext::IID,
            ID3D11VideoContext1::IID,
            ID3D11VideoContext2::IID,
            ID3D11VideoContext3::IID,
        ],
        Kind::VideoDecoder => vec![unknown, ID3D11DeviceChild::IID, ID3D11VideoDecoder::IID],
        Kind::VideoProcessor => vec![unknown, ID3D11DeviceChild::IID, ID3D11VideoProcessor::IID],
        Kind::VideoProcessorEnumerator => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11VideoProcessorEnumerator::IID,
            ID3D11VideoProcessorEnumerator1::IID,
        ],
        Kind::VideoDecoderOutputView => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11View::IID,
            ID3D11VideoDecoderOutputView::IID,
        ],
        Kind::VideoProcessorInputView => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11View::IID,
            ID3D11VideoProcessorInputView::IID,
        ],
        Kind::VideoProcessorOutputView => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11View::IID,
            ID3D11VideoProcessorOutputView::IID,
        ],
        Kind::VideoCryptoSession => vec![unknown, ID3D11DeviceChild::IID, ID3D11CryptoSession::IID],
        Kind::VideoAuthenticatedChannel => vec![
            unknown,
            ID3D11DeviceChild::IID,
            ID3D11AuthenticatedChannel::IID,
        ],
        Kind::Swapchain => vec![
            unknown,
            windows::Win32::Graphics::Dxgi::IDXGIObject::IID,
            windows::Win32::Graphics::Dxgi::IDXGIDeviceSubObject::IID,
            windows::Win32::Graphics::Dxgi::IDXGISwapChain::IID,
            windows::Win32::Graphics::Dxgi::IDXGISwapChain1::IID,
            windows::Win32::Graphics::Dxgi::IDXGISwapChain2::IID,
            windows::Win32::Graphics::Dxgi::IDXGISwapChain3::IID,
            windows::Win32::Graphics::Dxgi::IDXGISwapChain4::IID,
        ],
    }
}

unsafe fn wrap_object(
    inner: *mut c_void,
    kind: Kind,
    object_id: u32,
    table: Vec<usize>,
) -> *mut c_void {
    unsafe { wrap_object_with_owner_and_device(inner, kind, object_id, table, 0, 0) }
}

unsafe fn wrap_object_with_owner(
    inner: *mut c_void,
    kind: Kind,
    object_id: u32,
    table: Vec<usize>,
    owner: usize,
) -> *mut c_void {
    unsafe { wrap_object_with_owner_and_device(inner, kind, object_id, table, owner, 0) }
}

unsafe fn wrap_object_with_owner_and_device(
    inner: *mut c_void,
    kind: Kind,
    object_id: u32,
    table: Vec<usize>,
    owner: usize,
    device: usize,
) -> *mut c_void {
    let mut table = table;
    if !matches!(
        kind,
        Kind::Device | Kind::Swapchain | Kind::UserDefinedAnnotation
    ) {
        table[std::mem::offset_of!(ID3D11DeviceChild_Vtbl, SetPrivateData) / 8] =
            object_set_private_data as *const () as usize;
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
        owner,
        device,
        interfaces,
        _storage: storage,
    });
    let pointer = Box::into_raw(wrapper).cast::<c_void>();
    wrapper_registry().insert(
        pointer as usize,
        WrapperEntry {
            inner: inner as usize,
            object_id,
        },
    );
    pointer
}

fn set_common(table: &mut [usize]) {
    table[0] = wrapper_query_interface as *const () as usize;
    table[1] = wrapper_add_ref as *const () as usize;
    table[2] = wrapper_release as *const () as usize;
}

unsafe fn wrapper_from(this: *mut c_void) -> &'static Wrapper {
    unsafe { &*(this as *const Wrapper) }
}

const DEBUG_OBJECT_NAME: GUID = GUID::from_u128(0x429b8c22_9188_4b0c_8742_acb0bf85c200);
const DEBUG_OBJECT_NAME_W: GUID = GUID::from_u128(0x4cca5fd8_921f_42c8_8566_70caf2a9b741);

unsafe extern "system" fn object_set_private_data(
    this: *mut c_void,
    guid: *const GUID,
    data_size: u32,
    data: *const c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let original = unsafe { *(wrapper.inner as *const *const usize) };
    let function: unsafe extern "system" fn(
        *mut c_void,
        *const GUID,
        u32,
        *const c_void,
    ) -> HRESULT = unsafe {
        std::mem::transmute(
            *original.add(std::mem::offset_of!(ID3D11DeviceChild_Vtbl, SetPrivateData) / 8),
        )
    };
    let result = unsafe { function(wrapper.inner, guid, data_size, data) };
    if result.0 < 0 || wrapper.object_id == 0 || guid.is_null() {
        return result;
    }
    let guid = unsafe { *guid };
    let wide = guid == DEBUG_OBJECT_NAME_W;
    if !wide && guid != DEBUG_OBJECT_NAME {
        return result;
    }
    let bytes = if data.is_null() || data_size == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(data.cast::<u8>(), data_size as usize) }
    };
    let name = if wide {
        let units = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|chunk| u16::from_le_bytes(*chunk))
            .collect::<Vec<_>>();
        String::from_utf16_lossy(&units)
            .trim_end_matches('\0')
            .to_owned()
    } else {
        String::from_utf8_lossy(bytes)
            .trim_end_matches('\0')
            .to_owned()
    };
    let mut guard = state();
    if guard.finished {
        return result;
    }
    guard.records.push(md::Record::ObjectNamed {
        id: ObjectId::from_raw(wrapper.object_id),
        name,
    });
    result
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
    let inner = wrapper.inner;
    if wrapper.kind == Kind::Device {
        stop_removed_watchers();
    }
    wrapper_registry().remove(&(this as usize));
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
    unsafe { *output = std::ptr::null_mut() };
    let wrapper = unsafe { wrapper_from(this) };
    let iid = unsafe { &*riid };
    if wrapper.kind == Kind::Device && crate::engine::capture::is_dxgi_device_iid(iid) {
        let raw = unsafe { raw_query_interface_object(wrapper.inner, iid) };
        let Some(raw) = raw else {
            return HRESULT(-2147467262);
        };
        let wrapped = unsafe { crate::engine::capture::wrap_dxgi_device_raw(raw) };
        unsafe { *output = wrapped };
        return HRESULT(0);
    }
    if wrapper.interfaces.contains(iid) {
        wrapper.refs.fetch_add(1, Ordering::AcqRel);
        unsafe { *output = this };
        return HRESULT(0);
    }
    if matches!(
        wrapper.kind,
        Kind::Buffer | Kind::Texture1D | Kind::Texture2D | Kind::Texture3D
    ) {
        if *iid == IDXGIResource::IID || *iid == IDXGIResource1::IID {
            let wrapped = unsafe { wrap_dxgi_resource(wrapper, iid) };
            if wrapped.is_null() {
                return HRESULT(-2147467262);
            }
            unsafe { *output = wrapped };
            return HRESULT(0);
        }
        if *iid == IDXGIKeyedMutex::IID {
            let wrapped = unsafe { wrap_dxgi_keyed_mutex(wrapper) };
            if wrapped.is_null() {
                return HRESULT(-2147467262);
            }
            unsafe { *output = wrapped };
            return HRESULT(0);
        }
    }
    if wrapper.kind == Kind::Device
        && (*iid == ID3D11VideoDevice::IID
            || *iid == ID3D11VideoDevice1::IID
            || *iid == ID3D11VideoDevice2::IID)
    {
        let raw = unsafe { raw_query_interface_iid(wrapper.inner, iid) };
        if raw.is_null() {
            return HRESULT(-2147467262);
        }
        let wrapped =
            unsafe { wrap_object(raw, Kind::VideoDevice, 0, table_for(Kind::VideoDevice)) };
        unsafe { *output = wrapped };
        return HRESULT(0);
    }
    if wrapper.kind == Kind::Context
        && (*iid == ID3D11VideoContext::IID
            || *iid == ID3D11VideoContext1::IID
            || *iid == ID3D11VideoContext2::IID
            || *iid == ID3D11VideoContext3::IID)
    {
        let raw = unsafe { raw_query_interface_iid(wrapper.inner, iid) };
        if raw.is_null() {
            return HRESULT(-2147467262);
        }
        let wrapped =
            unsafe { wrap_object(raw, Kind::VideoContext, 0, table_for(Kind::VideoContext)) };
        unsafe { *output = wrapped };
        return HRESULT(0);
    }
    if wrapper.kind == Kind::Context && *iid == ID3DUserDefinedAnnotation::IID {
        let raw = unsafe { raw_query_interface_iid(wrapper.inner, iid) };
        if raw.is_null() {
            return HRESULT(-2147467262);
        }
        if state().finished {
            unsafe { *output = raw };
            return HRESULT(0);
        }
        let wrapped = unsafe {
            wrap_object_with_owner(
                raw,
                Kind::UserDefinedAnnotation,
                0,
                table_for(Kind::UserDefinedAnnotation),
                this as usize,
            )
        };
        unsafe { *output = wrapped };
        return HRESULT(0);
    }
    let raw = unsafe { raw_query_interface_iid(wrapper.inner, iid) };
    if raw.is_null() {
        HRESULT(-2147467262)
    } else {
        unsafe { *output = raw };
        HRESULT(0)
    }
}

unsafe fn wrap_dxgi_resource(wrapper: &Wrapper, iid: &GUID) -> *mut c_void {
    let raw1 = unsafe { raw_query_interface_object(wrapper.inner, &IDXGIResource1::IID) }
        .unwrap_or(std::ptr::null_mut());
    if !raw1.is_null() {
        return unsafe {
            wrap_object(
                raw1,
                Kind::DxgiResource1,
                wrapper.object_id,
                dxgi_resource_table(true),
            )
        };
    }
    if *iid == IDXGIResource1::IID {
        return std::ptr::null_mut();
    }
    let raw = unsafe { raw_query_interface_object(wrapper.inner, &IDXGIResource::IID) }
        .unwrap_or(std::ptr::null_mut());
    if raw.is_null() {
        return std::ptr::null_mut();
    }
    unsafe {
        wrap_object(
            raw,
            Kind::DxgiResource,
            wrapper.object_id,
            dxgi_resource_table(false),
        )
    }
}

unsafe fn wrap_dxgi_keyed_mutex(wrapper: &Wrapper) -> *mut c_void {
    let raw = unsafe { raw_query_interface_object(wrapper.inner, &IDXGIKeyedMutex::IID) }
        .unwrap_or(std::ptr::null_mut());
    if raw.is_null() {
        return std::ptr::null_mut();
    }
    unsafe {
        wrap_object(
            raw,
            Kind::DxgiKeyedMutex,
            wrapper.object_id,
            dxgi_keyed_mutex_table(),
        )
    }
}

fn wide_units(pointer: PCWSTR) -> Vec<u16> {
    if pointer.0.is_null() {
        return Vec::new();
    }
    let mut units = Vec::new();
    let mut index = 0usize;
    unsafe {
        while *pointer.0.add(index) != 0 {
            units.push(*pointer.0.add(index));
            index += 1;
        }
    }
    units
}

fn wide_string(pointer: PCWSTR) -> String {
    String::from_utf16_lossy(&wide_units(pointer))
}

fn append_active_command(command: md::Command) {
    let mut guard = state();
    if guard.finished {
        return;
    }
    let frame = guard.frames + 1;
    let mut recorded = None;
    if guard
        .active
        .as_ref()
        .is_some_and(|active| active.frame == frame)
    {
        if let Err(message) = touch_command_resources(&mut guard, &command) {
            drop(guard);
            abort_capture(&message);
        }
        let stack = guard.capture_stack();
        if let Some(active) = guard.active.as_mut() {
            active.commands.push(command);
            active.command_stacks.push(stack);
            recorded = Some(active.commands.len() as u32);
        }
    }
    if let Some(event) = recorded {
        drain_diagnostics(&mut guard, Some(frame), Some(event));
    }
}

unsafe extern "system" fn dxgi_resource_get_shared_handle(
    this: *mut c_void,
    handle: *mut HANDLE,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let result = if wrapper.kind == Kind::DxgiResource1 {
        let vtable = unsafe { &**(wrapper.inner as *const *const IDXGIResource1_Vtbl) };
        unsafe { (vtable.base__.GetSharedHandle)(wrapper.inner, handle) }
    } else {
        let vtable = unsafe { &**(wrapper.inner as *const *const IDXGIResource_Vtbl) };
        unsafe { (vtable.GetSharedHandle)(wrapper.inner, handle) }
    };
    if result.0 < 0 || handle.is_null() {
        return result;
    }
    let value = unsafe { *handle };
    if value.0.is_null() {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    guard.shared_handles.insert(
        (0, value.0 as usize),
        SharedTarget::Resource(wrapper.object_id),
    );
    result
}

unsafe extern "system" fn dxgi_resource_create_shared_handle(
    this: *mut c_void,
    attributes: *const windows::Win32::Security::SECURITY_ATTRIBUTES,
    access: u32,
    name: PCWSTR,
    handle: *mut HANDLE,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGIResource1_Vtbl) };
    let result =
        unsafe { (vtable.CreateSharedHandle)(wrapper.inner, attributes, access, name, handle) };
    if result.0 < 0 || handle.is_null() {
        return result;
    }
    let value = unsafe { *handle };
    if value.0.is_null() {
        return result;
    }
    let units = wide_units(name);
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let target = SharedTarget::Resource(wrapper.object_id);
    guard.shared_handles.insert((1, value.0 as usize), target);
    if !units.is_empty() {
        guard.shared_names.insert((0, units), target);
    }
    result
}

unsafe extern "system" fn fence_create_shared_handle(
    this: *mut c_void,
    attributes: *const windows::Win32::Security::SECURITY_ATTRIBUTES,
    access: u32,
    name: PCWSTR,
    handle: *mut HANDLE,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Fence_Vtbl) };
    let result =
        unsafe { (vtable.CreateSharedHandle)(wrapper.inner, attributes, access, name, handle) };
    if result.0 < 0 || handle.is_null() {
        return result;
    }
    let value = unsafe { *handle };
    if value.0.is_null() {
        return result;
    }
    let units = wide_units(name);
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let target = SharedTarget::Fence(wrapper.object_id);
    guard.shared_handles.insert((2, value.0 as usize), target);
    if !units.is_empty() {
        guard.shared_names.insert((1, units), target);
    }
    result
}

unsafe extern "system" fn dxgi_keyed_mutex_acquire(
    this: *mut c_void,
    key: u64,
    milliseconds: u32,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGIKeyedMutex_Vtbl) };
    let result = unsafe { (vtable.AcquireSync)(wrapper.inner, key, milliseconds) };
    if result.0 >= 0 {
        state().keyed_mutex_held.insert(wrapper.object_id);
        append_active_command(md::Command::AcquireKeyedMutex {
            resource: ObjectId::from_raw(wrapper.object_id),
            key,
            milliseconds,
        });
    }
    result
}

unsafe extern "system" fn dxgi_keyed_mutex_release(this: *mut c_void, key: u64) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGIKeyedMutex_Vtbl) };
    let result = unsafe { (vtable.ReleaseSync)(wrapper.inner, key) };
    if result.0 >= 0 {
        let mut guard = state();
        guard.keyed_mutex_keys.insert(wrapper.object_id, key);
        guard.keyed_mutex_held.remove(&wrapper.object_id);
        drop(guard);
        append_active_command(md::Command::ReleaseKeyedMutex {
            resource: ObjectId::from_raw(wrapper.object_id),
            key,
        });
    }
    result
}

fn resolve_object(pointer: *mut c_void, what: &str) -> Result<(usize, u32), String> {
    if pointer.is_null() {
        return Err(format!("Direct3D 11 {what} pointer is null"));
    }
    let registry = wrapper_registry();
    if let Some(entry) = registry.get(&(pointer as usize)) {
        if entry.object_id == 0 {
            return Err(format!(
                "Direct3D 11 {what} wrapper 0x{:x} was not recorded by the capture",
                pointer as usize
            ));
        }
        return Ok((entry.inner, entry.object_id));
    }
    drop(registry);
    let guard = state();
    if let Some(id) = guard.objects.get(&(pointer as usize)) {
        return Ok((pointer as usize, *id));
    }
    if guard.finished {
        return Ok((pointer as usize, 0));
    }
    Err(format!(
        "Direct3D 11 {what} pointer 0x{:x} is not tracked by the capture",
        pointer as usize
    ))
}

fn resolve_optional_object(
    pointer: *mut c_void,
    what: &str,
) -> Result<Option<(usize, u32)>, String> {
    if pointer.is_null() {
        Ok(None)
    } else {
        resolve_object(pointer, what).map(Some)
    }
}

fn resolve_resource(pointer: *mut c_void) -> Result<(usize, u32, md::ResourceDesc), String> {
    let (inner, id) = resolve_object(pointer, "resource")?;
    let guard = state();
    let resource = guard
        .resources
        .get(&id)
        .ok_or_else(|| format!("Direct3D 11 resource {id} is not tracked by the capture"))?;
    Ok((inner, id, resource.desc.clone()))
}

type ResolvedObject = (Option<usize>, Option<u32>);

fn resolve_object_list(
    start_slot: u32,
    count: u32,
    pointers: *const *mut c_void,
    what: &str,
) -> Result<Vec<ResolvedObject>, String> {
    if count != 0 && pointers.is_null() {
        return Err(format!("Direct3D 11 {what} pointer array is null"));
    }
    let mut result = Vec::with_capacity(count as usize);
    for index in 0..count as usize {
        let pointer = unsafe { *pointers.add(index) };
        match resolve_optional_object(pointer, what)? {
            Some((inner, id)) => result.push((Some(inner), Some(id))),
            None => result.push((None, None)),
        }
    }
    let _ = start_slot;
    Ok(result)
}

unsafe fn device_vtable(inner: *mut c_void) -> &'static ID3D11Device_Vtbl {
    unsafe { &**(inner as *const *const ID3D11Device_Vtbl) }
}

unsafe fn context_vtable(inner: *mut c_void) -> &'static ID3D11DeviceContext_Vtbl {
    unsafe { &**(inner as *const *const ID3D11DeviceContext_Vtbl) }
}

fn device_table() -> Vec<usize> {
    let slots = std::mem::size_of::<ID3D11Device5_Vtbl>() / 8;
    let mut table = (0..slots).map(blocker).collect::<Vec<_>>();
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateBuffer) / 8] =
        device_create_buffer as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateTexture1D) / 8] =
        device_create_texture1d as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateTexture2D) / 8] =
        device_create_texture2d as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateTexture3D) / 8] =
        device_create_texture3d as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateShaderResourceView) / 8] =
        device_create_shader_resource_view as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateUnorderedAccessView) / 8] =
        device_create_unordered_access_view as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateRenderTargetView) / 8] =
        device_create_render_target_view as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateDepthStencilView) / 8] =
        device_create_depth_stencil_view as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateInputLayout) / 8] =
        device_create_input_layout as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateVertexShader) / 8] =
        device_create_vertex_shader as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateGeometryShader) / 8] =
        device_create_geometry_shader as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateGeometryShaderWithStreamOutput) / 8] =
        device_create_geometry_shader_with_stream_output as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateHullShader) / 8] =
        device_create_hull_shader as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateDomainShader) / 8] =
        device_create_domain_shader as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreatePixelShader) / 8] =
        device_create_pixel_shader as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateComputeShader) / 8] =
        device_create_compute_shader as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateClassLinkage) / 8] =
        device_create_class_linkage as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateBlendState) / 8] =
        device_create_blend_state as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateDepthStencilState) / 8] =
        device_create_depth_stencil_state as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateRasterizerState) / 8] =
        device_create_rasterizer_state as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateSamplerState) / 8] =
        device_create_sampler_state as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateQuery) / 8] =
        device_create_query as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreatePredicate) / 8] =
        device_create_predicate as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateCounter) / 8] =
        device_create_counter as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, CreateDeferredContext) / 8] =
        device_create_deferred_context as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device1_Vtbl, CreateDeferredContext1) / 8] =
        device_create_deferred_context as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device2_Vtbl, CreateDeferredContext2) / 8] =
        device_create_deferred_context as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device3_Vtbl, CreateDeferredContext3) / 8] =
        device_create_deferred_context as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device1_Vtbl, CreateBlendState1) / 8] =
        device_create_blend_state1 as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device1_Vtbl, CreateRasterizerState1) / 8] =
        device_create_rasterizer_state1 as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device3_Vtbl, CreateRasterizerState2) / 8] =
        device_create_rasterizer_state2 as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device3_Vtbl, CreateQuery1) / 8] =
        device_create_query1 as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device3_Vtbl, CreateTexture2D1) / 8] =
        device_create_texture2d1 as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device3_Vtbl, CreateTexture3D1) / 8] =
        device_create_texture3d1 as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device3_Vtbl, CreateShaderResourceView1) / 8] =
        device_create_shader_resource_view1 as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device3_Vtbl, CreateUnorderedAccessView1) / 8] =
        device_create_unordered_access_view1 as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device3_Vtbl, CreateRenderTargetView1) / 8] =
        device_create_render_target_view1 as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device3_Vtbl, WriteToSubresource) / 8] =
        device_write_to_subresource as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device3_Vtbl, ReadFromSubresource) / 8] =
        device_read_from_subresource as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device1_Vtbl, CreateDeviceContextState) / 8] =
        device_create_context_state as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, OpenSharedResource) / 8] =
        device_open_shared_resource as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device1_Vtbl, OpenSharedResource1) / 8] =
        device_open_shared_resource1 as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device1_Vtbl, OpenSharedResourceByName) / 8] =
        device_open_shared_resource_by_name as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device5_Vtbl, CreateFence) / 8] =
        device_create_fence as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device5_Vtbl, OpenSharedFence) / 8] =
        device_open_shared_fence as *const () as usize;
    for slot in [
        std::mem::offset_of!(ID3D11Device_Vtbl, GetImmediateContext) / 8,
        std::mem::offset_of!(ID3D11Device1_Vtbl, GetImmediateContext1) / 8,
        std::mem::offset_of!(ID3D11Device2_Vtbl, GetImmediateContext2) / 8,
        std::mem::offset_of!(ID3D11Device3_Vtbl, GetImmediateContext3) / 8,
    ] {
        table[slot] = device_get_immediate_context as *const () as usize;
    }
    for slot in [
        std::mem::offset_of!(ID3D11Device_Vtbl, CheckFormatSupport) / 8,
        std::mem::offset_of!(ID3D11Device_Vtbl, CheckMultisampleQualityLevels) / 8,
        std::mem::offset_of!(ID3D11Device2_Vtbl, CheckMultisampleQualityLevels1) / 8,
        std::mem::offset_of!(ID3D11Device_Vtbl, CheckCounterInfo) / 8,
        std::mem::offset_of!(ID3D11Device_Vtbl, CheckCounter) / 8,
        std::mem::offset_of!(ID3D11Device_Vtbl, CheckFeatureSupport) / 8,
        std::mem::offset_of!(ID3D11Device_Vtbl, GetPrivateData) / 8,
        std::mem::offset_of!(ID3D11Device_Vtbl, SetPrivateData) / 8,
        std::mem::offset_of!(ID3D11Device_Vtbl, SetPrivateDataInterface) / 8,
        std::mem::offset_of!(ID3D11Device_Vtbl, GetFeatureLevel) / 8,
        std::mem::offset_of!(ID3D11Device_Vtbl, GetCreationFlags) / 8,
        std::mem::offset_of!(ID3D11Device_Vtbl, GetExceptionMode) / 8,
        std::mem::offset_of!(ID3D11Device_Vtbl, SetExceptionMode) / 8,
    ] {
        table[slot] = forwarder(slot);
    }
    table[std::mem::offset_of!(ID3D11Device2_Vtbl, GetResourceTiling) / 8] =
        device_get_resource_tiling as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device_Vtbl, GetDeviceRemovedReason) / 8] =
        device_get_device_removed_reason as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device4_Vtbl, RegisterDeviceRemovedEvent) / 8] =
        device_register_device_removed_event as *const () as usize;
    table[std::mem::offset_of!(ID3D11Device4_Vtbl, UnregisterDeviceRemoved) / 8] =
        device_unregister_device_removed as *const () as usize;
    set_common(&mut table);
    table
}

fn context_table() -> Vec<usize> {
    let slots = std::mem::size_of::<ID3D11DeviceContext4_Vtbl>() / 8;
    let mut table = (0..slots).map(blocker).collect::<Vec<_>>();
    for (offset, entry) in table[3..=6].iter_mut().enumerate() {
        *entry = forwarder(offset + 3);
    }
    for (field, handler) in [
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, VSSetConstantBuffers) / 8,
            context_vs_set_constant_buffers as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, PSSetShaderResources) / 8,
            context_ps_set_shader_resources as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, PSSetShader) / 8,
            context_ps_set_shader as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, PSSetSamplers) / 8,
            context_ps_set_samplers as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, VSSetShader) / 8,
            context_vs_set_shader as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, DrawIndexed) / 8,
            context_draw_indexed as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, Draw) / 8,
            context_draw as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, Map) / 8,
            context_map as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, Unmap) / 8,
            context_unmap as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, PSSetConstantBuffers) / 8,
            context_ps_set_constant_buffers as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, IASetInputLayout) / 8,
            context_set_input_layout as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, IASetVertexBuffers) / 8,
            context_set_vertex_buffers as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, IASetIndexBuffer) / 8,
            context_set_index_buffer as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, DrawIndexedInstanced) / 8,
            context_draw_indexed_instanced as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, DrawInstanced) / 8,
            context_draw_instanced as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, IASetPrimitiveTopology) / 8,
            context_set_primitive_topology as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, VSSetShaderResources) / 8,
            context_vs_set_shader_resources as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, VSSetSamplers) / 8,
            context_vs_set_samplers as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, OMSetRenderTargets) / 8,
            context_set_render_targets as *const () as usize,
        ),
        (
            std::mem::offset_of!(
                ID3D11DeviceContext_Vtbl,
                OMSetRenderTargetsAndUnorderedAccessViews
            ) / 8,
            context_set_render_targets_and_unordered_access_views as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, OMSetBlendState) / 8,
            context_set_blend_state as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, OMSetDepthStencilState) / 8,
            context_set_depth_stencil_state as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, Dispatch) / 8,
            context_dispatch as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, RSSetState) / 8,
            context_set_rasterizer_state as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, RSSetViewports) / 8,
            context_set_viewports as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, RSSetScissorRects) / 8,
            context_set_scissor_rects as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, CopySubresourceRegion) / 8,
            context_copy_subresource_region as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, CopyResource) / 8,
            context_copy_resource as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, UpdateSubresource) / 8,
            context_update_subresource as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, ClearRenderTargetView) / 8,
            context_clear_render_target_view as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, ClearUnorderedAccessViewUint) / 8,
            context_clear_unordered_access_view_uint as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, ClearUnorderedAccessViewFloat) / 8,
            context_clear_unordered_access_view_float as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, ClearDepthStencilView) / 8,
            context_clear_depth_stencil_view as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, GenerateMips) / 8,
            context_generate_mips as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, SetResourceMinLOD) / 8,
            context_set_resource_min_lod as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, GetResourceMinLOD) / 8,
            context_get_resource_min_lod as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, ResolveSubresource) / 8,
            context_resolve_subresource as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, CSSetShaderResources) / 8,
            context_cs_set_shader_resources as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, CSSetUnorderedAccessViews) / 8,
            context_set_unordered_access_views as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, CSSetShader) / 8,
            context_cs_set_shader as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, CSSetSamplers) / 8,
            context_cs_set_samplers as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, CSSetConstantBuffers) / 8,
            context_cs_set_constant_buffers as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, ClearState) / 8,
            context_clear_state as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, Flush) / 8,
            context_flush as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, GSSetShader) / 8,
            context_gs_set_shader as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, GSSetConstantBuffers) / 8,
            context_gs_set_constant_buffers as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, GSSetShaderResources) / 8,
            context_gs_set_shader_resources as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, GSSetSamplers) / 8,
            context_gs_set_samplers as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, HSSetShader) / 8,
            context_hs_set_shader as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, HSSetConstantBuffers) / 8,
            context_hs_set_constant_buffers as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, HSSetShaderResources) / 8,
            context_hs_set_shader_resources as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, HSSetSamplers) / 8,
            context_hs_set_samplers as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, DSSetShader) / 8,
            context_ds_set_shader as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, DSSetConstantBuffers) / 8,
            context_ds_set_constant_buffers as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, DSSetShaderResources) / 8,
            context_ds_set_shader_resources as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, DSSetSamplers) / 8,
            context_ds_set_samplers as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, SOSetTargets) / 8,
            context_set_stream_output_targets as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, DrawAuto) / 8,
            context_draw_auto as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, DrawInstancedIndirect) / 8,
            context_draw_instanced_indirect as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, DrawIndexedInstancedIndirect) / 8,
            context_draw_indexed_instanced_indirect as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, DispatchIndirect) / 8,
            context_dispatch_indirect as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, CopyStructureCount) / 8,
            context_copy_structure_count as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, Begin) / 8,
            context_begin_query as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, End) / 8,
            context_end_query as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, GetData) / 8,
            context_get_data as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, SetPredication) / 8,
            context_set_predication as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, ExecuteCommandList) / 8,
            context_execute_command_list as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext_Vtbl, FinishCommandList) / 8,
            context_finish_command_list as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, CopySubresourceRegion1) / 8,
            context_copy_subresource_region1 as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, UpdateSubresource1) / 8,
            context_update_subresource1 as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, DiscardResource) / 8,
            context_discard_resource as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, DiscardView) / 8,
            context_discard_view as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, VSSetConstantBuffers1) / 8,
            context_vs_set_constant_buffer_ranges as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, HSSetConstantBuffers1) / 8,
            context_hs_set_constant_buffer_ranges as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, DSSetConstantBuffers1) / 8,
            context_ds_set_constant_buffer_ranges as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, GSSetConstantBuffers1) / 8,
            context_gs_set_constant_buffer_ranges as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, PSSetConstantBuffers1) / 8,
            context_ps_set_constant_buffer_ranges as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, CSSetConstantBuffers1) / 8,
            context_cs_set_constant_buffer_ranges as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, ClearView) / 8,
            context_clear_view as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, DiscardView1) / 8,
            context_discard_view1 as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, SwapDeviceContextState) / 8,
            context_swap_device_context_state as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext2_Vtbl, UpdateTileMappings) / 8,
            context_update_tile_mappings as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext2_Vtbl, CopyTileMappings) / 8,
            context_copy_tile_mappings as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext2_Vtbl, CopyTiles) / 8,
            context_copy_tiles as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext2_Vtbl, UpdateTiles) / 8,
            context_update_tiles as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext2_Vtbl, ResizeTilePool) / 8,
            context_resize_tile_pool as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext2_Vtbl, TiledResourceBarrier) / 8,
            context_tiled_resource_barrier as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext2_Vtbl, SetMarkerInt) / 8,
            context_set_marker_int as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext2_Vtbl, BeginEventInt) / 8,
            context_begin_event_int as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext2_Vtbl, EndEvent) / 8,
            context_end_event as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext3_Vtbl, Flush1) / 8,
            context_flush1 as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext3_Vtbl, SetHardwareProtectionState) / 8,
            context_set_hardware_protection_state as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext4_Vtbl, Signal) / 8,
            context_signal_fence as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11DeviceContext4_Vtbl, Wait) / 8,
            context_wait_fence as *const () as usize,
        ),
    ] {
        table[field] = handler;
    }
    for slot in [
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, VSGetConstantBuffers) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, PSGetShaderResources) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, PSGetShader) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, PSGetSamplers) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, VSGetShader) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, PSGetConstantBuffers) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, IAGetInputLayout) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, IAGetVertexBuffers) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, IAGetIndexBuffer) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, GSGetConstantBuffers) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, GSGetShader) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, IAGetPrimitiveTopology) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, VSGetShaderResources) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, VSGetSamplers) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, GetPredication) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, GSGetShaderResources) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, GSGetSamplers) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, OMGetRenderTargets) / 8,
        std::mem::offset_of!(
            ID3D11DeviceContext_Vtbl,
            OMGetRenderTargetsAndUnorderedAccessViews
        ) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, OMGetBlendState) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, OMGetDepthStencilState) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, SOGetTargets) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, RSGetState) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, RSGetViewports) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, RSGetScissorRects) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, HSGetShaderResources) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, HSGetShader) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, HSGetSamplers) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, HSGetConstantBuffers) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, DSGetShaderResources) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, DSGetShader) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, DSGetSamplers) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, DSGetConstantBuffers) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, CSGetShaderResources) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, CSGetUnorderedAccessViews) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, CSGetShader) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, CSGetSamplers) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, CSGetConstantBuffers) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, GetType) / 8,
        std::mem::offset_of!(ID3D11DeviceContext_Vtbl, GetContextFlags) / 8,
        std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, VSGetConstantBuffers1) / 8,
        std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, HSGetConstantBuffers1) / 8,
        std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, DSGetConstantBuffers1) / 8,
        std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, GSGetConstantBuffers1) / 8,
        std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, PSGetConstantBuffers1) / 8,
        std::mem::offset_of!(ID3D11DeviceContext1_Vtbl, CSGetConstantBuffers1) / 8,
        std::mem::offset_of!(ID3D11DeviceContext2_Vtbl, IsAnnotationEnabled) / 8,
        std::mem::offset_of!(ID3D11DeviceContext3_Vtbl, GetHardwareProtectionState) / 8,
    ] {
        table[slot] = forwarder(slot);
    }
    set_common(&mut table);
    table
}

fn register_video_object(guard: &mut State, object: md::VideoObject) -> u32 {
    let id = guard.next_id;
    guard.next_id += 1;
    let resource = match &object {
        md::VideoObject::DecoderOutputView { resource, .. }
        | md::VideoObject::ProcessorInputView { resource, .. }
        | md::VideoObject::ProcessorOutputView { resource, .. } => Some(resource.raw()),
        _ => None,
    };
    if let Some(resource) = resource {
        guard.view_resources.insert(id, resource);
    }
    guard.records.push(md::Record::Video {
        id: ObjectId::from_raw(id),
        object,
    });
    id
}

fn video_device_table() -> Vec<usize> {
    let slots = std::mem::size_of::<ID3D11VideoDevice2_Vtbl>() / 8;
    let mut table = (0..slots).map(blocker).collect::<Vec<_>>();
    for slot in [
        std::mem::offset_of!(ID3D11VideoDevice_Vtbl, CreateVideoDecoder) / 8,
        std::mem::offset_of!(ID3D11VideoDevice_Vtbl, CreateVideoProcessor) / 8,
        std::mem::offset_of!(ID3D11VideoDevice_Vtbl, CreateVideoDecoderOutputView) / 8,
        std::mem::offset_of!(ID3D11VideoDevice_Vtbl, CreateVideoProcessorInputView) / 8,
        std::mem::offset_of!(ID3D11VideoDevice_Vtbl, CreateVideoProcessorOutputView) / 8,
        std::mem::offset_of!(ID3D11VideoDevice_Vtbl, CreateVideoProcessorEnumerator) / 8,
        std::mem::offset_of!(ID3D11VideoDevice_Vtbl, GetVideoDecoderProfileCount) / 8,
        std::mem::offset_of!(ID3D11VideoDevice_Vtbl, GetVideoDecoderProfile) / 8,
        std::mem::offset_of!(ID3D11VideoDevice_Vtbl, CheckVideoDecoderFormat) / 8,
        std::mem::offset_of!(ID3D11VideoDevice_Vtbl, GetVideoDecoderConfigCount) / 8,
        std::mem::offset_of!(ID3D11VideoDevice_Vtbl, GetVideoDecoderConfig) / 8,
        std::mem::offset_of!(ID3D11VideoDevice_Vtbl, GetContentProtectionCaps) / 8,
        std::mem::offset_of!(ID3D11VideoDevice_Vtbl, CheckCryptoKeyExchange) / 8,
        std::mem::offset_of!(ID3D11VideoDevice_Vtbl, SetPrivateData) / 8,
        std::mem::offset_of!(ID3D11VideoDevice_Vtbl, SetPrivateDataInterface) / 8,
        std::mem::offset_of!(ID3D11VideoDevice1_Vtbl, GetCryptoSessionPrivateDataSize) / 8,
        std::mem::offset_of!(ID3D11VideoDevice1_Vtbl, GetVideoDecoderCaps) / 8,
        std::mem::offset_of!(ID3D11VideoDevice1_Vtbl, CheckVideoDecoderDownsampling) / 8,
        std::mem::offset_of!(
            ID3D11VideoDevice1_Vtbl,
            RecommendVideoDecoderDownsampleParameters
        ) / 8,
        std::mem::offset_of!(ID3D11VideoDevice2_Vtbl, CheckFeatureSupport) / 8,
    ] {
        table[slot] = forwarder(slot);
    }
    table[std::mem::offset_of!(ID3D11VideoDevice_Vtbl, CreateVideoDecoder) / 8] =
        video_create_decoder as *const () as usize;
    table[std::mem::offset_of!(ID3D11VideoDevice_Vtbl, CreateVideoProcessor) / 8] =
        video_create_processor as *const () as usize;
    table[std::mem::offset_of!(ID3D11VideoDevice_Vtbl, CreateVideoDecoderOutputView) / 8] =
        video_create_decoder_output_view as *const () as usize;
    table[std::mem::offset_of!(ID3D11VideoDevice_Vtbl, CreateVideoProcessorInputView) / 8] =
        video_create_processor_input_view as *const () as usize;
    table[std::mem::offset_of!(ID3D11VideoDevice_Vtbl, CreateVideoProcessorOutputView) / 8] =
        video_create_processor_output_view as *const () as usize;
    table[std::mem::offset_of!(ID3D11VideoDevice_Vtbl, CreateVideoProcessorEnumerator) / 8] =
        video_create_processor_enumerator as *const () as usize;
    table[std::mem::offset_of!(ID3D11VideoDevice_Vtbl, CreateAuthenticatedChannel) / 8] =
        video_create_authenticated_channel as *const () as usize;
    table[std::mem::offset_of!(ID3D11VideoDevice_Vtbl, CreateCryptoSession) / 8] =
        video_create_crypto_session as *const () as usize;
    set_common(&mut table);
    table
}

unsafe extern "system" fn video_create_decoder(
    this: *mut c_void,
    desc: *const D3D11_VIDEO_DECODER_DESC,
    config: *const D3D11_VIDEO_DECODER_CONFIG,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoDevice_Vtbl) };
    let result = unsafe { (vtable.CreateVideoDecoder)(wrapper.inner, desc, config, output) };
    if result.0 < 0 || output.is_null() || state().finished {
        return result;
    }
    let descriptor = unsafe { *output };
    if descriptor.is_null() {
        return result;
    }
    if desc.is_null() || config.is_null() {
        abort_capture("Direct3D 11 CreateVideoDecoder received a null descriptor");
    }
    let object = md::VideoObject::Decoder {
        desc: translate::video_decoder_desc_from_windows(unsafe { &*desc }),
        config: translate::video_decoder_config_from_windows(unsafe { &*config }),
    };
    let id = {
        let mut guard = state();
        if guard.finished {
            return result;
        }
        register_video_object(&mut guard, object)
    };
    let wrapped = unsafe {
        wrap_object(
            descriptor,
            Kind::VideoDecoder,
            id,
            table_for(Kind::VideoDecoder),
        )
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn video_create_processor(
    this: *mut c_void,
    enumerator: *mut c_void,
    rate_conversion_index: u32,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoDevice_Vtbl) };
    let (inner_enumerator, enumerator_id) =
        match resolve_object(enumerator, "video processor enumerator") {
            Ok(value) => value,
            Err(message) => abort_capture(&message),
        };
    let result = unsafe {
        (vtable.CreateVideoProcessor)(
            wrapper.inner,
            inner_enumerator as *mut c_void,
            rate_conversion_index,
            output,
        )
    };
    if result.0 < 0 || output.is_null() || state().finished {
        return result;
    }
    let descriptor = unsafe { *output };
    if descriptor.is_null() {
        return result;
    }
    let id = {
        let mut guard = state();
        if guard.finished {
            return result;
        }
        register_video_object(
            &mut guard,
            md::VideoObject::Processor {
                enumerator: ObjectId::from_raw(enumerator_id),
                rate_conversion_index,
            },
        )
    };
    let wrapped = unsafe {
        wrap_object(
            descriptor,
            Kind::VideoProcessor,
            id,
            table_for(Kind::VideoProcessor),
        )
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn video_create_processor_enumerator(
    this: *mut c_void,
    desc: *const D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoDevice_Vtbl) };
    let result = unsafe { (vtable.CreateVideoProcessorEnumerator)(wrapper.inner, desc, output) };
    if result.0 < 0 || output.is_null() || state().finished {
        return result;
    }
    let descriptor = unsafe { *output };
    if descriptor.is_null() {
        return result;
    }
    if desc.is_null() {
        abort_capture("Direct3D 11 CreateVideoProcessorEnumerator received a null descriptor");
    }
    let object = md::VideoObject::ProcessorEnumerator(
        translate::video_processor_content_desc_from_windows(unsafe { &*desc }),
    );
    let id = {
        let mut guard = state();
        if guard.finished {
            return result;
        }
        register_video_object(&mut guard, object)
    };
    let wrapped = unsafe {
        wrap_object(
            descriptor,
            Kind::VideoProcessorEnumerator,
            id,
            table_for(Kind::VideoProcessorEnumerator),
        )
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn video_create_crypto_session(
    this: *mut c_void,
    crypto_type: *const GUID,
    decoder_profile: *const GUID,
    key_exchange_type: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoDevice_Vtbl) };
    let result = unsafe {
        (vtable.CreateCryptoSession)(
            wrapper.inner,
            crypto_type,
            decoder_profile,
            key_exchange_type,
            output,
        )
    };
    if result.0 < 0 || output.is_null() || state().finished {
        return result;
    }
    let descriptor = unsafe { *output };
    if descriptor.is_null() {
        return result;
    }
    if crypto_type.is_null() || key_exchange_type.is_null() {
        abort_capture(
            "Direct3D 11 CreateCryptoSession received a null crypto or key exchange GUID",
        );
    }
    let object = md::VideoObject::CryptoSession {
        crypto_type: translate::guid_to_model(unsafe { *crypto_type }),
        decoder_profile: if decoder_profile.is_null() {
            None
        } else {
            Some(translate::guid_to_model(unsafe { *decoder_profile }))
        },
        key_exchange_type: translate::guid_to_model(unsafe { *key_exchange_type }),
    };
    let id = {
        let mut guard = state();
        if guard.finished {
            return result;
        }
        register_video_object(&mut guard, object)
    };
    let wrapped = unsafe {
        wrap_object(
            descriptor,
            Kind::VideoCryptoSession,
            id,
            table_for(Kind::VideoCryptoSession),
        )
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn video_create_authenticated_channel(
    this: *mut c_void,
    channel_type: D3D11_AUTHENTICATED_CHANNEL_TYPE,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoDevice_Vtbl) };
    let result =
        unsafe { (vtable.CreateAuthenticatedChannel)(wrapper.inner, channel_type, output) };
    if result.0 < 0 || output.is_null() || state().finished {
        return result;
    }
    let descriptor = unsafe { *output };
    if descriptor.is_null() {
        return result;
    }
    let id = {
        let mut guard = state();
        if guard.finished {
            return result;
        }
        register_video_object(
            &mut guard,
            md::VideoObject::AuthenticatedChannel {
                channel_type: channel_type.0,
            },
        )
    };
    let wrapped = unsafe {
        wrap_object(
            descriptor,
            Kind::VideoAuthenticatedChannel,
            id,
            table_for(Kind::VideoAuthenticatedChannel),
        )
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn video_create_decoder_output_view(
    this: *mut c_void,
    resource: *mut c_void,
    desc: *const D3D11_VIDEO_DECODER_OUTPUT_VIEW_DESC,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoDevice_Vtbl) };
    let (inner_resource, resource_id) =
        match resolve_object(resource, "video decoder output resource") {
            Ok(value) => value,
            Err(message) => abort_capture(&message),
        };
    let result = unsafe {
        (vtable.CreateVideoDecoderOutputView)(
            wrapper.inner,
            inner_resource as *mut c_void,
            desc,
            output,
        )
    };
    if result.0 < 0 || output.is_null() || state().finished {
        return result;
    }
    let descriptor = unsafe { *output };
    if descriptor.is_null() {
        return result;
    }
    if desc.is_null() {
        abort_capture("Direct3D 11 CreateVideoDecoderOutputView received a null descriptor");
    }
    let object = md::VideoObject::DecoderOutputView {
        resource: ObjectId::from_raw(resource_id),
        desc: translate::video_decoder_output_view_from_windows(unsafe { &*desc }),
    };
    let id = {
        let mut guard = state();
        if guard.finished {
            return result;
        }
        register_video_object(&mut guard, object)
    };
    let wrapped = unsafe {
        wrap_object(
            descriptor,
            Kind::VideoDecoderOutputView,
            id,
            table_for(Kind::VideoDecoderOutputView),
        )
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn video_create_processor_input_view(
    this: *mut c_void,
    resource: *mut c_void,
    enumerator: *mut c_void,
    desc: *const D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoDevice_Vtbl) };
    let (inner_resource, resource_id) =
        match resolve_object(resource, "video processor input resource") {
            Ok(value) => value,
            Err(message) => abort_capture(&message),
        };
    let (inner_enumerator, enumerator_id) =
        match resolve_object(enumerator, "video processor enumerator") {
            Ok(value) => value,
            Err(message) => abort_capture(&message),
        };
    let result = unsafe {
        (vtable.CreateVideoProcessorInputView)(
            wrapper.inner,
            inner_resource as *mut c_void,
            inner_enumerator as *mut c_void,
            desc,
            output,
        )
    };
    if result.0 < 0 || output.is_null() || state().finished {
        return result;
    }
    let descriptor = unsafe { *output };
    if descriptor.is_null() {
        return result;
    }
    if desc.is_null() {
        abort_capture("Direct3D 11 CreateVideoProcessorInputView received a null descriptor");
    }
    let object = md::VideoObject::ProcessorInputView {
        resource: ObjectId::from_raw(resource_id),
        enumerator: ObjectId::from_raw(enumerator_id),
        desc: translate::video_processor_input_view_from_windows(unsafe { &*desc }),
    };
    let id = {
        let mut guard = state();
        if guard.finished {
            return result;
        }
        register_video_object(&mut guard, object)
    };
    let wrapped = unsafe {
        wrap_object(
            descriptor,
            Kind::VideoProcessorInputView,
            id,
            table_for(Kind::VideoProcessorInputView),
        )
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn video_create_processor_output_view(
    this: *mut c_void,
    resource: *mut c_void,
    enumerator: *mut c_void,
    desc: *const D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoDevice_Vtbl) };
    let (inner_resource, resource_id) =
        match resolve_object(resource, "video processor output resource") {
            Ok(value) => value,
            Err(message) => abort_capture(&message),
        };
    let (inner_enumerator, enumerator_id) =
        match resolve_object(enumerator, "video processor enumerator") {
            Ok(value) => value,
            Err(message) => abort_capture(&message),
        };
    let result = unsafe {
        (vtable.CreateVideoProcessorOutputView)(
            wrapper.inner,
            inner_resource as *mut c_void,
            inner_enumerator as *mut c_void,
            desc,
            output,
        )
    };
    if result.0 < 0 || output.is_null() || state().finished {
        return result;
    }
    let descriptor = unsafe { *output };
    if descriptor.is_null() {
        return result;
    }
    if desc.is_null() {
        abort_capture("Direct3D 11 CreateVideoProcessorOutputView received a null descriptor");
    }
    let object = md::VideoObject::ProcessorOutputView {
        resource: ObjectId::from_raw(resource_id),
        enumerator: ObjectId::from_raw(enumerator_id),
        desc: translate::video_processor_output_view_from_windows(unsafe { &*desc }),
    };
    let id = {
        let mut guard = state();
        if guard.finished {
            return result;
        }
        register_video_object(&mut guard, object)
    };
    let wrapped = unsafe {
        wrap_object(
            descriptor,
            Kind::VideoProcessorOutputView,
            id,
            table_for(Kind::VideoProcessorOutputView),
        )
    };
    unsafe { *output = wrapped };
    result
}

fn video_context_table() -> Vec<usize> {
    let slots = std::mem::size_of::<ID3D11VideoContext3_Vtbl>() / 8;
    let mut table = (0..slots).map(blocker).collect::<Vec<_>>();
    for slot in [
        std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorGetOutputTargetRect) / 8,
        std::mem::offset_of!(
            ID3D11VideoContext_Vtbl,
            VideoProcessorGetOutputBackgroundColor
        ) / 8,
        std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorGetOutputColorSpace) / 8,
        std::mem::offset_of!(
            ID3D11VideoContext_Vtbl,
            VideoProcessorGetOutputAlphaFillMode
        ) / 8,
        std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorGetOutputConstriction) / 8,
        std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorGetOutputStereoMode) / 8,
        std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorGetOutputExtension) / 8,
        std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorGetStreamFrameFormat) / 8,
        std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorGetStreamColorSpace) / 8,
        std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorGetStreamOutputRate) / 8,
        std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorGetStreamSourceRect) / 8,
        std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorGetStreamDestRect) / 8,
        std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorGetStreamAlpha) / 8,
        std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorGetStreamPalette) / 8,
        std::mem::offset_of!(
            ID3D11VideoContext_Vtbl,
            VideoProcessorGetStreamPixelAspectRatio
        ) / 8,
        std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorGetStreamLumaKey) / 8,
        std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorGetStreamStereoFormat) / 8,
        std::mem::offset_of!(
            ID3D11VideoContext_Vtbl,
            VideoProcessorGetStreamAutoProcessingMode
        ) / 8,
        std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorGetStreamFilter) / 8,
        std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorGetStreamExtension) / 8,
        std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorGetStreamRotation) / 8,
        std::mem::offset_of!(ID3D11VideoContext1_Vtbl, GetDataForNewHardwareKey) / 8,
        std::mem::offset_of!(ID3D11VideoContext1_Vtbl, CheckCryptoSessionStatus) / 8,
        std::mem::offset_of!(ID3D11VideoContext1_Vtbl, VideoProcessorGetOutputColorSpace1) / 8,
        std::mem::offset_of!(ID3D11VideoContext1_Vtbl, VideoProcessorGetOutputShaderUsage) / 8,
        std::mem::offset_of!(ID3D11VideoContext1_Vtbl, VideoProcessorGetStreamColorSpace1) / 8,
        std::mem::offset_of!(ID3D11VideoContext1_Vtbl, VideoProcessorGetStreamMirror) / 8,
        std::mem::offset_of!(ID3D11VideoContext1_Vtbl, VideoProcessorGetBehaviorHints) / 8,
        std::mem::offset_of!(ID3D11VideoContext2_Vtbl, VideoProcessorGetOutputHDRMetaData) / 8,
        std::mem::offset_of!(ID3D11VideoContext2_Vtbl, VideoProcessorGetStreamHDRMetaData) / 8,
    ] {
        table[slot] = forwarder(slot);
    }
    for (field, handler) in [
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, GetDecoderBuffer) / 8,
            video_get_decoder_buffer as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, ReleaseDecoderBuffer) / 8,
            video_release_decoder_buffer as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, DecoderBeginFrame) / 8,
            video_decoder_begin_frame as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, DecoderEndFrame) / 8,
            video_decoder_end_frame as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, SubmitDecoderBuffers) / 8,
            video_submit_decoder_buffers as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorSetOutputTargetRect) / 8,
            video_set_output_target_rect as *const () as usize,
        ),
        (
            std::mem::offset_of!(
                ID3D11VideoContext_Vtbl,
                VideoProcessorSetOutputBackgroundColor
            ) / 8,
            video_set_output_background_color as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorSetOutputColorSpace) / 8,
            video_set_output_color_space as *const () as usize,
        ),
        (
            std::mem::offset_of!(
                ID3D11VideoContext_Vtbl,
                VideoProcessorSetOutputAlphaFillMode
            ) / 8,
            video_set_output_alpha_fill_mode as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorSetOutputConstriction) / 8,
            video_set_output_constriction as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorSetOutputStereoMode) / 8,
            video_set_output_stereo_mode as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorSetStreamFrameFormat) / 8,
            video_set_stream_frame_format as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorSetStreamColorSpace) / 8,
            video_set_stream_color_space as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorSetStreamOutputRate) / 8,
            video_set_stream_output_rate as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorSetStreamSourceRect) / 8,
            video_set_stream_source_rect as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorSetStreamDestRect) / 8,
            video_set_stream_dest_rect as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorSetStreamAlpha) / 8,
            video_set_stream_alpha as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorSetStreamPalette) / 8,
            video_set_stream_palette as *const () as usize,
        ),
        (
            std::mem::offset_of!(
                ID3D11VideoContext_Vtbl,
                VideoProcessorSetStreamPixelAspectRatio
            ) / 8,
            video_set_stream_pixel_aspect_ratio as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorSetStreamLumaKey) / 8,
            video_set_stream_luma_key as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorSetStreamStereoFormat) / 8,
            video_set_stream_stereo_format as *const () as usize,
        ),
        (
            std::mem::offset_of!(
                ID3D11VideoContext_Vtbl,
                VideoProcessorSetStreamAutoProcessingMode
            ) / 8,
            video_set_stream_auto_processing_mode as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorSetStreamFilter) / 8,
            video_set_stream_filter as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorBlt) / 8,
            video_processor_blt as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext1_Vtbl, VideoProcessorSetOutputColorSpace1) / 8,
            video_set_output_color_space1 as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext1_Vtbl, VideoProcessorSetOutputShaderUsage) / 8,
            video_set_output_shader_usage as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext1_Vtbl, VideoProcessorSetStreamColorSpace1) / 8,
            video_set_stream_color_space1 as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext1_Vtbl, VideoProcessorSetStreamMirror) / 8,
            video_set_stream_mirror as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorSetStreamRotation) / 8,
            video_set_stream_rotation as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorSetOutputExtension) / 8,
            video_set_output_extension as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, VideoProcessorSetStreamExtension) / 8,
            video_set_stream_extension as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, DecoderExtension) / 8,
            video_decoder_extension as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext1_Vtbl, SubmitDecoderBuffers1) / 8,
            video_submit_decoder_buffers1 as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext1_Vtbl, DecoderEnableDownsampling) / 8,
            video_decoder_enable_downsampling as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext1_Vtbl, DecoderUpdateDownsampling) / 8,
            video_decoder_update_downsampling as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext2_Vtbl, VideoProcessorSetOutputHDRMetaData) / 8,
            video_set_output_hdr_metadata as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext2_Vtbl, VideoProcessorSetStreamHDRMetaData) / 8,
            video_set_stream_hdr_metadata as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext3_Vtbl, DecoderBeginFrame1) / 8,
            video_decoder_begin_frame1 as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext3_Vtbl, SubmitDecoderBuffers2) / 8,
            video_submit_decoder_buffers2 as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, NegotiateCryptoSessionKeyExchange) / 8,
            video_negotiate_crypto_key_exchange as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, EncryptionBlt) / 8,
            video_encryption_blt as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, DecryptionBlt) / 8,
            video_decryption_blt as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, StartSessionKeyRefresh) / 8,
            video_start_session_key_refresh as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, FinishSessionKeyRefresh) / 8,
            video_finish_session_key_refresh as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, GetEncryptionBltKey) / 8,
            video_get_encryption_blt_key as *const () as usize,
        ),
        (
            std::mem::offset_of!(
                ID3D11VideoContext_Vtbl,
                NegotiateAuthenticatedChannelKeyExchange
            ) / 8,
            video_negotiate_auth_key_exchange as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, QueryAuthenticatedChannel) / 8,
            video_query_authenticated_channel as *const () as usize,
        ),
        (
            std::mem::offset_of!(ID3D11VideoContext_Vtbl, ConfigureAuthenticatedChannel) / 8,
            video_configure_authenticated_channel as *const () as usize,
        ),
    ] {
        table[field] = handler;
    }
    set_common(&mut table);
    table
}

fn video_context_result(_this: *mut c_void) -> bool {
    !state().finished
}

unsafe fn record_video_decoder_buffer(
    decoder: ObjectId,
    buffer_type: i32,
    pointer: usize,
    size: u32,
) {
    let mut guard = state();
    if guard.finished {
        return;
    }
    let key = (decoder.raw(), buffer_type);
    guard.released_decoder_buffers.remove(&key);
    guard.decoder_buffers.insert(key, (pointer, size));
}

unsafe extern "system" fn video_get_decoder_buffer(
    this: *mut c_void,
    decoder: *mut c_void,
    buffer_type: D3D11_VIDEO_DECODER_BUFFER_TYPE,
    buffer_size: *mut u32,
    buffer_pointer: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_decoder, decoder_id) = match resolve_object(decoder, "video decoder") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let decoder = inner_decoder as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    let result = unsafe {
        (vtable.GetDecoderBuffer)(
            wrapper.inner,
            decoder,
            buffer_type,
            buffer_size,
            buffer_pointer,
        )
    };
    if result.0 < 0 || state().finished {
        return result;
    }
    if buffer_size.is_null() || buffer_pointer.is_null() {
        abort_capture("Direct3D 11 GetDecoderBuffer returned null output pointers");
    }
    let size = unsafe { *buffer_size };
    let pointer = unsafe { *buffer_pointer } as usize;
    let decoder_id = ObjectId::from_raw(decoder_id);
    unsafe { record_video_decoder_buffer(decoder_id, buffer_type.0, pointer, size) };
    append_context_command(
        wrapper,
        md::Command::VideoDecoderGetBuffer {
            decoder: decoder_id,
            buffer_type: buffer_type.0,
        },
    );
    result
}

unsafe extern "system" fn video_release_decoder_buffer(
    this: *mut c_void,
    decoder: *mut c_void,
    buffer_type: D3D11_VIDEO_DECODER_BUFFER_TYPE,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_decoder, decoder_id) = match resolve_object(decoder, "video decoder") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let decoder = inner_decoder as *mut c_void;
    let snapshot = {
        let guard = state();
        guard
            .decoder_buffers
            .get(&(decoder_id, buffer_type.0))
            .copied()
            .map(|(pointer, size)| {
                if pointer == 0 {
                    Vec::new()
                } else {
                    unsafe { std::slice::from_raw_parts(pointer as *const u8, size as usize) }
                        .to_vec()
                }
            })
    };
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    let result = unsafe { (vtable.ReleaseDecoderBuffer)(wrapper.inner, decoder, buffer_type) };
    if result.0 < 0 || state().finished {
        return result;
    }
    {
        let mut guard = state();
        if !guard.finished {
            guard.decoder_buffers.remove(&(decoder_id, buffer_type.0));
            if let Some(data) = snapshot {
                guard
                    .released_decoder_buffers
                    .insert((decoder_id, buffer_type.0), data);
            }
        }
    }
    append_context_command(
        wrapper,
        md::Command::VideoDecoderReleaseBuffer {
            decoder: ObjectId::from_raw(decoder_id),
            buffer_type: buffer_type.0,
        },
    );
    result
}

unsafe extern "system" fn video_decoder_begin_frame(
    this: *mut c_void,
    decoder: *mut c_void,
    view: *mut c_void,
    content_key_size: u32,
    content_key: *const c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_decoder, decoder_id) = match resolve_object(decoder, "video decoder") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let (inner_view, view_id) = match resolve_object(view, "video decoder output view") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let decoder = inner_decoder as *mut c_void;
    let view = inner_view as *mut c_void;
    let mut key = Vec::new();
    if content_key_size > 0 {
        if content_key.is_null() {
            abort_capture("Direct3D 11 DecoderBeginFrame received a null content key");
        }
        key = unsafe {
            std::slice::from_raw_parts(content_key.cast::<u8>(), content_key_size as usize)
        }
        .to_vec();
    }
    if video_context_result(this) {
        prepare_context(wrapper);
        touch_immediate_resources(wrapper, &[ObjectId::from_raw(view_id)]);
    }
    let result = unsafe {
        (vtable.DecoderBeginFrame)(wrapper.inner, decoder, view, content_key_size, content_key)
    };
    if result.0 >= 0 && !state().finished {
        {
            let mut guard = state();
            if !guard.finished {
                let raw = decoder_id;
                guard.decoder_buffers.retain(|(id, _), _| *id != raw);
                guard
                    .released_decoder_buffers
                    .retain(|(id, _), _| *id != raw);
            }
        }
        append_context_command(
            wrapper,
            md::Command::VideoDecoderBeginFrame {
                decoder: ObjectId::from_raw(decoder_id),
                output_view: ObjectId::from_raw(view_id),
                content_key: key,
            },
        );
    }
    result
}

unsafe extern "system" fn video_decoder_end_frame(
    this: *mut c_void,
    decoder: *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_decoder, decoder_id) = match resolve_object(decoder, "video decoder") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let decoder = inner_decoder as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    let result = unsafe { (vtable.DecoderEndFrame)(wrapper.inner, decoder) };
    if result.0 >= 0 && !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoDecoderEndFrame {
                decoder: ObjectId::from_raw(decoder_id),
            },
        );
    }
    result
}

unsafe extern "system" fn video_submit_decoder_buffers(
    this: *mut c_void,
    decoder: *mut c_void,
    count: u32,
    descriptors: *const D3D11_VIDEO_DECODER_BUFFER_DESC,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_decoder, decoder_id) = match resolve_object(decoder, "video decoder") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let decoder = inner_decoder as *mut c_void;
    if count > 0 && descriptors.is_null() {
        abort_capture("Direct3D 11 SubmitDecoderBuffers received a null descriptor array");
    }
    let mut buffers = Vec::with_capacity(count as usize);
    for index in 0..count as usize {
        let descriptor = unsafe { &*descriptors.add(index) };
        let iv = if descriptor.IVSize > 0 {
            if descriptor.pIV.is_null() {
                abort_capture("Direct3D 11 SubmitDecoderBuffers received a null IV pointer");
            }
            unsafe {
                std::slice::from_raw_parts(descriptor.pIV.cast::<u8>(), descriptor.IVSize as usize)
            }
            .to_vec()
        } else {
            Vec::new()
        };
        let contents = decoder_buffer_contents(decoder_id, descriptor.BufferType.0);
        buffers.push(md::VideoDecoderBuffer {
            desc: md::VideoDecoderBufferDesc {
                buffer_type: descriptor.BufferType.0,
                buffer_index: descriptor.BufferIndex,
                data_offset: descriptor.DataOffset,
                data_size: descriptor.DataSize,
                first_mb_address: descriptor.FirstMBaddress,
                mbs_in_buffer: descriptor.NumMBsInBuffer,
                width: descriptor.Width,
                height: descriptor.Height,
                stride: descriptor.Stride,
                reserved_bits: descriptor.ReservedBits,
                iv,
                partial_encryption: descriptor.PartialEncryption.as_bool(),
                encrypted_block_info: md::EncryptedBlockInfo {
                    encrypted_bytes_at_beginning: descriptor
                        .EncryptedBlockInfo
                        .NumEncryptedBytesAtBeginning,
                    bytes_in_skip_pattern: descriptor.EncryptedBlockInfo.NumBytesInSkipPattern,
                    bytes_in_encrypt_pattern: descriptor
                        .EncryptedBlockInfo
                        .NumBytesInEncryptPattern,
                },
            },
            contents,
        });
    }
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    let result =
        unsafe { (vtable.SubmitDecoderBuffers)(wrapper.inner, decoder, count, descriptors) };
    if result.0 >= 0 && !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoDecoderSubmitBuffers {
                decoder: ObjectId::from_raw(decoder_id),
                buffers,
            },
        );
    }
    result
}

unsafe extern "system" fn video_set_output_target_rect(
    this: *mut c_void,
    processor: *mut c_void,
    enable: BOOL,
    rect: *const windows::Win32::Foundation::RECT,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_rect = if enable.as_bool() && !rect.is_null() {
        Some(translate::rect_from_windows(unsafe { *rect }))
    } else {
        None
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe { (vtable.VideoProcessorSetOutputTargetRect)(wrapper.inner, processor, enable, rect) };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetOutputTargetRect {
                processor: ObjectId::from_raw(processor_id),
                enable: enable.as_bool(),
                rect: model_rect,
            },
        );
    }
}

unsafe extern "system" fn video_set_output_background_color(
    this: *mut c_void,
    processor: *mut c_void,
    ycbcr: BOOL,
    color: *const D3D11_VIDEO_COLOR,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if color.is_null() {
        abort_capture("Direct3D 11 VideoProcessorSetOutputBackgroundColor received a null color");
    }
    let model_color = translate::video_color_from_windows(unsafe { &*color }, ycbcr.as_bool());
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetOutputBackgroundColor)(wrapper.inner, processor, ycbcr, color)
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetOutputBackgroundColor {
                processor: ObjectId::from_raw(processor_id),
                ycbcr: ycbcr.as_bool(),
                color: model_color,
            },
        );
    }
}

unsafe extern "system" fn video_set_output_color_space(
    this: *mut c_void,
    processor: *mut c_void,
    color_space: *const D3D11_VIDEO_PROCESSOR_COLOR_SPACE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if color_space.is_null() {
        abort_capture("Direct3D 11 VideoProcessorSetOutputColorSpace received a null color space");
    }
    let bits = unsafe { (*color_space)._bitfield };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe { (vtable.VideoProcessorSetOutputColorSpace)(wrapper.inner, processor, color_space) };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetOutputColorSpace {
                processor: ObjectId::from_raw(processor_id),
                color_space: bits,
            },
        );
    }
}

unsafe extern "system" fn video_set_output_alpha_fill_mode(
    this: *mut c_void,
    processor: *mut c_void,
    mode: D3D11_VIDEO_PROCESSOR_ALPHA_FILL_MODE,
    stream_index: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetOutputAlphaFillMode)(wrapper.inner, processor, mode, stream_index)
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetOutputAlphaFillMode {
                processor: ObjectId::from_raw(processor_id),
                mode: mode.0,
                stream_index,
            },
        );
    }
}

unsafe extern "system" fn video_set_output_constriction(
    this: *mut c_void,
    processor: *mut c_void,
    enable: BOOL,
    size: windows::Win32::Foundation::SIZE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_size = md::VideoSize {
        width: size.cx,
        height: size.cy,
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe { (vtable.VideoProcessorSetOutputConstriction)(wrapper.inner, processor, enable, size) };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetOutputConstriction {
                processor: ObjectId::from_raw(processor_id),
                enable: enable.as_bool(),
                size: model_size,
            },
        );
    }
}

unsafe extern "system" fn video_set_output_stereo_mode(
    this: *mut c_void,
    processor: *mut c_void,
    enable: BOOL,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe { (vtable.VideoProcessorSetOutputStereoMode)(wrapper.inner, processor, enable) };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetOutputStereoMode {
                processor: ObjectId::from_raw(processor_id),
                enable: enable.as_bool(),
            },
        );
    }
}

unsafe extern "system" fn video_set_stream_frame_format(
    this: *mut c_void,
    processor: *mut c_void,
    stream: u32,
    format: D3D11_VIDEO_FRAME_FORMAT,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetStreamFrameFormat)(wrapper.inner, processor, stream, format)
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetStreamFrameFormat {
                processor: ObjectId::from_raw(processor_id),
                stream,
                format: format.0,
            },
        );
    }
}

unsafe extern "system" fn video_set_stream_color_space(
    this: *mut c_void,
    processor: *mut c_void,
    stream: u32,
    color_space: *const D3D11_VIDEO_PROCESSOR_COLOR_SPACE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if color_space.is_null() {
        abort_capture("Direct3D 11 VideoProcessorSetStreamColorSpace received a null color space");
    }
    let bits = unsafe { (*color_space)._bitfield };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetStreamColorSpace)(wrapper.inner, processor, stream, color_space)
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetStreamColorSpace {
                processor: ObjectId::from_raw(processor_id),
                stream,
                color_space: bits,
            },
        );
    }
}

unsafe extern "system" fn video_set_stream_output_rate(
    this: *mut c_void,
    processor: *mut c_void,
    stream: u32,
    output_rate: D3D11_VIDEO_PROCESSOR_OUTPUT_RATE,
    repeat_frame: BOOL,
    custom_rate: *const windows::Win32::Graphics::Dxgi::Common::DXGI_RATIONAL,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_rate = if !custom_rate.is_null() {
        Some(md::Rational {
            numerator: unsafe { (*custom_rate).Numerator },
            denominator: unsafe { (*custom_rate).Denominator },
        })
    } else {
        None
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetStreamOutputRate)(
            wrapper.inner,
            processor,
            stream,
            output_rate,
            repeat_frame,
            custom_rate,
        )
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetStreamOutputRate {
                processor: ObjectId::from_raw(processor_id),
                stream,
                output_rate: output_rate.0,
                repeat_frame: repeat_frame.as_bool(),
                custom_rate: model_rate,
            },
        );
    }
}

unsafe extern "system" fn video_set_stream_source_rect(
    this: *mut c_void,
    processor: *mut c_void,
    stream: u32,
    enable: BOOL,
    rect: *const windows::Win32::Foundation::RECT,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_rect = if !rect.is_null() {
        Some(translate::rect_from_windows(unsafe { *rect }))
    } else {
        None
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetStreamSourceRect)(wrapper.inner, processor, stream, enable, rect)
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetStreamSourceRect {
                processor: ObjectId::from_raw(processor_id),
                stream,
                enable: enable.as_bool(),
                rect: model_rect,
            },
        );
    }
}

unsafe extern "system" fn video_set_stream_dest_rect(
    this: *mut c_void,
    processor: *mut c_void,
    stream: u32,
    enable: BOOL,
    rect: *const windows::Win32::Foundation::RECT,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_rect = if !rect.is_null() {
        Some(translate::rect_from_windows(unsafe { *rect }))
    } else {
        None
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetStreamDestRect)(wrapper.inner, processor, stream, enable, rect)
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetStreamDestRect {
                processor: ObjectId::from_raw(processor_id),
                stream,
                enable: enable.as_bool(),
                rect: model_rect,
            },
        );
    }
}

unsafe extern "system" fn video_set_stream_alpha(
    this: *mut c_void,
    processor: *mut c_void,
    stream: u32,
    enable: BOOL,
    alpha: f32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetStreamAlpha)(wrapper.inner, processor, stream, enable, alpha)
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetStreamAlpha {
                processor: ObjectId::from_raw(processor_id),
                stream,
                enable: enable.as_bool(),
                alpha,
            },
        );
    }
}

unsafe extern "system" fn video_set_stream_palette(
    this: *mut c_void,
    processor: *mut c_void,
    stream: u32,
    count: u32,
    entries: *const u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_entries = if count > 0 && !entries.is_null() {
        unsafe { std::slice::from_raw_parts(entries, count as usize) }.to_vec()
    } else {
        Vec::new()
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetStreamPalette)(wrapper.inner, processor, stream, count, entries)
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetStreamPalette {
                processor: ObjectId::from_raw(processor_id),
                stream,
                entries: model_entries,
            },
        );
    }
}

unsafe extern "system" fn video_set_stream_pixel_aspect_ratio(
    this: *mut c_void,
    processor: *mut c_void,
    stream: u32,
    enable: BOOL,
    source_rate: *const windows::Win32::Graphics::Dxgi::Common::DXGI_RATIONAL,
    destination_rate: *const windows::Win32::Graphics::Dxgi::Common::DXGI_RATIONAL,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let source = if source_rate.is_null() {
        None
    } else {
        Some(md::Rational {
            numerator: unsafe { (*source_rate).Numerator },
            denominator: unsafe { (*source_rate).Denominator },
        })
    };
    let destination = if destination_rate.is_null() {
        None
    } else {
        Some(md::Rational {
            numerator: unsafe { (*destination_rate).Numerator },
            denominator: unsafe { (*destination_rate).Denominator },
        })
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetStreamPixelAspectRatio)(
            wrapper.inner,
            processor,
            stream,
            enable,
            source_rate,
            destination_rate,
        )
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetStreamPixelAspectRatio {
                processor: ObjectId::from_raw(processor_id),
                stream,
                enable: enable.as_bool(),
                source_rate: source,
                destination_rate: destination,
            },
        );
    }
}

unsafe extern "system" fn video_set_stream_luma_key(
    this: *mut c_void,
    processor: *mut c_void,
    stream: u32,
    enable: BOOL,
    lower: f32,
    upper: f32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetStreamLumaKey)(
            wrapper.inner,
            processor,
            stream,
            enable,
            lower,
            upper,
        )
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetStreamLumaKey {
                processor: ObjectId::from_raw(processor_id),
                stream,
                enable: enable.as_bool(),
                lower,
                upper,
            },
        );
    }
}

unsafe extern "system" fn video_set_stream_stereo_format(
    this: *mut c_void,
    processor: *mut c_void,
    stream: u32,
    enable: BOOL,
    format: D3D11_VIDEO_PROCESSOR_STEREO_FORMAT,
    left_view_frame0: BOOL,
    base_view_frame0: BOOL,
    flip_mode: D3D11_VIDEO_PROCESSOR_STEREO_FLIP_MODE,
    mono_offset: i32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetStreamStereoFormat)(
            wrapper.inner,
            processor,
            stream,
            enable,
            format,
            left_view_frame0,
            base_view_frame0,
            flip_mode,
            mono_offset,
        )
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetStreamStereoFormat {
                processor: ObjectId::from_raw(processor_id),
                stream,
                enable: enable.as_bool(),
                format: format.0,
                left_view_frame0: left_view_frame0.as_bool(),
                base_view_frame0: base_view_frame0.as_bool(),
                flip_mode: flip_mode.0,
                mono_offset,
            },
        );
    }
}

unsafe extern "system" fn video_set_stream_auto_processing_mode(
    this: *mut c_void,
    processor: *mut c_void,
    stream: u32,
    enable: BOOL,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetStreamAutoProcessingMode)(wrapper.inner, processor, stream, enable)
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetStreamAutoProcessingMode {
                processor: ObjectId::from_raw(processor_id),
                stream,
                enable: enable.as_bool(),
            },
        );
    }
}

unsafe extern "system" fn video_set_stream_filter(
    this: *mut c_void,
    processor: *mut c_void,
    stream: u32,
    filter: D3D11_VIDEO_PROCESSOR_FILTER,
    enable: BOOL,
    level: i32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetStreamFilter)(
            wrapper.inner,
            processor,
            stream,
            filter,
            enable,
            level,
        )
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetStreamFilter {
                processor: ObjectId::from_raw(processor_id),
                stream,
                filter: filter.0,
                enable: enable.as_bool(),
                level,
            },
        );
    }
}

unsafe extern "system" fn video_set_stream_rotation(
    this: *mut c_void,
    processor: *mut c_void,
    stream: u32,
    enable: BOOL,
    rotation: D3D11_VIDEO_PROCESSOR_ROTATION,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetStreamRotation)(wrapper.inner, processor, stream, enable, rotation)
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetStreamRotation {
                processor: ObjectId::from_raw(processor_id),
                stream,
                enable: enable.as_bool(),
                rotation: rotation.0,
            },
        );
    }
}

unsafe extern "system" fn video_set_output_color_space1(
    this: *mut c_void,
    processor: *mut c_void,
    color_space: windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_TYPE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext1_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe { (vtable.VideoProcessorSetOutputColorSpace1)(wrapper.inner, processor, color_space) };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetOutputColorSpace1 {
                processor: ObjectId::from_raw(processor_id),
                color_space: color_space.0,
            },
        );
    }
}

unsafe extern "system" fn video_set_output_shader_usage(
    this: *mut c_void,
    processor: *mut c_void,
    shader_usage: BOOL,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext1_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe { (vtable.VideoProcessorSetOutputShaderUsage)(wrapper.inner, processor, shader_usage) };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetOutputShaderUsage {
                processor: ObjectId::from_raw(processor_id),
                shader_usage: shader_usage.as_bool(),
            },
        );
    }
}

unsafe extern "system" fn video_set_stream_color_space1(
    this: *mut c_void,
    processor: *mut c_void,
    stream: u32,
    color_space: windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_TYPE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext1_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetStreamColorSpace1)(wrapper.inner, processor, stream, color_space)
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetStreamColorSpace1 {
                processor: ObjectId::from_raw(processor_id),
                stream,
                color_space: color_space.0,
            },
        );
    }
}

unsafe extern "system" fn video_set_stream_mirror(
    this: *mut c_void,
    processor: *mut c_void,
    stream: u32,
    enable: BOOL,
    flip_horizontal: BOOL,
    flip_vertical: BOOL,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext1_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let processor = inner_processor as *mut c_void;
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetStreamMirror)(
            wrapper.inner,
            processor,
            stream,
            enable,
            flip_horizontal,
            flip_vertical,
        )
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetStreamMirror {
                processor: ObjectId::from_raw(processor_id),
                stream,
                enable: enable.as_bool(),
                flip_horizontal: flip_horizontal.as_bool(),
                flip_vertical: flip_vertical.as_bool(),
            },
        );
    }
}

fn copy_video_bytes(pointer: *const c_void, size: u32, what: &str) -> Vec<u8> {
    if size == 0 {
        return Vec::new();
    }
    if pointer.is_null() {
        abort_capture(&format!("Direct3D 11 {what} received a null data pointer"));
    }
    unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size as usize) }.to_vec()
}

fn decoder_buffer_contents(decoder_id: u32, buffer_type: i32) -> Vec<u8> {
    let guard = state();
    if let Some(data) = guard
        .released_decoder_buffers
        .get(&(decoder_id, buffer_type))
    {
        return data.clone();
    }
    let Some((pointer, size)) = guard
        .decoder_buffers
        .get(&(decoder_id, buffer_type))
        .copied()
    else {
        abort_capture("Direct3D 11 decoder buffer submission used a buffer that was not acquired");
    };
    if pointer == 0 {
        abort_capture("Direct3D 11 decoder buffer pointer is null");
    }
    unsafe { std::slice::from_raw_parts(pointer as *const u8, size as usize) }.to_vec()
}

fn capture_sub_sample_mappings(
    pointer: *const D3D11_VIDEO_DECODER_SUB_SAMPLE_MAPPING_BLOCK,
    count: u32,
    what: &str,
) -> Vec<md::VideoSubSampleMappingBlock> {
    if count == 0 {
        return Vec::new();
    }
    if pointer.is_null() {
        abort_capture(&format!(
            "Direct3D 11 {what} received a null sub-sample mapping pointer"
        ));
    }
    unsafe { std::slice::from_raw_parts(pointer, count as usize) }
        .iter()
        .map(|block| md::VideoSubSampleMappingBlock {
            clear_size: block.ClearSize,
            encrypted_size: block.EncryptedSize,
        })
        .collect()
}

unsafe extern "system" fn video_submit_decoder_buffers1(
    this: *mut c_void,
    decoder: *mut c_void,
    count: u32,
    descriptors: *const D3D11_VIDEO_DECODER_BUFFER_DESC1,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext1_Vtbl) };
    let (inner_decoder, decoder_id) = match resolve_object(decoder, "video decoder") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if count > 0 && descriptors.is_null() {
        abort_capture("Direct3D 11 SubmitDecoderBuffers1 received a null descriptor array");
    }
    let mut buffers = Vec::with_capacity(count as usize);
    for index in 0..count as usize {
        let descriptor = unsafe { &*descriptors.add(index) };
        let iv = copy_video_bytes(
            descriptor.pIV,
            descriptor.IVSize,
            "SubmitDecoderBuffers1 IV",
        );
        let mappings = capture_sub_sample_mappings(
            descriptor.pSubSampleMappingBlock,
            descriptor.SubSampleMappingCount,
            "SubmitDecoderBuffers1",
        );
        let contents = decoder_buffer_contents(decoder_id, descriptor.BufferType.0);
        buffers.push(md::VideoDecoderBuffer1 {
            desc: md::VideoDecoderBufferDesc1 {
                buffer_type: descriptor.BufferType.0,
                data_offset: descriptor.DataOffset,
                data_size: descriptor.DataSize,
                iv,
                sub_sample_mapping: mappings,
            },
            contents,
        });
    }
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    let result = unsafe {
        (vtable.SubmitDecoderBuffers1)(
            wrapper.inner,
            inner_decoder as *mut c_void,
            count,
            descriptors,
        )
    };
    if result.0 >= 0 && !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoDecoderSubmitBuffers1 {
                decoder: ObjectId::from_raw(decoder_id),
                buffers,
            },
        );
    }
    result
}

unsafe extern "system" fn video_submit_decoder_buffers2(
    this: *mut c_void,
    decoder: *mut c_void,
    count: u32,
    descriptors: *const D3D11_VIDEO_DECODER_BUFFER_DESC2,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext3_Vtbl) };
    let (inner_decoder, decoder_id) = match resolve_object(decoder, "video decoder") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if count > 0 && descriptors.is_null() {
        abort_capture("Direct3D 11 SubmitDecoderBuffers2 received a null descriptor array");
    }
    let mut buffers = Vec::with_capacity(count as usize);
    for index in 0..count as usize {
        let descriptor = unsafe { &*descriptors.add(index) };
        let iv = copy_video_bytes(
            descriptor.pIV,
            descriptor.IVSize,
            "SubmitDecoderBuffers2 IV",
        );
        let mappings = capture_sub_sample_mappings(
            descriptor.pSubSampleMappingBlock,
            descriptor.SubSampleMappingCount,
            "SubmitDecoderBuffers2",
        );
        let contents = decoder_buffer_contents(decoder_id, descriptor.BufferType.0);
        buffers.push(md::VideoDecoderBuffer2 {
            desc: md::VideoDecoderBufferDesc2 {
                desc1: md::VideoDecoderBufferDesc1 {
                    buffer_type: descriptor.BufferType.0,
                    data_offset: descriptor.DataOffset,
                    data_size: descriptor.DataSize,
                    iv,
                    sub_sample_mapping: mappings,
                },
                encrypted_stripe_blocks: descriptor.cBlocksStripeEncrypted,
                clear_stripe_blocks: descriptor.cBlocksStripeClear,
            },
            contents,
        });
    }
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    let result = unsafe {
        (vtable.SubmitDecoderBuffers2)(
            wrapper.inner,
            inner_decoder as *mut c_void,
            count,
            descriptors,
        )
    };
    if result.0 >= 0 && !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoDecoderSubmitBuffers2 {
                decoder: ObjectId::from_raw(decoder_id),
                buffers,
            },
        );
    }
    result
}

unsafe extern "system" fn video_decoder_begin_frame1(
    this: *mut c_void,
    decoder: *mut c_void,
    view: *mut c_void,
    content_key_size: u32,
    content_key: *const c_void,
    num_component_histograms: u32,
    histogram_offsets: *const u32,
    histogram_buffers: *const *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext3_Vtbl) };
    let (inner_decoder, decoder_id) = match resolve_object(decoder, "video decoder") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let (inner_view, view_id) = match resolve_object(view, "video decoder output view") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let key = copy_video_bytes(
        content_key,
        content_key_size,
        "DecoderBeginFrame1 content key",
    );
    let offsets = if num_component_histograms == 0 {
        Vec::new()
    } else {
        if histogram_offsets.is_null() {
            abort_capture("Direct3D 11 DecoderBeginFrame1 received a null histogram offset array");
        }
        unsafe { std::slice::from_raw_parts(histogram_offsets, num_component_histograms as usize) }
            .to_vec()
    };
    let mut model_buffers = Vec::with_capacity(num_component_histograms as usize);
    let mut inner_buffers: Vec<*mut c_void> = Vec::with_capacity(num_component_histograms as usize);
    if num_component_histograms > 0 {
        if histogram_buffers.is_null() {
            abort_capture("Direct3D 11 DecoderBeginFrame1 received a null histogram buffer array");
        }
        for index in 0..num_component_histograms as usize {
            let pointer = unsafe { *histogram_buffers.add(index) };
            if pointer.is_null() {
                model_buffers.push(None);
                inner_buffers.push(std::ptr::null_mut());
            } else {
                let (inner, id) = match resolve_object(pointer, "decoder histogram buffer") {
                    Ok(value) => value,
                    Err(message) => abort_capture(&message),
                };
                model_buffers.push(Some(ObjectId::from_raw(id)));
                inner_buffers.push(inner as *mut c_void);
            }
        }
    }
    if video_context_result(this) {
        prepare_context(wrapper);
        let mut ids = vec![ObjectId::from_raw(view_id)];
        ids.extend(model_buffers.iter().flatten().copied());
        touch_immediate_resources(wrapper, &ids);
    }
    let result = unsafe {
        (vtable.DecoderBeginFrame1)(
            wrapper.inner,
            inner_decoder as *mut c_void,
            inner_view as *mut c_void,
            content_key_size,
            content_key,
            num_component_histograms,
            if offsets.is_empty() {
                std::ptr::null()
            } else {
                offsets.as_ptr()
            },
            if inner_buffers.is_empty() {
                std::ptr::null()
            } else {
                inner_buffers.as_ptr()
            },
        )
    };
    if result.0 >= 0 && !state().finished {
        {
            let mut guard = state();
            if !guard.finished {
                let raw = decoder_id;
                guard.decoder_buffers.retain(|(id, _), _| *id != raw);
                guard
                    .released_decoder_buffers
                    .retain(|(id, _), _| *id != raw);
            }
        }
        append_context_command(
            wrapper,
            md::Command::VideoDecoderBeginFrame1 {
                decoder: ObjectId::from_raw(decoder_id),
                output_view: ObjectId::from_raw(view_id),
                content_key: key,
                histogram_offsets: offsets,
                histogram_buffers: model_buffers,
            },
        );
    }
    result
}

unsafe extern "system" fn video_decoder_extension(
    this: *mut c_void,
    decoder: *mut c_void,
    extension: *const D3D11_VIDEO_DECODER_EXTENSION,
) -> i32 {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_decoder, decoder_id) = match resolve_object(decoder, "video decoder") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if extension.is_null() {
        abort_capture("Direct3D 11 DecoderExtension received a null extension descriptor");
    }
    let original = unsafe { &*extension };
    let input = copy_video_bytes(
        original.pPrivateInputData,
        original.PrivateInputDataSize,
        "DecoderExtension private input",
    );
    let mut model_resources = Vec::with_capacity(original.ResourceCount as usize);
    let mut inner_resources: Vec<*mut c_void> = Vec::with_capacity(original.ResourceCount as usize);
    if original.ResourceCount > 0 {
        if original.ppResourceList.is_null() {
            abort_capture("Direct3D 11 DecoderExtension received a null resource list");
        }
        let raw_list = original.ppResourceList as *const *mut c_void;
        for index in 0..original.ResourceCount as usize {
            let pointer = unsafe { *raw_list.add(index) };
            if pointer.is_null() {
                model_resources.push(None);
                inner_resources.push(std::ptr::null_mut());
            } else {
                let (inner, id) = match resolve_object(pointer, "decoder extension resource") {
                    Ok(value) => value,
                    Err(message) => abort_capture(&message),
                };
                model_resources.push(Some(ObjectId::from_raw(id)));
                inner_resources.push(inner as *mut c_void);
            }
        }
    }
    let shadow = D3D11_VIDEO_DECODER_EXTENSION {
        Function: original.Function,
        pPrivateInputData: original.pPrivateInputData,
        PrivateInputDataSize: original.PrivateInputDataSize,
        pPrivateOutputData: original.pPrivateOutputData,
        PrivateOutputDataSize: original.PrivateOutputDataSize,
        ResourceCount: original.ResourceCount,
        ppResourceList: if inner_resources.is_empty() {
            original.ppResourceList
        } else {
            inner_resources
                .as_mut_ptr()
                .cast::<Option<ID3D11Resource>>()
        },
    };
    if video_context_result(this) {
        prepare_context(wrapper);
        let ids: Vec<ObjectId> = model_resources.iter().flatten().copied().collect();
        touch_immediate_resources(wrapper, &ids);
    }
    let result =
        unsafe { (vtable.DecoderExtension)(wrapper.inner, inner_decoder as *mut c_void, &shadow) };
    if result >= 0 && !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoDecoderExtension {
                decoder: ObjectId::from_raw(decoder_id),
                extension: md::VideoDecoderExtension {
                    function: original.Function,
                    input,
                    output_size: original.PrivateOutputDataSize,
                    resources: model_resources,
                },
            },
        );
    }
    result
}

unsafe extern "system" fn video_decoder_enable_downsampling(
    this: *mut c_void,
    decoder: *mut c_void,
    input_color_space: windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_TYPE,
    output_desc: *const D3D11_VIDEO_SAMPLE_DESC,
    reference_frame_count: u32,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext1_Vtbl) };
    let (inner_decoder, decoder_id) = match resolve_object(decoder, "video decoder") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if output_desc.is_null() {
        abort_capture("Direct3D 11 DecoderEnableDownsampling received a null output descriptor");
    }
    let output = translate::video_sample_desc_from_windows(unsafe { &*output_desc });
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    let result = unsafe {
        (vtable.DecoderEnableDownsampling)(
            wrapper.inner,
            inner_decoder as *mut c_void,
            input_color_space,
            output_desc,
            reference_frame_count,
        )
    };
    if result.0 >= 0 && !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoDecoderEnableDownsampling {
                decoder: ObjectId::from_raw(decoder_id),
                input_color_space: input_color_space.0,
                output,
                reference_frame_count,
            },
        );
    }
    result
}

unsafe extern "system" fn video_decoder_update_downsampling(
    this: *mut c_void,
    decoder: *mut c_void,
    output_desc: *const D3D11_VIDEO_SAMPLE_DESC,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext1_Vtbl) };
    let (inner_decoder, decoder_id) = match resolve_object(decoder, "video decoder") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if output_desc.is_null() {
        abort_capture("Direct3D 11 DecoderUpdateDownsampling received a null output descriptor");
    }
    let output = translate::video_sample_desc_from_windows(unsafe { &*output_desc });
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    let result = unsafe {
        (vtable.DecoderUpdateDownsampling)(wrapper.inner, inner_decoder as *mut c_void, output_desc)
    };
    if result.0 >= 0 && !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoDecoderUpdateDownsampling {
                decoder: ObjectId::from_raw(decoder_id),
                output,
            },
        );
    }
    result
}

unsafe extern "system" fn video_set_output_extension(
    this: *mut c_void,
    processor: *mut c_void,
    guid: *const GUID,
    data_size: u32,
    data: *const c_void,
) -> i32 {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if guid.is_null() {
        abort_capture("Direct3D 11 VideoProcessorSetOutputExtension received a null GUID");
    }
    let model_guid = translate::guid_to_model(unsafe { *guid });
    let model_data = copy_video_bytes(data, data_size, "VideoProcessorSetOutputExtension");
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    let result = unsafe {
        (vtable.VideoProcessorSetOutputExtension)(
            wrapper.inner,
            inner_processor as *mut c_void,
            guid,
            data_size,
            data,
        )
    };
    if result >= 0 && !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetOutputExtension {
                processor: ObjectId::from_raw(processor_id),
                guid: model_guid,
                data: model_data,
            },
        );
    }
    result
}

unsafe extern "system" fn video_set_stream_extension(
    this: *mut c_void,
    processor: *mut c_void,
    stream: u32,
    guid: *const GUID,
    data_size: u32,
    data: *const c_void,
) -> i32 {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if guid.is_null() {
        abort_capture("Direct3D 11 VideoProcessorSetStreamExtension received a null GUID");
    }
    let model_guid = translate::guid_to_model(unsafe { *guid });
    let model_data = copy_video_bytes(data, data_size, "VideoProcessorSetStreamExtension");
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    let result = unsafe {
        (vtable.VideoProcessorSetStreamExtension)(
            wrapper.inner,
            inner_processor as *mut c_void,
            stream,
            guid,
            data_size,
            data,
        )
    };
    if result >= 0 && !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetStreamExtension {
                processor: ObjectId::from_raw(processor_id),
                stream,
                guid: model_guid,
                data: model_data,
            },
        );
    }
    result
}

unsafe extern "system" fn video_set_output_hdr_metadata(
    this: *mut c_void,
    processor: *mut c_void,
    metadata_type: windows::Win32::Graphics::Dxgi::DXGI_HDR_METADATA_TYPE,
    size: u32,
    data: *const c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext2_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_data = copy_video_bytes(data, size, "VideoProcessorSetOutputHDRMetaData");
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetOutputHDRMetaData)(
            wrapper.inner,
            inner_processor as *mut c_void,
            metadata_type,
            size,
            data,
        )
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetOutputHdrMetadata {
                processor: ObjectId::from_raw(processor_id),
                metadata_type: metadata_type.0,
                data: model_data,
            },
        );
    }
}

unsafe extern "system" fn video_set_stream_hdr_metadata(
    this: *mut c_void,
    processor: *mut c_void,
    stream: u32,
    metadata_type: windows::Win32::Graphics::Dxgi::DXGI_HDR_METADATA_TYPE,
    size: u32,
    data: *const c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext2_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_data = copy_video_bytes(data, size, "VideoProcessorSetStreamHDRMetaData");
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.VideoProcessorSetStreamHDRMetaData)(
            wrapper.inner,
            inner_processor as *mut c_void,
            stream,
            metadata_type,
            size,
            data,
        )
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorSetStreamHdrMetadata {
                processor: ObjectId::from_raw(processor_id),
                stream,
                metadata_type: metadata_type.0,
                data: model_data,
            },
        );
    }
}

unsafe extern "system" fn video_negotiate_crypto_key_exchange(
    this: *mut c_void,
    session: *mut c_void,
    data_size: u32,
    data: *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_session, session_id) = match resolve_object(session, "video crypto session") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_data = copy_video_bytes(data, data_size, "NegotiateCryptoSessionKeyExchange");
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    let result = unsafe {
        (vtable.NegotiateCryptoSessionKeyExchange)(
            wrapper.inner,
            inner_session as *mut c_void,
            data_size,
            data,
        )
    };
    if result.0 >= 0 && !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoCryptoNegotiateKeyExchange {
                session: ObjectId::from_raw(session_id),
                data: model_data,
            },
        );
    }
    result
}

unsafe extern "system" fn video_encryption_blt(
    this: *mut c_void,
    session: *mut c_void,
    source: *mut c_void,
    destination: *mut c_void,
    iv_size: u32,
    iv: *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_session, session_id) = match resolve_object(session, "video crypto session") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let (inner_source, source_id) = match resolve_object(source, "video encryption source surface")
    {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let (inner_destination, destination_id) =
        match resolve_object(destination, "video encryption destination surface") {
            Ok(value) => value,
            Err(message) => abort_capture(&message),
        };
    let model_iv = copy_video_bytes(iv, iv_size, "EncryptionBlt IV");
    if video_context_result(this) {
        prepare_context(wrapper);
        touch_immediate_resources(
            wrapper,
            &[
                ObjectId::from_raw(source_id),
                ObjectId::from_raw(destination_id),
            ],
        );
    }
    unsafe {
        (vtable.EncryptionBlt)(
            wrapper.inner,
            inner_session as *mut c_void,
            inner_source as *mut c_void,
            inner_destination as *mut c_void,
            iv_size,
            iv,
        )
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoCryptoEncryptionBlt {
                session: ObjectId::from_raw(session_id),
                source: ObjectId::from_raw(source_id),
                destination: ObjectId::from_raw(destination_id),
                iv: model_iv,
            },
        );
    }
}

unsafe extern "system" fn video_decryption_blt(
    this: *mut c_void,
    session: *mut c_void,
    source: *mut c_void,
    destination: *mut c_void,
    encrypted_block_info: *const D3D11_ENCRYPTED_BLOCK_INFO,
    content_key_size: u32,
    content_key: *const c_void,
    iv_size: u32,
    iv: *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_session, session_id) = match resolve_object(session, "video crypto session") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let (inner_source, source_id) = match resolve_object(source, "video decryption source surface")
    {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let (inner_destination, destination_id) =
        match resolve_object(destination, "video decryption destination surface") {
            Ok(value) => value,
            Err(message) => abort_capture(&message),
        };
    let block_info = if encrypted_block_info.is_null() {
        None
    } else {
        Some(translate::encrypted_block_info_from_windows(unsafe {
            &*encrypted_block_info
        }))
    };
    let model_key = copy_video_bytes(content_key, content_key_size, "DecryptionBlt content key");
    let model_iv = copy_video_bytes(iv, iv_size, "DecryptionBlt IV");
    if video_context_result(this) {
        prepare_context(wrapper);
        touch_immediate_resources(
            wrapper,
            &[
                ObjectId::from_raw(source_id),
                ObjectId::from_raw(destination_id),
            ],
        );
    }
    unsafe {
        (vtable.DecryptionBlt)(
            wrapper.inner,
            inner_session as *mut c_void,
            inner_source as *mut c_void,
            inner_destination as *mut c_void,
            encrypted_block_info,
            content_key_size,
            content_key,
            iv_size,
            iv,
        )
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoCryptoDecryptionBlt {
                session: ObjectId::from_raw(session_id),
                source: ObjectId::from_raw(source_id),
                destination: ObjectId::from_raw(destination_id),
                encrypted_block_info: block_info,
                content_key: model_key,
                iv: model_iv,
            },
        );
    }
}

unsafe extern "system" fn video_start_session_key_refresh(
    this: *mut c_void,
    session: *mut c_void,
    random_number_size: u32,
    random_number: *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_session, session_id) = match resolve_object(session, "video crypto session") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if random_number_size > 0 && random_number.is_null() {
        abort_capture("Direct3D 11 StartSessionKeyRefresh received a null random number buffer");
    }
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe {
        (vtable.StartSessionKeyRefresh)(
            wrapper.inner,
            inner_session as *mut c_void,
            random_number_size,
            random_number,
        )
    };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoCryptoStartSessionKeyRefresh {
                session: ObjectId::from_raw(session_id),
                random_number_size,
            },
        );
    }
}

unsafe extern "system" fn video_finish_session_key_refresh(
    this: *mut c_void,
    session: *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_session, session_id) = match resolve_object(session, "video crypto session") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    unsafe { (vtable.FinishSessionKeyRefresh)(wrapper.inner, inner_session as *mut c_void) };
    if !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoCryptoFinishSessionKeyRefresh {
                session: ObjectId::from_raw(session_id),
            },
        );
    }
}

unsafe extern "system" fn video_get_encryption_blt_key(
    this: *mut c_void,
    session: *mut c_void,
    key_size: u32,
    key: *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_session, session_id) = match resolve_object(session, "video crypto session") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if key_size > 0 && key.is_null() {
        abort_capture("Direct3D 11 GetEncryptionBltKey received a null key buffer");
    }
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    let result = unsafe {
        (vtable.GetEncryptionBltKey)(wrapper.inner, inner_session as *mut c_void, key_size, key)
    };
    if result.0 >= 0 && !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoCryptoGetEncryptionBltKey {
                session: ObjectId::from_raw(session_id),
                key_size,
            },
        );
    }
    result
}

unsafe extern "system" fn video_negotiate_auth_key_exchange(
    this: *mut c_void,
    channel: *mut c_void,
    data_size: u32,
    data: *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_channel, channel_id) = match resolve_object(channel, "video authenticated channel") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_data = copy_video_bytes(data, data_size, "NegotiateAuthenticatedChannelKeyExchange");
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    let result = unsafe {
        (vtable.NegotiateAuthenticatedChannelKeyExchange)(
            wrapper.inner,
            inner_channel as *mut c_void,
            data_size,
            data,
        )
    };
    if result.0 >= 0 && !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoAuthNegotiateKeyExchange {
                channel: ObjectId::from_raw(channel_id),
                data: model_data,
            },
        );
    }
    result
}

unsafe extern "system" fn video_query_authenticated_channel(
    this: *mut c_void,
    channel: *mut c_void,
    input_size: u32,
    input: *const c_void,
    output_size: u32,
    output: *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_channel, channel_id) = match resolve_object(channel, "video authenticated channel") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_input = copy_video_bytes(input, input_size, "QueryAuthenticatedChannel input");
    if output_size > 0 && output.is_null() {
        abort_capture("Direct3D 11 QueryAuthenticatedChannel received a null output buffer");
    }
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    let result = unsafe {
        (vtable.QueryAuthenticatedChannel)(
            wrapper.inner,
            inner_channel as *mut c_void,
            input_size,
            input,
            output_size,
            output,
        )
    };
    if result.0 >= 0 && !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoAuthQuery {
                channel: ObjectId::from_raw(channel_id),
                input: model_input,
                output_size,
            },
        );
    }
    result
}

unsafe extern "system" fn video_configure_authenticated_channel(
    this: *mut c_void,
    channel: *mut c_void,
    input_size: u32,
    input: *const c_void,
    output: *mut D3D11_AUTHENTICATED_CONFIGURE_OUTPUT,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_channel, channel_id) = match resolve_object(channel, "video authenticated channel") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_input = copy_video_bytes(input, input_size, "ConfigureAuthenticatedChannel input");
    if output.is_null() {
        abort_capture("Direct3D 11 ConfigureAuthenticatedChannel received a null output pointer");
    }
    if video_context_result(this) {
        prepare_context(wrapper);
    }
    let result = unsafe {
        (vtable.ConfigureAuthenticatedChannel)(
            wrapper.inner,
            inner_channel as *mut c_void,
            input_size,
            input,
            output,
        )
    };
    if result.0 >= 0 && !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoAuthConfigure {
                channel: ObjectId::from_raw(channel_id),
                input: model_input,
            },
        );
    }
    result
}

struct BltStreamViews {
    past: Vec<Option<ID3D11VideoProcessorInputView>>,
    future: Vec<Option<ID3D11VideoProcessorInputView>>,
    past_right: Vec<Option<ID3D11VideoProcessorInputView>>,
    future_right: Vec<Option<ID3D11VideoProcessorInputView>>,
}

fn unwrap_video_input_view(
    pointer: *mut c_void,
    what: &str,
) -> (Option<ObjectId>, Option<ID3D11VideoProcessorInputView>) {
    if pointer.is_null() {
        return (None, None);
    }
    let (inner, id) = match resolve_object(pointer, what) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if inner == 0 {
        abort_capture(&format!("Direct3D 11 {what} has a null inner pointer"));
    }
    unsafe { raw_add_ref(inner as *mut c_void) };
    let view = unsafe { ID3D11VideoProcessorInputView::from_raw(inner as *mut c_void) };
    (Some(ObjectId::from_raw(id)), Some(view))
}

fn unwrap_video_input_views(
    pointer: *const *mut c_void,
    count: u32,
    what: &str,
) -> (Vec<ObjectId>, Vec<Option<ID3D11VideoProcessorInputView>>) {
    if count == 0 {
        return (Vec::new(), Vec::new());
    }
    if pointer.is_null() {
        abort_capture(&format!("Direct3D 11 {what} array is null"));
    }
    let mut ids = Vec::with_capacity(count as usize);
    let mut views: Vec<Option<ID3D11VideoProcessorInputView>> = Vec::with_capacity(count as usize);
    for index in 0..count as usize {
        let raw = unsafe { *pointer.add(index) };
        let (id, view) = unwrap_video_input_view(raw, what);
        let Some(id) = id else {
            abort_capture(&format!("Direct3D 11 {what} array contains a null view"));
        };
        ids.push(id);
        views.push(view);
    }
    (ids, views)
}

unsafe extern "system" fn video_processor_blt(
    this: *mut c_void,
    processor: *mut c_void,
    output_view: *mut c_void,
    output_frame: u32,
    stream_count: u32,
    streams: *const D3D11_VIDEO_PROCESSOR_STREAM,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11VideoContext_Vtbl) };
    let (inner_processor, processor_id) = match resolve_object(processor, "video processor") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let (inner_output_view, output_view_id) =
        match resolve_object(output_view, "video processor output view") {
            Ok(value) => value,
            Err(message) => abort_capture(&message),
        };
    if stream_count > 0 && streams.is_null() {
        abort_capture("Direct3D 11 VideoProcessorBlt received a null stream array");
    }
    let mut model_streams = Vec::with_capacity(stream_count as usize);
    let mut storage: Vec<Box<BltStreamViews>> = Vec::with_capacity(stream_count as usize);
    let mut shadow_streams = Vec::with_capacity(stream_count as usize);
    for index in 0..stream_count as usize {
        let stream = unsafe { &*streams.add(index) };
        let input_pointer = unsafe {
            let field = std::ptr::addr_of!(stream.pInputSurface);
            let raw = field as *const *mut c_void;
            *raw
        };
        let input_right_pointer = unsafe {
            let field = std::ptr::addr_of!(stream.pInputSurfaceRight);
            let raw = field as *const *mut c_void;
            *raw
        };
        let (input_surface, input_view) =
            unwrap_video_input_view(input_pointer, "video processor input view");
        let (input_surface_right, input_view_right) =
            unwrap_video_input_view(input_right_pointer, "video processor input view");
        let (past_frames, past_views) = unwrap_video_input_views(
            stream.ppPastSurfaces as *const *mut c_void,
            stream.PastFrames,
            "video processor input view",
        );
        let (future_frames, future_views) = unwrap_video_input_views(
            stream.ppFutureSurfaces as *const *mut c_void,
            stream.FutureFrames,
            "video processor input view",
        );
        let (past_frames_right, past_right_views) = unwrap_video_input_views(
            stream.ppPastSurfacesRight as *const *mut c_void,
            stream.PastFrames,
            "video processor input view",
        );
        let (future_frames_right, future_right_views) = unwrap_video_input_views(
            stream.ppFutureSurfacesRight as *const *mut c_void,
            stream.FutureFrames,
            "video processor input view",
        );
        model_streams.push(md::VideoProcessorStream {
            enable: stream.Enable.as_bool(),
            output_index: stream.OutputIndex,
            input_frame_or_field: stream.InputFrameOrField,
            past_frames,
            input_surface,
            future_frames,
            past_frames_right,
            input_surface_right,
            future_frames_right,
        });
        let views = Box::new(BltStreamViews {
            past: past_views,
            future: future_views,
            past_right: past_right_views,
            future_right: future_right_views,
        });
        let views_pointer = &*views as *const BltStreamViews;
        storage.push(views);
        shadow_streams.push(D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: stream.Enable,
            OutputIndex: stream.OutputIndex,
            InputFrameOrField: stream.InputFrameOrField,
            PastFrames: stream.PastFrames,
            FutureFrames: stream.FutureFrames,
            ppPastSurfaces: if unsafe { (*views_pointer).past.is_empty() } {
                std::ptr::null_mut()
            } else {
                unsafe { (*views_pointer).past.as_ptr().cast_mut() }
            },
            pInputSurface: ManuallyDrop::new(input_view),
            ppFutureSurfaces: if unsafe { (*views_pointer).future.is_empty() } {
                std::ptr::null_mut()
            } else {
                unsafe { (*views_pointer).future.as_ptr().cast_mut() }
            },
            ppPastSurfacesRight: if unsafe { (*views_pointer).past_right.is_empty() } {
                std::ptr::null_mut()
            } else {
                unsafe { (*views_pointer).past_right.as_ptr().cast_mut() }
            },
            pInputSurfaceRight: ManuallyDrop::new(input_view_right),
            ppFutureSurfacesRight: if unsafe { (*views_pointer).future_right.is_empty() } {
                std::ptr::null_mut()
            } else {
                unsafe { (*views_pointer).future_right.as_ptr().cast_mut() }
            },
        });
    }
    if video_context_result(this) {
        prepare_context(wrapper);
        let mut ids = vec![ObjectId::from_raw(output_view_id)];
        for stream in &model_streams {
            ids.extend(stream.view_ids());
        }
        touch_immediate_resources(wrapper, &ids);
    }
    let result = unsafe {
        (vtable.VideoProcessorBlt)(
            wrapper.inner,
            inner_processor as *mut c_void,
            inner_output_view as *mut c_void,
            output_frame,
            stream_count,
            if shadow_streams.is_empty() {
                std::ptr::null()
            } else {
                shadow_streams.as_ptr()
            },
        )
    };
    for stream in &mut shadow_streams {
        unsafe {
            ManuallyDrop::drop(&mut stream.pInputSurface);
            ManuallyDrop::drop(&mut stream.pInputSurfaceRight);
        }
    }
    drop(storage);
    if result.0 >= 0 && !state().finished {
        append_context_command(
            wrapper,
            md::Command::VideoProcessorBlt {
                processor: ObjectId::from_raw(processor_id),
                output_view: ObjectId::from_raw(output_view_id),
                output_frame,
                streams: model_streams,
            },
        );
    }
    result
}

fn forward_all_table(slots: usize) -> Vec<usize> {
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    set_common(&mut table);
    table
}

fn table_for(kind: Kind) -> Vec<usize> {
    match kind {
        Kind::Device => device_table(),
        Kind::Context => context_table(),
        Kind::Buffer => forward_all_table(std::mem::size_of::<ID3D11Buffer_Vtbl>() / 8),
        Kind::Texture1D => forward_all_table(std::mem::size_of::<ID3D11Texture1D_Vtbl>() / 8),
        Kind::Texture2D => texture2d_table(),
        Kind::Texture3D => texture3d_table(),
        Kind::RenderTargetView => {
            forward_all_table(std::mem::size_of::<ID3D11RenderTargetView1_Vtbl>() / 8)
        }
        Kind::DepthStencilView => {
            forward_all_table(std::mem::size_of::<ID3D11DepthStencilView_Vtbl>() / 8)
        }
        Kind::ShaderResourceView => {
            forward_all_table(std::mem::size_of::<ID3D11ShaderResourceView1_Vtbl>() / 8)
        }
        Kind::UnorderedAccessView => {
            forward_all_table(std::mem::size_of::<ID3D11UnorderedAccessView1_Vtbl>() / 8)
        }
        Kind::ClassLinkage => class_linkage_table(),
        Kind::ClassInstance => {
            forward_all_table(std::mem::size_of::<ID3D11ClassInstance_Vtbl>() / 8)
        }
        Kind::UserDefinedAnnotation => user_defined_annotation_table(),
        Kind::VideoDevice => video_device_table(),
        Kind::VideoContext => video_context_table(),
        Kind::VideoDecoder => forward_all_table(std::mem::size_of::<ID3D11VideoDecoder_Vtbl>() / 8),
        Kind::VideoProcessor => {
            forward_all_table(std::mem::size_of::<ID3D11VideoProcessor_Vtbl>() / 8)
        }
        Kind::VideoProcessorEnumerator => {
            forward_all_table(std::mem::size_of::<ID3D11VideoProcessorEnumerator1_Vtbl>() / 8)
        }
        Kind::VideoDecoderOutputView => {
            forward_all_table(std::mem::size_of::<ID3D11VideoDecoderOutputView_Vtbl>() / 8)
        }
        Kind::VideoProcessorInputView => {
            forward_all_table(std::mem::size_of::<ID3D11VideoProcessorInputView_Vtbl>() / 8)
        }
        Kind::VideoProcessorOutputView => {
            forward_all_table(std::mem::size_of::<ID3D11VideoProcessorOutputView_Vtbl>() / 8)
        }
        Kind::VideoCryptoSession => {
            forward_all_table(std::mem::size_of::<ID3D11CryptoSession_Vtbl>() / 8)
        }
        Kind::VideoAuthenticatedChannel => {
            forward_all_table(std::mem::size_of::<ID3D11AuthenticatedChannel_Vtbl>() / 8)
        }
        Kind::VertexShader => forward_all_table(std::mem::size_of::<ID3D11VertexShader_Vtbl>() / 8),
        Kind::GeometryShader => {
            forward_all_table(std::mem::size_of::<ID3D11GeometryShader_Vtbl>() / 8)
        }
        Kind::HullShader => forward_all_table(std::mem::size_of::<ID3D11HullShader_Vtbl>() / 8),
        Kind::DomainShader => forward_all_table(std::mem::size_of::<ID3D11DomainShader_Vtbl>() / 8),
        Kind::PixelShader => forward_all_table(std::mem::size_of::<ID3D11PixelShader_Vtbl>() / 8),
        Kind::ComputeShader => {
            forward_all_table(std::mem::size_of::<ID3D11ComputeShader_Vtbl>() / 8)
        }
        Kind::InputLayout => forward_all_table(std::mem::size_of::<ID3D11InputLayout_Vtbl>() / 8),
        Kind::RasterizerState => {
            forward_all_table(std::mem::size_of::<ID3D11RasterizerState_Vtbl>() / 8)
        }
        Kind::DepthStencilState => {
            forward_all_table(std::mem::size_of::<ID3D11DepthStencilState_Vtbl>() / 8)
        }
        Kind::BlendState => forward_all_table(std::mem::size_of::<ID3D11BlendState_Vtbl>() / 8),
        Kind::SamplerState => forward_all_table(std::mem::size_of::<ID3D11SamplerState_Vtbl>() / 8),
        Kind::Query => forward_all_table(std::mem::size_of::<ID3D11Query1_Vtbl>() / 8),
        Kind::Predicate => forward_all_table(std::mem::size_of::<ID3D11Predicate_Vtbl>() / 8),
        Kind::Counter => forward_all_table(std::mem::size_of::<ID3D11Counter_Vtbl>() / 8),
        Kind::ContextState => {
            forward_all_table(std::mem::size_of::<ID3DDeviceContextState_Vtbl>() / 8)
        }
        Kind::Fence => fence_table(),
        Kind::CommandList => forward_all_table(std::mem::size_of::<ID3D11CommandList_Vtbl>() / 8),
        Kind::Swapchain => swapchain_table(),
        Kind::DxgiResource => dxgi_resource_table(false),
        Kind::DxgiResource1 => dxgi_resource_table(true),
        Kind::DxgiKeyedMutex => dxgi_keyed_mutex_table(),
    }
}

fn fence_table() -> Vec<usize> {
    let slots = std::mem::size_of::<ID3D11Fence_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    table[std::mem::offset_of!(ID3D11Fence_Vtbl, CreateSharedHandle) / 8] =
        fence_create_shared_handle as *const () as usize;
    set_common(&mut table);
    table
}

fn dxgi_resource_table(resource1: bool) -> Vec<usize> {
    let slots = if resource1 {
        std::mem::size_of::<IDXGIResource1_Vtbl>() / 8
    } else {
        std::mem::size_of::<IDXGIResource_Vtbl>() / 8
    };
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    table[std::mem::offset_of!(IDXGIResource_Vtbl, GetSharedHandle) / 8] =
        dxgi_resource_get_shared_handle as *const () as usize;
    if resource1 {
        table[std::mem::offset_of!(IDXGIResource1_Vtbl, CreateSharedHandle) / 8] =
            dxgi_resource_create_shared_handle as *const () as usize;
    }
    set_common(&mut table);
    table
}

fn dxgi_keyed_mutex_table() -> Vec<usize> {
    let slots = std::mem::size_of::<IDXGIKeyedMutex_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    table[std::mem::offset_of!(IDXGIKeyedMutex_Vtbl, AcquireSync) / 8] =
        dxgi_keyed_mutex_acquire as *const () as usize;
    table[std::mem::offset_of!(IDXGIKeyedMutex_Vtbl, ReleaseSync) / 8] =
        dxgi_keyed_mutex_release as *const () as usize;
    set_common(&mut table);
    table
}

fn texture2d_table() -> Vec<usize> {
    let slots = std::mem::size_of::<ID3D11Texture2D1_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    table[std::mem::offset_of!(ID3D11Texture2D_Vtbl, GetDesc) / 8] =
        texture2d_get_desc as *const () as usize;
    table[std::mem::offset_of!(ID3D11Texture2D1_Vtbl, GetDesc1) / 8] =
        texture2d_get_desc1 as *const () as usize;
    set_common(&mut table);
    table
}

unsafe extern "system" fn texture2d_get_desc(this: *mut c_void, desc: *mut D3D11_TEXTURE2D_DESC) {
    let wrapper = unsafe { wrapper_from(this) };
    if !desc.is_null() {
        let guard = state();
        if let Some(desc_md) = guard
            .resources
            .get(&wrapper.object_id)
            .and_then(|resource| match &resource.desc.kind {
                md::ResourceKind::Texture2D(texture) => Some(*texture),
                _ => None,
            })
        {
            unsafe {
                *desc = translate::texture2d_desc_to_windows(&desc_md);
            }
            return;
        }
    }
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Texture2D_Vtbl) };
    unsafe { (vtable.GetDesc)(wrapper.inner, desc) };
}

unsafe extern "system" fn texture2d_get_desc1(this: *mut c_void, desc: *mut D3D11_TEXTURE2D_DESC1) {
    let wrapper = unsafe { wrapper_from(this) };
    if !desc.is_null() {
        let guard = state();
        if let Some(desc_md) = guard
            .resources
            .get(&wrapper.object_id)
            .and_then(|resource| match &resource.desc.kind {
                md::ResourceKind::Texture2D(texture) => Some(*texture),
                _ => None,
            })
        {
            unsafe {
                *desc = translate::texture2d_desc_to_windows1(&desc_md);
            }
            return;
        }
    }
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Texture2D1_Vtbl) };
    unsafe { (vtable.GetDesc1)(wrapper.inner, desc) };
}

fn texture3d_table() -> Vec<usize> {
    let slots = std::mem::size_of::<ID3D11Texture3D1_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    table[std::mem::offset_of!(ID3D11Texture3D_Vtbl, GetDesc) / 8] =
        texture3d_get_desc as *const () as usize;
    table[std::mem::offset_of!(ID3D11Texture3D1_Vtbl, GetDesc1) / 8] =
        texture3d_get_desc1 as *const () as usize;
    set_common(&mut table);
    table
}

unsafe extern "system" fn texture3d_get_desc(this: *mut c_void, desc: *mut D3D11_TEXTURE3D_DESC) {
    let wrapper = unsafe { wrapper_from(this) };
    if !desc.is_null() {
        let guard = state();
        if let Some(desc_md) = guard
            .resources
            .get(&wrapper.object_id)
            .and_then(|resource| match &resource.desc.kind {
                md::ResourceKind::Texture3D(texture) => Some(*texture),
                _ => None,
            })
        {
            unsafe {
                *desc = translate::texture3d_desc_to_windows(&desc_md);
            }
            return;
        }
    }
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Texture3D_Vtbl) };
    unsafe { (vtable.GetDesc)(wrapper.inner, desc) };
}

unsafe extern "system" fn texture3d_get_desc1(this: *mut c_void, desc: *mut D3D11_TEXTURE3D_DESC1) {
    let wrapper = unsafe { wrapper_from(this) };
    if !desc.is_null() {
        let guard = state();
        if let Some(desc_md) = guard
            .resources
            .get(&wrapper.object_id)
            .and_then(|resource| match &resource.desc.kind {
                md::ResourceKind::Texture3D(texture) => Some(*texture),
                _ => None,
            })
        {
            unsafe {
                *desc = translate::texture3d_desc_to_windows1(&desc_md);
            }
            return;
        }
    }
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Texture3D1_Vtbl) };
    unsafe { (vtable.GetDesc1)(wrapper.inner, desc) };
}

fn swapchain_table() -> Vec<usize> {
    let slots = std::mem::size_of::<windows::Win32::Graphics::Dxgi::IDXGISwapChain4_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    let present = std::mem::offset_of!(IDXGISwapChain_Vtbl, Present) / 8;
    table[present] = swapchain_present as *const () as usize;
    let get_buffer = std::mem::offset_of!(IDXGISwapChain_Vtbl, GetBuffer) / 8;
    table[get_buffer] = swapchain_get_buffer as *const () as usize;
    let present1 = std::mem::offset_of!(IDXGISwapChain1_Vtbl, Present1) / 8;
    table[present1] = swapchain_present1 as *const () as usize;
    let resize = std::mem::offset_of!(IDXGISwapChain_Vtbl, ResizeBuffers) / 8;
    table[resize] = swapchain_resize_buffers as *const () as usize;
    let resize1 = std::mem::offset_of!(IDXGISwapChain3_Vtbl, ResizeBuffers1) / 8;
    table[resize1] = swapchain_resize_buffers1 as *const () as usize;
    set_common(&mut table);
    table
}

fn register_resource_locked(
    guard: &mut State,
    raw: *mut c_void,
    desc: md::ResourceDesc,
    kind: Kind,
) -> (u32, *mut c_void) {
    let id = guard.next_id;
    guard.next_id += 1;
    unsafe { raw_add_ref(raw) };
    let owned = unsafe { ID3D11Resource::from_raw(raw) };
    guard.resources.insert(
        id,
        LiveResource {
            id,
            desc: desc.clone(),
            inner: raw as usize,
            _owned: owned,
        },
    );
    guard.objects.insert(raw as usize, id);
    guard.records.push(md::Record::Resource {
        id: ObjectId::from_raw(id),
        resource: desc,
    });
    let stack = guard.capture_stack();
    if stack != 0 {
        guard.records.push(md::Record::ResourceStack {
            resource: ObjectId::from_raw(id),
            stack,
        });
    }
    let wrapped = unsafe { wrap_object(raw, kind, id, table_for(kind)) };
    (id, wrapped)
}

unsafe fn wrap_recorded_object(
    raw: *mut c_void,
    kind: Kind,
    build: impl FnOnce(ObjectId) -> md::Record,
) -> *mut c_void {
    let mut guard = state();
    if guard.finished {
        drop(guard);
        return raw;
    }
    let id = guard.next_id;
    guard.next_id += 1;
    let object = ObjectId::from_raw(id);
    guard.objects.insert(raw as usize, id);
    let record = build(object);
    if let md::Record::View { view, .. } = &record {
        guard.view_resources.insert(id, view.resource.raw());
    }
    guard.records.push(record);
    drop(guard);
    unsafe { wrap_object(raw, kind, id, table_for(kind)) }
}

unsafe fn buffer_desc_of(raw: *mut c_void) -> md::BufferDesc {
    let vtable = unsafe { &**(raw as *const *const ID3D11Buffer_Vtbl) };
    let mut desc = D3D11_BUFFER_DESC::default();
    unsafe { (vtable.GetDesc)(raw, &mut desc) };
    translate::buffer_desc_from_windows(&desc)
}

unsafe fn texture_desc_of(raw: *mut c_void) -> Result<md::Texture2DDesc, String> {
    let texture_ptr = unsafe { raw_query_interface_iid(raw, &ID3D11Texture2D::IID) };
    if texture_ptr.is_null() {
        return Err("Direct3D 11 swapchain buffer does not expose ID3D11Texture2D".to_owned());
    }
    let texture = unsafe { ID3D11Texture2D::from_raw(texture_ptr) };
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    let vtable = unsafe { &**(texture_ptr as *const *const ID3D11Texture2D_Vtbl) };
    unsafe { (vtable.GetDesc)(texture_ptr, &mut desc) };
    drop(texture);
    Ok(translate::texture2d_desc_from_windows(&desc))
}

unsafe fn render_target_view_desc(raw: *mut c_void) -> D3D11_RENDER_TARGET_VIEW_DESC {
    let vtable = unsafe { &**(raw as *const *const ID3D11RenderTargetView_Vtbl) };
    let mut desc = D3D11_RENDER_TARGET_VIEW_DESC::default();
    unsafe { (vtable.GetDesc)(raw, &mut desc) };
    desc
}

unsafe fn depth_stencil_view_desc(raw: *mut c_void) -> D3D11_DEPTH_STENCIL_VIEW_DESC {
    let vtable = unsafe { &**(raw as *const *const ID3D11DepthStencilView_Vtbl) };
    let mut desc = D3D11_DEPTH_STENCIL_VIEW_DESC::default();
    unsafe { (vtable.GetDesc)(raw, &mut desc) };
    desc
}

unsafe fn shader_resource_view_desc(raw: *mut c_void) -> D3D11_SHADER_RESOURCE_VIEW_DESC {
    let vtable = unsafe { &**(raw as *const *const ID3D11ShaderResourceView_Vtbl) };
    let mut desc = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
    unsafe { (vtable.GetDesc)(raw, &mut desc) };
    desc
}

unsafe fn unordered_access_view_desc(raw: *mut c_void) -> D3D11_UNORDERED_ACCESS_VIEW_DESC {
    let vtable = unsafe { &**(raw as *const *const ID3D11UnorderedAccessView_Vtbl) };
    let mut desc = D3D11_UNORDERED_ACCESS_VIEW_DESC::default();
    unsafe { (vtable.GetDesc)(raw, &mut desc) };
    desc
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
    guard.settings.capture_id = Some(trigger.id);
    guard.settings.max_bytes = trigger.max_bytes;
    set_failure_path(failure_journal(&trigger.path));
    true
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
    let Some(trigger) = control.try_claim(godray_control::TriggerApi::Direct3d) else {
        return;
    };
    let start = if guard.frame_touched {
        guard.frames.saturating_add(2)
    } else {
        guard.frames.saturating_add(1)
    };
    accept_live_trigger(guard, trigger, start);
}

fn begin_frame(guard: &mut State, frame: u32) -> Result<(), String> {
    refresh_mapped_shadows(guard)?;
    let context = ManuallyDrop::new(unsafe {
        ID3D11DeviceContext::from_raw(guard.context_inner as *mut c_void)
    });
    let initial_commands = super::snapshot::capture(&guard.objects, &context)?;
    let mut initial_accesses = Vec::new();
    for command in &initial_commands {
        reference::command_accesses(command, &mut initial_accesses);
    }
    guard.records.push(md::Record::FrameBegin(frame));
    let initial_stacks = vec![0; initial_commands.len()];
    guard.active = Some(ActiveFrame {
        frame,
        start: BTreeMap::new(),
        start_reused: BTreeMap::new(),
        content_skipped: BTreeSet::new(),
        snapshot_bytes: 0,
        writes: BTreeSet::new(),
        commands: initial_commands,
        command_stacks: initial_stacks,
        queries: QueryTracker::new(),
    });
    capture_accesses(guard, &initial_accesses)?;
    let mapped: Vec<ObjectId> = guard
        .mapped
        .iter()
        .map(|mapped| ObjectId::from_raw(mapped.resource))
        .collect();
    capture_start_ids(guard, &mapped)?;
    Ok(())
}

fn mapped_snapshot_supported(desc: &md::ResourceDesc) -> bool {
    match &desc.kind {
        md::ResourceKind::Buffer(_) => true,
        md::ResourceKind::Texture1D(texture) => {
            texture.mip_levels.saturating_mul(texture.array_size) <= 1
        }
        md::ResourceKind::Texture2D(texture) => {
            texture.mip_levels.saturating_mul(texture.array_size) <= 1
        }
        md::ResourceKind::Texture3D(texture) => texture.mip_levels <= 1,
    }
}

fn refresh_mapped_shadows(guard: &mut State) -> Result<(), String> {
    let mut observed = Vec::with_capacity(guard.mapped.len());
    for mapped in &guard.mapped {
        if mapped.shadow.is_none() {
            continue;
        }
        let Some(desc) = guard
            .resources
            .get(&mapped.resource)
            .map(|resource| resource.desc.clone())
        else {
            continue;
        };
        if !mapped_snapshot_supported(&desc) {
            continue;
        }
        let data = unsafe {
            capture_mapped_data(
                &desc,
                mapped.subresource,
                mapped.p_data,
                mapped.row_pitch,
                mapped.depth_pitch,
            )
        }?;
        observed.push((mapped.resource, mapped.subresource, mapped.inner, data));
    }
    let mut changed = Vec::new();
    for (resource, subresource, inner, data) in observed {
        let Some(mapped) = guard.mapped.iter_mut().find(|mapped| {
            mapped.resource == resource
                && mapped.subresource == subresource
                && mapped.inner == inner
        }) else {
            continue;
        };
        if mapped.shadow.as_deref() != Some(data.as_slice()) {
            mapped.shadow = Some(data);
            changed.push(resource);
        }
    }
    for resource in changed {
        crate::engine::com::bump_content_generation(&mut guard.content_generations, resource);
    }
    Ok(())
}

fn finish_frame(guard: &mut State, present: md::Present) -> Result<Option<PendingWrite>, String> {
    capture_start_ids(guard, &[present.image])?;
    if let Some(active) = guard.active.as_mut() {
        active.writes.insert(present.image.raw());
    }
    let Some(active) = guard.active.take() else {
        return Ok(None);
    };
    let frame = active.frame;
    let mut writes = active.writes;
    writes.extend(reference::shader_writes(
        &guard.records,
        &active.commands,
        &guard.view_resources,
    ));
    for &id in &writes {
        crate::engine::com::bump_content_generation(&mut guard.content_generations, id);
    }
    drain_diagnostics(guard, Some(frame), None);
    let device =
        ManuallyDrop::new(unsafe { ID3D11Device::from_raw(guard.device_inner as *mut c_void) });
    let context = ManuallyDrop::new(unsafe {
        ID3D11DeviceContext::from_raw(guard.context_inner as *mut c_void)
    });
    let mut start_ids: BTreeSet<u32> = active.start.keys().copied().collect();
    start_ids.extend(active.start_reused.keys().copied());
    let resources: Vec<(u32, usize, md::ResourceDesc)> = start_ids
        .iter()
        .filter(|id| writes.contains(id))
        .filter_map(|id| {
            guard
                .resources
                .get(id)
                .map(|resource| (resource.id, resource.inner, resource.desc.clone()))
        })
        .filter(|(id, _, desc)| {
            content::snapshot_supported(desc)
                && (!content::is_tile_pool(desc) || !guard.pool_texture_mapped(*id))
        })
        .collect();
    let mut stats = godray_model::ContentCaptureStats::default();
    for id in &start_ids {
        let bytes = active
            .start
            .get(id)
            .map(|data| data.len() as u64)
            .or_else(|| active.start_reused.get(id).map(|baseline| baseline.bytes));
        if let Some(bytes) = bytes {
            stats.captured = stats.captured.saturating_add(1);
            stats.captured_bytes = stats.captured_bytes.saturating_add(bytes);
            if active.start_reused.contains_key(id) || !writes.contains(id) {
                stats.reused = stats.reused.saturating_add(1);
                stats.reused_bytes = stats.reused_bytes.saturating_add(bytes);
            }
        }
    }
    for (id, resource) in &guard.resources {
        if start_ids.contains(id) || !content::snapshot_supported(&resource.desc) {
            continue;
        }
        stats.skipped = stats.skipped.saturating_add(1);
        stats.skipped_bytes = stats
            .skipped_bytes
            .saturating_add(crate::d3d11::canonical_size(&resource.desc).unwrap_or(0));
    }
    let end_inputs: BTreeMap<u32, usize> = resources
        .iter()
        .map(|(id, inner, _)| (*id, *inner))
        .collect();
    if !active.commands.is_empty() {
        guard.records.push(md::Record::Commands {
            frame,
            commands: active.commands,
        });
        if active.command_stacks.iter().any(|stack| *stack != 0) {
            guard.records.push(md::Record::EventStacks {
                frame,
                first: 1,
                stacks: active.command_stacks,
            });
        }
    }
    let results = active
        .queries
        .finish(&device, &context, &guard.queries)
        .map_err(|message| {
            format!("Direct3D 11 capture could not read frame {frame} query results: {message}")
        })?;
    for result in results {
        guard
            .records
            .push(md::Record::QueryResult { frame, result });
    }
    guard.records.push(md::Record::Present { frame, present });
    guard.records.push(md::Record::FrameEnd(frame));
    guard
        .records
        .push(md::Record::ContentStats { frame, stats });
    let ActiveFrame {
        start: mut start_data,
        mut start_reused,
        content_skipped,
        ..
    } = active;
    let mut skip_warnings = Vec::new();
    if !content_skipped.is_empty() {
        let mut oversized = (0usize, 0u64);
        let mut budget = (0usize, 0u64);
        for id in &content_skipped {
            let Some(resource) = guard.resources.get(id) else {
                continue;
            };
            let size = crate::d3d11::canonical_size(&resource.desc).unwrap_or(0);
            if size > MAX_RESOURCE_CONTENT_BYTES {
                oversized.0 += 1;
                oversized.1 = oversized.1.saturating_add(size);
            } else {
                budget.0 += 1;
                budget.1 = budget.1.saturating_add(size);
            }
        }
        if oversized.0 > 0 {
            skip_warnings.push(format!(
                "Direct3D 11 content capture skipped {} resource(s) totaling {} bytes because each exceeds the {} MiB per-resource snapshot limit",
                oversized.0,
                oversized.1,
                MAX_RESOURCE_CONTENT_BYTES >> 20
            ));
        }
        if budget.0 > 0 {
            skip_warnings.push(format!(
                "Direct3D 11 content capture skipped {} resource(s) totaling {} bytes because they exceed the {} MiB per-frame snapshot budget",
                budget.0,
                budget.1,
                MAX_FRAME_CONTENT_BYTES >> 20
            ));
        }
    }
    for warning in skip_warnings {
        guard.records.push(md::Record::Warning(warning));
    }
    for id in start_ids {
        let resource = ObjectId::from_raw(id);
        let desc = guard.resources.get(&id).map(|entry| entry.desc.clone());
        let needs_full = desc
            .as_ref()
            .is_some_and(|desc| crate::d3d11::content_ranges(desc).is_some());
        let previous_baseline = guard.content_baselines.get(&id).cloned();
        let generation = guard.content_generations.get(&id).copied().unwrap_or(0);
        let mut had_start = false;
        let mut start_actual = false;
        let mut start_full: Option<Arc<Vec<u8>>> = None;
        let mut reused = start_reused.remove(&id);
        if let Some(data) = start_data.remove(&id) {
            had_start = true;
            let mut emitted = false;
            if let (Some(baseline), Some(desc)) = (&previous_baseline, &desc)
                && let Some(spans) = texture_content_spans(desc, &baseline.data, &data)
            {
                if spans.iter().all(|span| span.reused) {
                    push_content_reuse(
                        &mut guard.records,
                        frame,
                        ContentStage::Start,
                        resource,
                        baseline.source,
                    );
                    reused = Some(baseline.clone());
                    start_full = Some(baseline.data.clone());
                } else {
                    emit_content_parts(
                        &mut guard.records,
                        frame,
                        ContentStage::Start,
                        resource,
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
                let snapshot = needs_full.then(|| Arc::new(data.clone()));
                guard.records.push(md::Record::Content {
                    frame,
                    stage: ContentStage::Start,
                    resource,
                    data,
                });
                start_full = snapshot;
                start_actual = true;
            }
        } else if let Some(baseline) = &reused {
            had_start = true;
            push_content_reuse(
                &mut guard.records,
                frame,
                ContentStage::Start,
                resource,
                baseline.source,
            );
            start_full = Some(baseline.data.clone());
        }
        let end_data = if let (Some(inner), Some(desc)) = (end_inputs.get(&id), desc.as_ref()) {
            let data = if content::is_tile_pool(desc) {
                let md::ResourceKind::Buffer(buffer) = &desc.kind else {
                    unreachable!("tile pool is a buffer");
                };
                unsafe {
                    content::read_tile_pool(
                        &device,
                        &context,
                        *inner as *mut c_void,
                        u64::from(buffer.byte_width),
                    )
                }
            } else {
                let key = guard.keyed_mutex_key(id);
                let held = guard.keyed_mutex_acquired(id);
                unsafe {
                    content::read_contents_keyed(
                        &device,
                        &context,
                        *inner as *mut c_void,
                        desc,
                        key,
                        held,
                    )
                }
            }
            .map_err(|message| {
                format!("Direct3D 11 capture could not read resource {id} end content: {message}")
            })?;
            Some(data)
        } else {
            None
        };
        if let Some(data) = end_data {
            let bytes = u64::try_from(data.len())
                .map_err(|_| "Direct3D 11 content length does not fit in u64".to_owned())?;
            let mut emitted = false;
            let mut reuses_start = false;
            if let (Some(start_bytes), Some(desc)) = (start_full.as_ref(), &desc)
                && let Some(spans) = texture_content_spans(desc, start_bytes, &data)
            {
                if spans.iter().all(|span| span.reused) {
                    push_content_reuse(
                        &mut guard.records,
                        frame,
                        ContentStage::End,
                        resource,
                        godray_model::ContentSource::new(frame, ContentStage::Start),
                    );
                    reuses_start = true;
                } else {
                    emit_content_parts(
                        &mut guard.records,
                        frame,
                        ContentStage::End,
                        resource,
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
                        id,
                        ContentBaseline {
                            source: godray_model::ContentSource::new(frame, ContentStage::Start),
                            generation,
                            bytes: u64::try_from(start_bytes.len()).unwrap_or(u64::MAX),
                            data: start_bytes,
                        },
                    );
                } else if let Some(baseline) = reused {
                    guard.content_baselines.insert(
                        id,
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
                    let snapshot = needs_full.then(|| Arc::new(data.clone()));
                    guard.records.push(md::Record::Content {
                        frame,
                        stage: ContentStage::End,
                        resource,
                        data,
                    });
                    snapshot.unwrap_or_else(|| Arc::new(Vec::new()))
                };
                guard.content_baselines.insert(
                    id,
                    ContentBaseline {
                        source: godray_model::ContentSource::new(frame, ContentStage::End),
                        generation,
                        bytes,
                        data: baseline_data,
                    },
                );
            }
        } else if had_start && !writes.contains(&id) {
            push_content_reuse(
                &mut guard.records,
                frame,
                ContentStage::End,
                resource,
                godray_model::ContentSource::new(frame, ContentStage::Start),
            );
            if start_actual && let Some(start_bytes) = start_full {
                guard.content_baselines.insert(
                    id,
                    ContentBaseline {
                        source: godray_model::ContentSource::new(frame, ContentStage::Start),
                        generation,
                        bytes: u64::try_from(start_bytes.len()).unwrap_or(u64::MAX),
                        data: start_bytes,
                    },
                );
            } else if let Some(baseline) = reused {
                guard.content_baselines.insert(
                    id,
                    ContentBaseline {
                        source: baseline.source,
                        generation,
                        bytes: baseline.bytes,
                        data: baseline.data,
                    },
                );
            }
        } else if writes.contains(&id) {
            guard.content_baselines.remove(&id);
        }
    }
    guard.frames = frame;
    guard.frame_touched = false;
    if frame != guard.settings.last {
        return Ok(None);
    }
    let Some(path) = guard.settings.path.clone() else {
        return Err("Direct3D 11 capture finished without an output path".to_owned());
    };
    let capture_id = guard.settings.capture_id.take();
    let max_bytes = guard.settings.max_bytes;
    let all = std::mem::take(&mut guard.records);
    let (baseline, capture): (Vec<md::Record>, Vec<md::Record>) =
        all.into_iter().partition(persistent_record);
    guard.records = baseline.clone();
    let mut records = baseline;
    records.extend(capture);
    reset_capture_session(guard);
    Ok(Some(PendingWrite {
        path,
        records,
        capture_id,
        max_bytes,
    }))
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
    crate::debug::collect_d3d11(&mut records, &crate::debug::capture_search_roots(&path));
    match crate::d3d11::write_limited(&path, &records, max_bytes) {
        Ok(_) => {
            if let Some(id) = capture_id
                && let Some(control) = godray_control::global()
            {
                control.finish(id, Ok(path));
            }
        }
        Err(error) => {
            let message = format!("Direct3D 11 capture could not be written: {error}");
            failure_message(&message);
            if let Some(id) = capture_id
                && let Some(control) = godray_control::global()
            {
                control.reject(id, message);
            }
        }
    }
}

fn prepare_frame() {
    let mut guard = state();
    if guard.finished {
        return;
    }
    poll_live_trigger(&mut guard);
    guard.frame_touched = true;
    let frame = guard.frames + 1;
    if frame < guard.settings.first || frame > guard.settings.last {
        return;
    }
    if guard.active.is_none()
        && let Err(message) = begin_frame(&mut guard, frame)
    {
        drop(guard);
        abort_capture(&message);
    }
}

fn prepare_context(wrapper: &Wrapper) {
    if wrapper.device != 0 && wrapper.device != state().device_inner {
        return;
    }
    if wrapper.object_id == 0 {
        prepare_frame();
    }
}

fn append_context_command(wrapper: &Wrapper, command: md::Command) {
    let mut guard = state();
    if guard.finished {
        return;
    }
    if wrapper.device != 0 && wrapper.device != guard.device_inner {
        return;
    }
    let mut recorded = None;
    if wrapper.object_id == 0 {
        let frame = guard.frames + 1;
        if guard
            .active
            .as_ref()
            .is_some_and(|active| active.frame == frame)
        {
            if let Err(message) = touch_command_resources(&mut guard, &command) {
                drop(guard);
                abort_capture(&message);
            }
            let stack = guard.capture_stack();
            let state = &mut *guard;
            let active = state
                .active
                .as_mut()
                .expect("Direct3D 11 active frame exists");
            let event = u32::try_from(active.commands.len() + 1)
                .expect("Direct3D 11 command count fits u32");
            active.queries.track(&state.records, &command, event);
            active.commands.push(command);
            active.command_stacks.push(stack);
            recorded = Some((Some(frame), Some(event)));
        }
    } else if guard
        .deferred_contexts
        .contains_key(&(wrapper.inner as usize))
    {
        let stack = guard.capture_stack();
        if let Some(deferred) = guard.deferred_contexts.get_mut(&(wrapper.inner as usize)) {
            deferred.commands.push(command);
            deferred.command_stacks.push(stack);
        }
        recorded = Some((None, None));
    }
    if let Some((frame, event)) = recorded {
        drain_diagnostics(&mut guard, frame, event);
    }
}

unsafe fn current_buffer_index(swapchain: *mut c_void) -> u32 {
    let pointer = unsafe { raw_query_interface_iid(swapchain, &IDXGISwapChain3::IID) };
    if pointer.is_null() {
        return 0;
    }
    let swapchain3 = unsafe { IDXGISwapChain3::from_raw(pointer) };
    let index = unsafe { swapchain3.GetCurrentBackBufferIndex() };
    drop(swapchain3);
    index
}

unsafe fn ensure_swapchain_buffer(
    guard: &mut State,
    wrapper: &Wrapper,
    index: u32,
) -> Result<u32, String> {
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGISwapChain_Vtbl) };
    let mut raw = std::ptr::null_mut();
    let result =
        unsafe { (vtable.GetBuffer)(wrapper.inner, index, &ID3D11Texture2D::IID, &mut raw) };
    if result.0 < 0 || raw.is_null() {
        return Err(format!(
            "Direct3D 11 swap chain GetBuffer({index}) failed with 0x{:08x}",
            result.0
        ));
    }
    let desc = unsafe { texture_desc_of(raw)? };
    let (id, wrapped) = register_resource_locked(
        guard,
        raw,
        md::ResourceDesc {
            kind: md::ResourceKind::Texture2D(desc),
            initial: None,
        },
        Kind::Texture2D,
    );
    unsafe { raw_release(wrapped) };
    if let Some(swapchain) = guard.swapchains.get_mut(&wrapper.object_id) {
        swapchain.buffers.insert(index, id);
    }
    Ok(id)
}

unsafe extern "system" fn swapchain_get_buffer(
    this: *mut c_void,
    index: u32,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGISwapChain_Vtbl) };
    let result = unsafe { (vtable.GetBuffer)(wrapper.inner, index, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    if state().finished {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let existing = guard
        .swapchains
        .get(&wrapper.object_id)
        .and_then(|swapchain| swapchain.buffers.get(&index).copied())
        .or_else(|| {
            guard
                .resources
                .values()
                .find(|resource| resource.inner == raw as usize)
                .map(|resource| resource.id)
        });
    let wrapped = match existing {
        Some(id) => unsafe { wrap_object(raw, Kind::Texture2D, id, table_for(Kind::Texture2D)) },
        None => {
            let desc = match unsafe { texture_desc_of(raw) } {
                Ok(desc) => desc,
                Err(message) => {
                    drop(guard);
                    abort_capture(&message);
                }
            };
            let (id, wrapped) = register_resource_locked(
                &mut guard,
                raw,
                md::ResourceDesc {
                    kind: md::ResourceKind::Texture2D(desc),
                    initial: None,
                },
                Kind::Texture2D,
            );
            if let Some(swapchain) = guard.swapchains.get_mut(&wrapper.object_id) {
                swapchain.buffers.insert(index, id);
            }
            wrapped
        }
    };
    if let Some(swapchain) = guard.swapchains.get_mut(&wrapper.object_id)
        && let Some(id) = existing
    {
        swapchain.buffers.insert(index, id);
    }
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe fn release_swapchain_buffers(wrapper: &Wrapper) {
    let removed: Vec<u32> = {
        let guard = state();
        if guard.finished {
            return;
        }
        guard
            .swapchains
            .get(&wrapper.object_id)
            .map(|swapchain| swapchain.buffers.values().copied().collect())
            .unwrap_or_default()
    };
    if removed.is_empty() {
        return;
    }
    let mut guard = state();
    if guard.finished {
        return;
    }
    for id in &removed {
        guard.resources.remove(id);
    }
    guard.objects.retain(|_, id| !removed.contains(id));
    if let Some(swapchain) = guard.swapchains.get_mut(&wrapper.object_id) {
        swapchain.buffers.clear();
    }
}

unsafe fn record_swapchain_resize(wrapper: &Wrapper, desc: md::SwapchainDesc) {
    let mut guard = state();
    if guard.finished {
        return;
    }
    let Some(swapchain) = guard.swapchains.get_mut(&wrapper.object_id) else {
        return;
    };
    swapchain.desc = desc;
    swapchain.buffers.clear();
    guard.records.push(md::Record::SwapchainResized {
        id: ObjectId::from_raw(wrapper.object_id),
        swapchain: desc,
    });
}

unsafe extern "system" fn swapchain_resize_buffers(
    this: *mut c_void,
    buffer_count: u32,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    flags: u32,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    if state().finished {
        let vtable = unsafe { &**(wrapper.inner as *const *const IDXGISwapChain_Vtbl) };
        return unsafe {
            (vtable.ResizeBuffers)(wrapper.inner, buffer_count, width, height, format, flags)
        };
    }
    unsafe { release_swapchain_buffers(wrapper) };
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGISwapChain_Vtbl) };
    let result = unsafe {
        (vtable.ResizeBuffers)(wrapper.inner, buffer_count, width, height, format, flags)
    };
    if result.0 >= 0 {
        let current = state()
            .swapchains
            .get(&wrapper.object_id)
            .map(|swapchain| swapchain.desc)
            .unwrap_or(md::SwapchainDesc {
                width,
                height,
                format: format.0 as u32,
                stereo: false,
                sample_count: 1,
                sample_quality: 0,
                buffer_usage: 0,
                buffer_count,
                scaling: 0,
                swap_effect: 0,
                alpha_mode: 0,
                flags,
            });
        let mut desc = current;
        desc.width = width;
        desc.height = height;
        desc.format = format.0 as u32;
        if buffer_count != 0 {
            desc.buffer_count = buffer_count;
        }
        unsafe { record_swapchain_resize(wrapper, desc) };
    }
    result
}

unsafe extern "system" fn swapchain_resize_buffers1(
    this: *mut c_void,
    buffer_count: u32,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    flags: u32,
    creation_node_mask: *const u32,
    present_queues: *const *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    if state().finished {
        let vtable = unsafe { &**(wrapper.inner as *const *const IDXGISwapChain3_Vtbl) };
        return unsafe {
            (vtable.ResizeBuffers1)(
                wrapper.inner,
                buffer_count,
                width,
                height,
                format,
                flags,
                creation_node_mask,
                present_queues,
            )
        };
    }
    unsafe { release_swapchain_buffers(wrapper) };
    let mut unwrapped = Vec::new();
    let unwrapped_pointer = if buffer_count != 0 && !present_queues.is_null() {
        for index in 0..buffer_count as usize {
            let pointer = unsafe { *present_queues.add(index) };
            unwrapped.push(unwrap_object_pointer(pointer));
        }
        unwrapped.as_ptr()
    } else {
        present_queues
    };
    let vtable = unsafe { &**(wrapper.inner as *const *const IDXGISwapChain3_Vtbl) };
    let result = unsafe {
        (vtable.ResizeBuffers1)(
            wrapper.inner,
            buffer_count,
            width,
            height,
            format,
            flags,
            creation_node_mask,
            unwrapped_pointer,
        )
    };
    if result.0 >= 0 {
        let current = state()
            .swapchains
            .get(&wrapper.object_id)
            .map(|swapchain| swapchain.desc)
            .unwrap_or(md::SwapchainDesc {
                width,
                height,
                format: format.0 as u32,
                stereo: false,
                sample_count: 1,
                sample_quality: 0,
                buffer_usage: 0,
                buffer_count,
                scaling: 0,
                swap_effect: 0,
                alpha_mode: 0,
                flags,
            });
        let mut desc = current;
        desc.width = width;
        desc.height = height;
        desc.format = format.0 as u32;
        if buffer_count != 0 {
            desc.buffer_count = buffer_count;
        }
        unsafe { record_swapchain_resize(wrapper, desc) };
    }
    result
}

unsafe extern "system" fn swapchain_present(
    this: *mut c_void,
    sync_interval: u32,
    flags: windows::Win32::Graphics::Dxgi::DXGI_PRESENT,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    unsafe {
        perform_present(wrapper, sync_interval, flags.0, || {
            let vtable = &**(wrapper.inner as *const *const IDXGISwapChain_Vtbl);
            (vtable.Present)(wrapper.inner, sync_interval, flags)
        })
    }
}

unsafe extern "system" fn swapchain_present1(
    this: *mut c_void,
    sync_interval: u32,
    flags: windows::Win32::Graphics::Dxgi::DXGI_PRESENT,
    parameters: *const windows::Win32::Graphics::Dxgi::DXGI_PRESENT_PARAMETERS,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    unsafe {
        perform_present(wrapper, sync_interval, flags.0, || {
            let vtable = &**(wrapper.inner as *const *const IDXGISwapChain1_Vtbl);
            (vtable.Present1)(wrapper.inner, sync_interval, flags, parameters)
        })
    }
}

unsafe fn perform_present(
    wrapper: &Wrapper,
    sync_interval: u32,
    flags: u32,
    original: impl FnOnce() -> HRESULT,
) -> HRESULT {
    if state().finished {
        return original();
    }
    let mut pending = None;
    let mut captured_frame = None;
    {
        let mut guard = state();
        if guard.finished {
            drop(guard);
            return original();
        }
        poll_live_trigger(&mut guard);
        let frame = guard.frames + 1;
        if frame >= guard.settings.first && frame <= guard.settings.last {
            if guard.active.is_none()
                && let Err(message) = begin_frame(&mut guard, frame)
            {
                drop(guard);
                abort_capture(&message);
            }
            let index = unsafe { current_buffer_index(wrapper.inner) };
            let existing = guard
                .swapchains
                .get(&wrapper.object_id)
                .and_then(|swapchain| swapchain.buffers.get(&index).copied());
            let image = match existing {
                Some(id) => id,
                None => match unsafe { ensure_swapchain_buffer(&mut guard, wrapper, index) } {
                    Ok(id) => id,
                    Err(message) => {
                        drop(guard);
                        abort_capture(&message);
                    }
                },
            };
            let present = md::Present {
                swapchain: ObjectId::from_raw(wrapper.object_id),
                image_index: index,
                image: ObjectId::from_raw(image),
                sync_interval,
                flags,
            };
            pending = match finish_frame(&mut guard, present) {
                Ok(pending) => pending,
                Err(message) => {
                    drop(guard);
                    abort_capture(&message);
                }
            };
            captured_frame = Some(frame);
        } else {
            guard.frames = frame;
        }
        guard.frame_touched = false;
    }
    let result = original();
    if result.0 < 0 {
        if let Some(pending) = pending.as_mut() {
            let mut guard = state();
            if let Some(record) = present_failure_record(&mut guard, result, captured_frame) {
                drop(guard);
                pending.records.push(record);
            }
        } else {
            record_present_failure(result);
        }
    }
    publish_capture(pending);
    result
}

const UNSUPPORTED_MISC_FLAGS: u32 = 524288;
const POOL_BUFFER_KIND: u8 = 1;
const POOL_TEXTURE_KIND: u8 = 2;

fn note_pool_kind(guard: &mut State, operation: &md::TileOperation) {
    let md::TileOperation::Update(update) = operation else {
        return;
    };
    let Some(tile_pool) = update.tile_pool else {
        return;
    };
    let Some(resource) = guard.resources.get(&update.resource.raw()) else {
        return;
    };
    let kind = match &resource.desc.kind {
        md::ResourceKind::Buffer(_) => POOL_BUFFER_KIND,
        md::ResourceKind::Texture1D(_)
        | md::ResourceKind::Texture2D(_)
        | md::ResourceKind::Texture3D(_) => POOL_TEXTURE_KIND,
    };
    *guard.pool_kinds.entry(tile_pool.raw()).or_default() |= kind;
}

unsafe fn buffer_initial_data(
    desc: &md::BufferDesc,
    initial: *const D3D11_SUBRESOURCE_DATA,
) -> Option<Vec<u8>> {
    if initial.is_null() || desc.byte_width == 0 {
        return None;
    }
    let pointer = unsafe { (*initial).pSysMem };
    if pointer.is_null() {
        return None;
    }
    Some(
        unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), desc.byte_width as usize) }
            .to_vec(),
    )
}

unsafe fn texture_initial_data(
    kind: &md::ResourceKind,
    initial: *const D3D11_SUBRESOURCE_DATA,
) -> Result<Option<Vec<u8>>, String> {
    if initial.is_null() {
        return Ok(None);
    }
    if let Some(layout) = planar_layout(kind)? {
        let total = usize::try_from(layout.total_bytes)
            .map_err(|_| "Direct3D 11 planar initial content does not fit this host".to_owned())?;
        let mut data = vec![0u8; total];
        for layer in 0..layout.layers {
            let source = unsafe { &*initial.add(layer as usize) };
            if source.pSysMem.is_null() {
                return Err(format!(
                    "Direct3D 11 planar texture initial data for layer {layer} has a null pointer"
                ));
            }
            let pitch = source.SysMemPitch;
            let minimum = layout
                .planes
                .iter()
                .map(|plane| plane.row_bytes)
                .max()
                .unwrap_or(0);
            if pitch < minimum {
                return Err(format!(
                    "Direct3D 11 planar texture initial data for layer {layer} has row pitch {pitch}, expected at least {minimum}"
                ));
            }
            for slice in layout.layer_slices(layer) {
                let row_bytes = slice.row_bytes as usize;
                let base_rows = layout.native_row_base(slice)? as usize;
                let target = usize::try_from(slice.offset)
                    .map_err(|_| "Direct3D 11 planar initial offset overflow".to_owned())?;
                for row in 0..slice.rows as usize {
                    let source_row = unsafe {
                        source
                            .pSysMem
                            .cast::<u8>()
                            .add((base_rows + row) * pitch as usize)
                    };
                    let destination = target + row * row_bytes;
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            source_row,
                            data.as_mut_ptr().add(destination),
                            row_bytes,
                        );
                    }
                }
            }
        }
        return Ok(Some(data));
    }
    let layouts = resource_layout(kind)?;
    let total = layouts
        .last()
        .map_or(0usize, |slice| (slice.offset + slice.len) as usize);
    let mut data = vec![0u8; total];
    for (index, slice) in layouts.iter().enumerate() {
        let source = unsafe { &*initial.add(index) };
        if source.pSysMem.is_null() {
            return Err(format!(
                "Direct3D 11 texture initial data for subresource {index} has a null pointer"
            ));
        }
        for layer in 0..slice.depth as usize {
            for row in 0..slice.rows as usize {
                let source_row = unsafe {
                    source.pSysMem.cast::<u8>().add(
                        layer * source.SysMemSlicePitch as usize
                            + row * source.SysMemPitch as usize,
                    )
                };
                let destination = slice.offset as usize
                    + (layer * slice.rows as usize + row) * slice.row_bytes as usize;
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        source_row,
                        data.as_mut_ptr().add(destination),
                        slice.row_bytes as usize,
                    );
                }
            }
        }
    }
    Ok(Some(data))
}

fn validate_texture_layout(kind: &md::ResourceKind) -> Result<(), String> {
    let layout = match kind {
        md::ResourceKind::Texture2D(texture) => texture.layout,
        md::ResourceKind::Texture3D(texture) => texture.layout,
        md::ResourceKind::Buffer(_) | md::ResourceKind::Texture1D(_) => return Ok(()),
    };
    if layout != md::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE {
        return Ok(());
    }
    let slices = resource_layout(kind)?;
    for slice in &slices {
        crate::standard_swizzle::resource_layout_11(kind, slice.subresource)?
            .ok_or_else(|| "Direct3D 11 texture is not using standard swizzle".to_owned())?;
    }
    Ok(())
}

fn validate_texture_format(kind: &md::ResourceKind) -> Result<(), String> {
    let format = match kind {
        md::ResourceKind::Buffer(_) => return Ok(()),
        md::ResourceKind::Texture1D(texture) => texture.format,
        md::ResourceKind::Texture2D(texture) => texture.format,
        md::ResourceKind::Texture3D(texture) => texture.format,
    };
    let Some(pixel) = godray_image::PixelFormat::from_dxgi_code(format) else {
        return Err(format!(
            "Direct3D 11 texture format 0x{format:x} has no pixel layout"
        ));
    };
    if pixel.is_multiplanar() {
        match kind {
            md::ResourceKind::Texture2D(_) => {
                planar_layout(kind)?;
                return Ok(());
            }
            _ => {
                return Err(format!(
                    "Direct3D 11 multiplanar format {pixel} is only captured for texture2d"
                ));
            }
        }
    }
    Ok(())
}

unsafe extern "system" fn device_create_buffer(
    this: *mut c_void,
    desc: *const D3D11_BUFFER_DESC,
    initial: *const D3D11_SUBRESOURCE_DATA,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    if state().finished {
        return unsafe { (vtable.CreateBuffer)(wrapper.inner, desc, initial, output) };
    }
    let result = unsafe { (vtable.CreateBuffer)(wrapper.inner, desc, initial, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() {
        return result;
    }
    let model = unsafe { buffer_desc_of(raw) };
    if model.misc_flags & UNSUPPORTED_MISC_FLAGS != 0 {
        abort_capture(&format!(
            "Direct3D 11 buffer misc flags 0x{:x} are not supported yet",
            model.misc_flags
        ));
    }
    let initial = unsafe { buffer_initial_data(&model, initial) };
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let (_, wrapped) = register_resource_locked(
        &mut guard,
        raw,
        md::ResourceDesc {
            kind: md::ResourceKind::Buffer(model),
            initial,
        },
        Kind::Buffer,
    );
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_texture2d(
    this: *mut c_void,
    desc: *const D3D11_TEXTURE2D_DESC,
    initial: *const D3D11_SUBRESOURCE_DATA,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    if state().finished {
        return unsafe { (vtable.CreateTexture2D)(wrapper.inner, desc, initial, output) };
    }
    let original_desc = if desc.is_null() {
        None
    } else {
        Some(unsafe { *desc })
    };
    let mut adjusted = original_desc.unwrap_or_default();
    let changed = !desc.is_null() && msaa::adjust_creation_desc(&mut adjusted);
    let call_desc = if changed { &adjusted } else { desc };
    let result = unsafe { (vtable.CreateTexture2D)(wrapper.inner, call_desc, initial, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let model = match original_desc {
        Some(desc) => translate::texture2d_desc_from_windows(&desc),
        None => unsafe { texture_desc_of(raw) }.unwrap_or_else(|message| abort_capture(&message)),
    };
    if model.misc_flags & UNSUPPORTED_MISC_FLAGS != 0 {
        abort_capture(&format!(
            "Direct3D 11 texture misc flags 0x{:x} are not supported yet",
            model.misc_flags
        ));
    }
    let kind = md::ResourceKind::Texture2D(model);
    if let Err(message) = validate_texture_format(&kind) {
        abort_capture(&message);
    }
    let initial = if model.sample_count > 1 {
        None
    } else {
        match unsafe { texture_initial_data(&kind, initial) } {
            Ok(initial) => initial,
            Err(message) => abort_capture(&message),
        }
    };
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let (_, wrapped) = register_resource_locked(
        &mut guard,
        raw,
        md::ResourceDesc { kind, initial },
        Kind::Texture2D,
    );
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_texture1d(
    this: *mut c_void,
    desc: *const D3D11_TEXTURE1D_DESC,
    initial: *const D3D11_SUBRESOURCE_DATA,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    if state().finished {
        return unsafe { (vtable.CreateTexture1D)(wrapper.inner, desc, initial, output) };
    }
    let result = unsafe { (vtable.CreateTexture1D)(wrapper.inner, desc, initial, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let model = unsafe {
        let texture_ptr = raw_query_interface_iid(raw, &ID3D11Texture1D::IID);
        if texture_ptr.is_null() {
            abort_capture("Direct3D 11 CreateTexture1D returned a non-texture object");
        }
        let mut raw_desc = D3D11_TEXTURE1D_DESC::default();
        let vtable = &**(texture_ptr as *const *const ID3D11Texture1D_Vtbl);
        (vtable.GetDesc)(texture_ptr, &mut raw_desc);
        raw_release(texture_ptr);
        translate::texture1d_desc_from_windows(&raw_desc)
    };
    if model.misc_flags & UNSUPPORTED_MISC_FLAGS != 0 {
        abort_capture(&format!(
            "Direct3D 11 texture misc flags 0x{:x} are not supported yet",
            model.misc_flags
        ));
    }
    let kind = md::ResourceKind::Texture1D(model);
    if let Err(message) = validate_texture_format(&kind) {
        abort_capture(&message);
    }
    let initial = match unsafe { texture_initial_data(&kind, initial) } {
        Ok(initial) => initial,
        Err(message) => abort_capture(&message),
    };
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let (_, wrapped) = register_resource_locked(
        &mut guard,
        raw,
        md::ResourceDesc { kind, initial },
        Kind::Texture1D,
    );
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_texture3d(
    this: *mut c_void,
    desc: *const D3D11_TEXTURE3D_DESC,
    initial: *const D3D11_SUBRESOURCE_DATA,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    if state().finished {
        return unsafe { (vtable.CreateTexture3D)(wrapper.inner, desc, initial, output) };
    }
    let result = unsafe { (vtable.CreateTexture3D)(wrapper.inner, desc, initial, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let model = unsafe {
        let texture_ptr = raw_query_interface_iid(raw, &ID3D11Texture3D::IID);
        if texture_ptr.is_null() {
            abort_capture("Direct3D 11 CreateTexture3D returned a non-texture object");
        }
        let mut raw_desc = D3D11_TEXTURE3D_DESC::default();
        let vtable = &**(texture_ptr as *const *const ID3D11Texture3D_Vtbl);
        (vtable.GetDesc)(texture_ptr, &mut raw_desc);
        raw_release(texture_ptr);
        translate::texture3d_desc_from_windows(&raw_desc)
    };
    if model.misc_flags & UNSUPPORTED_MISC_FLAGS != 0 {
        abort_capture(&format!(
            "Direct3D 11 texture misc flags 0x{:x} are not supported yet",
            model.misc_flags
        ));
    }
    let kind = md::ResourceKind::Texture3D(model);
    if let Err(message) = validate_texture_format(&kind) {
        abort_capture(&message);
    }
    let initial = match unsafe { texture_initial_data(&kind, initial) } {
        Ok(initial) => initial,
        Err(message) => abort_capture(&message),
    };
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let (_, wrapped) = register_resource_locked(
        &mut guard,
        raw,
        md::ResourceDesc { kind, initial },
        Kind::Texture3D,
    );
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_render_target_view(
    this: *mut c_void,
    resource: *mut c_void,
    desc: *const D3D11_RENDER_TARGET_VIEW_DESC,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (resource_inner, resource_id) = match resolve_object(resource, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let override_desc = if desc.is_null() {
        let guard = state();
        guard
            .resources
            .get(&resource_id)
            .and_then(|entry| match &entry.desc.kind {
                md::ResourceKind::Texture2D(texture) => msaa::rtv_desc_for_null(texture),
                _ => None,
            })
    } else {
        None
    };
    let call_desc = if let Some(override_desc) = &override_desc {
        override_desc as *const _
    } else {
        desc
    };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe {
        (vtable.CreateRenderTargetView)(
            wrapper.inner,
            resource_inner as *mut c_void,
            call_desc,
            output,
        )
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let raw_desc = unsafe { render_target_view_desc(raw) };
    let view = match translate::render_target_view_from_windows(
        ObjectId::from_raw(resource_id),
        &raw_desc,
    ) {
        Ok(view) => view,
        Err(message) => abort_capture(&message),
    };
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::RenderTargetView, |id| md::Record::View {
            id,
            view,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_depth_stencil_view(
    this: *mut c_void,
    resource: *mut c_void,
    desc: *const D3D11_DEPTH_STENCIL_VIEW_DESC,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (resource_inner, resource_id) = match resolve_object(resource, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let override_desc = if desc.is_null() {
        let guard = state();
        guard
            .resources
            .get(&resource_id)
            .and_then(|entry| match &entry.desc.kind {
                md::ResourceKind::Texture2D(texture) => msaa::dsv_desc_for_null(texture),
                _ => None,
            })
    } else {
        None
    };
    let call_desc = if let Some(override_desc) = &override_desc {
        override_desc as *const _
    } else {
        desc
    };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe {
        (vtable.CreateDepthStencilView)(
            wrapper.inner,
            resource_inner as *mut c_void,
            call_desc,
            output,
        )
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let raw_desc = unsafe { depth_stencil_view_desc(raw) };
    let view = match translate::depth_stencil_view_from_windows(
        ObjectId::from_raw(resource_id),
        &raw_desc,
    ) {
        Ok(view) => view,
        Err(message) => abort_capture(&message),
    };
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::DepthStencilView, |id| md::Record::View {
            id,
            view,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_shader_resource_view(
    this: *mut c_void,
    resource: *mut c_void,
    desc: *const D3D11_SHADER_RESOURCE_VIEW_DESC,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (resource_inner, resource_id) = match resolve_object(resource, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let missing_bind_flag = {
        let guard = state();
        guard.resources.get(&resource_id).is_some_and(|entry| {
            matches!(&entry.desc.kind, md::ResourceKind::Texture2D(texture)
                if texture.sample_count > 1 && texture.bind_flags & 8 == 0)
        })
    };
    if missing_bind_flag {
        return HRESULT(0x80070057u32 as i32);
    }
    let override_desc = if desc.is_null() {
        let guard = state();
        guard
            .resources
            .get(&resource_id)
            .and_then(|entry| match &entry.desc.kind {
                md::ResourceKind::Texture2D(texture) => msaa::srv_desc_for_null(texture),
                _ => None,
            })
    } else {
        None
    };
    let call_desc = if let Some(override_desc) = &override_desc {
        override_desc as *const _
    } else {
        desc
    };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe {
        (vtable.CreateShaderResourceView)(
            wrapper.inner,
            resource_inner as *mut c_void,
            call_desc,
            output,
        )
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let raw_desc = unsafe { shader_resource_view_desc(raw) };
    let view = match translate::shader_resource_view_from_windows(
        ObjectId::from_raw(resource_id),
        &raw_desc,
    ) {
        Ok(view) => view,
        Err(message) => abort_capture(&message),
    };
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::ShaderResourceView, |id| md::Record::View {
            id,
            view,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_unordered_access_view(
    this: *mut c_void,
    resource: *mut c_void,
    desc: *const D3D11_UNORDERED_ACCESS_VIEW_DESC,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (resource_inner, resource_id) = match resolve_object(resource, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe {
        (vtable.CreateUnorderedAccessView)(
            wrapper.inner,
            resource_inner as *mut c_void,
            desc,
            output,
        )
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let raw_desc = unsafe { unordered_access_view_desc(raw) };
    let view = match translate::unordered_access_view_from_windows(
        ObjectId::from_raw(resource_id),
        &raw_desc,
    ) {
        Ok(view) => view,
        Err(message) => abort_capture(&message),
    };
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::UnorderedAccessView, |id| md::Record::View {
            id,
            view,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe fn copy_bytecode(pointer: *const c_void, length: usize) -> Vec<u8> {
    if pointer.is_null() || length == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), length) }.to_vec()
    }
}

unsafe fn resolve_linkage(
    linkage: *mut c_void,
) -> Result<(Option<*mut c_void>, Option<ObjectId>), String> {
    if linkage.is_null() {
        return Ok((None, None));
    }
    let (inner, id) = resolve_object(linkage, "class linkage")?;
    Ok((Some(inner as *mut c_void), Some(ObjectId::from_raw(id))))
}

fn user_defined_annotation_table() -> Vec<usize> {
    let slots = std::mem::size_of::<ID3DUserDefinedAnnotation_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    table[std::mem::offset_of!(ID3DUserDefinedAnnotation_Vtbl, BeginEvent) / 8] =
        annotation_begin_event as *const () as usize;
    table[std::mem::offset_of!(ID3DUserDefinedAnnotation_Vtbl, EndEvent) / 8] =
        annotation_end_event as *const () as usize;
    table[std::mem::offset_of!(ID3DUserDefinedAnnotation_Vtbl, SetMarker) / 8] =
        annotation_set_marker as *const () as usize;
    table[std::mem::offset_of!(ID3DUserDefinedAnnotation_Vtbl, GetStatus) / 8] =
        annotation_get_status as *const () as usize;
    set_common(&mut table);
    table
}

fn annotation_owner(wrapper: &Wrapper) -> Option<&'static Wrapper> {
    if wrapper.owner == 0 {
        None
    } else {
        Some(unsafe { wrapper_from(wrapper.owner as *mut c_void) })
    }
}

unsafe extern "system" fn annotation_begin_event(this: *mut c_void, name: PCWSTR) -> i32 {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3DUserDefinedAnnotation_Vtbl) };
    if state().finished {
        return unsafe { (vtable.BeginEvent)(wrapper.inner, name) };
    }
    let owner = annotation_owner(wrapper);
    if let Some(owner) = owner {
        prepare_context(owner);
    }
    let result = unsafe { (vtable.BeginEvent)(wrapper.inner, name) };
    if let Some(owner) = owner {
        let label = wide_string(name);
        append_context_command(owner, md::Command::BeginEvent { label, data: 0 });
    }
    result
}

unsafe extern "system" fn annotation_end_event(this: *mut c_void) -> i32 {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3DUserDefinedAnnotation_Vtbl) };
    if state().finished {
        return unsafe { (vtable.EndEvent)(wrapper.inner) };
    }
    let owner = annotation_owner(wrapper);
    if let Some(owner) = owner {
        prepare_context(owner);
    }
    let result = unsafe { (vtable.EndEvent)(wrapper.inner) };
    if let Some(owner) = owner {
        append_context_command(owner, md::Command::EndEvent);
    }
    result
}

unsafe extern "system" fn annotation_set_marker(this: *mut c_void, name: PCWSTR) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3DUserDefinedAnnotation_Vtbl) };
    if state().finished {
        unsafe { (vtable.SetMarker)(wrapper.inner, name) };
        return;
    }
    let owner = annotation_owner(wrapper);
    if let Some(owner) = owner {
        prepare_context(owner);
    }
    unsafe { (vtable.SetMarker)(wrapper.inner, name) };
    if let Some(owner) = owner {
        let label = wide_string(name);
        append_context_command(owner, md::Command::SetMarker { label, data: 0 });
    }
}

unsafe extern "system" fn annotation_get_status(this: *mut c_void) -> BOOL {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3DUserDefinedAnnotation_Vtbl) };
    unsafe { (vtable.GetStatus)(wrapper.inner) }
}

fn class_linkage_table() -> Vec<usize> {
    let slots = std::mem::size_of::<ID3D11ClassLinkage_Vtbl>() / 8;
    let mut table = (0..slots).map(forwarder).collect::<Vec<_>>();
    table[std::mem::offset_of!(ID3D11ClassLinkage_Vtbl, GetClassInstance) / 8] =
        class_linkage_get_class_instance as *const () as usize;
    table[std::mem::offset_of!(ID3D11ClassLinkage_Vtbl, CreateClassInstance) / 8] =
        class_linkage_create_class_instance as *const () as usize;
    set_common(&mut table);
    table
}

unsafe extern "system" fn device_create_class_linkage(
    this: *mut c_void,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    if state().finished {
        return unsafe { (vtable.CreateClassLinkage)(wrapper.inner, output) };
    }
    let result = unsafe { (vtable.CreateClassLinkage)(wrapper.inner, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::ClassLinkage, |id| md::Record::ClassLinkage {
            id,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn class_linkage_get_class_instance(
    this: *mut c_void,
    name: PCSTR,
    index: u32,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11ClassLinkage_Vtbl) };
    if state().finished {
        return unsafe { (vtable.GetClassInstance)(wrapper.inner, name, index, output) };
    }
    let result = unsafe { (vtable.GetClassInstance)(wrapper.inner, name, index, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let linkage = ObjectId::from_raw(wrapper.object_id);
    let desc = md::ClassInstanceDesc::Named {
        name: translate::read_cstr(name),
        index,
    };
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::ClassInstance, |id| md::Record::ClassInstance {
            id,
            linkage,
            desc,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn class_linkage_create_class_instance(
    this: *mut c_void,
    name: PCSTR,
    constant_buffer_offset: u32,
    constant_vector_offset: u32,
    texture_offset: u32,
    sampler_offset: u32,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11ClassLinkage_Vtbl) };
    if state().finished {
        return unsafe {
            (vtable.CreateClassInstance)(
                wrapper.inner,
                name,
                constant_buffer_offset,
                constant_vector_offset,
                texture_offset,
                sampler_offset,
                output,
            )
        };
    }
    let result = unsafe {
        (vtable.CreateClassInstance)(
            wrapper.inner,
            name,
            constant_buffer_offset,
            constant_vector_offset,
            texture_offset,
            sampler_offset,
            output,
        )
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let linkage = ObjectId::from_raw(wrapper.object_id);
    let desc = md::ClassInstanceDesc::Created {
        name: translate::read_cstr(name),
        constant_buffer_offset,
        constant_vector_offset,
        texture_offset,
        sampler_offset,
    };
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::ClassInstance, |id| md::Record::ClassInstance {
            id,
            linkage,
            desc,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_vertex_shader(
    this: *mut c_void,
    bytecode: *const c_void,
    length: usize,
    linkage: *mut c_void,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    if state().finished {
        return unsafe {
            (vtable.CreateVertexShader)(
                wrapper.inner,
                bytecode,
                length,
                unwrap_object_pointer(linkage),
                output,
            )
        };
    }
    let (linkage_inner, class_linkage) = match unsafe { resolve_linkage(linkage) } {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let result = unsafe {
        (vtable.CreateVertexShader)(
            wrapper.inner,
            bytecode,
            length,
            linkage_inner.unwrap_or(std::ptr::null_mut()),
            output,
        )
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let shader = md::Shader {
        stage: md::ShaderStage::Vertex,
        bytecode: unsafe { copy_bytecode(bytecode, length) },
        stream_output: None,
        class_linkage,
    };
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::VertexShader, |id| md::Record::Shader {
            id,
            shader,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_pixel_shader(
    this: *mut c_void,
    bytecode: *const c_void,
    length: usize,
    linkage: *mut c_void,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    if state().finished {
        return unsafe {
            (vtable.CreatePixelShader)(
                wrapper.inner,
                bytecode,
                length,
                unwrap_object_pointer(linkage),
                output,
            )
        };
    }
    let (linkage_inner, class_linkage) = match unsafe { resolve_linkage(linkage) } {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let result = unsafe {
        (vtable.CreatePixelShader)(
            wrapper.inner,
            bytecode,
            length,
            linkage_inner.unwrap_or(std::ptr::null_mut()),
            output,
        )
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let shader = md::Shader {
        stage: md::ShaderStage::Pixel,
        bytecode: unsafe { copy_bytecode(bytecode, length) },
        stream_output: None,
        class_linkage,
    };
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::PixelShader, |id| md::Record::Shader {
            id,
            shader,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_compute_shader(
    this: *mut c_void,
    bytecode: *const c_void,
    length: usize,
    linkage: *mut c_void,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    if state().finished {
        return unsafe {
            (vtable.CreateComputeShader)(
                wrapper.inner,
                bytecode,
                length,
                unwrap_object_pointer(linkage),
                output,
            )
        };
    }
    let (linkage_inner, class_linkage) = match unsafe { resolve_linkage(linkage) } {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let result = unsafe {
        (vtable.CreateComputeShader)(
            wrapper.inner,
            bytecode,
            length,
            linkage_inner.unwrap_or(std::ptr::null_mut()),
            output,
        )
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let shader = md::Shader {
        stage: md::ShaderStage::Compute,
        bytecode: unsafe { copy_bytecode(bytecode, length) },
        stream_output: None,
        class_linkage,
    };
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::ComputeShader, |id| md::Record::Shader {
            id,
            shader,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe fn create_simple_shader(
    this: *mut c_void,
    bytecode: *const c_void,
    length: usize,
    linkage: *mut c_void,
    output: *mut *mut c_void,
    stage: md::ShaderStage,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let call = match stage {
        md::ShaderStage::Geometry => vtable.CreateGeometryShader,
        md::ShaderStage::Hull => vtable.CreateHullShader,
        md::ShaderStage::Domain => vtable.CreateDomainShader,
        _ => abort_capture("Direct3D 11 simple shader creation expects a pipeline stage"),
    };
    if state().finished {
        return unsafe {
            call(
                wrapper.inner,
                bytecode,
                length,
                unwrap_object_pointer(linkage),
                output,
            )
        };
    }
    let (linkage_inner, class_linkage) = match unsafe { resolve_linkage(linkage) } {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let result = unsafe {
        call(
            wrapper.inner,
            bytecode,
            length,
            linkage_inner.unwrap_or(std::ptr::null_mut()),
            output,
        )
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let shader = md::Shader {
        stage,
        bytecode: unsafe { copy_bytecode(bytecode, length) },
        stream_output: None,
        class_linkage,
    };
    let kind = match stage {
        md::ShaderStage::Geometry => Kind::GeometryShader,
        md::ShaderStage::Hull => Kind::HullShader,
        md::ShaderStage::Domain => Kind::DomainShader,
        _ => abort_capture("Direct3D 11 simple shader creation expects a pipeline stage"),
    };
    let wrapped =
        unsafe { wrap_recorded_object(raw, kind, |id| md::Record::Shader { id, shader }) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_geometry_shader(
    this: *mut c_void,
    bytecode: *const c_void,
    length: usize,
    linkage: *mut c_void,
    output: *mut *mut c_void,
) -> HRESULT {
    unsafe {
        create_simple_shader(
            this,
            bytecode,
            length,
            linkage,
            output,
            md::ShaderStage::Geometry,
        )
    }
}

unsafe extern "system" fn device_create_hull_shader(
    this: *mut c_void,
    bytecode: *const c_void,
    length: usize,
    linkage: *mut c_void,
    output: *mut *mut c_void,
) -> HRESULT {
    unsafe {
        create_simple_shader(
            this,
            bytecode,
            length,
            linkage,
            output,
            md::ShaderStage::Hull,
        )
    }
}

unsafe extern "system" fn device_create_domain_shader(
    this: *mut c_void,
    bytecode: *const c_void,
    length: usize,
    linkage: *mut c_void,
    output: *mut *mut c_void,
) -> HRESULT {
    unsafe {
        create_simple_shader(
            this,
            bytecode,
            length,
            linkage,
            output,
            md::ShaderStage::Domain,
        )
    }
}

unsafe extern "system" fn device_create_geometry_shader_with_stream_output(
    this: *mut c_void,
    bytecode: *const c_void,
    length: usize,
    elements: *const D3D11_SO_DECLARATION_ENTRY,
    element_count: u32,
    strides: *const u32,
    stride_count: u32,
    rasterized_stream: u32,
    linkage: *mut c_void,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    if state().finished {
        return unsafe {
            (vtable.CreateGeometryShaderWithStreamOutput)(
                wrapper.inner,
                bytecode,
                length,
                elements,
                element_count,
                strides,
                stride_count,
                rasterized_stream,
                unwrap_object_pointer(linkage),
                output,
            )
        };
    }
    let (linkage_inner, class_linkage) = match unsafe { resolve_linkage(linkage) } {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let result = unsafe {
        (vtable.CreateGeometryShaderWithStreamOutput)(
            wrapper.inner,
            bytecode,
            length,
            elements,
            element_count,
            strides,
            stride_count,
            rasterized_stream,
            linkage_inner.unwrap_or(std::ptr::null_mut()),
            output,
        )
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let stream_output = translate::stream_output_from_windows(
        elements,
        element_count,
        strides,
        stride_count,
        rasterized_stream,
    );
    let shader = md::Shader {
        stage: md::ShaderStage::Geometry,
        bytecode: unsafe { copy_bytecode(bytecode, length) },
        stream_output: Some(stream_output),
        class_linkage,
    };
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::GeometryShader, |id| md::Record::Shader {
            id,
            shader,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_input_layout(
    this: *mut c_void,
    elements: *const D3D11_INPUT_ELEMENT_DESC,
    count: u32,
    bytecode: *const c_void,
    bytecode_length: usize,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    if state().finished {
        return unsafe {
            (vtable.CreateInputLayout)(
                wrapper.inner,
                elements,
                count,
                bytecode,
                bytecode_length,
                output,
            )
        };
    }
    let result = unsafe {
        (vtable.CreateInputLayout)(
            wrapper.inner,
            elements,
            count,
            bytecode,
            bytecode_length,
            output,
        )
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let layout = translate::input_layout_from_windows(elements, count, bytecode, bytecode_length);
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::InputLayout, |id| md::Record::InputLayout {
            id,
            layout,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_blend_state(
    this: *mut c_void,
    desc: *const D3D11_BLEND_DESC,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    if state().finished {
        return unsafe { (vtable.CreateBlendState)(wrapper.inner, desc, output) };
    }
    let result = unsafe { (vtable.CreateBlendState)(wrapper.inner, desc, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let raw_desc = unsafe {
        let state_vtable = &**(raw as *const *const ID3D11BlendState_Vtbl);
        let mut raw_desc = D3D11_BLEND_DESC::default();
        (state_vtable.GetDesc)(raw, &mut raw_desc);
        raw_desc
    };
    let state = md::StateObject::Blend(Box::new(translate::blend_from_windows(&raw_desc)));
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::BlendState, |id| md::Record::State { id, state })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_depth_stencil_state(
    this: *mut c_void,
    desc: *const D3D11_DEPTH_STENCIL_DESC,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    if state().finished {
        return unsafe { (vtable.CreateDepthStencilState)(wrapper.inner, desc, output) };
    }
    let result = unsafe { (vtable.CreateDepthStencilState)(wrapper.inner, desc, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let raw_desc = unsafe {
        let state_vtable = &**(raw as *const *const ID3D11DepthStencilState_Vtbl);
        let mut raw_desc = D3D11_DEPTH_STENCIL_DESC::default();
        (state_vtable.GetDesc)(raw, &mut raw_desc);
        raw_desc
    };
    let state =
        md::StateObject::DepthStencil(translate::depth_stencil_state_from_windows(&raw_desc));
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::DepthStencilState, |id| md::Record::State {
            id,
            state,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_rasterizer_state(
    this: *mut c_void,
    desc: *const D3D11_RASTERIZER_DESC,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    if state().finished {
        return unsafe { (vtable.CreateRasterizerState)(wrapper.inner, desc, output) };
    }
    let result = unsafe { (vtable.CreateRasterizerState)(wrapper.inner, desc, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let raw_desc = unsafe {
        let state_vtable = &**(raw as *const *const ID3D11RasterizerState_Vtbl);
        let mut raw_desc = D3D11_RASTERIZER_DESC::default();
        (state_vtable.GetDesc)(raw, &mut raw_desc);
        raw_desc
    };
    let state = md::StateObject::Rasterizer(translate::rasterizer_from_windows(&raw_desc));
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::RasterizerState, |id| md::Record::State {
            id,
            state,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_sampler_state(
    this: *mut c_void,
    desc: *const D3D11_SAMPLER_DESC,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    if state().finished {
        return unsafe { (vtable.CreateSamplerState)(wrapper.inner, desc, output) };
    }
    let result = unsafe { (vtable.CreateSamplerState)(wrapper.inner, desc, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let raw_desc = unsafe {
        let state_vtable = &**(raw as *const *const ID3D11SamplerState_Vtbl);
        let mut raw_desc = D3D11_SAMPLER_DESC::default();
        (state_vtable.GetDesc)(raw, &mut raw_desc);
        raw_desc
    };
    let state = md::StateObject::Sampler(translate::sampler_from_windows(&raw_desc));
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::SamplerState, |id| md::Record::State {
            id,
            state,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_blend_state1(
    this: *mut c_void,
    desc: *const D3D11_BLEND_DESC1,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device1_Vtbl) };
    if state().finished {
        return unsafe { (vtable.CreateBlendState1)(wrapper.inner, desc, output) };
    }
    let result = unsafe { (vtable.CreateBlendState1)(wrapper.inner, desc, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let raw_desc = unsafe {
        let state_vtable = &**(raw as *const *const ID3D11BlendState1_Vtbl);
        let mut raw_desc = D3D11_BLEND_DESC1::default();
        (state_vtable.GetDesc1)(raw, &mut raw_desc);
        raw_desc
    };
    let state = md::StateObject::Blend(Box::new(translate::blend1_from_windows(&raw_desc)));
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::BlendState, |id| md::Record::State { id, state })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_rasterizer_state1(
    this: *mut c_void,
    desc: *const D3D11_RASTERIZER_DESC1,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device1_Vtbl) };
    if state().finished {
        return unsafe { (vtable.CreateRasterizerState1)(wrapper.inner, desc, output) };
    }
    let result = unsafe { (vtable.CreateRasterizerState1)(wrapper.inner, desc, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let raw_desc = unsafe {
        let state_vtable = &**(raw as *const *const ID3D11RasterizerState1_Vtbl);
        let mut raw_desc = D3D11_RASTERIZER_DESC1::default();
        (state_vtable.GetDesc1)(raw, &mut raw_desc);
        raw_desc
    };
    let state = md::StateObject::Rasterizer(translate::rasterizer1_from_windows(&raw_desc));
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::RasterizerState, |id| md::Record::State {
            id,
            state,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_rasterizer_state2(
    this: *mut c_void,
    desc: *const D3D11_RASTERIZER_DESC2,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device3_Vtbl) };
    if state().finished {
        return unsafe { (vtable.CreateRasterizerState2)(wrapper.inner, desc, output) };
    }
    let result = unsafe { (vtable.CreateRasterizerState2)(wrapper.inner, desc, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let raw_desc = unsafe {
        let state_vtable = &**(raw as *const *const ID3D11RasterizerState2_Vtbl);
        let mut raw_desc = D3D11_RASTERIZER_DESC2::default();
        (state_vtable.GetDesc2)(raw, &mut raw_desc);
        raw_desc
    };
    let state = md::StateObject::Rasterizer(translate::rasterizer2_from_windows(&raw_desc));
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::RasterizerState, |id| md::Record::State {
            id,
            state,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_query(
    this: *mut c_void,
    desc: *const D3D11_QUERY_DESC,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    if state().finished {
        return unsafe { (vtable.CreateQuery)(wrapper.inner, desc, output) };
    }
    let result = unsafe { (vtable.CreateQuery)(wrapper.inner, desc, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let raw_desc = unsafe {
        let query_vtable = &**(raw as *const *const ID3D11Query_Vtbl);
        let mut raw_desc = D3D11_QUERY_DESC::default();
        (query_vtable.GetDesc)(raw, &mut raw_desc);
        raw_desc
    };
    let query = md::QueryDesc {
        query: raw_desc.Query.0 as u32,
        misc_flags: raw_desc.MiscFlags,
        context_type: 0,
    };
    let mut tracked = None;
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::Query, |id| {
            tracked = Some(id.raw());
            md::Record::Query {
                id,
                desc: query,
                predicate: false,
            }
        })
    };
    if let Some(id) = tracked {
        unsafe { raw_add_ref(raw) };
        let owned = unsafe { ID3D11Query::from_raw(raw) };
        let mut guard = state();
        if !guard.finished {
            guard.queries.insert(
                id,
                LiveQuery {
                    desc: query,
                    query: owned,
                },
            );
        }
    }
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_predicate(
    this: *mut c_void,
    desc: *const D3D11_QUERY_DESC,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    if state().finished {
        return unsafe { (vtable.CreatePredicate)(wrapper.inner, desc, output) };
    }
    let result = unsafe { (vtable.CreatePredicate)(wrapper.inner, desc, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let raw_desc = unsafe {
        let query_vtable = &**(raw as *const *const ID3D11Query_Vtbl);
        let mut raw_desc = D3D11_QUERY_DESC::default();
        (query_vtable.GetDesc)(raw, &mut raw_desc);
        raw_desc
    };
    let query = md::QueryDesc {
        query: raw_desc.Query.0 as u32,
        misc_flags: raw_desc.MiscFlags,
        context_type: 0,
    };
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::Predicate, |id| md::Record::Query {
            id,
            desc: query,
            predicate: true,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_query1(
    this: *mut c_void,
    desc: *const D3D11_QUERY_DESC1,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device3_Vtbl) };
    if state().finished {
        return unsafe { (vtable.CreateQuery1)(wrapper.inner, desc, output) };
    }
    let result = unsafe { (vtable.CreateQuery1)(wrapper.inner, desc, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let raw_desc = unsafe {
        let query_vtable = &**(raw as *const *const ID3D11Query1_Vtbl);
        let mut raw_desc = D3D11_QUERY_DESC1::default();
        (query_vtable.GetDesc1)(raw, &mut raw_desc);
        raw_desc
    };
    let query = md::QueryDesc {
        query: raw_desc.Query.0 as u32,
        misc_flags: raw_desc.MiscFlags,
        context_type: raw_desc.ContextType.0 as u32,
    };
    let mut tracked = None;
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::Query, |id| {
            tracked = Some(id.raw());
            md::Record::Query {
                id,
                desc: query,
                predicate: false,
            }
        })
    };
    if let Some(id) = tracked {
        unsafe { raw_add_ref(raw) };
        let owned = unsafe { ID3D11Query::from_raw(raw) };
        let mut guard = state();
        if !guard.finished {
            guard.queries.insert(
                id,
                LiveQuery {
                    desc: query,
                    query: owned,
                },
            );
        }
    }
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_deferred_context(
    this: *mut c_void,
    flags: u32,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe { (vtable.CreateDeferredContext)(wrapper.inner, flags, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let wrapped = unsafe { wrap_deferred_context(raw, wrapper.inner as usize) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_get_immediate_context(
    this: *mut c_void,
    output: *mut *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    unsafe { (vtable.GetImmediateContext)(wrapper.inner, output) };
    if output.is_null() {
        return;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return;
    }
    let wrapped = unsafe { wrap_context(raw, wrapper.inner as usize) };
    unsafe { *output = wrapped };
}

fn inner_pointer_array(count: u32, pointers: *const *mut c_void) -> Vec<*mut c_void> {
    if count == 0 || pointers.is_null() {
        return Vec::new();
    }
    (0..count as usize)
        .map(|index| unwrap_object_pointer(unsafe { *pointers.add(index) }))
        .collect()
}

unsafe fn invoke_set_shader(
    vtable: &ID3D11DeviceContext_Vtbl,
    inner: *mut c_void,
    stage: md::ShaderStage,
    shader: *mut c_void,
    class_instances: *const *mut c_void,
    num_class_instances: u32,
) {
    unsafe {
        match stage {
            md::ShaderStage::Vertex => {
                (vtable.VSSetShader)(inner, shader, class_instances, num_class_instances)
            }
            md::ShaderStage::Pixel => {
                (vtable.PSSetShader)(inner, shader, class_instances, num_class_instances)
            }
            md::ShaderStage::Compute => {
                (vtable.CSSetShader)(inner, shader, class_instances, num_class_instances)
            }
            md::ShaderStage::Geometry => {
                (vtable.GSSetShader)(inner, shader, class_instances, num_class_instances)
            }
            md::ShaderStage::Hull => {
                (vtable.HSSetShader)(inner, shader, class_instances, num_class_instances)
            }
            md::ShaderStage::Domain => {
                (vtable.DSSetShader)(inner, shader, class_instances, num_class_instances)
            }
        }
    }
}

unsafe fn invoke_set_constant_buffers(
    vtable: &ID3D11DeviceContext_Vtbl,
    inner: *mut c_void,
    stage: md::ShaderStage,
    start_slot: u32,
    count: u32,
    pointers: *const *mut c_void,
) {
    unsafe {
        match stage {
            md::ShaderStage::Vertex => {
                (vtable.VSSetConstantBuffers)(inner, start_slot, count, pointers)
            }
            md::ShaderStage::Pixel => {
                (vtable.PSSetConstantBuffers)(inner, start_slot, count, pointers)
            }
            md::ShaderStage::Compute => {
                (vtable.CSSetConstantBuffers)(inner, start_slot, count, pointers)
            }
            md::ShaderStage::Geometry => {
                (vtable.GSSetConstantBuffers)(inner, start_slot, count, pointers)
            }
            md::ShaderStage::Hull => {
                (vtable.HSSetConstantBuffers)(inner, start_slot, count, pointers)
            }
            md::ShaderStage::Domain => {
                (vtable.DSSetConstantBuffers)(inner, start_slot, count, pointers)
            }
        }
    }
}

unsafe fn invoke_set_shader_resources(
    vtable: &ID3D11DeviceContext_Vtbl,
    inner: *mut c_void,
    stage: md::ShaderStage,
    start_slot: u32,
    count: u32,
    pointers: *const *mut c_void,
) {
    unsafe {
        match stage {
            md::ShaderStage::Vertex => {
                (vtable.VSSetShaderResources)(inner, start_slot, count, pointers)
            }
            md::ShaderStage::Pixel => {
                (vtable.PSSetShaderResources)(inner, start_slot, count, pointers)
            }
            md::ShaderStage::Compute => {
                (vtable.CSSetShaderResources)(inner, start_slot, count, pointers)
            }
            md::ShaderStage::Geometry => {
                (vtable.GSSetShaderResources)(inner, start_slot, count, pointers)
            }
            md::ShaderStage::Hull => {
                (vtable.HSSetShaderResources)(inner, start_slot, count, pointers)
            }
            md::ShaderStage::Domain => {
                (vtable.DSSetShaderResources)(inner, start_slot, count, pointers)
            }
        }
    }
}

unsafe fn invoke_set_samplers(
    vtable: &ID3D11DeviceContext_Vtbl,
    inner: *mut c_void,
    stage: md::ShaderStage,
    start_slot: u32,
    count: u32,
    pointers: *const *mut c_void,
) {
    unsafe {
        match stage {
            md::ShaderStage::Vertex => (vtable.VSSetSamplers)(inner, start_slot, count, pointers),
            md::ShaderStage::Pixel => (vtable.PSSetSamplers)(inner, start_slot, count, pointers),
            md::ShaderStage::Compute => (vtable.CSSetSamplers)(inner, start_slot, count, pointers),
            md::ShaderStage::Geometry => (vtable.GSSetSamplers)(inner, start_slot, count, pointers),
            md::ShaderStage::Hull => (vtable.HSSetSamplers)(inner, start_slot, count, pointers),
            md::ShaderStage::Domain => (vtable.DSSetSamplers)(inner, start_slot, count, pointers),
        }
    }
}

unsafe fn apply_set_shader(
    this: *mut c_void,
    shader: *mut c_void,
    class_instances: *const *mut c_void,
    num_class_instances: u32,
    stage: md::ShaderStage,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        let shader = unwrap_object_pointer(shader);
        let inners = inner_pointer_array(num_class_instances, class_instances);
        unsafe {
            invoke_set_shader(
                vtable,
                wrapper.inner,
                stage,
                shader,
                inners.as_ptr(),
                inners.len() as u32,
            );
        }
        return;
    }
    let (shader_inner, shader_id) = match resolve_optional_object(shader, "shader") {
        Ok(Some((inner, id))) => (inner as *mut c_void, Some(ObjectId::from_raw(id))),
        Ok(None) => (std::ptr::null_mut(), None),
        Err(message) => abort_capture(&message),
    };
    let mut instance_ids = Vec::with_capacity(num_class_instances as usize);
    let mut instance_inners = Vec::with_capacity(num_class_instances as usize);
    if !class_instances.is_null() {
        for index in 0..num_class_instances as usize {
            let pointer = unsafe { *class_instances.add(index) };
            match resolve_optional_object(pointer, "class instance") {
                Ok(Some((inner, id))) => {
                    instance_ids.push(Some(ObjectId::from_raw(id)));
                    instance_inners.push(inner as *mut c_void);
                }
                Ok(None) => {
                    instance_ids.push(None);
                    instance_inners.push(std::ptr::null_mut());
                }
                Err(message) => abort_capture(&message),
            }
        }
    }
    prepare_context(wrapper);
    unsafe {
        invoke_set_shader(
            vtable,
            wrapper.inner,
            stage,
            shader_inner,
            if instance_inners.is_empty() {
                std::ptr::null()
            } else {
                instance_inners.as_ptr()
            },
            instance_inners.len() as u32,
        );
    }
    append_context_command(
        wrapper,
        md::Command::SetShader {
            stage,
            shader: shader_id,
            class_instances: instance_ids,
        },
    );
}

unsafe fn apply_set_constant_buffers(
    this: *mut c_void,
    start_slot: u32,
    count: u32,
    pointers: *const *mut c_void,
    stage: md::ShaderStage,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    let inners = inner_pointer_array(count, pointers);
    if state().finished {
        unsafe {
            invoke_set_constant_buffers(
                vtable,
                wrapper.inner,
                stage,
                start_slot,
                count,
                inners.as_ptr(),
            );
        }
        return;
    }
    let resolved = match resolve_object_list(start_slot, count, pointers, "constant buffer") {
        Ok(resolved) => resolved,
        Err(message) => abort_capture(&message),
    };
    let ids = resolved
        .into_iter()
        .map(|(_, id)| id.map(ObjectId::from_raw))
        .collect();
    prepare_context(wrapper);
    unsafe {
        invoke_set_constant_buffers(
            vtable,
            wrapper.inner,
            stage,
            start_slot,
            count,
            inners.as_ptr(),
        );
    }
    append_context_command(
        wrapper,
        md::Command::SetConstantBuffers {
            stage,
            start_slot,
            buffers: ids,
        },
    );
}

unsafe fn apply_set_shader_resources(
    this: *mut c_void,
    start_slot: u32,
    count: u32,
    pointers: *const *mut c_void,
    stage: md::ShaderStage,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    let inners = inner_pointer_array(count, pointers);
    if state().finished {
        unsafe {
            invoke_set_shader_resources(
                vtable,
                wrapper.inner,
                stage,
                start_slot,
                count,
                inners.as_ptr(),
            );
        }
        return;
    }
    let resolved = match resolve_object_list(start_slot, count, pointers, "shader resource view") {
        Ok(resolved) => resolved,
        Err(message) => abort_capture(&message),
    };
    let ids = resolved
        .into_iter()
        .map(|(_, id)| id.map(ObjectId::from_raw))
        .collect();
    prepare_context(wrapper);
    unsafe {
        invoke_set_shader_resources(
            vtable,
            wrapper.inner,
            stage,
            start_slot,
            count,
            inners.as_ptr(),
        );
    }
    append_context_command(
        wrapper,
        md::Command::SetShaderResources {
            stage,
            start_slot,
            views: ids,
        },
    );
}

unsafe fn apply_set_samplers(
    this: *mut c_void,
    start_slot: u32,
    count: u32,
    pointers: *const *mut c_void,
    stage: md::ShaderStage,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    let inners = inner_pointer_array(count, pointers);
    if state().finished {
        unsafe {
            invoke_set_samplers(
                vtable,
                wrapper.inner,
                stage,
                start_slot,
                count,
                inners.as_ptr(),
            );
        }
        return;
    }
    let resolved = match resolve_object_list(start_slot, count, pointers, "sampler") {
        Ok(resolved) => resolved,
        Err(message) => abort_capture(&message),
    };
    let ids = resolved
        .into_iter()
        .map(|(_, id)| id.map(ObjectId::from_raw))
        .collect();
    prepare_context(wrapper);
    unsafe {
        invoke_set_samplers(
            vtable,
            wrapper.inner,
            stage,
            start_slot,
            count,
            inners.as_ptr(),
        );
    }
    append_context_command(
        wrapper,
        md::Command::SetSamplers {
            stage,
            start_slot,
            samplers: ids,
        },
    );
}

macro_rules! shader_setter {
    ($name:ident, $stage:ident) => {
        unsafe extern "system" fn $name(
            this: *mut c_void,
            shader: *mut c_void,
            class_instances: *const *mut c_void,
            num_class_instances: u32,
        ) {
            unsafe {
                apply_set_shader(
                    this,
                    shader,
                    class_instances,
                    num_class_instances,
                    md::ShaderStage::$stage,
                );
            }
        }
    };
}

shader_setter!(context_vs_set_shader, Vertex);
shader_setter!(context_ps_set_shader, Pixel);
shader_setter!(context_cs_set_shader, Compute);
shader_setter!(context_gs_set_shader, Geometry);
shader_setter!(context_hs_set_shader, Hull);
shader_setter!(context_ds_set_shader, Domain);

macro_rules! stage_array_setter {
    ($name:ident, $apply:ident, $stage:ident) => {
        unsafe extern "system" fn $name(
            this: *mut c_void,
            start_slot: u32,
            count: u32,
            pointers: *const *mut c_void,
        ) {
            unsafe { $apply(this, start_slot, count, pointers, md::ShaderStage::$stage) };
        }
    };
}

stage_array_setter!(
    context_vs_set_constant_buffers,
    apply_set_constant_buffers,
    Vertex
);
stage_array_setter!(
    context_ps_set_constant_buffers,
    apply_set_constant_buffers,
    Pixel
);
stage_array_setter!(
    context_cs_set_constant_buffers,
    apply_set_constant_buffers,
    Compute
);
stage_array_setter!(
    context_vs_set_shader_resources,
    apply_set_shader_resources,
    Vertex
);
stage_array_setter!(
    context_ps_set_shader_resources,
    apply_set_shader_resources,
    Pixel
);
stage_array_setter!(
    context_cs_set_shader_resources,
    apply_set_shader_resources,
    Compute
);
stage_array_setter!(context_vs_set_samplers, apply_set_samplers, Vertex);
stage_array_setter!(context_ps_set_samplers, apply_set_samplers, Pixel);
stage_array_setter!(context_cs_set_samplers, apply_set_samplers, Compute);
stage_array_setter!(
    context_gs_set_constant_buffers,
    apply_set_constant_buffers,
    Geometry
);
stage_array_setter!(
    context_hs_set_constant_buffers,
    apply_set_constant_buffers,
    Hull
);
stage_array_setter!(
    context_ds_set_constant_buffers,
    apply_set_constant_buffers,
    Domain
);
stage_array_setter!(
    context_gs_set_shader_resources,
    apply_set_shader_resources,
    Geometry
);
stage_array_setter!(
    context_hs_set_shader_resources,
    apply_set_shader_resources,
    Hull
);
stage_array_setter!(
    context_ds_set_shader_resources,
    apply_set_shader_resources,
    Domain
);
stage_array_setter!(context_gs_set_samplers, apply_set_samplers, Geometry);
stage_array_setter!(context_hs_set_samplers, apply_set_samplers, Hull);
stage_array_setter!(context_ds_set_samplers, apply_set_samplers, Domain);

unsafe extern "system" fn context_set_input_layout(this: *mut c_void, layout: *mut c_void) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.IASetInputLayout)(wrapper.inner, unwrap_object_pointer(layout));
        }
        return;
    }
    let (inner, id) = match resolve_optional_object(layout, "input layout") {
        Ok(Some((inner, id))) => (inner as *mut c_void, Some(ObjectId::from_raw(id))),
        Ok(None) => (std::ptr::null_mut(), None),
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    unsafe { (vtable.IASetInputLayout)(wrapper.inner, inner) };
    append_context_command(wrapper, md::Command::SetInputLayout(id));
}

unsafe extern "system" fn context_set_vertex_buffers(
    this: *mut c_void,
    start_slot: u32,
    count: u32,
    buffers: *const *mut c_void,
    strides: *const u32,
    offsets: *const u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    let inners = inner_pointer_array(count, buffers);
    if state().finished {
        unsafe {
            (vtable.IASetVertexBuffers)(
                wrapper.inner,
                start_slot,
                count,
                inners.as_ptr(),
                strides,
                offsets,
            );
        }
        return;
    }
    let resolved = match resolve_object_list(start_slot, count, buffers, "vertex buffer") {
        Ok(resolved) => resolved,
        Err(message) => abort_capture(&message),
    };
    let mut slots = Vec::with_capacity(count as usize);
    for (index, (_, id)) in resolved.into_iter().enumerate() {
        let Some(id) = id else {
            slots.push(None);
            continue;
        };
        let stride = if strides.is_null() {
            0
        } else {
            unsafe { *strides.add(index) }
        };
        let offset = if offsets.is_null() {
            0
        } else {
            unsafe { *offsets.add(index) }
        };
        slots.push(Some(md::VertexBufferSlot {
            resource: ObjectId::from_raw(id),
            offset,
            stride,
        }));
    }
    prepare_context(wrapper);
    unsafe {
        (vtable.IASetVertexBuffers)(
            wrapper.inner,
            start_slot,
            count,
            inners.as_ptr(),
            strides,
            offsets,
        );
    }
    append_context_command(wrapper, md::Command::SetVertexBuffers { start_slot, slots });
}

unsafe extern "system" fn context_set_index_buffer(
    this: *mut c_void,
    buffer: *mut c_void,
    format: DXGI_FORMAT,
    offset: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.IASetIndexBuffer)(wrapper.inner, unwrap_object_pointer(buffer), format, offset);
        }
        return;
    }
    let (inner, id) = match resolve_optional_object(buffer, "index buffer") {
        Ok(Some((inner, id))) => (inner as *mut c_void, Some(ObjectId::from_raw(id))),
        Ok(None) => (std::ptr::null_mut(), None),
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    unsafe { (vtable.IASetIndexBuffer)(wrapper.inner, inner, format, offset) };
    append_context_command(
        wrapper,
        md::Command::SetIndexBuffer {
            resource: id,
            format: format.0 as u32,
            offset,
        },
    );
}

unsafe extern "system" fn context_set_primitive_topology(
    this: *mut c_void,
    topology: D3D_PRIMITIVE_TOPOLOGY,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe { (vtable.IASetPrimitiveTopology)(wrapper.inner, topology) };
        return;
    }
    prepare_context(wrapper);
    unsafe { (vtable.IASetPrimitiveTopology)(wrapper.inner, topology) };
    append_context_command(
        wrapper,
        md::Command::SetPrimitiveTopology(topology.0 as u32),
    );
}

unsafe extern "system" fn context_set_unordered_access_views(
    this: *mut c_void,
    start_slot: u32,
    count: u32,
    views: *const *mut c_void,
    initial_counts: *const u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    let inners = inner_pointer_array(count, views);
    if state().finished {
        unsafe {
            (vtable.CSSetUnorderedAccessViews)(
                wrapper.inner,
                start_slot,
                count,
                inners.as_ptr(),
                initial_counts,
            );
        }
        return;
    }
    let resolved = match resolve_object_list(start_slot, count, views, "unordered access view") {
        Ok(resolved) => resolved,
        Err(message) => abort_capture(&message),
    };
    let ids = resolved
        .into_iter()
        .map(|(_, id)| id.map(ObjectId::from_raw))
        .collect();
    let counts = if initial_counts.is_null() {
        vec![u32::MAX; count as usize]
    } else {
        (0..count as usize)
            .map(|index| unsafe { *initial_counts.add(index) })
            .collect()
    };
    prepare_context(wrapper);
    unsafe {
        (vtable.CSSetUnorderedAccessViews)(
            wrapper.inner,
            start_slot,
            count,
            inners.as_ptr(),
            if initial_counts.is_null() {
                std::ptr::null()
            } else {
                counts.as_ptr()
            },
        );
    }
    append_context_command(
        wrapper,
        md::Command::SetUnorderedAccessViews {
            start_slot,
            views: ids,
            initial_counts: counts,
        },
    );
}

unsafe extern "system" fn context_set_render_targets(
    this: *mut c_void,
    count: u32,
    render_targets: *const *mut c_void,
    depth_stencil: *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if count == D3D11_KEEP_RENDER_TARGETS_AND_DEPTH_STENCIL {
        unsafe {
            (vtable.OMSetRenderTargets)(
                wrapper.inner,
                count,
                std::ptr::null(),
                std::ptr::null_mut(),
            );
        }
        return;
    }
    if state().finished {
        let inners = inner_pointer_array(count, render_targets);
        unsafe {
            (vtable.OMSetRenderTargets)(
                wrapper.inner,
                count,
                inners.as_ptr(),
                unwrap_object_pointer(depth_stencil),
            );
        }
        return;
    }
    let inners = inner_pointer_array(count, render_targets);
    let resolved = match resolve_object_list(0, count, render_targets, "render target view") {
        Ok(resolved) => resolved,
        Err(message) => abort_capture(&message),
    };
    let ids = resolved
        .into_iter()
        .map(|(_, id)| id.map(ObjectId::from_raw))
        .collect();
    let (depth_inner, depth_id) = match resolve_optional_object(depth_stencil, "depth stencil view")
    {
        Ok(Some((inner, id))) => (inner as *mut c_void, Some(ObjectId::from_raw(id))),
        Ok(None) => (std::ptr::null_mut(), None),
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    unsafe { (vtable.OMSetRenderTargets)(wrapper.inner, count, inners.as_ptr(), depth_inner) };
    append_context_command(
        wrapper,
        md::Command::SetRenderTargets {
            render_targets: ids,
            depth_stencil: depth_id,
        },
    );
}

unsafe extern "system" fn context_set_render_targets_and_unordered_access_views(
    this: *mut c_void,
    render_target_count: u32,
    render_targets: *const *mut c_void,
    depth_stencil: *mut c_void,
    uav_start_slot: u32,
    uav_count: u32,
    uavs: *const *mut c_void,
    initial_counts: *const u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    let keep_render_targets = render_target_count == D3D11_KEEP_RENDER_TARGETS_AND_DEPTH_STENCIL;
    let keep_uavs = uav_count == D3D11_KEEP_UNORDERED_ACCESS_VIEWS;
    if state().finished {
        let rtv_inners = if keep_render_targets {
            Vec::new()
        } else {
            inner_pointer_array(render_target_count, render_targets)
        };
        let uav_inners = if keep_uavs {
            Vec::new()
        } else {
            inner_pointer_array(uav_count, uavs)
        };
        unsafe {
            (vtable.OMSetRenderTargetsAndUnorderedAccessViews)(
                wrapper.inner,
                render_target_count,
                if keep_render_targets {
                    std::ptr::null()
                } else {
                    rtv_inners.as_ptr()
                },
                if keep_render_targets {
                    std::ptr::null_mut()
                } else {
                    unwrap_object_pointer(depth_stencil)
                },
                uav_start_slot,
                uav_count,
                if keep_uavs {
                    std::ptr::null()
                } else {
                    uav_inners.as_ptr()
                },
                if keep_uavs {
                    std::ptr::null()
                } else {
                    initial_counts
                },
            );
        }
        return;
    }
    if keep_render_targets && keep_uavs {
        unsafe {
            (vtable.OMSetRenderTargetsAndUnorderedAccessViews)(
                wrapper.inner,
                render_target_count,
                std::ptr::null(),
                std::ptr::null_mut(),
                uav_start_slot,
                uav_count,
                std::ptr::null(),
                std::ptr::null(),
            );
        }
        return;
    }
    let rtv_inners = if keep_render_targets {
        Vec::new()
    } else {
        inner_pointer_array(render_target_count, render_targets)
    };
    let rtv_ids = if keep_render_targets {
        None
    } else {
        let resolved =
            match resolve_object_list(0, render_target_count, render_targets, "render target view")
            {
                Ok(resolved) => resolved,
                Err(message) => abort_capture(&message),
            };
        Some(
            resolved
                .into_iter()
                .map(|(_, id)| id.map(ObjectId::from_raw))
                .collect(),
        )
    };
    let (depth_inner, depth_id) = if keep_render_targets {
        (std::ptr::null_mut(), None)
    } else {
        match resolve_optional_object(depth_stencil, "depth stencil view") {
            Ok(Some((inner, id))) => (inner as *mut c_void, Some(ObjectId::from_raw(id))),
            Ok(None) => (std::ptr::null_mut(), None),
            Err(message) => abort_capture(&message),
        }
    };
    let uav_inners = if keep_uavs {
        Vec::new()
    } else {
        inner_pointer_array(uav_count, uavs)
    };
    let uav_ids = if keep_uavs {
        None
    } else {
        let resolved =
            match resolve_object_list(uav_start_slot, uav_count, uavs, "unordered access view") {
                Ok(resolved) => resolved,
                Err(message) => abort_capture(&message),
            };
        Some(
            resolved
                .into_iter()
                .map(|(_, id)| id.map(ObjectId::from_raw))
                .collect(),
        )
    };
    let counts = if keep_uavs {
        Vec::new()
    } else if initial_counts.is_null() {
        vec![u32::MAX; uav_count as usize]
    } else {
        (0..uav_count as usize)
            .map(|index| unsafe { *initial_counts.add(index) })
            .collect()
    };
    prepare_context(wrapper);
    unsafe {
        (vtable.OMSetRenderTargetsAndUnorderedAccessViews)(
            wrapper.inner,
            render_target_count,
            if keep_render_targets {
                std::ptr::null()
            } else {
                rtv_inners.as_ptr()
            },
            depth_inner,
            uav_start_slot,
            uav_count,
            if keep_uavs {
                std::ptr::null()
            } else {
                uav_inners.as_ptr()
            },
            if keep_uavs || initial_counts.is_null() {
                std::ptr::null()
            } else {
                counts.as_ptr()
            },
        );
    }
    append_context_command(
        wrapper,
        md::Command::SetRenderTargetsAndUnorderedAccessViews {
            render_targets: rtv_ids,
            depth_stencil: depth_id,
            uav_start_slot,
            uavs: uav_ids,
            initial_counts: counts,
        },
    );
}

unsafe extern "system" fn context_set_blend_state(
    this: *mut c_void,
    state_pointer: *mut c_void,
    factor: *const f32,
    sample_mask: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.OMSetBlendState)(
                wrapper.inner,
                unwrap_object_pointer(state_pointer),
                factor,
                sample_mask,
            );
        }
        return;
    }
    let (inner, id) = match resolve_optional_object(state_pointer, "blend state") {
        Ok(Some((inner, id))) => (inner as *mut c_void, Some(ObjectId::from_raw(id))),
        Ok(None) => (std::ptr::null_mut(), None),
        Err(message) => abort_capture(&message),
    };
    let blend_factor = if factor.is_null() {
        [0.0f32; 4]
    } else {
        let slice = unsafe { std::slice::from_raw_parts(factor, 4) };
        [slice[0], slice[1], slice[2], slice[3]]
    };
    prepare_context(wrapper);
    unsafe { (vtable.OMSetBlendState)(wrapper.inner, inner, factor, sample_mask) };
    append_context_command(
        wrapper,
        md::Command::SetBlendState {
            state: id,
            factor: blend_factor,
            sample_mask,
        },
    );
}

unsafe extern "system" fn context_set_depth_stencil_state(
    this: *mut c_void,
    state_pointer: *mut c_void,
    stencil_ref: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.OMSetDepthStencilState)(
                wrapper.inner,
                unwrap_object_pointer(state_pointer),
                stencil_ref,
            );
        }
        return;
    }
    let (inner, id) = match resolve_optional_object(state_pointer, "depth stencil state") {
        Ok(Some((inner, id))) => (inner as *mut c_void, Some(ObjectId::from_raw(id))),
        Ok(None) => (std::ptr::null_mut(), None),
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    unsafe { (vtable.OMSetDepthStencilState)(wrapper.inner, inner, stencil_ref) };
    append_context_command(
        wrapper,
        md::Command::SetDepthStencilState {
            state: id,
            stencil_ref,
        },
    );
}

unsafe extern "system" fn context_set_rasterizer_state(
    this: *mut c_void,
    state_pointer: *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe { (vtable.RSSetState)(wrapper.inner, unwrap_object_pointer(state_pointer)) };
        return;
    }
    let (inner, id) = match resolve_optional_object(state_pointer, "rasterizer state") {
        Ok(Some((inner, id))) => (inner as *mut c_void, Some(ObjectId::from_raw(id))),
        Ok(None) => (std::ptr::null_mut(), None),
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    unsafe { (vtable.RSSetState)(wrapper.inner, inner) };
    append_context_command(wrapper, md::Command::SetRasterizerState(id));
}

unsafe extern "system" fn context_set_viewports(
    this: *mut c_void,
    count: u32,
    viewports: *const D3D11_VIEWPORT,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe { (vtable.RSSetViewports)(wrapper.inner, count, viewports) };
        return;
    }
    let mut converted = Vec::with_capacity(count as usize);
    if !viewports.is_null() {
        for index in 0..count as usize {
            let viewport = unsafe { &*viewports.add(index) };
            converted.push(Viewport {
                top_left_x: viewport.TopLeftX,
                top_left_y: viewport.TopLeftY,
                width: viewport.Width,
                height: viewport.Height,
                min_depth: viewport.MinDepth,
                max_depth: viewport.MaxDepth,
            });
        }
    }
    prepare_context(wrapper);
    unsafe { (vtable.RSSetViewports)(wrapper.inner, count, viewports) };
    append_context_command(wrapper, md::Command::SetViewports(converted));
}

unsafe extern "system" fn context_set_scissor_rects(
    this: *mut c_void,
    count: u32,
    rects: *const windows::Win32::Foundation::RECT,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe { (vtable.RSSetScissorRects)(wrapper.inner, count, rects) };
        return;
    }
    let mut converted = Vec::with_capacity(count as usize);
    if !rects.is_null() {
        for index in 0..count as usize {
            let rect = unsafe { &*rects.add(index) };
            converted.push(Rect {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            });
        }
    }
    prepare_context(wrapper);
    unsafe { (vtable.RSSetScissorRects)(wrapper.inner, count, rects) };
    append_context_command(wrapper, md::Command::SetScissorRects(converted));
}

unsafe extern "system" fn context_clear_render_target_view(
    this: *mut c_void,
    view: *mut c_void,
    color: *const f32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.ClearRenderTargetView)(wrapper.inner, unwrap_object_pointer(view), color);
        }
        return;
    }
    let (inner, id) = match resolve_object(view, "render target view") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if color.is_null() {
        abort_capture("Direct3D 11 ClearRenderTargetView received a null color");
    }
    let values = unsafe {
        let slice = std::slice::from_raw_parts(color, 4);
        [slice[0], slice[1], slice[2], slice[3]]
    };
    prepare_context(wrapper);
    touch_immediate_resources(wrapper, &[ObjectId::from_raw(id)]);
    unsafe { (vtable.ClearRenderTargetView)(wrapper.inner, inner as *mut c_void, color) };
    append_context_command(
        wrapper,
        md::Command::ClearRenderTargetView {
            view: ObjectId::from_raw(id),
            color: values,
        },
    );
}

unsafe extern "system" fn context_clear_depth_stencil_view(
    this: *mut c_void,
    view: *mut c_void,
    flags: u32,
    depth: f32,
    stencil: u8,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.ClearDepthStencilView)(
                wrapper.inner,
                unwrap_object_pointer(view),
                flags,
                depth,
                stencil,
            );
        }
        return;
    }
    let (inner, id) = match resolve_object(view, "depth stencil view") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    touch_immediate_resources(wrapper, &[ObjectId::from_raw(id)]);
    unsafe {
        (vtable.ClearDepthStencilView)(wrapper.inner, inner as *mut c_void, flags, depth, stencil)
    };
    append_context_command(
        wrapper,
        md::Command::ClearDepthStencilView {
            view: ObjectId::from_raw(id),
            flags,
            depth,
            stencil,
        },
    );
}

unsafe extern "system" fn context_clear_unordered_access_view_uint(
    this: *mut c_void,
    view: *mut c_void,
    values: *const u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.ClearUnorderedAccessViewUint)(
                wrapper.inner,
                unwrap_object_pointer(view),
                values,
            );
        }
        return;
    }
    let (inner, id) = match resolve_object(view, "unordered access view") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if values.is_null() {
        abort_capture("Direct3D 11 ClearUnorderedAccessViewUint received null values");
    }
    let array = unsafe {
        let slice = std::slice::from_raw_parts(values, 4);
        [slice[0], slice[1], slice[2], slice[3]]
    };
    prepare_context(wrapper);
    touch_immediate_resources(wrapper, &[ObjectId::from_raw(id)]);
    unsafe { (vtable.ClearUnorderedAccessViewUint)(wrapper.inner, inner as *mut c_void, values) };
    append_context_command(
        wrapper,
        md::Command::ClearUnorderedAccessViewUint {
            view: ObjectId::from_raw(id),
            values: array,
        },
    );
}

unsafe extern "system" fn context_clear_unordered_access_view_float(
    this: *mut c_void,
    view: *mut c_void,
    values: *const f32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.ClearUnorderedAccessViewFloat)(
                wrapper.inner,
                unwrap_object_pointer(view),
                values,
            );
        }
        return;
    }
    let (inner, id) = match resolve_object(view, "unordered access view") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if values.is_null() {
        abort_capture("Direct3D 11 ClearUnorderedAccessViewFloat received null values");
    }
    let array = unsafe {
        let slice = std::slice::from_raw_parts(values, 4);
        [slice[0], slice[1], slice[2], slice[3]]
    };
    prepare_context(wrapper);
    touch_immediate_resources(wrapper, &[ObjectId::from_raw(id)]);
    unsafe { (vtable.ClearUnorderedAccessViewFloat)(wrapper.inner, inner as *mut c_void, values) };
    append_context_command(
        wrapper,
        md::Command::ClearUnorderedAccessViewFloat {
            view: ObjectId::from_raw(id),
            values: array,
        },
    );
}

unsafe extern "system" fn context_draw(this: *mut c_void, vertex_count: u32, start_vertex: u32) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe { (vtable.Draw)(wrapper.inner, vertex_count, start_vertex) };
        return;
    }
    prepare_context(wrapper);
    unsafe { (vtable.Draw)(wrapper.inner, vertex_count, start_vertex) };
    append_context_command(
        wrapper,
        md::Command::Draw {
            vertex_count,
            start_vertex,
        },
    );
}

unsafe extern "system" fn context_draw_indexed(
    this: *mut c_void,
    index_count: u32,
    start_index: u32,
    base_vertex: i32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe { (vtable.DrawIndexed)(wrapper.inner, index_count, start_index, base_vertex) };
        return;
    }
    prepare_context(wrapper);
    unsafe { (vtable.DrawIndexed)(wrapper.inner, index_count, start_index, base_vertex) };
    append_context_command(
        wrapper,
        md::Command::DrawIndexed {
            index_count,
            start_index,
            base_vertex,
        },
    );
}

unsafe extern "system" fn context_draw_instanced(
    this: *mut c_void,
    vertex_count_per_instance: u32,
    instance_count: u32,
    start_vertex: u32,
    start_instance: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.DrawInstanced)(
                wrapper.inner,
                vertex_count_per_instance,
                instance_count,
                start_vertex,
                start_instance,
            );
        }
        return;
    }
    prepare_context(wrapper);
    unsafe {
        (vtable.DrawInstanced)(
            wrapper.inner,
            vertex_count_per_instance,
            instance_count,
            start_vertex,
            start_instance,
        );
    }
    append_context_command(
        wrapper,
        md::Command::DrawInstanced {
            vertex_count_per_instance,
            instance_count,
            start_vertex,
            start_instance,
        },
    );
}

unsafe extern "system" fn context_draw_indexed_instanced(
    this: *mut c_void,
    index_count_per_instance: u32,
    instance_count: u32,
    start_index: u32,
    base_vertex: i32,
    start_instance: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.DrawIndexedInstanced)(
                wrapper.inner,
                index_count_per_instance,
                instance_count,
                start_index,
                base_vertex,
                start_instance,
            );
        }
        return;
    }
    prepare_context(wrapper);
    unsafe {
        (vtable.DrawIndexedInstanced)(
            wrapper.inner,
            index_count_per_instance,
            instance_count,
            start_index,
            base_vertex,
            start_instance,
        );
    }
    append_context_command(
        wrapper,
        md::Command::DrawIndexedInstanced {
            index_count_per_instance,
            instance_count,
            start_index,
            base_vertex,
            start_instance,
        },
    );
}

unsafe extern "system" fn context_dispatch(this: *mut c_void, x: u32, y: u32, z: u32) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe { (vtable.Dispatch)(wrapper.inner, x, y, z) };
        return;
    }
    prepare_context(wrapper);
    unsafe { (vtable.Dispatch)(wrapper.inner, x, y, z) };
    append_context_command(wrapper, md::Command::Dispatch { x, y, z });
}

unsafe extern "system" fn context_copy_resource(
    this: *mut c_void,
    destination: *mut c_void,
    source: *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.CopyResource)(
                wrapper.inner,
                unwrap_object_pointer(destination),
                unwrap_object_pointer(source),
            );
        }
        return;
    }
    let (destination_inner, destination_id) = match resolve_object(destination, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let (source_inner, source_id) = match resolve_object(source, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    touch_immediate_resources(
        wrapper,
        &[
            ObjectId::from_raw(destination_id),
            ObjectId::from_raw(source_id),
        ],
    );
    unsafe {
        (vtable.CopyResource)(
            wrapper.inner,
            destination_inner as *mut c_void,
            source_inner as *mut c_void,
        );
    }
    append_context_command(
        wrapper,
        md::Command::CopyResource {
            destination: ObjectId::from_raw(destination_id),
            source: ObjectId::from_raw(source_id),
        },
    );
}

unsafe extern "system" fn context_copy_subresource_region(
    this: *mut c_void,
    destination: *mut c_void,
    destination_subresource: u32,
    destination_x: u32,
    destination_y: u32,
    destination_z: u32,
    source: *mut c_void,
    source_subresource: u32,
    source_box: *const D3D11_BOX,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.CopySubresourceRegion)(
                wrapper.inner,
                unwrap_object_pointer(destination),
                destination_subresource,
                destination_x,
                destination_y,
                destination_z,
                unwrap_object_pointer(source),
                source_subresource,
                source_box,
            );
        }
        return;
    }
    let (destination_inner, destination_id) = match resolve_object(destination, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let (source_inner, source_id) = match resolve_object(source, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_box = if source_box.is_null() {
        None
    } else {
        let rect = unsafe { &*source_box };
        Some(Box3D {
            left: rect.left,
            top: rect.top,
            front: rect.front,
            right: rect.right,
            bottom: rect.bottom,
            back: rect.back,
        })
    };
    prepare_context(wrapper);
    touch_immediate_resources(
        wrapper,
        &[
            ObjectId::from_raw(destination_id),
            ObjectId::from_raw(source_id),
        ],
    );
    unsafe {
        (vtable.CopySubresourceRegion)(
            wrapper.inner,
            destination_inner as *mut c_void,
            destination_subresource,
            destination_x,
            destination_y,
            destination_z,
            source_inner as *mut c_void,
            source_subresource,
            source_box,
        );
    }
    append_context_command(
        wrapper,
        md::Command::CopySubresourceRegion {
            destination: ObjectId::from_raw(destination_id),
            destination_subresource,
            destination_x,
            destination_y,
            destination_z,
            source: ObjectId::from_raw(source_id),
            source_subresource,
            source_box: model_box,
        },
    );
}

unsafe fn canonical_update_data(
    desc: &md::ResourceDesc,
    subresource: u32,
    destination_box: Option<&Box3D>,
    source: *const c_void,
    source_row_pitch: u32,
    source_depth_pitch: u32,
) -> Result<Vec<u8>, String> {
    match &desc.kind {
        md::ResourceKind::Buffer(buffer) => {
            let length = match destination_box {
                Some(rect) => {
                    if rect.right <= rect.left || rect.right > buffer.byte_width {
                        return Err(format!(
                            "Direct3D 11 buffer UpdateSubresource box [{}, {}) is outside the {}-byte buffer",
                            rect.left, rect.right, buffer.byte_width
                        ));
                    }
                    (rect.right - rect.left) as usize
                }
                None => buffer.byte_width as usize,
            };
            if length == 0 {
                return Ok(Vec::new());
            }
            if source.is_null() {
                return Err("Direct3D 11 buffer UpdateSubresource has a null source".to_owned());
            }
            Ok(unsafe { std::slice::from_raw_parts(source.cast::<u8>(), length) }.to_vec())
        }
        kind => {
            if let Some(layout) = planar_layout(kind)? {
                if destination_box.is_some() {
                    return Err(
                        "Direct3D 11 planar UpdateSubresource sub-box capture is not supported"
                            .to_owned(),
                    );
                }
                if subresource >= layout.layers {
                    return Err(format!(
                        "Direct3D 11 planar subresource {subresource} is out of range"
                    ));
                }
                if source.is_null() {
                    return Err("Direct3D 11 planar UpdateSubresource has a null source".to_owned());
                }
                let required = layout.planes.iter().map(|plane| plane.row_bytes).max();
                let pitch = if source_row_pitch == 0 {
                    layout.native_pitch()?
                } else {
                    source_row_pitch
                };
                if required.is_some_and(|minimum| pitch < minimum) {
                    return Err(format!(
                        "Direct3D 11 planar UpdateSubresource source row pitch {pitch} is smaller than the plane row size"
                    ));
                }
                let size =
                    usize::try_from(layout.layer_canonical_bytes(subresource)?).map_err(|_| {
                        "Direct3D 11 planar layer size does not fit this host".to_owned()
                    })?;
                let mut data = vec![0u8; size];
                let mut cursor = 0usize;
                for slice in layout.layer_slices(subresource) {
                    let base_rows = layout.native_row_base(slice)? as usize;
                    for row in 0..slice.rows as usize {
                        let source_row =
                            unsafe { source.cast::<u8>().add((base_rows + row) * pitch as usize) };
                        let row_bytes = slice.row_bytes as usize;
                        unsafe {
                            std::ptr::copy_nonoverlapping(
                                source_row,
                                data.as_mut_ptr().add(cursor),
                                row_bytes,
                            );
                        }
                        cursor += row_bytes;
                    }
                }
                return Ok(data);
            }
            let (_, extent, _) = content::box_for_subresource(desc, subresource, destination_box)?;
            let row_bytes = content::format_row_bytes(kind, extent[0])?;
            let rows = content::format_rows(kind, extent[1])?;
            let depth = extent[2];
            let row_pitch = if source_row_pitch == 0 {
                row_bytes
            } else {
                source_row_pitch
            };
            let depth_pitch = if source_depth_pitch == 0 {
                row_pitch
                    .checked_mul(rows)
                    .ok_or_else(|| "Direct3D 11 depth pitch overflow".to_owned())?
            } else {
                source_depth_pitch
            };
            let expected = row_bytes as usize * rows as usize * depth as usize;
            if source.is_null() && expected != 0 {
                return Err("Direct3D 11 texture UpdateSubresource has a null source".to_owned());
            }
            let mut data = vec![0u8; expected];
            for slice in 0..depth as usize {
                for row in 0..rows as usize {
                    let source_row = unsafe {
                        source
                            .cast::<u8>()
                            .add(slice * depth_pitch as usize + row * row_pitch as usize)
                    };
                    let destination =
                        slice * rows as usize * row_bytes as usize + row * row_bytes as usize;
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            source_row,
                            data.as_mut_ptr().add(destination),
                            row_bytes as usize,
                        );
                    }
                }
            }
            Ok(data)
        }
    }
}

unsafe extern "system" fn context_update_subresource(
    this: *mut c_void,
    destination: *mut c_void,
    destination_subresource: u32,
    destination_box: *const D3D11_BOX,
    source: *const c_void,
    source_row_pitch: u32,
    source_depth_pitch: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.UpdateSubresource)(
                wrapper.inner,
                unwrap_object_pointer(destination),
                destination_subresource,
                destination_box,
                source,
                source_row_pitch,
                source_depth_pitch,
            );
        }
        return;
    }
    let (inner, id, desc) = match resolve_resource(destination) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_box = if destination_box.is_null() {
        None
    } else {
        let rect = unsafe { &*destination_box };
        Some(Box3D {
            left: rect.left,
            top: rect.top,
            front: rect.front,
            right: rect.right,
            bottom: rect.bottom,
            back: rect.back,
        })
    };
    let data = match unsafe {
        canonical_update_data(
            &desc,
            destination_subresource,
            model_box.as_ref(),
            source,
            source_row_pitch,
            source_depth_pitch,
        )
    } {
        Ok(data) => data,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    touch_immediate_resources(wrapper, &[ObjectId::from_raw(id)]);
    unsafe {
        (vtable.UpdateSubresource)(
            wrapper.inner,
            inner as *mut c_void,
            destination_subresource,
            destination_box,
            source,
            source_row_pitch,
            source_depth_pitch,
        );
    }
    append_context_command(
        wrapper,
        md::Command::UpdateSubresource {
            destination: ObjectId::from_raw(id),
            destination_subresource,
            destination_box: model_box,
            data,
        },
    );
}

unsafe fn capture_mapped_data(
    desc: &md::ResourceDesc,
    subresource: u32,
    pointer: usize,
    row_pitch: u32,
    depth_pitch: u32,
) -> Result<Vec<u8>, String> {
    let source = pointer as *const c_void;
    if source.is_null() {
        return Err("Direct3D 11 mapped pointer is null".to_owned());
    }
    match &desc.kind {
        md::ResourceKind::Buffer(buffer) => Ok(unsafe {
            std::slice::from_raw_parts(source.cast::<u8>(), buffer.byte_width as usize)
        }
        .to_vec()),
        kind => {
            if let Some(layout) = crate::standard_swizzle::resource_layout_11(kind, subresource)? {
                let swizzled = usize::try_from(layout.swizzled_bytes()).map_err(|_| {
                    "Direct3D 11 standard swizzle mapping exceeds this host".to_owned()
                })?;
                let bytes = unsafe { std::slice::from_raw_parts(source.cast::<u8>(), swizzled) };
                return layout.unswizzle(bytes);
            }
            if let Some(layout) = planar_layout(kind)? {
                if subresource >= layout.layers {
                    return Err(format!(
                        "Direct3D 11 subresource {subresource} is out of range"
                    ));
                }
                let required = layout.planes.iter().map(|plane| plane.row_bytes).max();
                let pitch = if row_pitch == 0 {
                    layout.native_pitch()?
                } else {
                    row_pitch
                };
                if required.is_some_and(|minimum| pitch < minimum) {
                    return Err(format!(
                        "Direct3D 11 planar mapped row pitch {pitch} is smaller than the plane row size"
                    ));
                }
                let size =
                    usize::try_from(layout.layer_canonical_bytes(subresource)?).map_err(|_| {
                        "Direct3D 11 planar layer size does not fit this host".to_owned()
                    })?;
                let mut data = vec![0u8; size];
                let mut cursor = 0usize;
                for slice in layout.layer_slices(subresource) {
                    let base_rows = layout.native_row_base(slice)? as usize;
                    for row in 0..slice.rows as usize {
                        let source_row =
                            unsafe { source.cast::<u8>().add((base_rows + row) * pitch as usize) };
                        let row_bytes = slice.row_bytes as usize;
                        unsafe {
                            std::ptr::copy_nonoverlapping(
                                source_row,
                                data.as_mut_ptr().add(cursor),
                                row_bytes,
                            );
                        }
                        cursor += row_bytes;
                    }
                }
                return Ok(data);
            }
            let layouts = resource_layout(kind)?;
            let slice = layouts
                .iter()
                .find(|slice| slice.subresource == subresource)
                .ok_or_else(|| format!("Direct3D 11 subresource {subresource} is out of range"))?;
            let pitch = if row_pitch == 0 {
                slice.row_bytes
            } else {
                row_pitch
            };
            let slice_pitch = if depth_pitch == 0 {
                pitch
                    .checked_mul(slice.rows)
                    .ok_or_else(|| "Direct3D 11 depth pitch overflow".to_owned())?
            } else {
                depth_pitch
            };
            let mut data = vec![0u8; slice.len as usize];
            for layer in 0..slice.depth as usize {
                for row in 0..slice.rows as usize {
                    let source_row = unsafe {
                        source
                            .cast::<u8>()
                            .add(layer * slice_pitch as usize + row * pitch as usize)
                    };
                    let destination =
                        (layer * slice.rows as usize + row) * slice.row_bytes as usize;
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            source_row,
                            data.as_mut_ptr().add(destination),
                            slice.row_bytes as usize,
                        );
                    }
                }
            }
            Ok(data)
        }
    }
}

unsafe extern "system" fn context_map(
    this: *mut c_void,
    resource: *mut c_void,
    subresource: u32,
    map_type: D3D11_MAP,
    map_flags: u32,
    mapped: *mut D3D11_MAPPED_SUBRESOURCE,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        return unsafe {
            (vtable.Map)(
                wrapper.inner,
                unwrap_object_pointer(resource),
                subresource,
                map_type,
                map_flags,
                mapped,
            )
        };
    }
    let (inner, id) = match resolve_object(resource, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if map_type.0 != D3D11_MAP_READ.0 {
        prepare_context(wrapper);
        touch_immediate_resources(wrapper, &[ObjectId::from_raw(id)]);
    }
    let result = unsafe {
        (vtable.Map)(
            wrapper.inner,
            inner as *mut c_void,
            subresource,
            map_type,
            map_flags,
            mapped,
        )
    };
    if result.0 >= 0 && !mapped.is_null() && map_type.0 != D3D11_MAP_READ.0 {
        let mapped = unsafe { &*mapped };
        let mut guard = state();
        let desc = guard
            .resources
            .get(&id)
            .map(|resource| resource.desc.clone());
        let shadow = match desc {
            Some(desc) if mapped_snapshot_supported(&desc) => {
                match unsafe {
                    capture_mapped_data(
                        &desc,
                        subresource,
                        mapped.pData as usize,
                        mapped.RowPitch,
                        mapped.DepthPitch,
                    )
                } {
                    Ok(data) => Some(data),
                    Err(message) => {
                        drop(guard);
                        abort_capture(&message);
                    }
                }
            }
            _ => None,
        };
        guard.mapped.push(MappedWrite {
            resource: id,
            subresource,
            map_type: map_type.0 as u32,
            p_data: mapped.pData as usize,
            row_pitch: mapped.RowPitch,
            depth_pitch: mapped.DepthPitch,
            inner,
            shadow,
        });
    }
    result
}

unsafe extern "system" fn context_unmap(
    this: *mut c_void,
    resource: *mut c_void,
    subresource: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe { (vtable.Unmap)(wrapper.inner, unwrap_object_pointer(resource), subresource) };
        return;
    }
    let inner = unwrap_object_pointer(resource);
    let mut guard = state();
    let position = guard
        .mapped
        .iter()
        .position(|mapped| mapped.inner == inner as usize && mapped.subresource == subresource);
    let Some(position) = position else {
        unsafe { (vtable.Unmap)(wrapper.inner, inner, subresource) };
        return;
    };
    let mapped = guard.mapped.remove(position);
    let desc = guard
        .resources
        .get(&mapped.resource)
        .map(|resource| resource.desc.clone());
    let data = match desc {
        Some(desc) => match unsafe {
            capture_mapped_data(
                &desc,
                mapped.subresource,
                mapped.p_data,
                mapped.row_pitch,
                mapped.depth_pitch,
            )
        } {
            Ok(data) => Some(data),
            Err(message) => {
                drop(guard);
                abort_capture(&message);
            }
        },
        None => None,
    };
    if data.is_some() {
        crate::engine::com::bump_content_generation(
            &mut guard.content_generations,
            mapped.resource,
        );
    }
    unsafe { (vtable.Unmap)(wrapper.inner, inner, subresource) };
    drop(guard);
    if let Some(data) = data {
        append_context_command(
            wrapper,
            md::Command::MapWrite {
                resource: ObjectId::from_raw(mapped.resource),
                subresource: mapped.subresource,
                map_type: mapped.map_type,
                data,
            },
        );
    }
}

unsafe extern "system" fn context_resolve_subresource(
    this: *mut c_void,
    destination: *mut c_void,
    destination_subresource: u32,
    source: *mut c_void,
    source_subresource: u32,
    format: DXGI_FORMAT,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.ResolveSubresource)(
                wrapper.inner,
                unwrap_object_pointer(destination),
                destination_subresource,
                unwrap_object_pointer(source),
                source_subresource,
                format,
            );
        }
        return;
    }
    let (destination_inner, destination_id) = match resolve_object(destination, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let (source_inner, source_id) = match resolve_object(source, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    touch_immediate_resources(
        wrapper,
        &[
            ObjectId::from_raw(destination_id),
            ObjectId::from_raw(source_id),
        ],
    );
    unsafe {
        (vtable.ResolveSubresource)(
            wrapper.inner,
            destination_inner as *mut c_void,
            destination_subresource,
            source_inner as *mut c_void,
            source_subresource,
            format,
        );
    }
    append_context_command(
        wrapper,
        md::Command::ResolveSubresource {
            destination: ObjectId::from_raw(destination_id),
            destination_subresource,
            source: ObjectId::from_raw(source_id),
            source_subresource,
            format: format.0 as u32,
        },
    );
}

unsafe extern "system" fn context_generate_mips(this: *mut c_void, view: *mut c_void) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe { (vtable.GenerateMips)(wrapper.inner, unwrap_object_pointer(view)) };
        return;
    }
    let (inner, id) = match resolve_object(view, "shader resource view") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    touch_immediate_resources(wrapper, &[ObjectId::from_raw(id)]);
    unsafe { (vtable.GenerateMips)(wrapper.inner, inner as *mut c_void) };
    append_context_command(wrapper, md::Command::GenerateMips(ObjectId::from_raw(id)));
}

unsafe extern "system" fn context_clear_state(this: *mut c_void) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe { (vtable.ClearState)(wrapper.inner) };
        return;
    }
    prepare_context(wrapper);
    unsafe { (vtable.ClearState)(wrapper.inner) };
    append_context_command(wrapper, md::Command::ClearState);
}

unsafe extern "system" fn context_flush(this: *mut c_void) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe { (vtable.Flush)(wrapper.inner) };
        return;
    }
    prepare_context(wrapper);
    unsafe { (vtable.Flush)(wrapper.inner) };
    append_context_command(wrapper, md::Command::Flush);
}

unsafe extern "system" fn context_set_resource_min_lod(
    this: *mut c_void,
    resource: *mut c_void,
    min_lod: f32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.SetResourceMinLOD)(wrapper.inner, unwrap_object_pointer(resource), min_lod)
        };
        return;
    }
    let (inner, id) = match resolve_object(resource, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    unsafe { (vtable.SetResourceMinLOD)(wrapper.inner, inner as *mut c_void, min_lod) };
    append_context_command(
        wrapper,
        md::Command::SetResourceMinLOD {
            resource: ObjectId::from_raw(id),
            min_lod,
        },
    );
}

unsafe extern "system" fn context_get_resource_min_lod(
    this: *mut c_void,
    resource: *mut c_void,
) -> f32 {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    unsafe { (vtable.GetResourceMinLOD)(wrapper.inner, unwrap_object_pointer(resource)) }
}

unsafe fn context1_vtable(inner: *mut c_void) -> &'static ID3D11DeviceContext1_Vtbl {
    unsafe { &**(inner as *const *const ID3D11DeviceContext1_Vtbl) }
}

unsafe extern "system" fn context_set_stream_output_targets(
    this: *mut c_void,
    count: u32,
    buffers: *const *mut c_void,
    offsets: *const u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        let inners = inner_pointer_array(count, buffers);
        unsafe { (vtable.SOSetTargets)(wrapper.inner, count, inners.as_ptr(), offsets) };
        return;
    }
    let resolved = match resolve_object_list(0, count, buffers, "stream output buffer") {
        Ok(resolved) => resolved,
        Err(message) => abort_capture(&message),
    };
    let inners = inner_pointer_array(count, buffers);
    let mut targets = Vec::with_capacity(count as usize);
    let mut converted_offsets = Vec::with_capacity(count as usize);
    for (index, (_, id)) in resolved.into_iter().enumerate() {
        let offset = if offsets.is_null() {
            0
        } else {
            unsafe { *offsets.add(index) }
        };
        converted_offsets.push(offset);
        if let Some(id) = id {
            targets.push(Some(md::StreamOutputTarget {
                buffer: ObjectId::from_raw(id),
                offset,
            }));
        } else {
            targets.push(None);
        }
    }
    prepare_context(wrapper);
    unsafe {
        (vtable.SOSetTargets)(
            wrapper.inner,
            count,
            inners.as_ptr(),
            if offsets.is_null() {
                std::ptr::null()
            } else {
                converted_offsets.as_ptr()
            },
        );
    }
    append_context_command(wrapper, md::Command::SetStreamOutputTargets { targets });
}

unsafe extern "system" fn context_draw_auto(this: *mut c_void) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe { (vtable.DrawAuto)(wrapper.inner) };
        return;
    }
    prepare_context(wrapper);
    unsafe { (vtable.DrawAuto)(wrapper.inner) };
    append_context_command(wrapper, md::Command::DrawAuto);
}

unsafe extern "system" fn context_draw_instanced_indirect(
    this: *mut c_void,
    buffer: *mut c_void,
    offset: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.DrawInstancedIndirect)(wrapper.inner, unwrap_object_pointer(buffer), offset)
        };
        return;
    }
    let (inner, id) = match resolve_object(buffer, "indirect argument buffer") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    unsafe { (vtable.DrawInstancedIndirect)(wrapper.inner, inner as *mut c_void, offset) };
    append_context_command(
        wrapper,
        md::Command::DrawInstancedIndirect {
            buffer: ObjectId::from_raw(id),
            offset,
        },
    );
}

unsafe extern "system" fn context_draw_indexed_instanced_indirect(
    this: *mut c_void,
    buffer: *mut c_void,
    offset: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.DrawIndexedInstancedIndirect)(
                wrapper.inner,
                unwrap_object_pointer(buffer),
                offset,
            )
        };
        return;
    }
    let (inner, id) = match resolve_object(buffer, "indirect argument buffer") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    unsafe { (vtable.DrawIndexedInstancedIndirect)(wrapper.inner, inner as *mut c_void, offset) };
    append_context_command(
        wrapper,
        md::Command::DrawIndexedInstancedIndirect {
            buffer: ObjectId::from_raw(id),
            offset,
        },
    );
}

unsafe extern "system" fn context_dispatch_indirect(
    this: *mut c_void,
    buffer: *mut c_void,
    offset: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe { (vtable.DispatchIndirect)(wrapper.inner, unwrap_object_pointer(buffer), offset) };
        return;
    }
    let (inner, id) = match resolve_object(buffer, "indirect argument buffer") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    unsafe { (vtable.DispatchIndirect)(wrapper.inner, inner as *mut c_void, offset) };
    append_context_command(
        wrapper,
        md::Command::DispatchIndirect {
            buffer: ObjectId::from_raw(id),
            offset,
        },
    );
}

unsafe extern "system" fn context_copy_structure_count(
    this: *mut c_void,
    destination: *mut c_void,
    destination_offset: u32,
    source: *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.CopyStructureCount)(
                wrapper.inner,
                unwrap_object_pointer(destination),
                destination_offset,
                unwrap_object_pointer(source),
            )
        };
        return;
    }
    let (destination_inner, destination_id) = match resolve_object(destination, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let (source_inner, source_id) = match resolve_object(source, "unordered access view") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    touch_immediate_resources(
        wrapper,
        &[
            ObjectId::from_raw(destination_id),
            ObjectId::from_raw(source_id),
        ],
    );
    unsafe {
        (vtable.CopyStructureCount)(
            wrapper.inner,
            destination_inner as *mut c_void,
            destination_offset,
            source_inner as *mut c_void,
        );
    }
    append_context_command(
        wrapper,
        md::Command::CopyStructureCount {
            destination: ObjectId::from_raw(destination_id),
            destination_offset,
            source: ObjectId::from_raw(source_id),
        },
    );
}

unsafe extern "system" fn context_begin_query(this: *mut c_void, query: *mut c_void) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe { (vtable.Begin)(wrapper.inner, unwrap_object_pointer(query)) };
        return;
    }
    let (inner, id) = match resolve_object(query, "query") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    unsafe { (vtable.Begin)(wrapper.inner, inner as *mut c_void) };
    append_context_command(wrapper, md::Command::BeginQuery(ObjectId::from_raw(id)));
}

unsafe extern "system" fn context_end_query(this: *mut c_void, query: *mut c_void) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe { (vtable.End)(wrapper.inner, unwrap_object_pointer(query)) };
        return;
    }
    let (inner, id) = match resolve_object(query, "query") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    unsafe { (vtable.End)(wrapper.inner, inner as *mut c_void) };
    append_context_command(wrapper, md::Command::EndQuery(ObjectId::from_raw(id)));
}

unsafe extern "system" fn context_get_data(
    this: *mut c_void,
    query: *mut c_void,
    output: *mut c_void,
    data_size: u32,
    flags: u32,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if wrapper.object_id != 0 || state().finished {
        return unsafe {
            (vtable.GetData)(
                wrapper.inner,
                unwrap_object_pointer(query),
                output,
                data_size,
                flags,
            )
        };
    }
    let (inner, id) = match resolve_object(query, "query") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let result = unsafe {
        (vtable.GetData)(
            wrapper.inner,
            inner as *mut c_void,
            output,
            data_size,
            flags,
        )
    };
    if result.0 != 0 || output.is_null() || data_size == 0 {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let Some(query_type) = guard.queries.get(&id).map(|live| live.desc.query) else {
        return result;
    };
    let Some(data) = (unsafe { query_capture::copy_data(query_type, output, data_size) }) else {
        return result;
    };
    if let Some(active) = guard.active.as_mut() {
        active.queries.complete(id, query_type, data);
    }
    result
}

unsafe extern "system" fn context_set_predication(
    this: *mut c_void,
    predicate: *mut c_void,
    value: BOOL,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe { (vtable.SetPredication)(wrapper.inner, unwrap_object_pointer(predicate), value) };
        return;
    }
    let (inner, id) = match resolve_optional_object(predicate, "predicate") {
        Ok(Some((inner, id))) => (inner as *mut c_void, Some(ObjectId::from_raw(id))),
        Ok(None) => (std::ptr::null_mut(), None),
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    unsafe { (vtable.SetPredication)(wrapper.inner, inner, value) };
    append_context_command(
        wrapper,
        md::Command::SetPredication {
            predicate: id,
            value: value.as_bool(),
        },
    );
}

unsafe extern "system" fn context_execute_command_list(
    this: *mut c_void,
    command_list: *mut c_void,
    restore_state: BOOL,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.ExecuteCommandList)(
                wrapper.inner,
                unwrap_object_pointer(command_list),
                restore_state,
            )
        };
        return;
    }
    if command_list.is_null() {
        unsafe { (vtable.ExecuteCommandList)(wrapper.inner, std::ptr::null_mut(), restore_state) };
        return;
    }
    let (inner, id) = match resolve_object(command_list, "command list") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    let list_id = ObjectId::from_raw(id);
    let definition = if wrapper.object_id == 0 {
        let guard = state();
        if guard.finished {
            None
        } else {
            let mut accesses = Vec::new();
            reference::command_list_accesses(&guard.records, list_id, &mut accesses);
            let commands = guard.records.iter().rev().find_map(|record| match record {
                md::Record::CommandList { id, list } if *id == list_id => {
                    Some(list.commands.clone())
                }
                _ => None,
            });
            drop(guard);
            touch_accesses(&accesses);
            commands
        }
    } else {
        None
    };
    unsafe { (vtable.ExecuteCommandList)(wrapper.inner, inner as *mut c_void, restore_state) };
    if wrapper.object_id != 0 {
        append_context_command(
            wrapper,
            md::Command::ExecuteCommandList {
                list: list_id,
                restore_state: restore_state.as_bool(),
            },
        );
        return;
    }
    let Some(commands) = definition else {
        append_context_command(
            wrapper,
            md::Command::ExecuteCommandList {
                list: list_id,
                restore_state: restore_state.as_bool(),
            },
        );
        return;
    };
    let skip = match u32::try_from(commands.len() + 1) {
        Ok(skip) => skip,
        Err(_) => abort_capture("Direct3D 11 command list exceeds the event id range"),
    };
    append_context_command(
        wrapper,
        md::Command::BeginEvent {
            label: md::synthetic_command_list_label(list_id, restore_state.as_bool(), skip),
            data: md::SYNTHETIC_COMMAND_LIST_MARKER,
        },
    );
    for command in &commands {
        append_context_command(wrapper, command.clone());
    }
    append_context_command(wrapper, md::Command::EndEvent);
    let active = {
        let guard = state();
        guard
            .active
            .as_ref()
            .is_some_and(|active| active.frame == guard.frames + 1)
    };
    for command in commands {
        match command {
            md::Command::UpdateTileMappings { update } => {
                let operation = md::TileOperation::Update(update);
                note_pool_kind(&mut state(), &operation);
                if !active {
                    record_tile_operation(wrapper, operation);
                }
            }
            md::Command::CopyTileMappings { copy } => {
                if !active {
                    record_tile_operation(wrapper, md::TileOperation::Copy(copy));
                }
            }
            md::Command::ResizeTilePool {
                tile_pool,
                new_size,
            } => {
                update_live_pool_size(tile_pool.raw(), new_size);
                if !active {
                    record_tile_operation(
                        wrapper,
                        md::TileOperation::Resize {
                            tile_pool,
                            new_size,
                        },
                    );
                }
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn context_finish_command_list(
    this: *mut c_void,
    restore_state: BOOL,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context_vtable(wrapper.inner) };
    let result = unsafe { (vtable.FinishCommandList)(wrapper.inner, restore_state, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let Some(deferred) = guard.deferred_contexts.get_mut(&(wrapper.inner as usize)) else {
        return result;
    };
    let origin = deferred.id;
    let commands = std::mem::take(&mut deferred.commands);
    deferred.command_stacks.clear();
    let id = guard.next_id;
    guard.next_id += 1;
    guard.records.push(md::Record::CommandList {
        id: ObjectId::from_raw(id),
        list: md::CommandList {
            origin,
            restore_state: restore_state.as_bool(),
            commands,
        },
    });
    drop(guard);
    let wrapped = unsafe { wrap_object(raw, Kind::CommandList, id, table_for(Kind::CommandList)) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn context_copy_subresource_region1(
    this: *mut c_void,
    destination: *mut c_void,
    destination_subresource: u32,
    destination_x: u32,
    destination_y: u32,
    destination_z: u32,
    source: *mut c_void,
    source_subresource: u32,
    source_box: *const D3D11_BOX,
    copy_flags: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context1_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.CopySubresourceRegion1)(
                wrapper.inner,
                unwrap_object_pointer(destination),
                destination_subresource,
                destination_x,
                destination_y,
                destination_z,
                unwrap_object_pointer(source),
                source_subresource,
                source_box,
                copy_flags,
            );
        }
        return;
    }
    let (destination_inner, destination_id) = match resolve_object(destination, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let (source_inner, source_id) = match resolve_object(source, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_box = if source_box.is_null() {
        None
    } else {
        let rect = unsafe { &*source_box };
        Some(Box3D {
            left: rect.left,
            top: rect.top,
            front: rect.front,
            right: rect.right,
            bottom: rect.bottom,
            back: rect.back,
        })
    };
    prepare_context(wrapper);
    touch_immediate_resources(
        wrapper,
        &[
            ObjectId::from_raw(destination_id),
            ObjectId::from_raw(source_id),
        ],
    );
    unsafe {
        (vtable.CopySubresourceRegion1)(
            wrapper.inner,
            destination_inner as *mut c_void,
            destination_subresource,
            destination_x,
            destination_y,
            destination_z,
            source_inner as *mut c_void,
            source_subresource,
            source_box,
            copy_flags,
        );
    }
    append_context_command(
        wrapper,
        md::Command::CopySubresourceRegion1 {
            destination: ObjectId::from_raw(destination_id),
            destination_subresource,
            destination_x,
            destination_y,
            destination_z,
            source: ObjectId::from_raw(source_id),
            source_subresource,
            source_box: model_box,
            copy_flags,
        },
    );
}

unsafe extern "system" fn context_update_subresource1(
    this: *mut c_void,
    destination: *mut c_void,
    destination_subresource: u32,
    destination_box: *const D3D11_BOX,
    source: *const c_void,
    source_row_pitch: u32,
    source_depth_pitch: u32,
    copy_flags: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context1_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.UpdateSubresource1)(
                wrapper.inner,
                unwrap_object_pointer(destination),
                destination_subresource,
                destination_box,
                source,
                source_row_pitch,
                source_depth_pitch,
                copy_flags,
            );
        }
        return;
    }
    let (inner, id, desc) = match resolve_resource(destination) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_box = if destination_box.is_null() {
        None
    } else {
        let rect = unsafe { &*destination_box };
        Some(Box3D {
            left: rect.left,
            top: rect.top,
            front: rect.front,
            right: rect.right,
            bottom: rect.bottom,
            back: rect.back,
        })
    };
    let data = match unsafe {
        canonical_update_data(
            &desc,
            destination_subresource,
            model_box.as_ref(),
            source,
            source_row_pitch,
            source_depth_pitch,
        )
    } {
        Ok(data) => data,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    touch_immediate_resources(wrapper, &[ObjectId::from_raw(id)]);
    unsafe {
        (vtable.UpdateSubresource1)(
            wrapper.inner,
            inner as *mut c_void,
            destination_subresource,
            destination_box,
            source,
            source_row_pitch,
            source_depth_pitch,
            copy_flags,
        );
    }
    append_context_command(
        wrapper,
        md::Command::UpdateSubresource1 {
            destination: ObjectId::from_raw(id),
            destination_subresource,
            destination_box: model_box,
            data,
            copy_flags,
        },
    );
}

unsafe extern "system" fn context_discard_resource(this: *mut c_void, resource: *mut c_void) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context1_vtable(wrapper.inner) };
    if state().finished {
        unsafe { (vtable.DiscardResource)(wrapper.inner, unwrap_object_pointer(resource)) };
        return;
    }
    let (inner, id) = match resolve_object(resource, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    touch_immediate_resources(wrapper, &[ObjectId::from_raw(id)]);
    unsafe { (vtable.DiscardResource)(wrapper.inner, inner as *mut c_void) };
    append_context_command(
        wrapper,
        md::Command::DiscardResource(ObjectId::from_raw(id)),
    );
}

unsafe extern "system" fn context_discard_view(this: *mut c_void, view: *mut c_void) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context1_vtable(wrapper.inner) };
    if state().finished {
        unsafe { (vtable.DiscardView)(wrapper.inner, unwrap_object_pointer(view)) };
        return;
    }
    let (inner, id) = match resolve_object(view, "view") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    touch_immediate_resources(wrapper, &[ObjectId::from_raw(id)]);
    unsafe { (vtable.DiscardView)(wrapper.inner, inner as *mut c_void) };
    append_context_command(
        wrapper,
        md::Command::DiscardView {
            view: ObjectId::from_raw(id),
            rects: Vec::new(),
        },
    );
}

unsafe extern "system" fn context_discard_view1(
    this: *mut c_void,
    view: *mut c_void,
    rects: *const windows::Win32::Foundation::RECT,
    rect_count: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context1_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.DiscardView1)(
                wrapper.inner,
                unwrap_object_pointer(view),
                rects,
                rect_count,
            )
        };
        return;
    }
    let (inner, id) = match resolve_object(view, "view") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let mut converted = Vec::with_capacity(rect_count as usize);
    if !rects.is_null() {
        for index in 0..rect_count as usize {
            let rect = unsafe { &*rects.add(index) };
            converted.push(Rect {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            });
        }
    }
    prepare_context(wrapper);
    touch_immediate_resources(wrapper, &[ObjectId::from_raw(id)]);
    unsafe { (vtable.DiscardView1)(wrapper.inner, inner as *mut c_void, rects, rect_count) };
    append_context_command(
        wrapper,
        md::Command::DiscardView {
            view: ObjectId::from_raw(id),
            rects: converted,
        },
    );
}

unsafe extern "system" fn context_clear_view(
    this: *mut c_void,
    view: *mut c_void,
    color: *const f32,
    rects: *const windows::Win32::Foundation::RECT,
    rect_count: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context1_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.ClearView)(
                wrapper.inner,
                unwrap_object_pointer(view),
                color,
                rects,
                rect_count,
            )
        };
        return;
    }
    let (inner, id) = match resolve_object(view, "view") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if color.is_null() {
        abort_capture("Direct3D 11 ClearView received a null color");
    }
    let values = unsafe {
        let slice = std::slice::from_raw_parts(color, 4);
        [slice[0], slice[1], slice[2], slice[3]]
    };
    let mut converted = Vec::with_capacity(rect_count as usize);
    if !rects.is_null() {
        for index in 0..rect_count as usize {
            let rect = unsafe { &*rects.add(index) };
            converted.push(Rect {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            });
        }
    }
    prepare_context(wrapper);
    touch_immediate_resources(wrapper, &[ObjectId::from_raw(id)]);
    unsafe {
        (vtable.ClearView)(
            wrapper.inner,
            inner as *mut c_void,
            color,
            rects,
            rect_count,
        )
    };
    append_context_command(
        wrapper,
        md::Command::ClearView {
            view: ObjectId::from_raw(id),
            color: values,
            rects: converted,
        },
    );
}

unsafe fn invoke_set_constant_buffer_ranges(
    vtable: &ID3D11DeviceContext1_Vtbl,
    inner: *mut c_void,
    stage: md::ShaderStage,
    start_slot: u32,
    count: u32,
    buffers: *const *mut c_void,
    first: *const u32,
    num: *const u32,
) {
    unsafe {
        match stage {
            md::ShaderStage::Vertex => {
                (vtable.VSSetConstantBuffers1)(inner, start_slot, count, buffers, first, num)
            }
            md::ShaderStage::Pixel => {
                (vtable.PSSetConstantBuffers1)(inner, start_slot, count, buffers, first, num)
            }
            md::ShaderStage::Compute => {
                (vtable.CSSetConstantBuffers1)(inner, start_slot, count, buffers, first, num)
            }
            md::ShaderStage::Geometry => {
                (vtable.GSSetConstantBuffers1)(inner, start_slot, count, buffers, first, num)
            }
            md::ShaderStage::Hull => {
                (vtable.HSSetConstantBuffers1)(inner, start_slot, count, buffers, first, num)
            }
            md::ShaderStage::Domain => {
                (vtable.DSSetConstantBuffers1)(inner, start_slot, count, buffers, first, num)
            }
        }
    }
}

unsafe fn apply_set_constant_buffer_ranges(
    this: *mut c_void,
    start_slot: u32,
    count: u32,
    buffers: *const *mut c_void,
    first_constants: *const u32,
    num_constants: *const u32,
    stage: md::ShaderStage,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context1_vtable(wrapper.inner) };
    let inners = inner_pointer_array(count, buffers);
    if state().finished {
        unsafe {
            invoke_set_constant_buffer_ranges(
                vtable,
                wrapper.inner,
                stage,
                start_slot,
                count,
                inners.as_ptr(),
                first_constants,
                num_constants,
            );
        }
        return;
    }
    let resolved = match resolve_object_list(start_slot, count, buffers, "constant buffer") {
        Ok(resolved) => resolved,
        Err(message) => abort_capture(&message),
    };
    let ids = resolved
        .into_iter()
        .map(|(_, id)| id.map(ObjectId::from_raw))
        .collect();
    let first = if first_constants.is_null() {
        vec![0u32; count as usize]
    } else {
        (0..count as usize)
            .map(|index| unsafe { *first_constants.add(index) })
            .collect()
    };
    let num = if num_constants.is_null() {
        vec![u32::MAX; count as usize]
    } else {
        (0..count as usize)
            .map(|index| unsafe { *num_constants.add(index) })
            .collect()
    };
    prepare_context(wrapper);
    unsafe {
        invoke_set_constant_buffer_ranges(
            vtable,
            wrapper.inner,
            stage,
            start_slot,
            count,
            inners.as_ptr(),
            first.as_ptr(),
            num.as_ptr(),
        );
    }
    append_context_command(
        wrapper,
        md::Command::SetConstantBufferRanges {
            stage,
            start_slot,
            buffers: ids,
            first_constants: first,
            num_constants: num,
        },
    );
}

macro_rules! constant_range_setter {
    ($name:ident, $stage:ident) => {
        unsafe extern "system" fn $name(
            this: *mut c_void,
            start_slot: u32,
            count: u32,
            buffers: *const *mut c_void,
            first_constants: *const u32,
            num_constants: *const u32,
        ) {
            unsafe {
                apply_set_constant_buffer_ranges(
                    this,
                    start_slot,
                    count,
                    buffers,
                    first_constants,
                    num_constants,
                    md::ShaderStage::$stage,
                );
            }
        }
    };
}

constant_range_setter!(context_vs_set_constant_buffer_ranges, Vertex);
constant_range_setter!(context_ps_set_constant_buffer_ranges, Pixel);
constant_range_setter!(context_cs_set_constant_buffer_ranges, Compute);
constant_range_setter!(context_gs_set_constant_buffer_ranges, Geometry);
constant_range_setter!(context_hs_set_constant_buffer_ranges, Hull);
constant_range_setter!(context_ds_set_constant_buffer_ranges, Domain);

fn guid_bytes(guid: &GUID) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    unsafe {
        std::ptr::copy_nonoverlapping((guid as *const GUID).cast::<u8>(), bytes.as_mut_ptr(), 16);
    }
    bytes
}

fn tile_coordinate_from_windows(value: &D3D11_TILED_RESOURCE_COORDINATE) -> md::TileCoordinate {
    md::TileCoordinate {
        x: value.X,
        y: value.Y,
        z: value.Z,
        subresource: value.Subresource,
    }
}

fn tile_region_from_windows(value: &D3D11_TILE_REGION_SIZE) -> md::TileRegionSize {
    md::TileRegionSize {
        num_tiles: value.NumTiles,
        use_box: value.bUseBox.as_bool(),
        width: value.Width,
        height: value.Height,
        depth: value.Depth,
    }
}

fn tile_operation_command(operation: md::TileOperation) -> md::Command {
    match operation {
        md::TileOperation::Update(update) => md::Command::UpdateTileMappings { update },
        md::TileOperation::Copy(copy) => md::Command::CopyTileMappings { copy },
        md::TileOperation::Resize {
            tile_pool,
            new_size,
        } => md::Command::ResizeTilePool {
            tile_pool,
            new_size,
        },
    }
}

fn record_tile_operation(wrapper: &Wrapper, operation: md::TileOperation) {
    if wrapper.object_id == 0 {
        let mut guard = state();
        if guard.finished {
            return;
        }
        note_pool_kind(&mut guard, &operation);
        let frame = guard.frames + 1;
        if guard
            .active
            .as_ref()
            .is_some_and(|active| active.frame == frame)
        {
            let command = tile_operation_command(operation);
            let stack = guard.capture_stack();
            if let Some(active) = guard.active.as_mut() {
                active.commands.push(command);
                active.command_stacks.push(stack);
            }
        } else {
            let frame = guard.frames;
            guard
                .records
                .push(md::Record::TileOperation { frame, operation });
        }
    } else {
        append_context_command(wrapper, tile_operation_command(operation));
    }
}

fn resource_total_tiles(device_inner: usize, resource_inner: usize) -> Result<u32, String> {
    if device_inner == 0 {
        return Err("Direct3D 11 device is not recorded".to_owned());
    }
    let device2 =
        unsafe { raw_query_interface_iid(device_inner as *mut c_void, &ID3D11Device2::IID) };
    if device2.is_null() {
        return Err("Direct3D 11 GetResourceTiling requires ID3D11Device2".to_owned());
    }
    let vtable = unsafe { &**(device2 as *const *const ID3D11Device2_Vtbl) };
    let mut total = 0u32;
    unsafe {
        (vtable.GetResourceTiling)(
            device2,
            resource_inner as *mut c_void,
            &mut total,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
        );
        raw_release(device2);
    }
    if total == 0 {
        return Err("Direct3D 11 tiled resource reports zero tiles".to_owned());
    }
    Ok(total)
}

fn update_live_pool_size(tile_pool: u32, new_size: u64) {
    let Ok(size) = u32::try_from(new_size) else {
        abort_capture("Direct3D 11 tile pool size exceeds u32");
    };
    let mut guard = state();
    if guard.finished {
        return;
    }
    if let Some(resource) = guard.resources.get_mut(&tile_pool)
        && let md::ResourceKind::Buffer(buffer) = &mut resource.desc.kind
    {
        buffer.byte_width = size;
    }
}

unsafe fn shared_resource_desc(raw: *mut c_void) -> Result<(md::ResourceDesc, Kind), String> {
    let buffer_ptr = unsafe { raw_query_interface_iid(raw, &ID3D11Buffer::IID) };
    if !buffer_ptr.is_null() {
        let vtable = unsafe { &**(buffer_ptr as *const *const ID3D11Buffer_Vtbl) };
        let mut desc = D3D11_BUFFER_DESC::default();
        unsafe { (vtable.GetDesc)(buffer_ptr, &mut desc) };
        unsafe { raw_release(buffer_ptr) };
        let model = translate::buffer_desc_from_windows(&desc);
        return Ok((
            md::ResourceDesc {
                kind: md::ResourceKind::Buffer(model),
                initial: None,
            },
            Kind::Buffer,
        ));
    }
    let texture1d_ptr = unsafe { raw_query_interface_iid(raw, &ID3D11Texture1D::IID) };
    if !texture1d_ptr.is_null() {
        let vtable = unsafe { &**(texture1d_ptr as *const *const ID3D11Texture1D_Vtbl) };
        let mut desc = D3D11_TEXTURE1D_DESC::default();
        unsafe { (vtable.GetDesc)(texture1d_ptr, &mut desc) };
        unsafe { raw_release(texture1d_ptr) };
        let model = translate::texture1d_desc_from_windows(&desc);
        let kind = md::ResourceKind::Texture1D(model);
        validate_texture_format(&kind)?;
        return Ok((
            md::ResourceDesc {
                kind,
                initial: None,
            },
            Kind::Texture1D,
        ));
    }
    let texture2d_ptr = unsafe { raw_query_interface_iid(raw, &ID3D11Texture2D::IID) };
    if !texture2d_ptr.is_null() {
        let vtable = unsafe { &**(texture2d_ptr as *const *const ID3D11Texture2D_Vtbl) };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { (vtable.GetDesc)(texture2d_ptr, &mut desc) };
        unsafe { raw_release(texture2d_ptr) };
        let model = translate::texture2d_desc_from_windows(&desc);
        let kind = md::ResourceKind::Texture2D(model);
        validate_texture_format(&kind)?;
        return Ok((
            md::ResourceDesc {
                kind,
                initial: None,
            },
            Kind::Texture2D,
        ));
    }
    let texture3d_ptr = unsafe { raw_query_interface_iid(raw, &ID3D11Texture3D::IID) };
    if !texture3d_ptr.is_null() {
        let vtable = unsafe { &**(texture3d_ptr as *const *const ID3D11Texture3D_Vtbl) };
        let mut desc = D3D11_TEXTURE3D_DESC::default();
        unsafe { (vtable.GetDesc)(texture3d_ptr, &mut desc) };
        unsafe { raw_release(texture3d_ptr) };
        let model = translate::texture3d_desc_from_windows(&desc);
        let kind = md::ResourceKind::Texture3D(model);
        validate_texture_format(&kind)?;
        return Ok((
            md::ResourceDesc {
                kind,
                initial: None,
            },
            Kind::Texture3D,
        ));
    }
    Err("Direct3D 11 shared resource has no supported resource interface".to_owned())
}

fn resource_kind_of(desc: &md::ResourceDesc) -> Kind {
    match &desc.kind {
        md::ResourceKind::Buffer(_) => Kind::Buffer,
        md::ResourceKind::Texture1D(_) => Kind::Texture1D,
        md::ResourceKind::Texture2D(_) => Kind::Texture2D,
        md::ResourceKind::Texture3D(_) => Kind::Texture3D,
    }
}

unsafe fn canonical_resource_interface(raw: *mut c_void, kind: Kind) -> *mut c_void {
    let iid = match kind {
        Kind::Buffer => ID3D11Buffer::IID,
        Kind::Texture1D => ID3D11Texture1D::IID,
        Kind::Texture2D => ID3D11Texture2D::IID,
        Kind::Texture3D => ID3D11Texture3D::IID,
        _ => return raw,
    };
    let canonical = unsafe { raw_query_interface_iid(raw, &iid) };
    if canonical.is_null() {
        return raw;
    }
    unsafe { raw_release(raw) };
    canonical
}

unsafe fn wrap_shared_resource(
    guard: &mut State,
    raw: *mut c_void,
    shared: Option<SharedTarget>,
    description: &str,
) -> *mut c_void {
    if let Some(SharedTarget::Resource(id)) = shared
        && let Some(entry) = guard.resources.get(&id)
    {
        let kind = resource_kind_of(&entry.desc);
        let raw = unsafe { canonical_resource_interface(raw, kind) };
        guard.objects.insert(raw as usize, id);
        return unsafe { wrap_object(raw, kind, id, table_for(kind)) };
    }
    let (desc, kind) = match unsafe { shared_resource_desc(raw) } {
        Ok(value) => value,
        Err(message) => abort_capture(&format!(
            "Direct3D 11 {description} returned a resource capture cannot describe: {message}"
        )),
    };
    if let md::ResourceKind::Buffer(buffer) = &desc.kind
        && buffer.misc_flags & UNSUPPORTED_MISC_FLAGS != 0
    {
        abort_capture(&format!(
            "Direct3D 11 {description} returned a buffer with unsupported misc flags 0x{:x}",
            buffer.misc_flags
        ));
    }
    let raw = unsafe { canonical_resource_interface(raw, kind) };
    let (_, wrapped) = register_resource_locked(guard, raw, desc, kind);
    guard.records.push(md::Record::Warning(format!(
        "Direct3D 11 {description} imported a shared resource created outside the captured device; replay recreates it locally from captured content"
    )));
    wrapped
}

unsafe extern "system" fn device_create_counter(
    this: *mut c_void,
    desc: *const D3D11_COUNTER_DESC,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    if state().finished {
        return unsafe { (vtable.CreateCounter)(wrapper.inner, desc, output) };
    }
    let result = unsafe { (vtable.CreateCounter)(wrapper.inner, desc, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let raw_desc = unsafe {
        let counter_vtable = &**(raw as *const *const ID3D11Counter_Vtbl);
        let mut raw_desc = D3D11_COUNTER_DESC::default();
        (counter_vtable.GetDesc)(raw, &mut raw_desc);
        raw_desc
    };
    let counter = md::CounterDesc {
        counter: raw_desc.Counter.0 as u32,
        misc_flags: raw_desc.MiscFlags,
    };
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::Counter, |id| md::Record::Counter {
            id,
            desc: counter,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_context_state(
    this: *mut c_void,
    flags: u32,
    feature_levels: *const D3D_FEATURE_LEVEL,
    feature_level_count: u32,
    sdk_version: u32,
    emulated_interface: *const GUID,
    chosen_feature_level: *mut D3D_FEATURE_LEVEL,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device1_Vtbl) };
    let result = unsafe {
        (vtable.CreateDeviceContextState)(
            wrapper.inner,
            flags,
            feature_levels,
            feature_level_count,
            sdk_version,
            emulated_interface,
            chosen_feature_level,
            output,
        )
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let levels = if feature_levels.is_null() || feature_level_count == 0 {
        Vec::new()
    } else {
        (0..feature_level_count as usize)
            .map(|index| unsafe { (*feature_levels.add(index)).0 as u32 })
            .collect()
    };
    let interface = if emulated_interface.is_null() {
        None
    } else {
        Some(guid_bytes(unsafe { &*emulated_interface }))
    };
    let chosen = if chosen_feature_level.is_null() {
        0
    } else {
        unsafe { (*chosen_feature_level).0 as u32 }
    };
    let desc = md::ContextStateDesc {
        flags,
        feature_levels: levels,
        sdk_version,
        emulated_interface: interface,
        chosen_feature_level: chosen,
    };
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::ContextState, |id| md::Record::ContextState {
            id,
            desc,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_fence(
    this: *mut c_void,
    initial_value: u64,
    flags: D3D11_FENCE_FLAG,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device5_Vtbl) };
    let result = unsafe { (vtable.CreateFence)(wrapper.inner, initial_value, flags, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let desc = md::FenceDesc {
        initial_value,
        flags: flags.0 as u32,
        shared: false,
    };
    let wrapped =
        unsafe { wrap_recorded_object(raw, Kind::Fence, |id| md::Record::Fence { id, desc }) };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_open_shared_fence(
    this: *mut c_void,
    handle: HANDLE,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let shared = {
        let guard = state();
        guard.shared_handles.get(&(2, handle.0 as usize)).copied()
    };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device5_Vtbl) };
    let result = unsafe { (vtable.OpenSharedFence)(wrapper.inner, handle, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let wrapped = if let Some(SharedTarget::Fence(id)) = shared {
        let mut guard = state();
        guard.objects.insert(raw as usize, id);
        drop(guard);
        unsafe { wrap_object(raw, Kind::Fence, id, table_for(Kind::Fence)) }
    } else {
        let fence_ptr = unsafe { raw_query_interface_iid(raw, &ID3D11Fence::IID) };
        if fence_ptr.is_null() {
            abort_capture("Direct3D 11 OpenSharedFence returned a non-fence interface");
        }
        let fence_vtable = unsafe { &**(fence_ptr as *const *const ID3D11Fence_Vtbl) };
        let completed = unsafe { (fence_vtable.GetCompletedValue)(fence_ptr) };
        unsafe { raw_release(fence_ptr) };
        let desc = md::FenceDesc {
            initial_value: completed,
            flags: 0,
            shared: true,
        };
        let wrapped =
            unsafe { wrap_recorded_object(raw, Kind::Fence, |id| md::Record::Fence { id, desc }) };
        let mut guard = state();
        guard.records.push(md::Record::Warning(
            "Direct3D 11 OpenSharedFence imported a fence created outside the captured device; replay recreates it from its completed value".to_owned(),
        ));
        drop(guard);
        wrapped
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_open_shared_resource(
    this: *mut c_void,
    handle: HANDLE,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let shared = {
        let guard = state();
        guard.shared_handles.get(&(0, handle.0 as usize)).copied()
    };
    let vtable = unsafe { device_vtable(wrapper.inner) };
    let result = unsafe { (vtable.OpenSharedResource)(wrapper.inner, handle, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let wrapped = unsafe { wrap_shared_resource(&mut guard, raw, shared, "OpenSharedResource") };
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_open_shared_resource1(
    this: *mut c_void,
    handle: HANDLE,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let shared = {
        let guard = state();
        guard.shared_handles.get(&(1, handle.0 as usize)).copied()
    };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device1_Vtbl) };
    let result = unsafe { (vtable.OpenSharedResource1)(wrapper.inner, handle, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let wrapped = unsafe { wrap_shared_resource(&mut guard, raw, shared, "OpenSharedResource1") };
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_open_shared_resource_by_name(
    this: *mut c_void,
    name: PCWSTR,
    access: u32,
    riid: *const GUID,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let units = wide_units(name);
    let shared = {
        let guard = state();
        guard.shared_names.get(&(0, units)).copied()
    };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device1_Vtbl) };
    let result =
        unsafe { (vtable.OpenSharedResourceByName)(wrapper.inner, name, access, riid, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let wrapped =
        unsafe { wrap_shared_resource(&mut guard, raw, shared, "OpenSharedResourceByName") };
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_shader_resource_view1(
    this: *mut c_void,
    resource: *mut c_void,
    desc: *const D3D11_SHADER_RESOURCE_VIEW_DESC1,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (resource_inner, resource_id) = match resolve_object(resource, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if state().finished {
        let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device3_Vtbl) };
        return unsafe {
            (vtable.CreateShaderResourceView1)(
                wrapper.inner,
                resource_inner as *mut c_void,
                desc,
                output,
            )
        };
    }
    if desc.is_null() {
        return unsafe {
            device_create_shader_resource_view(this, resource, std::ptr::null(), output)
        };
    }
    let view = match translate::shader_resource_view1_from_windows(
        ObjectId::from_raw(resource_id),
        unsafe { &*desc },
    ) {
        Ok(view) => view,
        Err(message) => abort_capture(&message),
    };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device3_Vtbl) };
    let result = unsafe {
        (vtable.CreateShaderResourceView1)(
            wrapper.inner,
            resource_inner as *mut c_void,
            desc,
            output,
        )
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::ShaderResourceView, |id| md::Record::View {
            id,
            view,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_unordered_access_view1(
    this: *mut c_void,
    resource: *mut c_void,
    desc: *const D3D11_UNORDERED_ACCESS_VIEW_DESC1,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (resource_inner, resource_id) = match resolve_object(resource, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if state().finished {
        let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device3_Vtbl) };
        return unsafe {
            (vtable.CreateUnorderedAccessView1)(
                wrapper.inner,
                resource_inner as *mut c_void,
                desc,
                output,
            )
        };
    }
    if desc.is_null() {
        return unsafe {
            device_create_unordered_access_view(this, resource, std::ptr::null(), output)
        };
    }
    let view = match translate::unordered_access_view1_from_windows(
        ObjectId::from_raw(resource_id),
        unsafe { &*desc },
    ) {
        Ok(view) => view,
        Err(message) => abort_capture(&message),
    };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device3_Vtbl) };
    let result = unsafe {
        (vtable.CreateUnorderedAccessView1)(
            wrapper.inner,
            resource_inner as *mut c_void,
            desc,
            output,
        )
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::UnorderedAccessView, |id| md::Record::View {
            id,
            view,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_render_target_view1(
    this: *mut c_void,
    resource: *mut c_void,
    desc: *const D3D11_RENDER_TARGET_VIEW_DESC1,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let (resource_inner, resource_id) = match resolve_object(resource, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    if state().finished {
        let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device3_Vtbl) };
        return unsafe {
            (vtable.CreateRenderTargetView1)(
                wrapper.inner,
                resource_inner as *mut c_void,
                desc,
                output,
            )
        };
    }
    if desc.is_null() {
        return unsafe {
            device_create_render_target_view(this, resource, std::ptr::null(), output)
        };
    }
    let view =
        match translate::render_target_view1_from_windows(ObjectId::from_raw(resource_id), unsafe {
            &*desc
        }) {
            Ok(view) => view,
            Err(message) => abort_capture(&message),
        };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device3_Vtbl) };
    let result = unsafe {
        (vtable.CreateRenderTargetView1)(wrapper.inner, resource_inner as *mut c_void, desc, output)
    };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let wrapped = unsafe {
        wrap_recorded_object(raw, Kind::RenderTargetView, |id| md::Record::View {
            id,
            view,
        })
    };
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_texture2d1(
    this: *mut c_void,
    desc: *const D3D11_TEXTURE2D_DESC1,
    initial: *const D3D11_SUBRESOURCE_DATA,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device3_Vtbl) };
    if desc.is_null() || state().finished {
        return unsafe { (vtable.CreateTexture2D1)(wrapper.inner, desc, initial, output) };
    }
    let original_desc = unsafe { *desc };
    let mut adjusted = original_desc;
    let changed = msaa::adjust_creation_desc1(&mut adjusted);
    let call_desc = if changed { &adjusted } else { desc };
    let result = unsafe { (vtable.CreateTexture2D1)(wrapper.inner, call_desc, initial, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let model = translate::texture2d_desc1_from_windows(&original_desc);
    if model.misc_flags & UNSUPPORTED_MISC_FLAGS != 0 {
        abort_capture(&format!(
            "Direct3D 11 texture misc flags 0x{:x} are not supported yet",
            model.misc_flags
        ));
    }
    let kind = md::ResourceKind::Texture2D(model);
    if let Err(message) =
        validate_texture_format(&kind).and_then(|_| validate_texture_layout(&kind))
    {
        abort_capture(&message);
    }
    let initial = if model.sample_count > 1 {
        None
    } else {
        match unsafe { texture_initial_data(&kind, initial) } {
            Ok(initial) => initial,
            Err(message) => abort_capture(&message),
        }
    };
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let (_, wrapped) = register_resource_locked(
        &mut guard,
        raw,
        md::ResourceDesc { kind, initial },
        Kind::Texture2D,
    );
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_create_texture3d1(
    this: *mut c_void,
    desc: *const D3D11_TEXTURE3D_DESC1,
    initial: *const D3D11_SUBRESOURCE_DATA,
    output: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device3_Vtbl) };
    if desc.is_null() || state().finished {
        return unsafe { (vtable.CreateTexture3D1)(wrapper.inner, desc, initial, output) };
    }
    let result = unsafe { (vtable.CreateTexture3D1)(wrapper.inner, desc, initial, output) };
    if result.0 < 0 || output.is_null() {
        return result;
    }
    let raw = unsafe { *output };
    if raw.is_null() || state().finished {
        return result;
    }
    let model = translate::texture3d_desc1_from_windows(unsafe { &*desc });
    if model.misc_flags & UNSUPPORTED_MISC_FLAGS != 0 {
        abort_capture(&format!(
            "Direct3D 11 texture misc flags 0x{:x} are not supported yet",
            model.misc_flags
        ));
    }
    let kind = md::ResourceKind::Texture3D(model);
    if let Err(message) =
        validate_texture_format(&kind).and_then(|_| validate_texture_layout(&kind))
    {
        abort_capture(&message);
    }
    let initial = match unsafe { texture_initial_data(&kind, initial) } {
        Ok(initial) => initial,
        Err(message) => abort_capture(&message),
    };
    let mut guard = state();
    if guard.finished {
        return result;
    }
    let (_, wrapped) = register_resource_locked(
        &mut guard,
        raw,
        md::ResourceDesc { kind, initial },
        Kind::Texture3D,
    );
    drop(guard);
    unsafe { *output = wrapped };
    result
}

unsafe extern "system" fn device_write_to_subresource(
    this: *mut c_void,
    resource: *mut c_void,
    subresource: u32,
    destination_box: *const D3D11_BOX,
    data: *const c_void,
    row_pitch: u32,
    depth_pitch: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device3_Vtbl) };
    if state().finished {
        unsafe {
            (vtable.WriteToSubresource)(
                wrapper.inner,
                unwrap_object_pointer(resource),
                subresource,
                destination_box,
                data,
                row_pitch,
                depth_pitch,
            );
        }
        return;
    }
    let (inner, id, desc) = match resolve_resource(resource) {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let model_box = if destination_box.is_null() {
        None
    } else {
        let rect = unsafe { &*destination_box };
        Some(Box3D {
            left: rect.left,
            top: rect.top,
            front: rect.front,
            right: rect.right,
            bottom: rect.bottom,
            back: rect.back,
        })
    };
    let canonical = match unsafe {
        canonical_update_data(
            &desc,
            subresource,
            model_box.as_ref(),
            data,
            row_pitch,
            depth_pitch,
        )
    } {
        Ok(canonical) => canonical,
        Err(message) => abort_capture(&message),
    };
    touch_active_resources(&[ObjectId::from_raw(id)]);
    unsafe {
        (vtable.WriteToSubresource)(
            wrapper.inner,
            inner as *mut c_void,
            subresource,
            destination_box,
            data,
            row_pitch,
            depth_pitch,
        );
    }
    {
        let mut guard = state();
        if !guard.finished {
            crate::engine::com::bump_content_generation(&mut guard.content_generations, id);
        }
    }
    append_active_command(md::Command::WriteSubresource {
        resource: ObjectId::from_raw(id),
        subresource,
        destination_box: model_box,
        data: canonical,
    });
}

unsafe extern "system" fn device_read_from_subresource(
    this: *mut c_void,
    destination_data: *mut c_void,
    destination_row_pitch: u32,
    destination_depth_pitch: u32,
    resource: *mut c_void,
    subresource: u32,
    source_box: *const D3D11_BOX,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11Device3_Vtbl) };
    if state().finished {
        unsafe {
            (vtable.ReadFromSubresource)(
                wrapper.inner,
                destination_data,
                destination_row_pitch,
                destination_depth_pitch,
                unwrap_object_pointer(resource),
                subresource,
                source_box,
            );
        }
        return;
    }
    let (inner, _) = match resolve_object(resource, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    unsafe {
        (vtable.ReadFromSubresource)(
            wrapper.inner,
            destination_data,
            destination_row_pitch,
            destination_depth_pitch,
            inner as *mut c_void,
            subresource,
            source_box,
        );
    }
}

unsafe extern "system" fn context_swap_device_context_state(
    this: *mut c_void,
    state_pointer: *mut c_void,
    previous: *mut *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { context1_vtable(wrapper.inner) };
    if state().finished {
        unsafe {
            (vtable.SwapDeviceContextState)(
                wrapper.inner,
                unwrap_object_pointer(state_pointer),
                previous,
            );
        }
        return;
    }
    if state_pointer.is_null() {
        unsafe { (vtable.SwapDeviceContextState)(wrapper.inner, std::ptr::null_mut(), previous) };
        return;
    }
    let (inner, id) = match resolve_object(state_pointer, "context state") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    unsafe {
        (vtable.SwapDeviceContextState)(wrapper.inner, inner as *mut c_void, previous);
    }
    let mut previous_id = None;
    if !previous.is_null() {
        let raw_previous = unsafe { *previous };
        if !raw_previous.is_null() {
            let mut guard = state();
            if !guard.finished {
                let existing = guard.objects.get(&(raw_previous as usize)).copied();
                let resolved_previous = match existing {
                    Some(previous_id) => previous_id,
                    None => {
                        let feature_level =
                            unsafe { device_feature_level(guard.device_inner as *mut c_void) };
                        let id = guard.next_id;
                        guard.next_id += 1;
                        guard.objects.insert(raw_previous as usize, id);
                        guard.records.push(md::Record::ContextState {
                            id: ObjectId::from_raw(id),
                            desc: md::ContextStateDesc {
                                flags: 0,
                                feature_levels: vec![feature_level],
                                sdk_version: D3D11_SDK_VERSION,
                                emulated_interface: Some(guid_bytes(&ID3D11Device::IID)),
                                chosen_feature_level: feature_level,
                            },
                        });
                        id
                    }
                };
                drop(guard);
                let wrapped = unsafe {
                    wrap_object(
                        raw_previous,
                        Kind::ContextState,
                        resolved_previous,
                        table_for(Kind::ContextState),
                    )
                };
                unsafe { *previous = wrapped };
                previous_id = Some(ObjectId::from_raw(resolved_previous));
            }
        }
    }
    if wrapper.object_id == 0 {
        append_context_command(
            wrapper,
            md::Command::SwapDeviceContextState {
                state: ObjectId::from_raw(id),
                previous: previous_id,
            },
        );
    }
}

unsafe extern "system" fn context_update_tile_mappings(
    this: *mut c_void,
    resource: *mut c_void,
    num_regions: u32,
    region_starts: *const D3D11_TILED_RESOURCE_COORDINATE,
    region_sizes: *const D3D11_TILE_REGION_SIZE,
    tile_pool: *mut c_void,
    num_ranges: u32,
    range_flags: *const u32,
    pool_offsets: *const u32,
    tile_counts: *const u32,
    flags: u32,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11DeviceContext2_Vtbl) };
    if state().finished {
        let pool_inner = unwrap_object_pointer(tile_pool);
        return unsafe {
            (vtable.UpdateTileMappings)(
                wrapper.inner,
                unwrap_object_pointer(resource),
                num_regions,
                region_starts,
                region_sizes,
                pool_inner,
                num_ranges,
                range_flags,
                pool_offsets,
                tile_counts,
                flags,
            )
        };
    }
    let (resource_inner, resource_id) = match resolve_object(resource, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let (pool_inner, pool_id) = match resolve_optional_object(tile_pool, "tile pool") {
        Ok(Some((inner, id))) => (inner as *mut c_void, Some(ObjectId::from_raw(id))),
        Ok(None) => (std::ptr::null_mut(), None),
        Err(message) => abort_capture(&message),
    };
    let device_inner = state().device_inner;
    prepare_context(wrapper);
    let mut touch_ids = vec![ObjectId::from_raw(resource_id)];
    touch_ids.extend(pool_id);
    touch_immediate_resources(wrapper, &touch_ids);
    let result = unsafe {
        (vtable.UpdateTileMappings)(
            wrapper.inner,
            resource_inner as *mut c_void,
            num_regions,
            region_starts,
            region_sizes,
            pool_inner,
            num_ranges,
            range_flags,
            pool_offsets,
            tile_counts,
            flags,
        )
    };
    if result.0 < 0 {
        return result;
    }
    if num_regions != 0 && region_starts.is_null() && num_regions != 1 {
        abort_capture("Direct3D 11 UpdateTileMappings accepted multiple null region starts");
    }
    let whole_resource = num_regions == 1 && region_starts.is_null() && region_sizes.is_null();
    let mut regions = Vec::with_capacity(num_regions as usize);
    let mut total_region_tiles = 0u64;
    for index in 0..num_regions as usize {
        let start = if region_starts.is_null() {
            md::TileCoordinate {
                x: 0,
                y: 0,
                z: 0,
                subresource: 0,
            }
        } else {
            tile_coordinate_from_windows(unsafe { &*region_starts.add(index) })
        };
        let size = if !region_sizes.is_null() {
            tile_region_from_windows(unsafe { &*region_sizes.add(index) })
        } else if whole_resource {
            let tiles = resource_total_tiles(device_inner, resource_inner)
                .unwrap_or_else(|message| abort_capture(&message));
            md::TileRegionSize {
                num_tiles: tiles,
                use_box: false,
                width: 0,
                height: 0,
                depth: 0,
            }
        } else {
            md::TileRegionSize {
                num_tiles: 1,
                use_box: false,
                width: 0,
                height: 0,
                depth: 0,
            }
        };
        let count = size
            .tile_count()
            .unwrap_or_else(|| abort_capture("Direct3D 11 tile region size overflows"));
        total_region_tiles = total_region_tiles
            .checked_add(count)
            .unwrap_or_else(|| abort_capture("Direct3D 11 tile region total overflows"));
        regions.push(md::TileMappingRegion { start, size });
    }
    let mut ranges = Vec::with_capacity(num_ranges as usize);
    for index in 0..num_ranges as usize {
        let range_flags = if range_flags.is_null() {
            0
        } else {
            unsafe { *range_flags.add(index) }
        };
        let tile_count = if !tile_counts.is_null() {
            unsafe { *tile_counts.add(index) }
        } else if num_ranges == 1 {
            u32::try_from(total_region_tiles)
                .unwrap_or_else(|_| abort_capture("Direct3D 11 tile count exceeds u32"))
        } else {
            abort_capture(
                "Direct3D 11 UpdateTileMappings accepted null tile counts for multiple ranges",
            );
        };
        let tile_pool_start_offset = if pool_offsets.is_null() {
            0
        } else {
            unsafe { *pool_offsets.add(index) }
        };
        ranges.push(md::TileMappingRange {
            flags: range_flags,
            tile_pool_start_offset,
            tile_count,
        });
    }
    record_tile_operation(
        wrapper,
        md::TileOperation::Update(md::TileMappingUpdate {
            resource: ObjectId::from_raw(resource_id),
            regions,
            tile_pool: pool_id,
            ranges,
            flags,
        }),
    );
    result
}

unsafe extern "system" fn context_copy_tile_mappings(
    this: *mut c_void,
    destination: *mut c_void,
    destination_coordinate: *const D3D11_TILED_RESOURCE_COORDINATE,
    source: *mut c_void,
    source_coordinate: *const D3D11_TILED_RESOURCE_COORDINATE,
    region_size: *const D3D11_TILE_REGION_SIZE,
    flags: u32,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11DeviceContext2_Vtbl) };
    if state().finished {
        return unsafe {
            (vtable.CopyTileMappings)(
                wrapper.inner,
                unwrap_object_pointer(destination),
                destination_coordinate,
                unwrap_object_pointer(source),
                source_coordinate,
                region_size,
                flags,
            )
        };
    }
    if destination_coordinate.is_null() || source_coordinate.is_null() || region_size.is_null() {
        abort_capture("Direct3D 11 CopyTileMappings received a null region");
    }
    let (destination_inner, destination_id) = match resolve_object(destination, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let (source_inner, source_id) = match resolve_object(source, "resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let copy = md::TileMappingCopy {
        destination: ObjectId::from_raw(destination_id),
        destination_coordinate: tile_coordinate_from_windows(unsafe { &*destination_coordinate }),
        source: ObjectId::from_raw(source_id),
        source_coordinate: tile_coordinate_from_windows(unsafe { &*source_coordinate }),
        region_size: tile_region_from_windows(unsafe { &*region_size }),
        flags,
    };
    prepare_context(wrapper);
    touch_immediate_resources(
        wrapper,
        &[
            ObjectId::from_raw(destination_id),
            ObjectId::from_raw(source_id),
        ],
    );
    let result = unsafe {
        (vtable.CopyTileMappings)(
            wrapper.inner,
            destination_inner as *mut c_void,
            destination_coordinate,
            source_inner as *mut c_void,
            source_coordinate,
            region_size,
            flags,
        )
    };
    if result.0 >= 0 {
        record_tile_operation(wrapper, md::TileOperation::Copy(copy));
    }
    result
}

unsafe extern "system" fn context_copy_tiles(
    this: *mut c_void,
    tiled_resource: *mut c_void,
    tile_region_start: *const D3D11_TILED_RESOURCE_COORDINATE,
    tile_region_size: *const D3D11_TILE_REGION_SIZE,
    buffer: *mut c_void,
    buffer_start_offset: u64,
    flags: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11DeviceContext2_Vtbl) };
    if state().finished {
        unsafe {
            (vtable.CopyTiles)(
                wrapper.inner,
                unwrap_object_pointer(tiled_resource),
                tile_region_start,
                tile_region_size,
                unwrap_object_pointer(buffer),
                buffer_start_offset,
                flags,
            );
        }
        return;
    }
    if tile_region_start.is_null() || tile_region_size.is_null() {
        abort_capture("Direct3D 11 CopyTiles received a null region");
    }
    let (resource_inner, resource_id) = match resolve_object(tiled_resource, "tiled resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let (buffer_inner, buffer_id) = match resolve_object(buffer, "buffer") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let start = tile_coordinate_from_windows(unsafe { &*tile_region_start });
    let size = tile_region_from_windows(unsafe { &*tile_region_size });
    prepare_context(wrapper);
    touch_immediate_resources(
        wrapper,
        &[
            ObjectId::from_raw(resource_id),
            ObjectId::from_raw(buffer_id),
        ],
    );
    unsafe {
        (vtable.CopyTiles)(
            wrapper.inner,
            resource_inner as *mut c_void,
            tile_region_start,
            tile_region_size,
            buffer_inner as *mut c_void,
            buffer_start_offset,
            flags,
        );
    }
    append_context_command(
        wrapper,
        md::Command::CopyTiles {
            tiled_resource: ObjectId::from_raw(resource_id),
            tile_region_start: start,
            tile_region_size: size,
            buffer: ObjectId::from_raw(buffer_id),
            buffer_start_offset,
            flags,
        },
    );
}

unsafe extern "system" fn context_update_tiles(
    this: *mut c_void,
    destination: *mut c_void,
    tile_region_start: *const D3D11_TILED_RESOURCE_COORDINATE,
    tile_region_size: *const D3D11_TILE_REGION_SIZE,
    source_data: *const c_void,
    flags: u32,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11DeviceContext2_Vtbl) };
    if state().finished {
        unsafe {
            (vtable.UpdateTiles)(
                wrapper.inner,
                unwrap_object_pointer(destination),
                tile_region_start,
                tile_region_size,
                source_data,
                flags,
            );
        }
        return;
    }
    if tile_region_start.is_null() || tile_region_size.is_null() {
        abort_capture("Direct3D 11 UpdateTiles received a null region");
    }
    let (inner, id) = match resolve_object(destination, "tiled resource") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let start = tile_coordinate_from_windows(unsafe { &*tile_region_start });
    let size = tile_region_from_windows(unsafe { &*tile_region_size });
    let tiles = size
        .tile_count()
        .and_then(|count| usize::try_from(count).ok())
        .unwrap_or_else(|| abort_capture("Direct3D 11 UpdateTiles tile count overflows"));
    let data = if tiles == 0 {
        Vec::new()
    } else {
        if source_data.is_null() {
            abort_capture("Direct3D 11 UpdateTiles received null tile data");
        }
        let bytes = tiles
            .checked_mul(65536)
            .unwrap_or_else(|| abort_capture("Direct3D 11 UpdateTiles tile data size overflows"));
        unsafe { std::slice::from_raw_parts(source_data.cast::<u8>(), bytes) }.to_vec()
    };
    prepare_context(wrapper);
    touch_immediate_resources(wrapper, &[ObjectId::from_raw(id)]);
    unsafe {
        (vtable.UpdateTiles)(
            wrapper.inner,
            inner as *mut c_void,
            tile_region_start,
            tile_region_size,
            source_data,
            flags,
        );
    }
    append_context_command(
        wrapper,
        md::Command::UpdateTiles {
            destination: ObjectId::from_raw(id),
            tile_region_start: start,
            tile_region_size: size,
            data,
            flags,
        },
    );
}

unsafe extern "system" fn context_resize_tile_pool(
    this: *mut c_void,
    tile_pool: *mut c_void,
    new_size: u64,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11DeviceContext2_Vtbl) };
    if state().finished {
        return unsafe {
            (vtable.ResizeTilePool)(wrapper.inner, unwrap_object_pointer(tile_pool), new_size)
        };
    }
    let (inner, id) = match resolve_object(tile_pool, "tile pool") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    touch_immediate_resources(wrapper, &[ObjectId::from_raw(id)]);
    let result = unsafe { (vtable.ResizeTilePool)(wrapper.inner, inner as *mut c_void, new_size) };
    if result.0 >= 0 {
        if wrapper.object_id == 0 {
            update_live_pool_size(id, new_size);
        }
        record_tile_operation(
            wrapper,
            md::TileOperation::Resize {
                tile_pool: ObjectId::from_raw(id),
                new_size,
            },
        );
    }
    result
}

unsafe extern "system" fn context_tiled_resource_barrier(
    this: *mut c_void,
    before: *mut c_void,
    after: *mut c_void,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11DeviceContext2_Vtbl) };
    if state().finished {
        unsafe {
            (vtable.TiledResourceBarrier)(
                wrapper.inner,
                unwrap_object_pointer(before),
                unwrap_object_pointer(after),
            );
        }
        return;
    }
    let before_resolved = match resolve_optional_object(before, "tiled resource barrier object") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    let after_resolved = match resolve_optional_object(after, "tiled resource barrier object") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    unsafe {
        (vtable.TiledResourceBarrier)(
            wrapper.inner,
            before_resolved.map_or(std::ptr::null_mut(), |(inner, _)| inner as *mut c_void),
            after_resolved.map_or(std::ptr::null_mut(), |(inner, _)| inner as *mut c_void),
        );
    }
    append_context_command(
        wrapper,
        md::Command::TiledResourceBarrier {
            before: before_resolved.map(|(_, id)| ObjectId::from_raw(id)),
            after: after_resolved.map(|(_, id)| ObjectId::from_raw(id)),
        },
    );
}

unsafe extern "system" fn context_set_marker_int(this: *mut c_void, label: PCWSTR, data: i32) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11DeviceContext2_Vtbl) };
    if state().finished {
        unsafe { (vtable.SetMarkerInt)(wrapper.inner, label, data) };
        return;
    }
    let text = wide_string(label);
    prepare_context(wrapper);
    unsafe { (vtable.SetMarkerInt)(wrapper.inner, label, data) };
    append_context_command(wrapper, md::Command::SetMarker { label: text, data });
}

unsafe extern "system" fn context_begin_event_int(this: *mut c_void, label: PCWSTR, data: i32) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11DeviceContext2_Vtbl) };
    if state().finished {
        unsafe { (vtable.BeginEventInt)(wrapper.inner, label, data) };
        return;
    }
    let text = wide_string(label);
    prepare_context(wrapper);
    unsafe { (vtable.BeginEventInt)(wrapper.inner, label, data) };
    append_context_command(wrapper, md::Command::BeginEvent { label: text, data });
}

unsafe extern "system" fn context_end_event(this: *mut c_void) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11DeviceContext2_Vtbl) };
    if state().finished {
        unsafe { (vtable.EndEvent)(wrapper.inner) };
        return;
    }
    prepare_context(wrapper);
    unsafe { (vtable.EndEvent)(wrapper.inner) };
    append_context_command(wrapper, md::Command::EndEvent);
}

unsafe extern "system" fn context_flush1(
    this: *mut c_void,
    context_type: D3D11_CONTEXT_TYPE,
    event: HANDLE,
) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11DeviceContext3_Vtbl) };
    if state().finished {
        unsafe { (vtable.Flush1)(wrapper.inner, context_type, event) };
        return;
    }
    prepare_context(wrapper);
    unsafe { (vtable.Flush1)(wrapper.inner, context_type, event) };
    append_context_command(
        wrapper,
        md::Command::Flush1 {
            context_type: context_type.0 as u32,
        },
    );
}

unsafe extern "system" fn context_set_hardware_protection_state(this: *mut c_void, enabled: BOOL) {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11DeviceContext3_Vtbl) };
    if state().finished {
        unsafe { (vtable.SetHardwareProtectionState)(wrapper.inner, enabled) };
        return;
    }
    prepare_context(wrapper);
    unsafe { (vtable.SetHardwareProtectionState)(wrapper.inner, enabled) };
    append_context_command(
        wrapper,
        md::Command::SetHardwareProtectionState {
            enabled: enabled.as_bool(),
        },
    );
}

unsafe extern "system" fn context_signal_fence(
    this: *mut c_void,
    fence: *mut c_void,
    value: u64,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11DeviceContext4_Vtbl) };
    if state().finished {
        return unsafe { (vtable.Signal)(wrapper.inner, unwrap_object_pointer(fence), value) };
    }
    let (inner, id) = match resolve_object(fence, "fence") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    let result = unsafe { (vtable.Signal)(wrapper.inner, inner as *mut c_void, value) };
    if result.0 >= 0 {
        append_context_command(
            wrapper,
            md::Command::SignalFence {
                fence: ObjectId::from_raw(id),
                value,
            },
        );
    }
    result
}

unsafe extern "system" fn context_wait_fence(
    this: *mut c_void,
    fence: *mut c_void,
    value: u64,
) -> HRESULT {
    let wrapper = unsafe { wrapper_from(this) };
    let vtable = unsafe { &**(wrapper.inner as *const *const ID3D11DeviceContext4_Vtbl) };
    if state().finished {
        return unsafe { (vtable.Wait)(wrapper.inner, unwrap_object_pointer(fence), value) };
    }
    let (inner, id) = match resolve_object(fence, "fence") {
        Ok(value) => value,
        Err(message) => abort_capture(&message),
    };
    prepare_context(wrapper);
    let result = unsafe { (vtable.Wait)(wrapper.inner, inner as *mut c_void, value) };
    if result.0 >= 0 {
        append_context_command(
            wrapper,
            md::Command::WaitFence {
                fence: ObjectId::from_raw(id),
                value,
            },
        );
    }
    result
}

fn blocked_slot_table(slot: usize) -> usize {
    abort_capture(&format!(
        "Direct3D 11 vtable slot {slot} exceeds the supported table"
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
    if state().finished {
        return unsafe { forward_slot(slot, this, args) };
    }
    let wrapper = unsafe { wrapper_from(this) };
    abort_capture(&format!(
        "the captured program called an unsupported Direct3D 11 {} method (vtable slot {slot}), so this capture cannot record it",
        wrapper.kind.name()
    ))
}

macro_rules! define_slot_functions {
    ($($forward:ident => $blocked:ident => $slot:literal),* $(,)?) => {
        $(
            unsafe extern "system" fn $forward(this: *mut c_void, a1: usize, a2: usize, a3: usize, a4: usize, a5: usize, a6: usize, a7: usize, a8: usize, a9: usize, a10: usize, a11: usize, a12: usize) -> usize {
                unsafe { forward_slot($slot, this, [a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12]) }
            }
            unsafe extern "system" fn $blocked(this: *mut c_void, a1: usize, a2: usize, a3: usize, a4: usize, a5: usize, a6: usize, a7: usize, a8: usize, a9: usize, a10: usize, a11: usize, a12: usize) -> usize {
                unsafe { blocked_slot($slot, this, [a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12]) }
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
                _ => abort_capture("Direct3D 11 vtable slot exceeds the supported table"),
            }
        }
    };
}

define_slot_functions! {
    forward_0 => blocked_0 => 0,
    forward_1 => blocked_1 => 1,
    forward_2 => blocked_2 => 2,
    forward_3 => blocked_3 => 3,
    forward_4 => blocked_4 => 4,
    forward_5 => blocked_5 => 5,
    forward_6 => blocked_6 => 6,
    forward_7 => blocked_7 => 7,
    forward_8 => blocked_8 => 8,
    forward_9 => blocked_9 => 9,
    forward_10 => blocked_10 => 10,
    forward_11 => blocked_11 => 11,
    forward_12 => blocked_12 => 12,
    forward_13 => blocked_13 => 13,
    forward_14 => blocked_14 => 14,
    forward_15 => blocked_15 => 15,
    forward_16 => blocked_16 => 16,
    forward_17 => blocked_17 => 17,
    forward_18 => blocked_18 => 18,
    forward_19 => blocked_19 => 19,
    forward_20 => blocked_20 => 20,
    forward_21 => blocked_21 => 21,
    forward_22 => blocked_22 => 22,
    forward_23 => blocked_23 => 23,
    forward_24 => blocked_24 => 24,
    forward_25 => blocked_25 => 25,
    forward_26 => blocked_26 => 26,
    forward_27 => blocked_27 => 27,
    forward_28 => blocked_28 => 28,
    forward_29 => blocked_29 => 29,
    forward_30 => blocked_30 => 30,
    forward_31 => blocked_31 => 31,
    forward_32 => blocked_32 => 32,
    forward_33 => blocked_33 => 33,
    forward_34 => blocked_34 => 34,
    forward_35 => blocked_35 => 35,
    forward_36 => blocked_36 => 36,
    forward_37 => blocked_37 => 37,
    forward_38 => blocked_38 => 38,
    forward_39 => blocked_39 => 39,
    forward_40 => blocked_40 => 40,
    forward_41 => blocked_41 => 41,
    forward_42 => blocked_42 => 42,
    forward_43 => blocked_43 => 43,
    forward_44 => blocked_44 => 44,
    forward_45 => blocked_45 => 45,
    forward_46 => blocked_46 => 46,
    forward_47 => blocked_47 => 47,
    forward_48 => blocked_48 => 48,
    forward_49 => blocked_49 => 49,
    forward_50 => blocked_50 => 50,
    forward_51 => blocked_51 => 51,
    forward_52 => blocked_52 => 52,
    forward_53 => blocked_53 => 53,
    forward_54 => blocked_54 => 54,
    forward_55 => blocked_55 => 55,
    forward_56 => blocked_56 => 56,
    forward_57 => blocked_57 => 57,
    forward_58 => blocked_58 => 58,
    forward_59 => blocked_59 => 59,
    forward_60 => blocked_60 => 60,
    forward_61 => blocked_61 => 61,
    forward_62 => blocked_62 => 62,
    forward_63 => blocked_63 => 63,
    forward_64 => blocked_64 => 64,
    forward_65 => blocked_65 => 65,
    forward_66 => blocked_66 => 66,
    forward_67 => blocked_67 => 67,
    forward_68 => blocked_68 => 68,
    forward_69 => blocked_69 => 69,
    forward_70 => blocked_70 => 70,
    forward_71 => blocked_71 => 71,
    forward_72 => blocked_72 => 72,
    forward_73 => blocked_73 => 73,
    forward_74 => blocked_74 => 74,
    forward_75 => blocked_75 => 75,
    forward_76 => blocked_76 => 76,
    forward_77 => blocked_77 => 77,
    forward_78 => blocked_78 => 78,
    forward_79 => blocked_79 => 79,
    forward_80 => blocked_80 => 80,
    forward_81 => blocked_81 => 81,
    forward_82 => blocked_82 => 82,
    forward_83 => blocked_83 => 83,
    forward_84 => blocked_84 => 84,
    forward_85 => blocked_85 => 85,
    forward_86 => blocked_86 => 86,
    forward_87 => blocked_87 => 87,
    forward_88 => blocked_88 => 88,
    forward_89 => blocked_89 => 89,
    forward_90 => blocked_90 => 90,
    forward_91 => blocked_91 => 91,
    forward_92 => blocked_92 => 92,
    forward_93 => blocked_93 => 93,
    forward_94 => blocked_94 => 94,
    forward_95 => blocked_95 => 95,
    forward_96 => blocked_96 => 96,
    forward_97 => blocked_97 => 97,
    forward_98 => blocked_98 => 98,
    forward_99 => blocked_99 => 99,
    forward_100 => blocked_100 => 100,
    forward_101 => blocked_101 => 101,
    forward_102 => blocked_102 => 102,
    forward_103 => blocked_103 => 103,
    forward_104 => blocked_104 => 104,
    forward_105 => blocked_105 => 105,
    forward_106 => blocked_106 => 106,
    forward_107 => blocked_107 => 107,
    forward_108 => blocked_108 => 108,
    forward_109 => blocked_109 => 109,
    forward_110 => blocked_110 => 110,
    forward_111 => blocked_111 => 111,
    forward_112 => blocked_112 => 112,
    forward_113 => blocked_113 => 113,
    forward_114 => blocked_114 => 114,
    forward_115 => blocked_115 => 115,
    forward_116 => blocked_116 => 116,
    forward_117 => blocked_117 => 117,
    forward_118 => blocked_118 => 118,
    forward_119 => blocked_119 => 119,
    forward_120 => blocked_120 => 120,
    forward_121 => blocked_121 => 121,
    forward_122 => blocked_122 => 122,
    forward_123 => blocked_123 => 123,
    forward_124 => blocked_124 => 124,
    forward_125 => blocked_125 => 125,
    forward_126 => blocked_126 => 126,
    forward_127 => blocked_127 => 127,
    forward_128 => blocked_128 => 128,
    forward_129 => blocked_129 => 129,
    forward_130 => blocked_130 => 130,
    forward_131 => blocked_131 => 131,
    forward_132 => blocked_132 => 132,
    forward_133 => blocked_133 => 133,
    forward_134 => blocked_134 => 134,
    forward_135 => blocked_135 => 135,
    forward_136 => blocked_136 => 136,
    forward_137 => blocked_137 => 137,
    forward_138 => blocked_138 => 138,
    forward_139 => blocked_139 => 139,
    forward_140 => blocked_140 => 140,
    forward_141 => blocked_141 => 141,
    forward_142 => blocked_142 => 142,
    forward_143 => blocked_143 => 143,
    forward_144 => blocked_144 => 144,
    forward_145 => blocked_145 => 145,
    forward_146 => blocked_146 => 146,
    forward_147 => blocked_147 => 147,
    forward_148 => blocked_148 => 148,
    forward_149 => blocked_149 => 149,
    forward_150 => blocked_150 => 150,
    forward_151 => blocked_151 => 151,
    forward_152 => blocked_152 => 152,
    forward_153 => blocked_153 => 153,
    forward_154 => blocked_154 => 154,
    forward_155 => blocked_155 => 155,
    forward_156 => blocked_156 => 156,
    forward_157 => blocked_157 => 157,
    forward_158 => blocked_158 => 158,
    forward_159 => blocked_159 => 159,
    forward_160 => blocked_160 => 160,
    forward_161 => blocked_161 => 161,
    forward_162 => blocked_162 => 162,
    forward_163 => blocked_163 => 163,
    forward_164 => blocked_164 => 164,
    forward_165 => blocked_165 => 165,
    forward_166 => blocked_166 => 166,
    forward_167 => blocked_167 => 167,
    forward_168 => blocked_168 => 168,
    forward_169 => blocked_169 => 169,
    forward_170 => blocked_170 => 170,
    forward_171 => blocked_171 => 171,
    forward_172 => blocked_172 => 172,
    forward_173 => blocked_173 => 173,
    forward_174 => blocked_174 => 174,
    forward_175 => blocked_175 => 175,
    forward_176 => blocked_176 => 176,
    forward_177 => blocked_177 => 177,
    forward_178 => blocked_178 => 178,
    forward_179 => blocked_179 => 179,
    forward_180 => blocked_180 => 180,
    forward_181 => blocked_181 => 181,
    forward_182 => blocked_182 => 182,
    forward_183 => blocked_183 => 183,
    forward_184 => blocked_184 => 184,
    forward_185 => blocked_185 => 185,
    forward_186 => blocked_186 => 186,
    forward_187 => blocked_187 => 187,
    forward_188 => blocked_188 => 188,
    forward_189 => blocked_189 => 189,
    forward_190 => blocked_190 => 190,
    forward_191 => blocked_191 => 191,
    forward_192 => blocked_192 => 192,
    forward_193 => blocked_193 => 193,
    forward_194 => blocked_194 => 194,
    forward_195 => blocked_195 => 195,
    forward_196 => blocked_196 => 196,
    forward_197 => blocked_197 => 197,
    forward_198 => blocked_198 => 198,
    forward_199 => blocked_199 => 199,
    forward_200 => blocked_200 => 200,
    forward_201 => blocked_201 => 201,
    forward_202 => blocked_202 => 202,
    forward_203 => blocked_203 => 203,
    forward_204 => blocked_204 => 204,
    forward_205 => blocked_205 => 205,
    forward_206 => blocked_206 => 206,
    forward_207 => blocked_207 => 207,
    forward_208 => blocked_208 => 208,
    forward_209 => blocked_209 => 209,
    forward_210 => blocked_210 => 210,
    forward_211 => blocked_211 => 211,
    forward_212 => blocked_212 => 212,
    forward_213 => blocked_213 => 213,
    forward_214 => blocked_214 => 214,
    forward_215 => blocked_215 => 215,
    forward_216 => blocked_216 => 216,
    forward_217 => blocked_217 => 217,
    forward_218 => blocked_218 => 218,
    forward_219 => blocked_219 => 219,
    forward_220 => blocked_220 => 220,
    forward_221 => blocked_221 => 221,
    forward_222 => blocked_222 => 222,
    forward_223 => blocked_223 => 223,
    forward_224 => blocked_224 => 224,
    forward_225 => blocked_225 => 225,
    forward_226 => blocked_226 => 226,
    forward_227 => blocked_227 => 227,
    forward_228 => blocked_228 => 228,
    forward_229 => blocked_229 => 229,
    forward_230 => blocked_230 => 230,
    forward_231 => blocked_231 => 231,
    forward_232 => blocked_232 => 232,
    forward_233 => blocked_233 => 233,
    forward_234 => blocked_234 => 234,
    forward_235 => blocked_235 => 235,
    forward_236 => blocked_236 => 236,
    forward_237 => blocked_237 => 237,
    forward_238 => blocked_238 => 238,
    forward_239 => blocked_239 => 239,
    forward_240 => blocked_240 => 240,
    forward_241 => blocked_241 => 241,
    forward_242 => blocked_242 => 242,
    forward_243 => blocked_243 => 243,
    forward_244 => blocked_244 => 244,
    forward_245 => blocked_245 => 245,
    forward_246 => blocked_246 => 246,
    forward_247 => blocked_247 => 247,
    forward_248 => blocked_248 => 248,
    forward_249 => blocked_249 => 249,
    forward_250 => blocked_250 => 250,
    forward_251 => blocked_251 => 251,
    forward_252 => blocked_252 => 252,
    forward_253 => blocked_253 => 253,
    forward_254 => blocked_254 => 254,
    forward_255 => blocked_255 => 255,
}
