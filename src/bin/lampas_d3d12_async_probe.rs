#![cfg(target_os = "windows")]

use std::ffi::{CString, c_char, c_void};
use std::mem::{ManuallyDrop, size_of};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, IDC_ARROW,
    LoadCursorW, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, RegisterClassW, SW_HIDE,
    SW_SHOWMINNOACTIVE, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WNDCLASSW,
    WS_OVERLAPPEDWINDOW,
};
use windows::core::{GUID, HRESULT, Interface, PCWSTR};

static KEEP_RUNNING: AtomicBool = AtomicBool::new(true);

const WIDTH: u32 = 32;
const HEIGHT: u32 = 32;
const FRAMES: usize = 2;
const D3D12_SDK_VERSION: u32 = 621;
const CLSID_SDK_CONFIGURATION: GUID = GUID::from_u128(0x7cda_6aca_a03e_49c8_9458_0334_d20e_07ce);
const IID_SDK_CONFIGURATION1: GUID = GUID::from_u128(0x8aaf_9303_ad25_48b9_9a57_d9c3_7e00_9d9f);
const IID_DEVICE_FACTORY: GUID = GUID::from_u128(0x61f3_07d3_d34e_4e7c_8374_3ba4_de23_cccb);
const IID_GRAPHICS_COMMAND_LIST12: GUID =
    GUID::from_u128(0x9524_ea5e_c1b0_4fe5_a203_a75a_bc5d_8e3a);
const COMMAND_LIST12_BASE: usize = size_of::<ID3D12GraphicsCommandList10_Vtbl>() / 8 + 2;
const COPY_BUFFER_REGIONS: usize = 0;
const COPY_TEXTURE_REGIONS: usize = 1;
const COPY_RESOURCES: usize = 2;
const COPY_TILES_ASYNC: usize = 3;
const TILE_BYTES: u64 = 65536;
const TILED_BUFFER_TILES: u32 = 2;
const RESOLVE_SUBRESOURCE_REGION_ASYNC: usize = 4;
const RESOLVE_QUERY_DATA_ASYNC: usize = 5;
const CLEAR_BOUND_DEPTH_STENCIL_VIEW: usize = 6;
const CLEAR_BOUND_RENDER_TARGET_VIEWS: usize = 7;
const CLEAR_TEXTURE_SUBRESOURCES: usize = 8;
const FILL_BUFFERS: usize = 9;

#[link(name = "d3d12")]
unsafe extern "system" {
    fn D3D12GetInterface(
        rclsid: *const GUID,
        riid: *const GUID,
        output: *mut *mut c_void,
    ) -> HRESULT;
}

unsafe fn object_slot(pointer: *mut c_void, slot: usize) -> usize {
    let table = unsafe { *(pointer as *const *const usize) };
    unsafe { *table.add(slot) }
}

unsafe fn release(pointer: *mut c_void) {
    let function: unsafe extern "system" fn(*mut c_void) -> u32 =
        unsafe { std::mem::transmute(object_slot(pointer, 2)) };
    unsafe { function(pointer) };
}

fn runtime_directory() -> Result<String, String> {
    let value = std::env::var_os("LAMPAS_PROBE_D3D12_RUNTIME")
        .or_else(|| std::env::var_os("LAMPAS_D3D12_RUNTIME"))
        .ok_or_else(|| "D3D12 runtime 1.621 not configured".to_owned())?;
    let path = PathBuf::from(value);
    let mut directory = if path.is_file() {
        path.parent().map(PathBuf::from).unwrap_or_default()
    } else {
        path
    };
    let mut text = directory.to_string_lossy().into_owned();
    if !text.ends_with('\\') && !text.ends_with('/') {
        text.push('\\');
    }
    if directory.join("D3D12Core.dll").is_file() {
        return Ok(text);
    }
    directory.push("D3D12Core.dll");
    if directory.is_file() {
        Ok(text)
    } else {
        Err(format!(
            "D3D12 runtime 1.621 not configured: {} is missing",
            directory.display()
        ))
    }
}

