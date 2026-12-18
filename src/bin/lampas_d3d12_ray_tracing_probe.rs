#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, RECT, WPARAM};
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
use windows::core::{Interface, PCWSTR};

static KEEP_RUNNING: AtomicBool = AtomicBool::new(true);

const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
const FRAMES: u32 = 2;
const IDENTIFIER_BYTES: usize = 32;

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
            let class_name = wide("lampas-d3d12-ray-tracing-probe");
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
            let title = wide("lampas d3d12 ray tracing probe");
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

fn read_bytes(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|error| format!("reading {}: {error}", path.display()))
}

fn set_name(resource: &ID3D12Resource, name: &str) {
    let name = wide(name);
    let _ = unsafe { resource.SetName(PCWSTR(name.as_ptr())) };
}

fn create_buffer(
    device: &ID3D12Device,
    heap_type: D3D12_HEAP_TYPE,
    size: u64,
    flags: D3D12_RESOURCE_FLAGS,
    initial_state: D3D12_RESOURCE_STATES,
    name: &str,
) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: heap_type,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: size.max(16),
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
    let mut buffer: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            initial_state,
            None,
            &mut buffer,
        )
    }
    .map_err(|error| format!("{name} buffer: {error}"))?;
    let buffer = buffer.ok_or_else(|| format!("{name} buffer missing"))?;
    set_name(&buffer, name);
    Ok(buffer)
}

fn upload_buffer(
    device: &ID3D12Device,
    bytes: &[u8],
    name: &str,
) -> Result<ID3D12Resource, String> {
    let buffer = create_buffer(
        device,
        D3D12_HEAP_TYPE_UPLOAD,
        bytes.len() as u64,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_GENERIC_READ,
        name,
    )?;
    let mut mapped: *mut c_void = std::ptr::null_mut();
    unsafe {
        buffer
            .Map(0, None, Some(&mut mapped))
            .map_err(|error| format!("map {name}: {error}"))?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.cast::<u8>(), bytes.len());
        buffer.Unmap(0, None);
    }
    Ok(buffer)
}

fn wait_gpu(device: &ID3D12Device, queue: &ID3D12CommandQueue) {
    unsafe {
        if let Ok(fence) = device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE)
            && let Ok(event) = CreateEventW(None, false, false, None)
        {
            let _ = queue.Signal(&fence, 1);
            if fence.GetCompletedValue() < 1 {
                let _ = fence.SetEventOnCompletion(1, event);
                WaitForSingleObject(event, 10_000);
            }
            let _ = CloseHandle(event);
        }
    }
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

fn uav_barrier(resource: &ID3D12Resource) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            UAV: ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                pResource: ManuallyDrop::new(Some(resource.clone())),
            }),
        },
    }
}

fn read_debug_messages(device: &ID3D12Device) {
    match device.cast::<ID3D12InfoQueue>() {
        Ok(info) => {
            let count = unsafe { info.GetNumStoredMessages() };
            eprintln!("debug layer messages: {count}");
            for index in 0..count {
                let mut size = 0usize;
                let _ = unsafe { info.GetMessage(index, None, &mut size) };
                let mut bytes = vec![0u64; size.div_ceil(8)];
                let message = bytes.as_mut_ptr().cast::<D3D12_MESSAGE>();
                if unsafe { info.GetMessage(index, Some(message), &mut size) }.is_ok() {
                    let text =
                        unsafe { std::ffi::CStr::from_ptr((*message).pDescription.cast::<i8>()) };
                    eprintln!("debug layer: {}", text.to_string_lossy());
                }
            }
        }
        Err(error) => eprintln!("debug layer info queue unavailable: {error}"),
    }
}

