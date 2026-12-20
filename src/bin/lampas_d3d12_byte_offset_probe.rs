#![cfg(target_os = "windows")]

use std::ffi::{CString, c_char, c_void};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::{D3D_FEATURE_LEVEL_11_0, ID3DBlob};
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

const D3D12_SDK_VERSION: u32 = 621;
const D3D12_FEATURE_OPTIONS22: D3D12_FEATURE = D3D12_FEATURE(65);
const CLSID_SDK_CONFIGURATION: GUID = GUID::from_u128(0x7cda_6aca_a03e_49c8_9458_0334_d20e_07ce);
const IID_SDK_CONFIGURATION1: GUID = GUID::from_u128(0x8aaf_9303_ad25_48b9_9a57_d9c3_7e00_9d9f);
const IID_DEVICE_FACTORY: GUID = GUID::from_u128(0x61f3_07d3_d34e_4e7c_8374_3ba4_de23_cccb);
const IID_DEVICE15: GUID = GUID::from_u128(0x76cff76f_1e9b_4450_8cdc_34f1af788e5b);
const SRV_DIMENSION_BUFFER_BYTE_OFFSET: i32 = 12;
const UAV_DIMENSION_BUFFER_BYTE_OFFSET: i32 = 9;
const DEFAULT_SHADER_4_COMPONENT_MAPPING: u32 = 0x1688;

static KEEP_RUNNING: AtomicBool = AtomicBool::new(true);

const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
const FRAMES: usize = 2;
const BUFFER_BYTES: usize = 64;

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
    let path = std::path::PathBuf::from(value);
    let mut directory = if path.is_file() {
        path.parent()
            .map(std::path::PathBuf::from)
            .unwrap_or_default()
    } else {
        path
    };
    let mut text = directory.to_string_lossy().into_owned();
    if !text.ends_with('\\') && !text.ends_with('/') {
        text.push('\\');
        directory = std::path::PathBuf::from(text.clone());
    }
    let core = directory.join("D3D12Core.dll");
    if core.is_file() {
        Ok(text)
    } else {
        Err(format!(
            "D3D12 runtime 1.621 not configured: {} is missing",
            core.display()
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

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Options22FeatureData {
    shader_execution_reordering_actually_reorders: i32,
    create_byte_offset_views_supported: i32,
    max_1d_dispatch_size: u32,
    max_1d_dispatch_mesh_size: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ByteOffsetSrvDesc {
    format: i32,
    dimension: i32,
    component_mapping: u32,
    offset: u64,
    size: u64,
    structure_byte_stride: u32,
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ByteOffsetUavDesc {
    format: i32,
    dimension: i32,
    offset: u64,
    size: u64,
    structure_byte_stride: u32,
    counter_offset: u64,
    flags: u32,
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
            let class_name = wide("lampas-d3d12-byte-offset-probe");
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
            let title = wide("lampas d3d12 byte offset probe");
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

fn load_shader(name: &str) -> Result<Vec<u8>, String> {
    let directory = std::env::var_os("LAMPAS_PROBE_SHADER_DIR")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| "LAMPAS_PROBE_SHADER_DIR is not set".to_owned())?;
    let path = directory.join(name);
    std::fs::read(&path).map_err(|error| format!("reading {}: {error}", path.display()))
}

fn root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature, String> {
    let ranges = [
        D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: 0,
        },
        D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: 0,
        },
    ];
    let parameters = [
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                    NumDescriptorRanges: 1,
                    pDescriptorRanges: &ranges[0],
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                    NumDescriptorRanges: 1,
                    pDescriptorRanges: &ranges[1],
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
    ];
    let desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: parameters.len() as u32,
        pParameters: parameters.as_ptr(),
        NumStaticSamplers: 0,
        pStaticSamplers: std::ptr::null(),
        Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
    };
    let mut blob: Option<ID3DBlob> = None;
    let mut error_blob: Option<ID3DBlob> = None;
    unsafe {
        D3D12SerializeRootSignature(
            &desc,
            D3D_ROOT_SIGNATURE_VERSION_1,
            &mut blob,
            Some(&mut error_blob),
        )
    }
    .map_err(|error| format!("root signature serialize: {error}"))?;
    let blob = blob.ok_or_else(|| "root signature blob missing".to_owned())?;
    let bytes = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    };
    unsafe { device.CreateRootSignature(0, bytes) }
        .map_err(|error| format!("root signature: {error}"))
}

fn pipeline(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    bytecode: &[u8],
) -> Result<ID3D12PipelineState, String> {
    let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
        pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
        CS: D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytecode.as_ptr().cast(),
            BytecodeLength: bytecode.len(),
        },
        ..Default::default()
    };
    unsafe { device.CreateComputePipelineState(&desc) }
        .map_err(|error| format!("compute pipeline: {error}"))
}

fn buffer_desc(size: u64, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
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
        Flags: flags,
    }
}