fn create_runtime_device() -> Result<ID3D12Device, String> {
    let directory = runtime_directory()?;
    let path = CString::new(directory.clone())
        .map_err(|_| "D3D12 runtime path contains a null byte".to_owned())?;
    let mut config: *mut c_void = std::ptr::null_mut();
    let result = unsafe {
        D3D12GetInterface(
            &CLSID_SDK_CONFIGURATION,
            &IID_SDK_CONFIGURATION1,
            &mut config,
        )
    };
    if result.0 < 0 || config.is_null() {
        return Err(format!(
            "D3D12GetInterface for ID3D12SDKConfiguration1 failed: 0x{:08x}",
            result.0
        ));
    }
    let create_factory: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const c_char,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe { std::mem::transmute(object_slot(config, 4)) };
    let mut factory: *mut c_void = std::ptr::null_mut();
    let result = unsafe {
        create_factory(
            config,
            D3D12_SDK_VERSION,
            path.as_ptr(),
            &IID_DEVICE_FACTORY,
            &mut factory,
        )
    };
    unsafe { release(config) };
    if result.0 < 0 || factory.is_null() {
        return Err(format!(
            "CreateDeviceFactory for Direct3D 12 SDK version {D3D12_SDK_VERSION} at {directory:?} failed: 0x{:08x}",
            result.0
        ));
    }
    let create_device: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        i32,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe { std::mem::transmute(object_slot(factory, 9)) };
    let mut raw: *mut c_void = std::ptr::null_mut();
    let result = unsafe {
        create_device(
            factory,
            std::ptr::null_mut(),
            D3D_FEATURE_LEVEL_11_0.0,
            &ID3D12Device::IID,
            &mut raw,
        )
    };
    unsafe { release(factory) };
    if result.0 < 0 || raw.is_null() {
        return Err(format!(
            "ID3D12DeviceFactory::CreateDevice failed: 0x{:08x}",
            result.0
        ));
    }
    Ok(unsafe { ID3D12Device::from_raw(raw) })
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_CLOSE => {
                let _ = DestroyWindow(window);
                LRESULT(0)
            }
            WM_DESTROY => {
                KEEP_RUNNING.store(false, Ordering::SeqCst);
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

struct Window {
    handle: HWND,
}

impl Window {
    fn create() -> Result<Self, String> {
        unsafe {
            let instance = GetModuleHandleW(None).map_err(|error| format!("module: {error}"))?;
            let class_name = wide("lampas-d3d12-async-probe");
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW)
                    .map_err(|error| format!("cursor: {error}"))?,
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err("RegisterClassW failed".to_owned());
            }
            let title = wide("lampas d3d12 async probe");
            let handle = CreateWindowExW(
                Default::default(),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                WIDTH as i32,
                HEIGHT as i32,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .map_err(|error| format!("window: {error}"))?;
            let mode = match std::env::var_os("LAMPAS_PROBE_SHOW") {
                Some(_) => SW_SHOWMINNOACTIVE,
                None => SW_HIDE,
            };
            let _ = ShowWindow(handle, mode);
            Ok(Self { handle })
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.handle);
        }
    }
}

fn pump_messages() {
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn set_name(resource: &ID3D12Resource, name: &str) {
    let name = wide(name);
    let _ = unsafe { resource.SetName(PCWSTR(name.as_ptr())) };
}

fn barrier(
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: ManuallyDrop::new(Some(resource.clone())),
                StateBefore: before,
                StateAfter: after,
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
            }),
        },
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ClearData {
    bytes: [u8; 16],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TextureCopyRegion {
    destination_x: u32,
    destination_y: u32,
    destination_z: u32,
    source_box: *const D3D12_BOX,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TextureTextureCopyDesc {
    destination: *mut c_void,
    destination_subresource: u32,
    source: *mut c_void,
    source_subresource: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BufferTextureCopyDesc {
    buffer: *mut c_void,
    texture: *mut c_void,
    subresource: u32,
    placed_footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
}

#[repr(C)]
#[derive(Clone, Copy)]
union TextureCopyData {
    texture_to_texture: TextureTextureCopyDesc,
    buffer_texture: BufferTextureCopyDesc,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TextureCopyDesc {
    kind: i32,
    num_regions: u32,
    copy_regions: *const TextureCopyRegion,
    data: TextureCopyData,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ClearTextureDesc {
    texture: *mut c_void,
    subresource_index: u32,
    clear_value: ClearData,
    format: u32,
    region: *const D3D12_BOX,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FillBufferDesc {
    buffer: *mut c_void,
    offset: u64,
    fill_value: ClearData,
    format: u32,
    raw_pattern_size_in_bytes: u32,
    repeat_count: u32,
}

const _: () = {
    assert!(size_of::<TextureCopyDesc>() == 72);
    assert!(size_of::<ClearTextureDesc>() == 40);
    assert!(size_of::<FillBufferDesc>() == 48);
};

fn raw_command_list12(list: &ID3D12GraphicsCommandList) -> Result<*mut c_void, String> {
    let raw = Interface::as_raw(list);
    let vtable = unsafe { *(raw as *const *const usize) };
    let query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
        unsafe { std::mem::transmute(*vtable) };
    let mut output: *mut c_void = std::ptr::null_mut();
    let result = unsafe { query(raw, &IID_GRAPHICS_COMMAND_LIST12, &mut output) };
    if result.0 < 0 || output.is_null() {
        return Err(format!(
            "ID3D12GraphicsCommandList12 is unavailable: 0x{:08x}",
            result.0
        ));
    }
    Ok(output)
}

unsafe fn list12_slot(list: *mut c_void, offset: usize) -> usize {
    unsafe { object_slot(list, COMMAND_LIST12_BASE + offset) }
}

fn query_async_commands_support(device: &ID3D12Device) -> Result<(), String> {
    const D3D12_FEATURE_ASYNC_COMMANDS: D3D12_FEATURE = D3D12_FEATURE(63);
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct AsyncCommandsFeatureData {
        implementation: i32,
    }
    let mut data = AsyncCommandsFeatureData::default();
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_ASYNC_COMMANDS,
            (&mut data as *mut AsyncCommandsFeatureData).cast(),
            std::mem::size_of::<AsyncCommandsFeatureData>() as u32,
        )
    };
    if result.is_err() {
        return Err("async commands unsupported: feature query failed".to_owned());
    }
    if data.implementation == 0 {
        return Err("async commands unsupported: device reports NOT_SUPPORTED".to_owned());
    }
    Ok(())
}

fn clear_value_floats(value: [f32; 4]) -> ClearData {
    let mut bytes = [0u8; 16];
    for (index, component) in value.into_iter().enumerate() {
        bytes[index * 4..index * 4 + 4].copy_from_slice(&component.to_le_bytes());
    }
    ClearData { bytes }
}

fn clear_value_uints(value: [u32; 4]) -> ClearData {
    let mut bytes = [0u8; 16];
    for (index, component) in value.into_iter().enumerate() {
        bytes[index * 4..index * 4 + 4].copy_from_slice(&component.to_le_bytes());
    }
    ClearData { bytes }
}

fn default_buffer(device: &ID3D12Device, size: u64, name: &str) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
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
        Flags: D3D12_RESOURCE_FLAG_NONE,
    };
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut resource,
        )
    }
    .map_err(|error| format!("{name} buffer: {error}"))?;
    let resource = resource.ok_or_else(|| format!("{name} buffer missing"))?;
    set_name(&resource, name);
    Ok(resource)
}

