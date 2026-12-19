#![cfg(target_os = "windows")]

use std::ffi::{CString, c_char, c_void};
use std::mem::ManuallyDrop;
use std::path::PathBuf;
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

static KEEP_RUNNING: AtomicBool = AtomicBool::new(true);

const WIDTH: u32 = 8;
const HEIGHT: u32 = 8;
const FRAMES: usize = 2;
const D3D12_SDK_VERSION: u32 = 621;
const D3D12_FEATURE_UAV_OF_DEPTH_STENCIL: D3D12_FEATURE = D3D12_FEATURE(81);
const CLSID_SDK_CONFIGURATION: GUID = GUID::from_u128(0x7cda_6aca_a03e_49c8_9458_0334_d20e_07ce);
const IID_SDK_CONFIGURATION1: GUID = GUID::from_u128(0x8aaf_9303_ad25_48b9_9a57_d9c3_7e00_9d9f);
const IID_DEVICE_FACTORY: GUID = GUID::from_u128(0x61f3_07d3_d34e_4e7c_8374_3ba4_de23_cccb);
const DXGI_FORMAT_R32_TYPELESS: DXGI_FORMAT = DXGI_FORMAT(39);
const DXGI_FORMAT_D32_FLOAT: DXGI_FORMAT = DXGI_FORMAT(40);
const DXGI_FORMAT_R32_FLOAT: DXGI_FORMAT = DXGI_FORMAT(41);
const DXGI_FORMAT_R16_TYPELESS: DXGI_FORMAT = DXGI_FORMAT(53);
const DXGI_FORMAT_D16_UNORM: DXGI_FORMAT = DXGI_FORMAT(55);
const DXGI_FORMAT_R16_UNORM: DXGI_FORMAT = DXGI_FORMAT(56);
const DXGI_FORMAT_R32G8X24_TYPELESS: DXGI_FORMAT = DXGI_FORMAT(19);
const DXGI_FORMAT_D32_FLOAT_S8X24_UINT: DXGI_FORMAT = DXGI_FORMAT(20);
const DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS: DXGI_FORMAT = DXGI_FORMAT(21);
const DXGI_FORMAT_X32_TYPELESS_G8X24_UINT: DXGI_FORMAT = DXGI_FORMAT(22);
const DXGI_FORMAT_R32G32_UINT: DXGI_FORMAT = DXGI_FORMAT(17);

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
            let class_name = wide("lampas-d3d12-depth-uav-probe");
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
            let title = wide("lampas d3d12 depth uav probe");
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
        .map(PathBuf::from)
        .ok_or_else(|| "LAMPAS_PROBE_SHADER_DIR is not set".to_owned())?;
    let path = directory.join(name);
    std::fs::read(&path).map_err(|error| format!("reading {}: {error}", path.display()))
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DepthUavFeatureData {
    supported: i32,
    d32s8_interleaved: i32,
}

fn depth_uav_support(device: &ID3D12Device) -> Result<DepthUavFeatureData, String> {
    let mut data = DepthUavFeatureData::default();
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_UAV_OF_DEPTH_STENCIL,
            (&mut data as *mut DepthUavFeatureData).cast(),
            std::mem::size_of::<DepthUavFeatureData>() as u32,
        )
    };
    let Ok(()) = result else {
        return Err("depth uav unsupported: feature query failed".to_owned());
    };
    if data.supported == 0 {
        return Err(
            "depth uav unsupported: device reports UAVOfDepthStencilSupported false".to_owned(),
        );
    }
    Ok(data)
}

fn depth_texture(
    device: &ID3D12Device,
    format: DXGI_FORMAT,
    name: &str,
) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: WIDTH as u64,
        Height: HEIGHT,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
    };
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_DEPTH_WRITE,
            None,
            &mut resource,
        )
    }
    .map_err(|error| format!("{name} texture: {error}"))?;
    let resource = resource.ok_or_else(|| format!("{name} texture missing"))?;
    set_name(&resource, name);
    Ok(resource)
}