fn create_buffer(
    device: &ID3D12Device,
    heap_type: D3D12_HEAP_TYPE,
    state: D3D12_RESOURCE_STATES,
    flags: D3D12_RESOURCE_FLAGS,
    name: &str,
) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: heap_type,
        ..Default::default()
    };
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &buffer_desc(BUFFER_BYTES as u64, flags),
            state,
            None,
            &mut resource,
        )
    }
    .map_err(|error| format!("buffer: {error}"))?;
    let resource = resource.ok_or_else(|| "buffer creation returned no resource".to_owned())?;
    set_name(&resource, name);
    Ok(resource)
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
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: std::mem::ManuallyDrop::new(Some(resource.clone())),
                StateBefore: before,
                StateAfter: after,
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
            }),
        },
    }
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
        .map_err(|error| format!("dxgi factory: {error}"))?;
    let device = create_runtime_device()?;
    let mut options = Options22FeatureData::default();
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_OPTIONS22,
            (&mut options as *mut Options22FeatureData).cast(),
            std::mem::size_of::<Options22FeatureData>() as u32,
        )
    };
    if result.is_err() || options.create_byte_offset_views_supported == 0 {
        return Err("byte offset views unsupported: device reports no support".to_owned());
    }
    let raw_device = device.as_raw();
    let mut device15 = std::ptr::null_mut();
    let query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
        unsafe { std::mem::transmute(object_slot(raw_device, 0)) };
    let result = unsafe { query(raw_device, &IID_DEVICE15, &mut device15) };
    if result.0 < 0 || device15.is_null() {
        return Err("byte offset views unsupported: ID3D12Device15 unavailable".to_owned());
    }
    let shader = load_shader("byte_offset.dxil")?;
    let root = root_signature(&device)?;
    let pipeline = pipeline(&device, &root, &shader)
        .map_err(|error| format!("byte offset pipeline unsupported: {error}"))?;
    let input = create_buffer(
        &device,
        D3D12_HEAP_TYPE_UPLOAD,
        D3D12_RESOURCE_STATE_GENERIC_READ,
        D3D12_RESOURCE_FLAG_NONE,
        "byte-offset-input",
    )?;
    let output = create_buffer(
        &device,
        D3D12_HEAP_TYPE_DEFAULT,
        D3D12_RESOURCE_STATE_COMMON,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        "byte-offset-output",
    )?;
    let input_values: Vec<f32> = (1..=16).map(|value| value as f32).collect();
    let read_range = D3D12_RANGE { Begin: 0, End: 0 };
    let mut pointer: *mut c_void = std::ptr::null_mut();
    unsafe {
        input
            .Map(0, Some(&read_range), Some(&mut pointer))
            .map_err(|error| format!("input map: {error}"))?;
    }
    if pointer.is_null() {
        return Err("input map returned a null pointer".to_owned());
    }
    unsafe {
        std::ptr::copy_nonoverlapping(
            input_values.as_ptr().cast::<u8>(),
            pointer.cast::<u8>(),
            BUFFER_BYTES,
        );
        input.Unmap(0, None);
    }
    let heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: 2,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        })
    }
    .map_err(|error| format!("descriptor heap: {error}"))?;
    let increment =
        unsafe { device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) }
            as usize;
    let cpu = unsafe { heap.GetCPUDescriptorHandleForHeapStart() };
    let gpu = unsafe { heap.GetGPUDescriptorHandleForHeapStart() };
    let srv = ByteOffsetSrvDesc {
        format: 41,
        dimension: SRV_DIMENSION_BUFFER_BYTE_OFFSET,
        component_mapping: DEFAULT_SHADER_4_COMPONENT_MAPPING,
        offset: 16,
        size: 16,
        structure_byte_stride: 0,
        flags: 0,
    };
    let try_srv: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const c_void,
        D3D12_CPU_DESCRIPTOR_HANDLE,
    ) -> HRESULT = unsafe {
        std::mem::transmute(object_slot(
            device15,
            std::mem::size_of::<ID3D12Device14_Vtbl>() / 8 + 2,
        ))
    };
    let result = unsafe {
        try_srv(
            device15,
            input.as_raw(),
            (&srv as *const ByteOffsetSrvDesc).cast(),
            cpu,
        )
    };
    if result.0 < 0 {
        return Err(format!(
            "byte offset views unsupported: TryCreateShaderResourceView failed 0x{:08x}",
            result.0
        ));
    }
    let mut uav_cpu = cpu;
    uav_cpu.ptr += increment;
    let uav = ByteOffsetUavDesc {
        format: 41,
        dimension: UAV_DIMENSION_BUFFER_BYTE_OFFSET,
        offset: 32,
        size: 16,
        structure_byte_stride: 0,
        counter_offset: 0,
        flags: 0,
    };
    let try_uav: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *mut c_void,
        *const c_void,
        D3D12_CPU_DESCRIPTOR_HANDLE,
    ) -> HRESULT = unsafe {
        std::mem::transmute(object_slot(
            device15,
            std::mem::size_of::<ID3D12Device14_Vtbl>() / 8 + 3,
        ))
    };
    let result = unsafe {
        try_uav(
            device15,
            output.as_raw(),
            std::ptr::null_mut(),
            (&uav as *const ByteOffsetUavDesc).cast(),
            uav_cpu,
        )
    };
    if result.0 < 0 {
        return Err(format!(
            "byte offset views unsupported: TryCreateUnorderedAccessView failed 0x{:08x}",
            result.0
        ));
    }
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
            let color = [0.1f32, 0.4, 0.7, 1.0];
            unsafe {
                allocator
                    .Reset()
                    .map_err(|error| format!("allocator reset: {error}"))?;
                list.Reset(allocator, None::<&ID3D12PipelineState>)
                    .map_err(|error| format!("list reset: {error}"))?;
                list.SetDescriptorHeaps(&[Some(heap.clone())]);
                list.SetComputeRootSignature(&root);
                list.SetComputeRootDescriptorTable(0, gpu);
                let mut uav_gpu = gpu;
                uav_gpu.ptr += increment as u64;
                list.SetComputeRootDescriptorTable(1, uav_gpu);
                list.SetPipelineState(&pipeline);
                list.Dispatch(1, 1, 1);
                list.ResourceBarrier(&[barrier(
                    &targets[index],
                    D3D12_RESOURCE_STATE_PRESENT,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                )]);
                list.ClearRenderTargetView(rtvs[index], &color, None);
                list.ResourceBarrier(&[barrier(
                    &targets[index],
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    D3D12_RESOURCE_STATE_PRESENT,
                )]);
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
        release(device15);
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