fn upload_buffer(
    device: &ID3D12Device,
    size: u64,
    pattern: impl Fn(usize) -> u8,
    name: &str,
) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_UPLOAD,
        ..Default::default()
    };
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
        Flags: D3D12_RESOURCE_FLAG_NONE,
    };
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_GENERIC_READ,
            None,
            &mut resource,
        )
    }
    .map_err(|error| format!("{name} upload buffer: {error}"))?;
    let resource = resource.ok_or_else(|| format!("{name} upload buffer missing"))?;
    set_name(&resource, name);
    let mut pointer: *mut c_void = std::ptr::null_mut();
    unsafe { resource.Map(0, None, Some(&mut pointer)) }
        .map_err(|error| format!("{name} map: {error}"))?;
    let bytes = unsafe { std::slice::from_raw_parts_mut(pointer.cast::<u8>(), size as usize) };
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = pattern(index);
    }
    unsafe { resource.Unmap(0, None) };
    Ok(resource)
}

fn texture_2d(
    device: &ID3D12Device,
    format: DXGI_FORMAT,
    samples: u32,
    flags: D3D12_RESOURCE_FLAGS,
    initial: D3D12_RESOURCE_STATES,
    name: &str,
) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: 8,
        Height: 8,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: samples,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: flags,
    };
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            initial,
            None,
            &mut resource,
        )
    }
    .map_err(|error| format!("{name} texture: {error}"))?;
    let resource = resource.ok_or_else(|| format!("{name} texture missing"))?;
    set_name(&resource, name);
    Ok(resource)
}

fn rtv_desc(format: DXGI_FORMAT) -> D3D12_RENDER_TARGET_VIEW_DESC {
    D3D12_RENDER_TARGET_VIEW_DESC {
        Format: format,
        ViewDimension: D3D12_RTV_DIMENSION_TEXTURE2D,
        ..Default::default()
    }
}

fn dsv_desc(format: DXGI_FORMAT) -> D3D12_DEPTH_STENCIL_VIEW_DESC {
    D3D12_DEPTH_STENCIL_VIEW_DESC {
        Format: format,
        ViewDimension: D3D12_DSV_DIMENSION_TEXTURE2D,
        Flags: D3D12_DSV_FLAG_NONE,
        ..Default::default()
    }
}

fn check_tiled_support(device: &ID3D12Device) -> Result<(), String> {
    let mut options = unsafe { std::mem::zeroed::<D3D12_FEATURE_DATA_D3D12_OPTIONS>() };
    unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS,
            (&mut options as *mut D3D12_FEATURE_DATA_D3D12_OPTIONS).cast(),
            size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS>() as u32,
        )
    }
    .map_err(|error| format!("tiled resources feature query: {error}"))?;
    if options.TiledResourcesTier == D3D12_TILED_RESOURCES_TIER_NOT_SUPPORTED {
        return Err("tiled resources unsupported: device reports tier 0".to_owned());
    }
    Ok(())
}