fn create_root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature, String> {
    let range = D3D12_DESCRIPTOR_RANGE {
        RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
        NumDescriptors: 1,
        BaseShaderRegister: 0,
        RegisterSpace: 0,
        OffsetInDescriptorsFromTableStart: 0,
    };
    let parameters = [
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

struct State {
    object: ID3D12StateObject,
    properties: ID3D12StateObjectProperties,
}

fn create_state_object(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    library: &[u8],
) -> Result<State, String> {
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
    let any_hit = wide("AnyHit");
    let closest_hit = wide("ClosestHit");
    let hit_desc = D3D12_HIT_GROUP_DESC {
        HitGroupExport: PCWSTR(hit_name.as_ptr()),
        Type: D3D12_HIT_GROUP_TYPE_TRIANGLES,
        AnyHitShaderImport: PCWSTR(any_hit.as_ptr()),
        ClosestHitShaderImport: PCWSTR(closest_hit.as_ptr()),
        IntersectionShaderImport: PCWSTR::null(),
    };
    let hit_alt_name = wide("HitGroupAlt");
    let closest_hit_alt = wide("ClosestHitAlt");
    let hit_alt_desc = D3D12_HIT_GROUP_DESC {
        HitGroupExport: PCWSTR(hit_alt_name.as_ptr()),
        Type: D3D12_HIT_GROUP_TYPE_TRIANGLES,
        AnyHitShaderImport: PCWSTR::null(),
        ClosestHitShaderImport: PCWSTR(closest_hit_alt.as_ptr()),
        IntersectionShaderImport: PCWSTR::null(),
    };
    let shader_config = D3D12_RAYTRACING_SHADER_CONFIG {
        MaxPayloadSizeInBytes: 8,
        MaxAttributeSizeInBytes: 8,
    };
    let pipeline_config = D3D12_RAYTRACING_PIPELINE_CONFIG {
        MaxTraceRecursionDepth: 1,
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
            Type: D3D12_STATE_SUBOBJECT_TYPE_HIT_GROUP,
            pDesc: (&hit_alt_desc as *const D3D12_HIT_GROUP_DESC).cast(),
        },
        D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_RAYTRACING_SHADER_CONFIG,
            pDesc: (&shader_config as *const D3D12_RAYTRACING_SHADER_CONFIG).cast(),
        },
        D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_RAYTRACING_PIPELINE_CONFIG,
            pDesc: (&pipeline_config as *const D3D12_RAYTRACING_PIPELINE_CONFIG).cast(),
        },
    ];
    let desc = D3D12_STATE_OBJECT_DESC {
        Type: D3D12_STATE_OBJECT_TYPE_RAYTRACING_PIPELINE,
        NumSubobjects: subobjects.len() as u32,
        pSubobjects: subobjects.as_ptr(),
    };
    let object: ID3D12StateObject = unsafe { device5.CreateStateObject(&desc) }
        .map_err(|error| format!("ray tracing state object: {error}"))?;
    let properties: ID3D12StateObjectProperties = object
        .cast()
        .map_err(|error| format!("state object properties: {error}"))?;
    Ok(State { object, properties })
}

fn shader_identifier(
    properties: &ID3D12StateObjectProperties,
    name: &str,
) -> Result<[u8; 32], String> {
    let name_wide = wide(name);
    let pointer = unsafe { properties.GetShaderIdentifier(PCWSTR(name_wide.as_ptr())) };
    if pointer.is_null() {
        return Err(format!("shader identifier {name} is missing"));
    }
    let mut identifier = [0u8; IDENTIFIER_BYTES];
    unsafe {
        std::ptr::copy_nonoverlapping(
            pointer.cast::<u8>(),
            identifier.as_mut_ptr(),
            IDENTIFIER_BYTES,
        );
    }
    Ok(identifier)
}

struct Acceleration {
    _vertex: ID3D12Resource,
    blas: ID3D12Resource,
    _instances: ID3D12Resource,
    tlas: ID3D12Resource,
    scratch: ID3D12Resource,
    blas_geometry: D3D12_RAYTRACING_GEOMETRY_DESC,
    tlas_inputs: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS,
}