fn format_supports_uav(device: &ID3D12Device, format: DXGI_FORMAT) -> bool {
    let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT {
        Format: format,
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

fn d32s8_supports_uav(device: &ID3D12Device, interleaved: bool) -> bool {
    if interleaved {
        format_supports_uav(device, DXGI_FORMAT_R32G32_UINT)
    } else {
        format_supports_uav(device, DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS)
            && format_supports_uav(device, DXGI_FORMAT_X32_TYPELESS_G8X24_UINT)
    }
}

fn create_root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature, String> {
    let range = D3D12_DESCRIPTOR_RANGE {
        RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
        NumDescriptors: 1,
        BaseShaderRegister: 0,
        RegisterSpace: 0,
        OffsetInDescriptorsFromTableStart: 0,
    };
    let parameters = [
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Constants: D3D12_ROOT_CONSTANTS {
                    ShaderRegister: 0,
                    RegisterSpace: 0,
                    Num32BitValues: 4,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                    NumDescriptorRanges: 1,
                    pDescriptorRanges: &range,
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

fn create_pipeline(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    bytecode: &[u8],
    name: &str,
) -> Result<ID3D12PipelineState, String> {
    let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
        pRootSignature: ManuallyDrop::new(Some(root.clone())),
        CS: D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytecode.as_ptr().cast(),
            BytecodeLength: bytecode.len(),
        },
        NodeMask: 0,
        CachedPSO: D3D12_CACHED_PIPELINE_STATE::default(),
        Flags: D3D12_PIPELINE_STATE_FLAG_NONE,
    };
    let pipeline: ID3D12PipelineState = unsafe { device.CreateComputePipelineState(&desc) }
        .map_err(|error| format!("{name} compute pipeline: {error}"))?;
    let name = wide(name);
    let object: ID3D12Object = pipeline.cast().expect("pipeline is an object");
    let _ = unsafe { object.SetName(PCWSTR(name.as_ptr())) };
    Ok(pipeline)
}

fn add_cpu(
    base: D3D12_CPU_DESCRIPTOR_HANDLE,
    index: u32,
    increment: u32,
) -> D3D12_CPU_DESCRIPTOR_HANDLE {
    D3D12_CPU_DESCRIPTOR_HANDLE {
        ptr: base.ptr + index as usize * increment as usize,
    }
}

fn add_gpu(
    base: D3D12_GPU_DESCRIPTOR_HANDLE,
    index: u32,
    increment: u32,
) -> D3D12_GPU_DESCRIPTOR_HANDLE {
    D3D12_GPU_DESCRIPTOR_HANDLE {
        ptr: base.ptr + u64::from(index) * u64::from(increment),
    }
}

fn barrier(
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    subresource_barrier(
        resource,
        D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
        before,
        after,
    )
}

fn subresource_barrier(
    resource: &ID3D12Resource,
    subresource: u32,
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
                Subresource: subresource,
            }),
        },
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

fn uav_desc(format: DXGI_FORMAT, plane_slice: u32) -> D3D12_UNORDERED_ACCESS_VIEW_DESC {
    D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: format,
        ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_UAV {
                MipSlice: 0,
                PlaneSlice: plane_slice,
            },
        },
    }
}

