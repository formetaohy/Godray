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

const WIDTH: u32 = 32;
const HEIGHT: u32 = 32;
const FRAMES: usize = 2;
const D3D12_SDK_VERSION: u32 = 621;
const CLSID_SDK_CONFIGURATION: GUID = GUID::from_u128(0x7cda_6aca_a03e_49c8_9458_0334_d20e_07ce);
const IID_SDK_CONFIGURATION1: GUID = GUID::from_u128(0x8aaf_9303_ad25_48b9_9a57_d9c3_7e00_9d9f);
const IID_DEVICE_FACTORY: GUID = GUID::from_u128(0x61f3_07d3_d34e_4e7c_8374_3ba4_de23_cccb);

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
            let class_name = wide("lampas-d3d12-sm610-probe");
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
            let title = wide("lampas d3d12 sm610 probe");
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

const D3D12_FEATURE_VARIABLE_GROUPSHARED_LIMITS: D3D12_FEATURE = D3D12_FEATURE(72);
const D3D12_FEATURE_D3D12_OPTIONS_RAYTRACING2: D3D12_FEATURE = D3D12_FEATURE(75);
const RAYTRACING_PIPELINE_FLAG_ALLOW_CLUSTERED_GEOMETRY: u32 = 0x800;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VariableGroupSharedFeatureData {
    compute: u32,
    amplification: u32,
    mesh: u32,
}

fn require_shader_model(device: &ID3D12Device) -> Result<(), String> {
    let required = D3D_SHADER_MODEL(0x6a);
    let mut model = D3D12_FEATURE_DATA_SHADER_MODEL {
        HighestShaderModel: required,
    };
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_SHADER_MODEL,
            (&mut model as *mut D3D12_FEATURE_DATA_SHADER_MODEL).cast(),
            std::mem::size_of::<D3D12_FEATURE_DATA_SHADER_MODEL>() as u32,
        )
    };
    if result.is_err() || model.HighestShaderModel.0 < required.0 {
        return Err(format!(
            "sm610 unsupported: device shader model {:#x}",
            model.HighestShaderModel.0
        ));
    }
    Ok(())
}

fn variable_group_shared_limits(
    device: &ID3D12Device,
) -> Result<VariableGroupSharedFeatureData, String> {
    let mut data = VariableGroupSharedFeatureData::default();
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_VARIABLE_GROUPSHARED_LIMITS,
            (&mut data as *mut VariableGroupSharedFeatureData).cast(),
            std::mem::size_of::<VariableGroupSharedFeatureData>() as u32,
        )
    };
    if result.is_err() {
        return Err("sm610 groupshared unsupported: feature query failed".to_owned());
    }
    if data.compute < 65536 {
        return Err(format!(
            "sm610 groupshared unsupported: device reports {} bytes per compute group",
            data.compute
        ));
    }
    Ok(data)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Raytracing2FeatureData {
    clusters_and_ptlas_supported: i32,
    template_instance_prefers_compressed1: i32,
}

fn raytracing2_support(device: &ID3D12Device) -> (bool, bool) {
    let mut data = Raytracing2FeatureData::default();
    let result = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS_RAYTRACING2,
            (&mut data as *mut Raytracing2FeatureData).cast(),
            std::mem::size_of::<Raytracing2FeatureData>() as u32,
        )
    };
    if result.is_err() {
        return (false, false);
    }
    (
        data.clusters_and_ptlas_supported != 0,
        data.template_instance_prefers_compressed1 != 0,
    )
}