fn create_tile_heap(device: &ID3D12Device, tiles: u32, name: &str) -> Result<ID3D12Heap, String> {
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: TILE_BYTES * u64::from(tiles),
        Properties: D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        },
        Alignment: u64::from(D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT),
        Flags: D3D12_HEAP_FLAG_NONE,
    };
    let mut heap: Option<ID3D12Heap> = None;
    unsafe { device.CreateHeap(&desc, &mut heap) }
        .map_err(|error| format!("{name} heap: {error}"))?;
    heap.ok_or_else(|| format!("{name} heap missing"))
}

fn create_reserved_buffer(
    device: &ID3D12Device,
    tiles: u32,
    name: &str,
) -> Result<ID3D12Resource, String> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: u64::from(D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT),
        Width: TILE_BYTES * u64::from(tiles),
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
        device.CreateReservedResource(&desc, D3D12_RESOURCE_STATE_COMMON, None, &mut resource)
    }
    .map_err(|error| format!("{name} reserved buffer: {error}"))?;
    let resource = resource.ok_or_else(|| format!("{name} reserved buffer missing"))?;
    set_name(&resource, name);
    Ok(resource)
}

fn create_readback_buffer(
    device: &ID3D12Device,
    size: u64,
    name: &str,
) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_READBACK,
        ..Default::default()
    };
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
        Flags: D3D12_RESOURCE_FLAG_NONE,
    };
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_COPY_DEST,
            None,
            &mut resource,
        )
    }
    .map_err(|error| format!("{name} readback buffer: {error}"))?;
    let resource = resource.ok_or_else(|| format!("{name} readback buffer missing"))?;
    set_name(&resource, name);
    Ok(resource)
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
        .map_err(|error| format!("dxgi factory: {error}"))?;
    let device = create_runtime_device()?;
    query_async_commands_support(&device)?;
    check_tiled_support(&device)?;
    let queue: ID3D12CommandQueue =
        unsafe { device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()) }
            .map_err(|error| format!("queue: {error}"))?;
    let swapchain_desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: WIDTH,
        Height: HEIGHT,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        Stereo: windows::core::BOOL(0),
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: FRAMES as u32,
        Scaling: DXGI_SCALING_NONE,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        AlphaMode: DXGI_ALPHA_MODE_IGNORE,
        Flags: 0,
    };
    let swapchain: IDXGISwapChain1 = unsafe {
        factory.CreateSwapChainForHwnd(&queue, window.handle, &swapchain_desc, None, None)
    }
    .map_err(|error| format!("swapchain: {error}"))?;
    let swapchain3: IDXGISwapChain3 = swapchain
        .cast()
        .map_err(|error| format!("swapchain3: {error}"))?;
    let rtv_heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
            NumDescriptors: FRAMES as u32,
            ..Default::default()
        })
    }
    .map_err(|error| format!("rtv heap: {error}"))?;
    let rtv_size =
        unsafe { device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) } as usize;
    let mut targets = Vec::new();
    let mut rtvs = Vec::new();
    for index in 0..FRAMES as u32 {
        let target: ID3D12Resource = unsafe { swapchain3.GetBuffer(index) }
            .map_err(|error| format!("back buffer: {error}"))?;
        let mut handle = unsafe { rtv_heap.GetCPUDescriptorHandleForHeapStart() };
        handle.ptr += index as usize * rtv_size;
        unsafe { device.CreateRenderTargetView(&target, None, handle) };
        targets.push(target);
        rtvs.push(handle);
    }

    let upload_source = upload_buffer(&device, 256, |index| index as u8, "async-upload-source")?;
    let dest_copy = default_buffer(&device, 256, "async-copy-dest")?;
    let fill_buffer = default_buffer(&device, 256, "async-fill-buffer")?;
    let copy_resources_source = upload_buffer(
        &device,
        256,
        |index| 0xa5u8.wrapping_add(index as u8),
        "async-copy-resources-source",
    )?;
    let copy_resources_dest = default_buffer(&device, 256, "async-copy-resources-dest")?;
    let tex_clear = texture_2d(
        &device,
        DXGI_FORMAT_R32G32B32A32_UINT,
        1,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_COMMON,
        "async-clear-texture",
    )?;
    let tex_src = texture_2d(
        &device,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        1,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_COMMON,
        "async-copy-texture-src",
    )?;
    let tex_dst = texture_2d(
        &device,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        1,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_COMMON,
        "async-copy-texture-dst",
    )?;
    let tex_upload = texture_2d(
        &device,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        1,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_COMMON,
        "async-upload-texture",
    )?;
    let texture_upload_buffer = upload_buffer(
        &device,
        256,
        |index| 0x70u8.wrapping_add(index as u8),
        "async-texture-upload-buffer",
    )?;
    let msaa_source = texture_2d(
        &device,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        4,
        D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        D3D12_RESOURCE_STATE_RENDER_TARGET,
        "async-msaa-source",
    )?;
    let msaa_destination = texture_2d(
        &device,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        1,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_COMMON,
        "async-resolve-destination",
    )?;
    let clear_target = texture_2d(
        &device,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        1,
        D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        D3D12_RESOURCE_STATE_RENDER_TARGET,
        "async-clear-target",
    )?;
    let clear_depth = texture_2d(
        &device,
        DXGI_FORMAT_D32_FLOAT,
        1,
        D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
        D3D12_RESOURCE_STATE_DEPTH_WRITE,
        "async-clear-depth",
    )?;
    let query_destination = default_buffer(&device, 256, "async-query-destination")?;
    let mut query_heap: Option<ID3D12QueryHeap> = None;
    unsafe {
        device.CreateQueryHeap(
            &D3D12_QUERY_HEAP_DESC {
                Type: D3D12_QUERY_HEAP_TYPE_OCCLUSION,
                Count: 2,
                NodeMask: 0,
            },
            &mut query_heap,
        )
    }
    .map_err(|error| format!("query heap: {error}"))?;
    let query_heap = query_heap.ok_or_else(|| "query heap missing".to_owned())?;

    let tile_pool = create_tile_heap(&device, TILED_BUFFER_TILES, "async-tile-pool")?;
    let tiled_buffer = create_reserved_buffer(&device, TILED_BUFFER_TILES, "async-tiled-buffer")?;
    let tile_upload = upload_buffer(
        &device,
        TILE_BYTES * u64::from(TILED_BUFFER_TILES),
        |index| ((index * 13 + 7) % 251) as u8,
        "async-tile-upload",
    )?;
    let tile_readback = create_readback_buffer(
        &device,
        TILE_BYTES * u64::from(TILED_BUFFER_TILES),
        "async-tile-readback",
    )?;
    let tile_start = D3D12_TILED_RESOURCE_COORDINATE {
        X: 0,
        Y: 0,
        Z: 0,
        Subresource: 0,
    };
    let tile_region = D3D12_TILE_REGION_SIZE {
        NumTiles: TILED_BUFFER_TILES,
        UseBox: windows::core::BOOL(0),
        Width: 0,
        Height: 0,
        Depth: 0,
    };
    let tile_range_flags = [D3D12_TILE_RANGE_FLAG_NONE];
    let tile_range_offsets = [0u32];
    let tile_range_counts = [TILED_BUFFER_TILES];
    unsafe {
        queue.UpdateTileMappings(
            &tiled_buffer,
            1,
            Some(&tile_start),
            Some(&tile_region),
            &tile_pool,
            1,
            Some(tile_range_flags.as_ptr()),
            Some(tile_range_offsets.as_ptr()),
            Some(tile_range_counts.as_ptr()),
            D3D12_TILE_MAPPING_FLAG_NONE,
        );
    }

    let extra_rtv_heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
            NumDescriptors: 2,
            ..Default::default()
        })
    }
    .map_err(|error| format!("clear rtv heap: {error}"))?;
    let extra_rtv_base = unsafe { extra_rtv_heap.GetCPUDescriptorHandleForHeapStart() };
    let extra_rtv_msaa = D3D12_CPU_DESCRIPTOR_HANDLE {
        ptr: extra_rtv_base.ptr + rtv_size,
    };
    let clear_target_rtv = extra_rtv_base;
    unsafe {
        let msaa_desc = D3D12_RENDER_TARGET_VIEW_DESC {
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            ViewDimension: D3D12_RTV_DIMENSION_TEXTURE2DMS,
            ..Default::default()
        };
        device.CreateRenderTargetView(&msaa_source, Some(&msaa_desc), extra_rtv_msaa);
        let target_desc = rtv_desc(DXGI_FORMAT_R8G8B8A8_UNORM);
        device.CreateRenderTargetView(&clear_target, Some(&target_desc), clear_target_rtv);
    }
    let dsv_heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_DSV,
            NumDescriptors: 1,
            ..Default::default()
        })
    }
    .map_err(|error| format!("dsv heap: {error}"))?;
    let clear_depth_dsv = unsafe { dsv_heap.GetCPUDescriptorHandleForHeapStart() };
    unsafe {
        let desc = dsv_desc(DXGI_FORMAT_D32_FLOAT);
        device.CreateDepthStencilView(&clear_depth, Some(&desc), clear_depth_dsv);
    }

    let allocators: Vec<ID3D12CommandAllocator> = (0..FRAMES)
        .map(|_| {
            unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }
                .map_err(|error| format!("allocator: {error}"))
        })
        .collect::<Result<_, _>>()?;
    let list: ID3D12GraphicsCommandList = unsafe {
        device.CreateCommandList(
            0,
            D3D12_COMMAND_LIST_TYPE_DIRECT,
            &allocators[0],
            None::<&ID3D12PipelineState>,
        )
    }
    .map_err(|error| format!("command list: {error}"))?;
    unsafe { list.Close() }.map_err(|error| format!("close: {error}"))?;
    let list12 = raw_command_list12(&list)?;
    let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
        .map_err(|error| format!("fence: {error}"))?;
    let fence_event = unsafe { CreateEventW(None, false, false, None) }
        .map_err(|error| format!("event: {error}"))?;
    let mut fence_value = 0u64;
    let limit = std::env::var("LAMPAS_PROBE_FRAMES")
        .ok()
        .and_then(|value| value.parse::<u32>().ok());
    let mut frames = 0u32;
    let result = (|| -> Result<(), String> {
        while KEEP_RUNNING.load(Ordering::SeqCst) {
            pump_messages();
            let index = unsafe { swapchain3.GetCurrentBackBufferIndex() } as usize;
            let allocator = &allocators[index];
            let clear = [0.1f32, 0.4, 0.7, 1.0];
            unsafe {
                allocator
                    .Reset()
                    .map_err(|error| format!("allocator reset: {error}"))?;
                list.Reset(allocator, None::<&ID3D12PipelineState>)
                    .map_err(|error| format!("list reset: {error}"))?;
                list.ResourceBarrier(&[barrier(
                    &targets[index],
                    D3D12_RESOURCE_STATE_PRESENT,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                )]);
                list.ClearRenderTargetView(rtvs[index], &clear, None);
                list.ResourceBarrier(&[barrier(
                    &targets[index],
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    D3D12_RESOURCE_STATE_PRESENT,
                )]);
                list.ResourceBarrier(&[
                    barrier(
                        &dest_copy,
                        D3D12_RESOURCE_STATE_COMMON,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    ),
                    barrier(
                        &fill_buffer,
                        D3D12_RESOURCE_STATE_COMMON,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    ),
                    barrier(
                        &copy_resources_dest,
                        D3D12_RESOURCE_STATE_COMMON,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    ),
                    barrier(
                        &tex_clear,
                        D3D12_RESOURCE_STATE_COMMON,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    ),
                    barrier(
                        &tex_src,
                        D3D12_RESOURCE_STATE_COMMON,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    ),
                    barrier(
                        &tex_dst,
                        D3D12_RESOURCE_STATE_COMMON,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    ),
                    barrier(
                        &tex_upload,
                        D3D12_RESOURCE_STATE_COMMON,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    ),
                    barrier(
                        &msaa_destination,
                        D3D12_RESOURCE_STATE_COMMON,
                        D3D12_RESOURCE_STATE_RESOLVE_DEST,
                    ),
                    barrier(
                        &query_destination,
                        D3D12_RESOURCE_STATE_COMMON,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    ),
                    barrier(
                        &tiled_buffer,
                        D3D12_RESOURCE_STATE_COMMON,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    ),
                ]);
                let copy_tiles_async: unsafe extern "system" fn(
                    *mut c_void,
                    *mut c_void,
                    *const D3D12_TILED_RESOURCE_COORDINATE,
                    *const D3D12_TILE_REGION_SIZE,
                    *mut c_void,
                    u64,
                    D3D12_TILE_COPY_FLAGS,
                ) = std::mem::transmute(list12_slot(list12, COPY_TILES_ASYNC));
                copy_tiles_async(
                    list12,
                    Interface::as_raw(&tiled_buffer),
                    &tile_start,
                    &tile_region,
                    Interface::as_raw(&tile_upload),
                    0,
                    D3D12_TILE_COPY_FLAG_LINEAR_BUFFER_TO_SWIZZLED_TILED_RESOURCE,
                );

                let dest = Interface::as_raw(&dest_copy);
                let source = Interface::as_raw(&upload_source);
                let destinations = [dest, dest];
                let destination_offsets = [0u64, 64];
                let sources = [source, source];
                let source_offsets = [0u64, 16];
                let sizes = [32u64, 16];
                let copy_buffer_regions: unsafe extern "system" fn(
                    *mut c_void,
                    u32,
                    *const *mut c_void,
                    *const u64,
                    *const *mut c_void,
                    *const u64,
                    *const u64,
                ) = std::mem::transmute(list12_slot(list12, COPY_BUFFER_REGIONS));
                copy_buffer_regions(
                    list12,
                    2,
                    destinations.as_ptr(),
                    destination_offsets.as_ptr(),
                    sources.as_ptr(),
                    source_offsets.as_ptr(),
                    sizes.as_ptr(),
                );

                let fill = FillBufferDesc {
                    buffer: Interface::as_raw(&fill_buffer),
                    offset: 0,
                    fill_value: ClearData {
                        bytes: [0xde, 0xad, 0xbe, 0xef, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
                    },
                    format: DXGI_FORMAT_UNKNOWN.0 as u32,
                    raw_pattern_size_in_bytes: 4,
                    repeat_count: 16,
                };
                let fill_buffers: unsafe extern "system" fn(
                    *mut c_void,
                    u32,
                    *const FillBufferDesc,
                ) = std::mem::transmute(list12_slot(list12, FILL_BUFFERS));
                fill_buffers(list12, 1, &fill);

                let resource_destinations = [Interface::as_raw(&copy_resources_dest)];
                let resource_sources = [Interface::as_raw(&copy_resources_source)];
                let copy_resources: unsafe extern "system" fn(
                    *mut c_void,
                    u32,
                    *const *mut c_void,
                    *const *mut c_void,
                ) = std::mem::transmute(list12_slot(list12, COPY_RESOURCES));
                copy_resources(
                    list12,
                    1,
                    resource_destinations.as_ptr(),
                    resource_sources.as_ptr(),
                );

                let clear_texture = ClearTextureDesc {
                    texture: Interface::as_raw(&tex_clear),
                    subresource_index: 0,
                    clear_value: clear_value_uints([
                        0x1111_1111,
                        0x2222_2222,
                        0x3333_3333,
                        0x4444_4444,
                    ]),
                    format: DXGI_FORMAT_R32G32B32A32_UINT.0 as u32,
                    region: std::ptr::null(),
                };
                let clear_texture_subresources: unsafe extern "system" fn(
                    *mut c_void,
                    u32,
                    *const ClearTextureDesc,
                ) = std::mem::transmute(list12_slot(list12, CLEAR_TEXTURE_SUBRESOURCES));
                clear_texture_subresources(list12, 1, &clear_texture);

                let clear_color_source = ClearTextureDesc {
                    texture: Interface::as_raw(&tex_src),
                    subresource_index: 0,
                    clear_value: clear_value_floats([0.25, 0.5, 0.75, 1.0]),
                    format: DXGI_FORMAT_R8G8B8A8_UNORM.0 as u32,
                    region: std::ptr::null(),
                };
                clear_texture_subresources(list12, 1, &clear_color_source);

                list.ResourceBarrier(&[barrier(
                    &tex_src,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                )]);

                let texture_regions = TextureCopyDesc {
                    kind: 0,
                    num_regions: 0,
                    copy_regions: std::ptr::null(),
                    data: TextureCopyData {
                        texture_to_texture: TextureTextureCopyDesc {
                            destination: Interface::as_raw(&tex_dst),
                            destination_subresource: 0,
                            source: Interface::as_raw(&tex_src),
                            source_subresource: 0,
                        },
                    },
                };
                let buffer_texture = TextureCopyDesc {
                    kind: 1,
                    num_regions: 0,
                    copy_regions: std::ptr::null(),
                    data: TextureCopyData {
                        buffer_texture: BufferTextureCopyDesc {
                            buffer: Interface::as_raw(&texture_upload_buffer),
                            texture: Interface::as_raw(&tex_upload),
                            subresource: 0,
                            placed_footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                                Offset: 0,
                                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                                    Width: 8,
                                    Height: 8,
                                    Depth: 1,
                                    RowPitch: 32,
                                },
                            },
                        },
                    },
                };
                let copy_texture_descs = [texture_regions, buffer_texture];
                let copy_texture_regions: unsafe extern "system" fn(
                    *mut c_void,
                    u32,
                    *const TextureCopyDesc,
                ) = std::mem::transmute(list12_slot(list12, COPY_TEXTURE_REGIONS));
                copy_texture_regions(list12, 2, copy_texture_descs.as_ptr());

                list.ResourceBarrier(&[
                    barrier(
                        &tex_src,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                        D3D12_RESOURCE_STATE_COMMON,
                    ),
                    barrier(
                        &tex_dst,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        D3D12_RESOURCE_STATE_COMMON,
                    ),
                    barrier(
                        &tex_upload,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        D3D12_RESOURCE_STATE_COMMON,
                    ),
                    barrier(
                        &tex_clear,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        D3D12_RESOURCE_STATE_COMMON,
                    ),
                ]);

                list.ClearRenderTargetView(extra_rtv_msaa, &[0.2, 0.4, 0.6, 1.0], None);
                list.ResourceBarrier(&[barrier(
                    &msaa_source,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    D3D12_RESOURCE_STATE_RESOLVE_SOURCE,
                )]);
                let resolve_region: unsafe extern "system" fn(
                    *mut c_void,
                    *mut c_void,
                    u32,
                    u32,
                    u32,
                    *mut c_void,
                    u32,
                    *const RECT,
                    i32,
                    i32,
                ) = std::mem::transmute(list12_slot(list12, RESOLVE_SUBRESOURCE_REGION_ASYNC));
                resolve_region(
                    list12,
                    Interface::as_raw(&msaa_destination),
                    0,
                    0,
                    0,
                    Interface::as_raw(&msaa_source),
                    0,
                    std::ptr::null(),
                    DXGI_FORMAT_R8G8B8A8_UNORM.0,
                    D3D12_RESOLVE_MODE_AVERAGE.0,
                );
                list.ResourceBarrier(&[
                    barrier(
                        &msaa_source,
                        D3D12_RESOURCE_STATE_RESOLVE_SOURCE,
                        D3D12_RESOURCE_STATE_RENDER_TARGET,
                    ),
                    barrier(
                        &msaa_destination,
                        D3D12_RESOURCE_STATE_RESOLVE_DEST,
                        D3D12_RESOURCE_STATE_COMMON,
                    ),
                ]);

                list.OMSetRenderTargets(1, Some(&clear_target_rtv), false, Some(&clear_depth_dsv));
                let rt_clear = clear_value_floats([0.9, 0.8, 0.1, 0.5]);
                let clear_bound_rt: unsafe extern "system" fn(
                    *mut c_void,
                    u32,
                    *const ClearData,
                    *const u32,
                    *const *const D3D12_BOX,
                ) = std::mem::transmute(list12_slot(list12, CLEAR_BOUND_RENDER_TARGET_VIEWS));
                clear_bound_rt(list12, 1, &rt_clear, std::ptr::null(), std::ptr::null());
                let clear_bound_ds: unsafe extern "system" fn(
                    *mut c_void,
                    i32,
                    f32,
                    u8,
                    u32,
                    *const D3D12_BOX,
                ) = std::mem::transmute(list12_slot(list12, CLEAR_BOUND_DEPTH_STENCIL_VIEW));
                clear_bound_ds(
                    list12,
                    D3D12_CLEAR_FLAG_DEPTH.0,
                    0.5,
                    0,
                    0,
                    std::ptr::null(),
                );

                list.BeginQuery(&query_heap, D3D12_QUERY_TYPE_OCCLUSION, 0);
                list.EndQuery(&query_heap, D3D12_QUERY_TYPE_OCCLUSION, 0);
                list.BeginQuery(&query_heap, D3D12_QUERY_TYPE_OCCLUSION, 1);
                list.EndQuery(&query_heap, D3D12_QUERY_TYPE_OCCLUSION, 1);
                let resolve_query: unsafe extern "system" fn(
                    *mut c_void,
                    *mut c_void,
                    i32,
                    u32,
                    u32,
                    *mut c_void,
                    u64,
                ) = std::mem::transmute(list12_slot(list12, RESOLVE_QUERY_DATA_ASYNC));
                resolve_query(
                    list12,
                    Interface::as_raw(&query_heap),
                    D3D12_QUERY_TYPE_OCCLUSION.0,
                    0,
                    2,
                    Interface::as_raw(&query_destination),
                    0,
                );

                list.ResourceBarrier(&[barrier(
                    &tiled_buffer,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                )]);
                copy_tiles_async(
                    list12,
                    Interface::as_raw(&tiled_buffer),
                    &tile_start,
                    &tile_region,
                    Interface::as_raw(&tile_readback),
                    0,
                    D3D12_TILE_COPY_FLAG_SWIZZLED_TILED_RESOURCE_TO_LINEAR_BUFFER,
                );
                list.ResourceBarrier(&[barrier(
                    &tiled_buffer,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                    D3D12_RESOURCE_STATE_COMMON,
                )]);
                list.ResourceBarrier(&[
                    barrier(
                        &dest_copy,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        D3D12_RESOURCE_STATE_COMMON,
                    ),
                    barrier(
                        &fill_buffer,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        D3D12_RESOURCE_STATE_COMMON,
                    ),
                    barrier(
                        &copy_resources_dest,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        D3D12_RESOURCE_STATE_COMMON,
                    ),
                    barrier(
                        &query_destination,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        D3D12_RESOURCE_STATE_COMMON,
                    ),
                ]);
                list.Close()
                    .map_err(|error| format!("list close: {error}"))?;
            }
            let command_list: ID3D12CommandList =
                list.cast().map_err(|error| format!("list cast: {error}"))?;
            fence_value += 1;
            unsafe {
                queue.ExecuteCommandLists(&[Some(command_list)]);
                queue
                    .Signal(&fence, fence_value)
                    .map_err(|error| format!("signal: {error}"))?;
                if fence.GetCompletedValue() < fence_value {
                    fence
                        .SetEventOnCompletion(fence_value, fence_event)
                        .map_err(|error| format!("fence wait: {error}"))?;
                    WaitForSingleObject(fence_event, 20_000);
                }
                let present = swapchain3.Present(1, DXGI_PRESENT(0));
                if present.is_err() {
                    return Err(format!("present: {present:?}"));
                }
            }
            frames += 1;
            if limit.is_some_and(|limit| frames >= limit) {
                break;
            }
        }
        Ok(())
    })();
    unsafe {
        let _ = CloseHandle(fence_event);
        release(list12);
    }
    result
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("probe error: {message}");
            ExitCode::FAILURE
        }
    }
}