fn create_acceleration(device: &ID3D12Device) -> Result<Acceleration, String> {
    let device5: ID3D12Device5 = device
        .cast()
        .map_err(|error| format!("device5 unsupported: {error}"))?;
    let vertices: [[f32; 3]; 3] = [[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [0.0, 1.0, 0.0]];
    let vertex_bytes: Vec<u8> = vertices
        .iter()
        .flat_map(|vertex| vertex.iter().flat_map(|value| value.to_le_bytes()))
        .collect();
    let vertex = upload_buffer(device, &vertex_bytes, "probe-vertices")?;
    let vertex_address = unsafe { vertex.GetGPUVirtualAddress() };
    let blas_geometry = D3D12_RAYTRACING_GEOMETRY_DESC {
        Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
        Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_NONE,
        Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
            Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                Transform3x4: 0,
                IndexFormat: DXGI_FORMAT_UNKNOWN,
                VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT,
                IndexCount: 0,
                VertexCount: 3,
                IndexBuffer: 0,
                VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                    StartAddress: vertex_address,
                    StrideInBytes: 12,
                },
            },
        },
    };
    let blas_inputs = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
        Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
        Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(
            D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE.0,
        ),
        NumDescs: 1,
        DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
        Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
            pGeometryDescs: &blas_geometry,
        },
    };
    let mut blas_info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
    unsafe {
        device5.GetRaytracingAccelerationStructurePrebuildInfo(&blas_inputs, &mut blas_info);
    }
    let blas = create_buffer(
        device,
        D3D12_HEAP_TYPE_DEFAULT,
        blas_info.ResultDataMaxSizeInBytes,
        D3D12_RESOURCE_FLAG_RAYTRACING_ACCELERATION_STRUCTURE
            | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE,
        "probe-blas",
    )?;
    let blas_address = unsafe { blas.GetGPUVirtualAddress() };
    let transform =
        |x: f32| -> [f32; 12] { [1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0] };
    let instance = |x: f32, id: u32, offset: u32| D3D12_RAYTRACING_INSTANCE_DESC {
        Transform: transform(x),
        _bitfield1: id | (0xff << 24),
        _bitfield2: offset & 0x00ff_ffff,
        AccelerationStructure: blas_address,
    };
    let instances = [instance(-1.5, 0, 0), instance(1.5, 1, 1)];
    let instance_bytes = unsafe {
        std::slice::from_raw_parts(
            instances.as_ptr().cast::<u8>(),
            std::mem::size_of_val(&instances),
        )
    };
    let instance_buffer = upload_buffer(device, instance_bytes, "probe-instances")?;
    let instance_address = unsafe { instance_buffer.GetGPUVirtualAddress() };
    let tlas_inputs = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
        Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL,
        Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(
            D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE.0,
        ),
        NumDescs: 2,
        DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
        Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
            InstanceDescs: instance_address,
        },
    };
    let mut tlas_info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
    unsafe {
        device5.GetRaytracingAccelerationStructurePrebuildInfo(&tlas_inputs, &mut tlas_info);
    }
    let tlas = create_buffer(
        device,
        D3D12_HEAP_TYPE_DEFAULT,
        tlas_info.ResultDataMaxSizeInBytes,
        D3D12_RESOURCE_FLAG_RAYTRACING_ACCELERATION_STRUCTURE
            | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE,
        "probe-tlas",
    )?;
    let scratch = create_buffer(
        device,
        D3D12_HEAP_TYPE_DEFAULT,
        blas_info
            .ScratchDataSizeInBytes
            .max(tlas_info.ScratchDataSizeInBytes)
            .max(256),
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_COMMON,
        "probe-scratch",
    )?;
    Ok(Acceleration {
        _vertex: vertex,
        blas,
        _instances: instance_buffer,
        tlas,
        scratch,
        blas_geometry,
        tlas_inputs,
    })
}