fn dispatch(
    list: &ID3D12GraphicsCommandList,
    pipeline: &ID3D12PipelineState,
    gpu_base: D3D12_GPU_DESCRIPTOR_HANDLE,
    increment: u32,
    descriptor: u32,
    params: [u32; 4],
) {
    unsafe {
        list.SetPipelineState(pipeline);
        list.SetComputeRoot32BitConstants(0, 4, params.as_ptr().cast(), 0);
        list.SetComputeRootDescriptorTable(1, add_gpu(gpu_base, descriptor, increment));
        list.Dispatch(1, 1, 1);
    }
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
        .map_err(|error| format!("dxgi factory: {error}"))?;
    let device = create_runtime_device()?;
    let feature = depth_uav_support(&device)?;
    let interleaved = feature.d32s8_interleaved != 0;
    let d32s8_supported = d32s8_supports_uav(&device, interleaved);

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
    let mut targets = Vec::new();
    for index in 0..FRAMES as u32 {
        let target: ID3D12Resource = unsafe { swapchain3.GetBuffer(index) }
            .map_err(|error| format!("back buffer: {error}"))?;
        set_name(&target, &format!("probe-backbuffer-{index}"));
        targets.push(target);
    }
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
    let mut rtvs = Vec::new();
    for (index, target) in targets.iter().enumerate() {
        let mut handle = unsafe { rtv_heap.GetCPUDescriptorHandleForHeapStart() };
        handle.ptr += index * rtv_size;
        unsafe { device.CreateRenderTargetView(target, None, handle) };
        rtvs.push(handle);
    }

    let shader = load_shader("depth_uav_float.dxil")?;
    let root = create_root_signature(&device)?;
    let pipeline = create_pipeline(&device, &root, &shader, "depth-float")?;
    let stencil_pipeline = if d32s8_supported && !interleaved {
        let shader = load_shader("depth_uav_stencil.dxil")?;
        Some(create_pipeline(&device, &root, &shader, "depth-stencil")?)
    } else {
        None
    };
    let interleaved_pipeline = if d32s8_supported && interleaved {
        let shader = load_shader("depth_uav_uint2.dxil")?;
        Some(create_pipeline(
            &device,
            &root,
            &shader,
            "depth-interleaved",
        )?)
    } else {
        None
    };

    let depth32 = depth_texture(&device, DXGI_FORMAT_R32_TYPELESS, "depth-uav-float")?;
    let depth16 = depth_texture(&device, DXGI_FORMAT_R16_TYPELESS, "depth-uav-16")?;
    let depth_stencil = if d32s8_supported {
        Some(depth_texture(
            &device,
            DXGI_FORMAT_R32G8X24_TYPELESS,
            "depth-uav-d32s8",
        )?)
    } else {
        None
    };

    let dsv_heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_DSV,
            NumDescriptors: if depth_stencil.is_some() { 3 } else { 2 },
            ..Default::default()
        })
    }
    .map_err(|error| format!("dsv heap: {error}"))?;
    let dsv_size =
        unsafe { device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_DSV) };
    let dsv_base = unsafe { dsv_heap.GetCPUDescriptorHandleForHeapStart() };
    let mut dsv_resources: Vec<(&ID3D12Resource, DXGI_FORMAT)> = vec![
        (&depth32, DXGI_FORMAT_D32_FLOAT),
        (&depth16, DXGI_FORMAT_D16_UNORM),
    ];
    if let Some(depth_stencil) = depth_stencil.as_ref() {
        dsv_resources.push((depth_stencil, DXGI_FORMAT_D32_FLOAT_S8X24_UINT));
    }
    for (index, (resource, format)) in dsv_resources.into_iter().enumerate() {
        let desc = dsv_desc(format);
        unsafe {
            device.CreateDepthStencilView(
                resource,
                Some(&desc),
                add_cpu(dsv_base, index as u32, dsv_size),
            )
        };
    }

    let mut uav_descriptors: Vec<(&ID3D12Resource, DXGI_FORMAT, u32)> = vec![
        (&depth32, DXGI_FORMAT_R32_FLOAT, 0),
        (&depth16, DXGI_FORMAT_R16_UNORM, 0),
    ];
    if let Some(depth_stencil) = depth_stencil.as_ref() {
        if interleaved {
            uav_descriptors.push((depth_stencil, DXGI_FORMAT_R32G32_UINT, 0));
        } else {
            uav_descriptors.push((depth_stencil, DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS, 0));
            uav_descriptors.push((depth_stencil, DXGI_FORMAT_X32_TYPELESS_G8X24_UINT, 1));
        }
    }
    let uav_heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: uav_descriptors.len() as u32,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        })
    }
    .map_err(|error| format!("uav heap: {error}"))?;
    let uav_size =
        unsafe { device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) };
    let uav_cpu = unsafe { uav_heap.GetCPUDescriptorHandleForHeapStart() };
    let uav_gpu = unsafe { uav_heap.GetGPUDescriptorHandleForHeapStart() };
    for (index, (resource, format, plane)) in uav_descriptors.into_iter().enumerate() {
        let desc = uav_desc(format, plane);
        unsafe {
            device.CreateUnorderedAccessView(
                resource,
                None,
                Some(&desc),
                add_cpu(uav_cpu, index as u32, uav_size),
            )
        };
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
            let color = [0.1 + (frames & 3) as f32 * 0.1, 0.4, 0.7, 1.0];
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
                list.ClearRenderTargetView(rtvs[index], &color, None);
                list.ResourceBarrier(&[barrier(
                    &targets[index],
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    D3D12_RESOURCE_STATE_PRESENT,
                )]);
                list.SetComputeRootSignature(&root);
                list.SetDescriptorHeaps(&[Some(uav_heap.clone())]);

                for (slot, resource) in [(0u32, &depth32), (1u32, &depth16)] {
                    list.ClearDepthStencilView(
                        add_cpu(dsv_base, slot, dsv_size),
                        D3D12_CLEAR_FLAG_DEPTH,
                        0.25,
                        0,
                        None,
                    );
                    list.ResourceBarrier(&[barrier(
                        resource,
                        D3D12_RESOURCE_STATE_DEPTH_WRITE,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    )]);
                    dispatch(
                        &list,
                        &pipeline,
                        uav_gpu,
                        uav_size,
                        slot,
                        [WIDTH, HEIGHT, 0, frames],
                    );
                    list.ResourceBarrier(&[barrier(
                        resource,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                        D3D12_RESOURCE_STATE_DEPTH_WRITE,
                    )]);
                }
                if let Some(depth_stencil) = depth_stencil.as_ref() {
                    list.ClearDepthStencilView(
                        add_cpu(dsv_base, 2, dsv_size),
                        D3D12_CLEAR_FLAG_DEPTH | D3D12_CLEAR_FLAG_STENCIL,
                        0.25,
                        0,
                        None,
                    );
                    list.ResourceBarrier(&[
                        subresource_barrier(
                            depth_stencil,
                            0,
                            D3D12_RESOURCE_STATE_DEPTH_WRITE,
                            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                        ),
                        subresource_barrier(
                            depth_stencil,
                            1,
                            D3D12_RESOURCE_STATE_DEPTH_WRITE,
                            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                        ),
                    ]);
                    if let Some(interleaved_pipeline) = interleaved_pipeline.as_ref() {
                        dispatch(
                            &list,
                            interleaved_pipeline,
                            uav_gpu,
                            uav_size,
                            2,
                            [WIDTH, HEIGHT, 0, frames],
                        );
                    } else {
                        dispatch(
                            &list,
                            &pipeline,
                            uav_gpu,
                            uav_size,
                            2,
                            [WIDTH, HEIGHT, 0, frames],
                        );
                        dispatch(
                            &list,
                            stencil_pipeline
                                .as_ref()
                                .expect("separate D32S8 stencil pipeline exists"),
                            uav_gpu,
                            uav_size,
                            3,
                            [WIDTH, HEIGHT, 0, frames],
                        );
                    }
                    list.ResourceBarrier(&[
                        subresource_barrier(
                            depth_stencil,
                            0,
                            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                            D3D12_RESOURCE_STATE_DEPTH_WRITE,
                        ),
                        subresource_barrier(
                            depth_stencil,
                            1,
                            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                            D3D12_RESOURCE_STATE_DEPTH_WRITE,
                        ),
                    ]);
                }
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
            }
            unsafe {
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