fn root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature, String> {
    let parameters = [
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 0,
                    RegisterSpace: 0,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 0,
                    RegisterSpace: 0,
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

fn create_raytracing_state_object(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    library: &[u8],
    allow_clusters: bool,
) -> Result<ID3D12StateObject, String> {
    let device5: ID3D12Device5 = device
        .cast()
        .map_err(|error| format!("device5 unsupported: {error}"))?;
    let root_desc = D3D12_GLOBAL_ROOT_SIGNATURE {
        pGlobalRootSignature: ManuallyDrop::new(Some(root.clone())),
    };
    let library_desc = D3D12_DXIL_LIBRARY_DESC {
        DXILLibrary: D3D12_SHADER_BYTECODE {
            pShaderBytecode: library.as_ptr().cast(),
            BytecodeLength: library.len(),
        },
        NumExports: 0,
        pExports: std::ptr::null(),
    };
    let hit_name = wide("HitGroup");
    let closest = wide("closest");
    let hit_desc = D3D12_HIT_GROUP_DESC {
        HitGroupExport: PCWSTR(hit_name.as_ptr()),
        Type: D3D12_HIT_GROUP_TYPE_TRIANGLES,
        AnyHitShaderImport: PCWSTR::null(),
        ClosestHitShaderImport: PCWSTR(closest.as_ptr()),
        IntersectionShaderImport: PCWSTR::null(),
    };
    let shader_config = D3D12_RAYTRACING_SHADER_CONFIG {
        MaxPayloadSizeInBytes: 16,
        MaxAttributeSizeInBytes: 8,
    };
    let pipeline_config = D3D12_RAYTRACING_PIPELINE_CONFIG1 {
        MaxTraceRecursionDepth: 1,
        Flags: D3D12_RAYTRACING_PIPELINE_FLAGS(if allow_clusters {
            RAYTRACING_PIPELINE_FLAG_ALLOW_CLUSTERED_GEOMETRY as i32
        } else {
            0
        }),
    };
    let subobjects = [
        D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_GLOBAL_ROOT_SIGNATURE,
            pDesc: (&root_desc as *const D3D12_GLOBAL_ROOT_SIGNATURE).cast(),
        },
        D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_DXIL_LIBRARY,
            pDesc: (&library_desc as *const D3D12_DXIL_LIBRARY_DESC).cast(),
        },
        D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_HIT_GROUP,
            pDesc: (&hit_desc as *const D3D12_HIT_GROUP_DESC).cast(),
        },
        D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_RAYTRACING_SHADER_CONFIG,
            pDesc: (&shader_config as *const D3D12_RAYTRACING_SHADER_CONFIG).cast(),
        },
        D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_RAYTRACING_PIPELINE_CONFIG1,
            pDesc: (&pipeline_config as *const D3D12_RAYTRACING_PIPELINE_CONFIG1).cast(),
        },
    ];
    let desc = D3D12_STATE_OBJECT_DESC {
        Type: D3D12_STATE_OBJECT_TYPE_RAYTRACING_PIPELINE,
        NumSubobjects: subobjects.len() as u32,
        pSubobjects: subobjects.as_ptr(),
    };
    unsafe { device5.CreateStateObject(&desc) }
        .map_err(|error| format!("ray tracing state object: {error}"))
}

fn output_buffer(device: &ID3D12Device, name: &str) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: 4096,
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
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            None,
            &mut resource,
        )
    }
    .map_err(|error| format!("{name} buffer: {error}"))?;
    let resource = resource.ok_or_else(|| format!("{name} buffer missing"))?;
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
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: ManuallyDrop::new(Some(resource.clone())),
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
    require_shader_model(&device)?;
    let limits = variable_group_shared_limits(&device)?;
    println!(
        "group-shared cs={} as={} ms={}",
        limits.compute, limits.amplification, limits.mesh
    );
    let (clusters, compressed) = raytracing2_support(&device);
    println!("raytracing2 clusters={clusters} compressed={compressed}");
    let shader = load_shader("sm610_compute.dxil")?;
    let library = load_shader("sm610_library.dxil")?;
    let root = root_signature(&device)?;
    let pipeline = create_pipeline(&device, &root, &shader, "sm610-compute")
        .map_err(|error| format!("sm610 compute pipeline unsupported: {error}"))?;
    let output = output_buffer(&device, "sm610-output")?;
    let state_object = match create_raytracing_state_object(&device, &root, &library, clusters) {
        Ok(object) => Some(object),
        Err(error) if clusters => {
            return Err(format!("sm610 clusters state object: {error}"));
        }
        Err(error) => {
            println!("sm610 state object skipped: {error}");
            None
        }
    };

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
                list.SetComputeRootSignature(&root);
                list.SetComputeRootUnorderedAccessView(1, output.GetGPUVirtualAddress());
                list.SetPipelineState(&pipeline);
                list.Dispatch(5, 1, 1);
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
    drop(state_object);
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