fn run(directory: &Path) -> Result<(), String> {
    let library = read_bytes(&directory.join("rt.dxil"))?;
    let window = Window::create()?;
    if std::env::var_os("LAMPAS_PROBE_DEBUG_LAYER").is_some() {
        let mut debug: Option<ID3D12Debug1> = None;
        match unsafe { D3D12GetDebugInterface(&mut debug) } {
            Ok(()) => {
                if let Some(debug) = debug {
                    unsafe { debug.EnableDebugLayer() };
                }
            }
            Err(error) => eprintln!("probe debug layer unavailable: {error}"),
        }
    }
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
        .map_err(|error| format!("dxgi factory: {error}"))?;
    let mut device_out: Option<ID3D12Device> = None;
    unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device_out) }
        .map_err(|error| format!("device: {error}"))?;
    let device = device_out.ok_or_else(|| "D3D12CreateDevice returned no device".to_owned())?;
    let device5: ID3D12Device5 = device
        .cast()
        .map_err(|error| format!("device5 unsupported: {error}"))?;
    let mut options5 = D3D12_FEATURE_DATA_D3D12_OPTIONS5::default();
    unsafe {
        device5.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS5,
            (&mut options5 as *mut D3D12_FEATURE_DATA_D3D12_OPTIONS5).cast(),
            std::mem::size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS5>() as u32,
        )
    }
    .map_err(|error| format!("options5: {error}"))?;
    if options5.RaytracingTier.0 < D3D12_RAYTRACING_TIER_1_0.0 {
        return Err("ray tracing unsupported: device reports raytracing tier below 1.0".to_owned());
    }
    let queue_desc = D3D12_COMMAND_QUEUE_DESC {
        Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
        ..Default::default()
    };
    let queue: ID3D12CommandQueue = unsafe { device.CreateCommandQueue(&queue_desc) }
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
        BufferCount: FRAMES,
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
    let rtv_increment =
        unsafe { device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) };
    let rtv_heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
            NumDescriptors: FRAMES,
            ..Default::default()
        })
    }
    .map_err(|error| format!("rtv heap: {error}"))?;
    let mut targets = Vec::new();
    for index in 0..FRAMES {
        let target: ID3D12Resource = unsafe { swapchain3.GetBuffer(index) }
            .map_err(|error| format!("back buffer: {error}"))?;
        let mut handle = unsafe { rtv_heap.GetCPUDescriptorHandleForHeapStart() };
        handle.ptr += index as usize * rtv_increment as usize;
        unsafe { device.CreateRenderTargetView(&target, None, handle) };
        targets.push(target);
    }
    let root = create_root_signature(&device)?;
    let acceleration = create_acceleration(&device)?;
    let state = create_state_object(&device, &root, &library)?;
    let identifiers = [
        ("RayGen", shader_identifier(&state.properties, "RayGen")?),
        ("MissA", shader_identifier(&state.properties, "MissA")?),
        ("MissB", shader_identifier(&state.properties, "MissB")?),
        (
            "HitGroup",
            shader_identifier(&state.properties, "HitGroup")?,
        ),
        (
            "HitGroupAlt",
            shader_identifier(&state.properties, "HitGroupAlt")?,
        ),
        (
            "Callable",
            shader_identifier(&state.properties, "Callable")?,
        ),
    ];
    let mut sbt_bytes = vec![0u8; 7 * IDENTIFIER_BYTES];
    let sbt_offsets = [
        0usize,
        2 * IDENTIFIER_BYTES,
        3 * IDENTIFIER_BYTES,
        4 * IDENTIFIER_BYTES,
        5 * IDENTIFIER_BYTES,
        6 * IDENTIFIER_BYTES,
    ];
    for ((_, identifier), offset) in identifiers.iter().zip(sbt_offsets) {
        sbt_bytes[offset..offset + IDENTIFIER_BYTES].copy_from_slice(identifier);
    }
    let sbt = upload_buffer(&device, &sbt_bytes, "probe-sbt")?;
    let sbt_address = unsafe { sbt.GetGPUVirtualAddress() };
    let output = create_buffer(
        &device,
        D3D12_HEAP_TYPE_DEFAULT,
        1024,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_COMMON,
        "probe-output",
    )?;
    let output_address = unsafe { output.GetGPUVirtualAddress() };
    let srv_heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: 1,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        })
    }
    .map_err(|error| format!("srv heap: {error}"))?;
    let srv_desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_UNKNOWN,
        ViewDimension: D3D12_SRV_DIMENSION_RAYTRACING_ACCELERATION_STRUCTURE,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            RaytracingAccelerationStructure: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_SRV {
                Location: unsafe { acceleration.tlas.GetGPUVirtualAddress() },
            },
        },
    };
    unsafe {
        device.CreateShaderResourceView(
            None,
            Some(&srv_desc),
            srv_heap.GetCPUDescriptorHandleForHeapStart(),
        )
    };
    let dispatch = D3D12_DISPATCH_RAYS_DESC {
        RayGenerationShaderRecord: D3D12_GPU_VIRTUAL_ADDRESS_RANGE {
            StartAddress: sbt_address,
            SizeInBytes: IDENTIFIER_BYTES as u64,
        },
        MissShaderTable: D3D12_GPU_VIRTUAL_ADDRESS_RANGE_AND_STRIDE {
            StartAddress: sbt_address + 2 * IDENTIFIER_BYTES as u64,
            SizeInBytes: 2 * IDENTIFIER_BYTES as u64,
            StrideInBytes: IDENTIFIER_BYTES as u64,
        },
        HitGroupTable: D3D12_GPU_VIRTUAL_ADDRESS_RANGE_AND_STRIDE {
            StartAddress: sbt_address + 4 * IDENTIFIER_BYTES as u64,
            SizeInBytes: 2 * IDENTIFIER_BYTES as u64,
            StrideInBytes: IDENTIFIER_BYTES as u64,
        },
        CallableShaderTable: D3D12_GPU_VIRTUAL_ADDRESS_RANGE_AND_STRIDE {
            StartAddress: sbt_address + 6 * IDENTIFIER_BYTES as u64,
            SizeInBytes: IDENTIFIER_BYTES as u64,
            StrideInBytes: IDENTIFIER_BYTES as u64,
        },
        Width: 1,
        Height: 1,
        Depth: 1,
    };
    let allocators: Vec<ID3D12CommandAllocator> = (0..FRAMES)
        .map(|_| {
            unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }
                .map_err(|error| format!("allocator: {error}"))
        })
        .collect::<Result<_, String>>()?;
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
    let list4: ID3D12GraphicsCommandList4 = list
        .cast()
        .map_err(|error| format!("command list4: {error}"))?;
    let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
        .map_err(|error| format!("fence: {error}"))?;
    let fence_event = unsafe { CreateEventW(None, false, false, None) }
        .map_err(|error| format!("fence event: {error}"))?;
    let mut fence_value = 0u64;
    let limit = std::env::var("LAMPAS_PROBE_FRAMES")
        .ok()
        .and_then(|value| value.parse::<u32>().ok());
    let mut frames = 0u32;
    let result = (|| -> Result<(), String> {
        while KEEP_RUNNING.load(Ordering::SeqCst) {
            pump_messages();
            let index = unsafe { swapchain3.GetCurrentBackBufferIndex() };
            let allocator = &allocators[index as usize];
            unsafe {
                allocator
                    .Reset()
                    .map_err(|error| format!("allocator reset: {error}"))?;
                list.Reset(allocator, None::<&ID3D12PipelineState>)
                    .map_err(|error| format!("list reset: {error}"))?;
            }
            let to_render = barrier(
                &targets[index as usize],
                D3D12_RESOURCE_STATE_PRESENT,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            );
            unsafe {
                list.ResourceBarrier(&[to_render]);
                let mut handle = rtv_heap.GetCPUDescriptorHandleForHeapStart();
                handle.ptr += index as usize * rtv_increment as usize;
                list.OMSetRenderTargets(1, Some(&handle), false, None);
                let color = [0.25f32, 0.5, 0.75, 1.0];
                list.ClearRenderTargetView(handle, &color, Some(&[]));
                let viewport = D3D12_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: WIDTH as f32,
                    Height: HEIGHT as f32,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                };
                list.RSSetViewports(&[viewport]);
                let scissor = RECT {
                    left: 0,
                    top: 0,
                    right: WIDTH as i32,
                    bottom: HEIGHT as i32,
                };
                list.RSSetScissorRects(&[scissor]);
                list.SetDescriptorHeaps(&[Some(srv_heap.clone())]);
                list.SetComputeRootSignature(&root);
                list.SetComputeRootDescriptorTable(
                    0,
                    srv_heap.GetGPUDescriptorHandleForHeapStart(),
                );
                list.SetComputeRootUnorderedAccessView(1, output_address);
                list4.SetPipelineState1(&state.object);
                let blas_inputs = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
                    Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
                    Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(
                        D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE.0,
                    ),
                    NumDescs: 1,
                    DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
                    Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
                        pGeometryDescs: &acceleration.blas_geometry,
                    },
                };
                let blas_desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                    DestAccelerationStructureData: acceleration.blas.GetGPUVirtualAddress(),
                    Inputs: blas_inputs,
                    SourceAccelerationStructureData: 0,
                    ScratchAccelerationStructureData: acceleration.scratch.GetGPUVirtualAddress(),
                };
                list4.BuildRaytracingAccelerationStructure(&blas_desc, None);
                list.ResourceBarrier(&[
                    uav_barrier(&acceleration.blas),
                    uav_barrier(&acceleration.scratch),
                ]);
                let tlas_desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                    DestAccelerationStructureData: acceleration.tlas.GetGPUVirtualAddress(),
                    Inputs: acceleration.tlas_inputs,
                    SourceAccelerationStructureData: 0,
                    ScratchAccelerationStructureData: acceleration.scratch.GetGPUVirtualAddress(),
                };
                list4.BuildRaytracingAccelerationStructure(&tlas_desc, None);
                list.ResourceBarrier(&[
                    uav_barrier(&acceleration.tlas),
                    uav_barrier(&acceleration.blas),
                ]);
                list4.DispatchRays(&dispatch);
            }
            let to_present = barrier(
                &targets[index as usize],
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_PRESENT,
            );
            unsafe {
                list.ResourceBarrier(&[to_present]);
                if let Err(error) = list.Close() {
                    read_debug_messages(&device);
                    return Err(format!("close: {error}"));
                }
                let command_list: ID3D12CommandList =
                    list.cast().map_err(|error| format!("cast: {error}"))?;
                queue.ExecuteCommandLists(&[Some(command_list)]);
            }
            fence_value += 1;
            unsafe {
                queue
                    .Signal(&fence, fence_value)
                    .map_err(|error| format!("signal: {error}"))?;
                if fence.GetCompletedValue() < fence_value {
                    fence
                        .SetEventOnCompletion(fence_value, fence_event)
                        .map_err(|error| format!("fence wait: {error}"))?;
                    WaitForSingleObject(fence_event, 10_000);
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
    wait_gpu(&device, &queue);
    unsafe {
        let _ = CloseHandle(fence_event);
    }
    result
}

fn main() -> ExitCode {
    let directory = std::env::var_os("LAMPAS_PROBE_SHADER_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    match run(&directory) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("probe error: {message}");
            ExitCode::FAILURE
        }
    }
}
