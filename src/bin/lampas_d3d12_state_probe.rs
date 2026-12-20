#![cfg(target_os = "windows")]

use std::ffi::{CString, c_char, c_void};
use std::mem::ManuallyDrop;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::{
    D3D_FEATURE_LEVEL_11_0, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob,
};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, IDC_ARROW,
    LoadCursorW, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, RegisterClassW, SW_HIDE,
    SW_SHOWMINNOACTIVE, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WNDCLASSW, WS_POPUP,
};
use windows::core::{GUID, HRESULT, Interface, PCWSTR};

static KEEP_RUNNING: AtomicBool = AtomicBool::new(true);

const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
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
            let class_name = wide("lampas-d3d12-state-probe");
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
            let title = wide("lampas d3d12 state probe");
            let handle = CreateWindowExW(
                Default::default(),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP,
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

fn load_shader(name: &str) -> Result<Vec<u8>, String> {
    let directory = std::env::var_os("LAMPAS_PROBE_SHADER_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| "LAMPAS_PROBE_SHADER_DIR is not set".to_owned())?;
    let path = directory.join(name);
    std::fs::read(&path).map_err(|error| format!("reading {}: {error}", path.display()))
}

fn create_root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature, String> {
    let parameters = [D3D12_ROOT_PARAMETER {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            Constants: D3D12_ROOT_CONSTANTS {
                ShaderRegister: 0,
                RegisterSpace: 0,
                Num32BitValues: 8,
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    }];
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

fn create_generic_program(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    vs: &[u8],
    ps: &[u8],
    cull: D3D12_CULL_MODE,
    name: &str,
    sample_count: u32,
    render_target_count: u32,
    independent_blend: bool,
    ps_entry: &str,
) -> Result<(ID3D12StateObject, D3D12_PROGRAM_IDENTIFIER), String> {
    let device5: ID3D12Device5 = device
        .cast()
        .map_err(|error| format!("device5 (generic program) unsupported: {error}"))?;
    let program_name = wide(name);
    let global_root = D3D12_GLOBAL_ROOT_SIGNATURE {
        pGlobalRootSignature: ManuallyDrop::new(Some(root.clone())),
    };
    let vs_library = D3D12_DXIL_LIBRARY_DESC {
        DXILLibrary: D3D12_SHADER_BYTECODE {
            pShaderBytecode: vs.as_ptr().cast(),
            BytecodeLength: vs.len(),
        },
        NumExports: 0,
        pExports: std::ptr::null(),
    };
    let ps_library = D3D12_DXIL_LIBRARY_DESC {
        DXILLibrary: D3D12_SHADER_BYTECODE {
            pShaderBytecode: ps.as_ptr().cast(),
            BytecodeLength: ps.len(),
        },
        NumExports: 0,
        pExports: std::ptr::null(),
    };
    let mut formats = [DXGI_FORMAT_UNKNOWN; 8];
    for format in formats.iter_mut().take(render_target_count.max(1) as usize) {
        *format = DXGI_FORMAT_R8G8B8A8_UNORM;
    }
    let render_targets = D3D12_RT_FORMAT_ARRAY {
        RTFormats: formats,
        NumRenderTargets: render_target_count.max(1),
    };
    let primitive_topology = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE;
    let rasterizer = D3D12_RASTERIZER_DESC {
        FillMode: D3D12_FILL_MODE_SOLID,
        CullMode: cull,
        FrontCounterClockwise: windows::core::BOOL(0),
        DepthBias: 0,
        DepthBiasClamp: 0.0,
        SlopeScaledDepthBias: 0.0,
        DepthClipEnable: windows::core::BOOL(1),
        MultisampleEnable: windows::core::BOOL(0),
        AntialiasedLineEnable: windows::core::BOOL(0),
        ForcedSampleCount: 0,
        ConservativeRaster: D3D12_CONSERVATIVE_RASTERIZATION_MODE_OFF,
    };
    let mut blend = D3D12_BLEND_DESC {
        IndependentBlendEnable: windows::core::BOOL(i32::from(independent_blend)),
        ..Default::default()
    };
    for target in blend
        .RenderTarget
        .iter_mut()
        .take(render_target_count.max(1) as usize)
    {
        target.BlendEnable = windows::core::BOOL(1);
        target.SrcBlend = D3D12_BLEND_SRC_ALPHA;
        target.DestBlend = D3D12_BLEND_INV_SRC_ALPHA;
        target.BlendOp = D3D12_BLEND_OP_ADD;
        target.SrcBlendAlpha = D3D12_BLEND_ONE;
        target.DestBlendAlpha = D3D12_BLEND_INV_SRC_ALPHA;
        target.BlendOpAlpha = D3D12_BLEND_OP_ADD;
        target.RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
    }
    let default_stencil_op = D3D12_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D12_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D12_STENCIL_OP_KEEP,
        StencilPassOp: D3D12_STENCIL_OP_KEEP,
        StencilFunc: D3D12_COMPARISON_FUNC_ALWAYS,
    };
    let depth_stencil = D3D12_DEPTH_STENCIL_DESC {
        DepthEnable: windows::core::BOOL(1),
        DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL,
        DepthFunc: D3D12_COMPARISON_FUNC_LESS,
        StencilEnable: windows::core::BOOL(0),
        StencilReadMask: 0xff,
        StencilWriteMask: 0xff,
        FrontFace: default_stencil_op,
        BackFace: default_stencil_op,
    };
    let depth_format = DXGI_FORMAT_D24_UNORM_S8_UINT;
    let sample_desc = DXGI_SAMPLE_DESC {
        Count: sample_count.max(1),
        Quality: 0,
    };
    let mut subobjects = Vec::with_capacity(12);
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_GLOBAL_ROOT_SIGNATURE,
        pDesc: std::ptr::from_ref(&global_root).cast(),
    });
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_DXIL_LIBRARY,
        pDesc: std::ptr::from_ref(&vs_library).cast(),
    });
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_DXIL_LIBRARY,
        pDesc: std::ptr::from_ref(&ps_library).cast(),
    });
    let render_targets_index = subobjects.len();
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_RENDER_TARGET_FORMATS,
        pDesc: std::ptr::from_ref(&render_targets).cast(),
    });
    let graphics_start = subobjects.len();
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_PRIMITIVE_TOPOLOGY,
        pDesc: std::ptr::from_ref(&primitive_topology).cast(),
    });
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_RASTERIZER,
        pDesc: std::ptr::from_ref(&rasterizer).cast(),
    });
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_BLEND,
        pDesc: std::ptr::from_ref(&blend).cast(),
    });
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL,
        pDesc: std::ptr::from_ref(&depth_stencil).cast(),
    });
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL_FORMAT,
        pDesc: std::ptr::from_ref(&depth_format).cast(),
    });
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_SAMPLE_DESC,
        pDesc: std::ptr::from_ref(&sample_desc).cast(),
    });
    let mut program_subobjects: Vec<*const D3D12_STATE_SUBOBJECT> =
        Vec::with_capacity(1 + subobjects.len() - graphics_start);
    program_subobjects.push(unsafe { subobjects.as_ptr().add(render_targets_index) });
    for index in graphics_start..subobjects.len() {
        program_subobjects.push(unsafe { subobjects.as_ptr().add(index) });
    }
    let vs_name = wide("vs_main");
    let ps_name = wide(ps_entry);
    let export_names = [PCWSTR(vs_name.as_ptr()), PCWSTR(ps_name.as_ptr())];
    let program = D3D12_GENERIC_PROGRAM_DESC {
        ProgramName: PCWSTR(program_name.as_ptr()),
        NumExports: export_names.len() as u32,
        pExports: export_names.as_ptr(),
        NumSubobjects: program_subobjects.len() as u32,
        ppSubobjects: program_subobjects.as_ptr(),
    };
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_GENERIC_PROGRAM,
        pDesc: std::ptr::from_ref(&program).cast(),
    });
    let desc = D3D12_STATE_OBJECT_DESC {
        Type: D3D12_STATE_OBJECT_TYPE_EXECUTABLE,
        NumSubobjects: subobjects.len() as u32,
        pSubobjects: subobjects.as_ptr(),
    };
    let state_object: ID3D12StateObject = match unsafe { device5.CreateStateObject(&desc) } {
        Ok(object) => object,
        Err(error) => {
            return Err(format!(
                "{name} generic program state object failed: {error}"
            ));
        }
    };
    let properties: ID3D12StateObjectProperties1 = state_object
        .cast()
        .map_err(|error| format!("{name} generic program properties: {error}"))?;
    let identifier = unsafe { properties.GetProgramIdentifier(PCWSTR(program_name.as_ptr())) };
    if identifier.OpaqueData.iter().all(|word| *word == 0) {
        return Err(format!(
            "{name} generic program unsupported: program identifier is empty"
        ));
    }
    Ok((state_object, identifier))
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

fn resource_desc(
    format: DXGI_FORMAT,
    sample_count: u32,
    flags: D3D12_RESOURCE_FLAGS,
) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: WIDTH as u64,
        Height: HEIGHT,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: sample_count,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: flags,
    }
}

fn create_committed(
    device: &ID3D12Device,
    desc: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
    clear: Option<&D3D12_CLEAR_VALUE>,
) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            desc,
            state,
            clear.map(std::ptr::from_ref),
            &mut resource,
        )
    }
    .map_err(|error| format!("msaa texture: {error}"))?;
    resource.ok_or_else(|| "msaa texture missing".to_owned())
}

fn copy_location(resource: &ID3D12Resource, subresource: u32) -> D3D12_TEXTURE_COPY_LOCATION {
    let mut location = D3D12_TEXTURE_COPY_LOCATION {
        pResource: ManuallyDrop::new(Some(resource.clone())),
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        ..Default::default()
    };
    location.Anonymous.SubresourceIndex = subresource;
    location
}

fn run_msaa_mrt(
    device: &ID3D12Device,
    queue: &ID3D12CommandQueue,
    swapchain3: &IDXGISwapChain3,
    vs: &[u8],
    ps: &[u8],
) -> Result<(), String> {
    let root = create_root_signature(device)?;
    let (state_object, program) = create_generic_program(
        device,
        &root,
        vs,
        ps,
        D3D12_CULL_MODE_NONE,
        "StateProbeMsaaMrt",
        4,
        2,
        true,
        "ps_mrt_main",
    )?;
    let _state_object = &state_object;
    let color0 = create_committed(
        device,
        &resource_desc(
            DXGI_FORMAT_R8G8B8A8_UNORM,
            4,
            D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        ),
        D3D12_RESOURCE_STATE_RENDER_TARGET,
        None,
    )?;
    let color1 = create_committed(
        device,
        &resource_desc(
            DXGI_FORMAT_R8G8B8A8_UNORM,
            4,
            D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        ),
        D3D12_RESOURCE_STATE_RENDER_TARGET,
        None,
    )?;
    let resolve0 = create_committed(
        device,
        &resource_desc(
            DXGI_FORMAT_R8G8B8A8_UNORM,
            1,
            D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        ),
        D3D12_RESOURCE_STATE_RENDER_TARGET,
        None,
    )?;
    let resolve1 = create_committed(
        device,
        &resource_desc(
            DXGI_FORMAT_R8G8B8A8_UNORM,
            1,
            D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        ),
        D3D12_RESOURCE_STATE_RENDER_TARGET,
        None,
    )?;
    let depth_clear = D3D12_CLEAR_VALUE {
        Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
        Anonymous: D3D12_CLEAR_VALUE_0 {
            DepthStencil: D3D12_DEPTH_STENCIL_VALUE {
                Depth: 1.0,
                Stencil: 0,
            },
        },
    };
    let depth = create_committed(
        device,
        &resource_desc(
            DXGI_FORMAT_D24_UNORM_S8_UINT,
            4,
            D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
        ),
        D3D12_RESOURCE_STATE_DEPTH_WRITE,
        Some(&depth_clear),
    )?;
    let rtv_heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
            NumDescriptors: 2,
            ..Default::default()
        })
    }
    .map_err(|error| format!("msaa rtv heap: {error}"))?;
    let rtv_size =
        unsafe { device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) };
    let rtv0 = unsafe { rtv_heap.GetCPUDescriptorHandleForHeapStart() };
    let mut rtv1 = rtv0;
    rtv1.ptr += rtv_size as usize;
    let rtv_desc = D3D12_RENDER_TARGET_VIEW_DESC {
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        ViewDimension: D3D12_RTV_DIMENSION_TEXTURE2DMS,
        ..Default::default()
    };
    unsafe {
        device.CreateRenderTargetView(&color0, Some(&rtv_desc), rtv0);
        device.CreateRenderTargetView(&color1, Some(&rtv_desc), rtv1);
    }
    let dsv_heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_DSV,
            NumDescriptors: 1,
            ..Default::default()
        })
    }
    .map_err(|error| format!("msaa dsv heap: {error}"))?;
    let dsv = unsafe { dsv_heap.GetCPUDescriptorHandleForHeapStart() };
    let dsv_desc = D3D12_DEPTH_STENCIL_VIEW_DESC {
        Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
        ViewDimension: D3D12_DSV_DIMENSION_TEXTURE2DMS,
        Flags: D3D12_DSV_FLAG_NONE,
        ..Default::default()
    };
    unsafe { device.CreateDepthStencilView(&depth, Some(&dsv_desc), dsv) };
    let mut targets = Vec::new();
    for index in 0..FRAMES as u32 {
        let target: ID3D12Resource = unsafe { swapchain3.GetBuffer(index) }
            .map_err(|error| format!("back buffer: {error}"))?;
        targets.push(target);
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
    let list10: ID3D12GraphicsCommandList10 = list
        .cast()
        .map_err(|error| format!("command list10: {error}"))?;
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
            unsafe {
                allocator
                    .Reset()
                    .map_err(|error| format!("allocator reset: {error}"))?;
                list.Reset(allocator, None::<&ID3D12PipelineState>)
                    .map_err(|error| format!("list reset: {error}"))?;
                if frames == 0 {
                    list.ResourceBarrier(&[
                        barrier(
                            &resolve0,
                            D3D12_RESOURCE_STATE_RENDER_TARGET,
                            D3D12_RESOURCE_STATE_RESOLVE_DEST,
                        ),
                        barrier(
                            &resolve1,
                            D3D12_RESOURCE_STATE_RENDER_TARGET,
                            D3D12_RESOURCE_STATE_RESOLVE_DEST,
                        ),
                    ]);
                } else {
                    list.ResourceBarrier(&[
                        barrier(
                            &color0,
                            D3D12_RESOURCE_STATE_RESOLVE_SOURCE,
                            D3D12_RESOURCE_STATE_RENDER_TARGET,
                        ),
                        barrier(
                            &color1,
                            D3D12_RESOURCE_STATE_RESOLVE_SOURCE,
                            D3D12_RESOURCE_STATE_RENDER_TARGET,
                        ),
                        barrier(
                            &resolve0,
                            D3D12_RESOURCE_STATE_COPY_SOURCE,
                            D3D12_RESOURCE_STATE_RESOLVE_DEST,
                        ),
                        barrier(
                            &resolve1,
                            D3D12_RESOURCE_STATE_COPY_SOURCE,
                            D3D12_RESOURCE_STATE_RESOLVE_DEST,
                        ),
                    ]);
                }
                let handles = [rtv0, rtv1];
                list.OMSetRenderTargets(2, Some(handles.as_ptr()), false, Some(&dsv));
                let clear = [0.1f32, 0.2, 0.3, 1.0];
                list.ClearRenderTargetView(rtv0, &clear, None);
                list.ClearRenderTargetView(rtv1, &clear, None);
                list.ClearDepthStencilView(
                    dsv,
                    D3D12_CLEAR_FLAG_DEPTH | D3D12_CLEAR_FLAG_STENCIL,
                    1.0,
                    0,
                    None,
                );
                list.SetGraphicsRootSignature(&root);
                list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                let program_desc = D3D12_SET_PROGRAM_DESC {
                    Type: D3D12_PROGRAM_TYPE_GENERIC_PIPELINE,
                    Anonymous: D3D12_SET_PROGRAM_DESC_0 {
                        GenericPipeline: D3D12_SET_GENERIC_PIPELINE_DESC {
                            ProgramIdentifier: program,
                        },
                    },
                };
                let params = [
                    0.5f32.to_bits(),
                    0.25f32.to_bits(),
                    0.75f32.to_bits(),
                    0.5f32.to_bits(),
                    0.5f32.to_bits(),
                    0u32,
                    0u32,
                    0u32,
                ];
                list10.SetProgram(&program_desc);
                list.SetGraphicsRoot32BitConstants(0, 8, params.as_ptr().cast(), 0);
                let viewport = D3D12_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: WIDTH as f32,
                    Height: HEIGHT as f32,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                };
                let scissor = windows::Win32::Foundation::RECT {
                    left: 0,
                    top: 0,
                    right: WIDTH as i32,
                    bottom: HEIGHT as i32,
                };
                list.RSSetViewports(&[viewport]);
                list.RSSetScissorRects(&[scissor]);
                list.DrawInstanced(3, 1, 0, 0);
                list.ResourceBarrier(&[
                    barrier(
                        &color0,
                        D3D12_RESOURCE_STATE_RENDER_TARGET,
                        D3D12_RESOURCE_STATE_RESOLVE_SOURCE,
                    ),
                    barrier(
                        &color1,
                        D3D12_RESOURCE_STATE_RENDER_TARGET,
                        D3D12_RESOURCE_STATE_RESOLVE_SOURCE,
                    ),
                ]);
                list.ResolveSubresource(&resolve0, 0, &color0, 0, DXGI_FORMAT_R8G8B8A8_UNORM);
                list.ResolveSubresource(&resolve1, 0, &color1, 0, DXGI_FORMAT_R8G8B8A8_UNORM);
                list.ResourceBarrier(&[
                    barrier(
                        &resolve0,
                        D3D12_RESOURCE_STATE_RESOLVE_DEST,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                    ),
                    barrier(
                        &resolve1,
                        D3D12_RESOURCE_STATE_RESOLVE_DEST,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                    ),
                    barrier(
                        &targets[index],
                        D3D12_RESOURCE_STATE_PRESENT,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    ),
                ]);
                let destination = copy_location(&targets[index], 0);
                let source0 = copy_location(&resolve0, 0);
                list.CopyTextureRegion(&destination, 0, 0, 0, &source0, None);
                let source1 = copy_location(&resolve1, 0);
                let source_box = D3D12_BOX {
                    left: 0,
                    top: 0,
                    front: 0,
                    right: WIDTH / 2,
                    bottom: HEIGHT,
                    back: 1,
                };
                list.CopyTextureRegion(
                    &destination,
                    WIDTH / 2,
                    0,
                    0,
                    &source1,
                    Some(std::ptr::from_ref(&source_box)),
                );
                list.ResourceBarrier(&[barrier(
                    &targets[index],
                    D3D12_RESOURCE_STATE_COPY_DEST,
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
    }
    result
}

fn run() -> Result<(), String> {
    let scenario = std::env::var("LAMPAS_PROBE_SCENARIO").unwrap_or_default();
    let vs = load_shader("state_vs.cso")?;
    let ps = load_shader(if scenario == "msaa-mrt" {
        "state_mrt_ps.cso"
    } else {
        "state_ps.cso"
    })?;
    let window = Window::create()?;
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
        .map_err(|error| format!("dxgi factory: {error}"))?;
    let device = create_runtime_device()?;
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
    if scenario == "msaa-mrt" {
        return run_msaa_mrt(&device, &queue, &swapchain3, &vs, &ps);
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
        unsafe { device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) };
    let mut targets = Vec::new();
    let mut rtvs = Vec::new();
    for index in 0..FRAMES as u32 {
        let target: ID3D12Resource = unsafe { swapchain3.GetBuffer(index) }
            .map_err(|error| format!("back buffer: {error}"))?;
        let mut handle = unsafe { rtv_heap.GetCPUDescriptorHandleForHeapStart() };
        handle.ptr += index as usize * rtv_size as usize;
        unsafe { device.CreateRenderTargetView(&target, None, handle) };
        targets.push(target);
        rtvs.push(handle);
    }
    let dsv_heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_DSV,
            NumDescriptors: 1,
            ..Default::default()
        })
    }
    .map_err(|error| format!("dsv heap: {error}"))?;
    let dsv = unsafe { dsv_heap.GetCPUDescriptorHandleForHeapStart() };
    let depth_clear = D3D12_CLEAR_VALUE {
        Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
        Anonymous: D3D12_CLEAR_VALUE_0 {
            DepthStencil: D3D12_DEPTH_STENCIL_VALUE {
                Depth: 1.0,
                Stencil: 0,
            },
        },
    };
    let depth = {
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
            Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
        };
        let mut resource: Option<ID3D12Resource> = None;
        unsafe {
            device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_DEPTH_WRITE,
                Some(&depth_clear),
                &mut resource,
            )
        }
        .map_err(|error| format!("depth texture: {error}"))?;
        resource.ok_or_else(|| "depth texture missing".to_owned())?
    };
    let dsv_desc = D3D12_DEPTH_STENCIL_VIEW_DESC {
        Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
        ViewDimension: D3D12_DSV_DIMENSION_TEXTURE2D,
        Flags: D3D12_DSV_FLAG_NONE,
        ..Default::default()
    };
    unsafe { device.CreateDepthStencilView(&depth, Some(&dsv_desc), dsv) };

    let root = create_root_signature(&device)?;
    let (state_back, back) = create_generic_program(
        &device,
        &root,
        &vs,
        &ps,
        D3D12_CULL_MODE_BACK,
        "StateProbeBack",
        1,
        1,
        false,
        "ps_main",
    )?;
    let (state_none, none) = create_generic_program(
        &device,
        &root,
        &vs,
        &ps,
        D3D12_CULL_MODE_NONE,
        "StateProbeNone",
        1,
        1,
        false,
        "ps_main",
    )?;
    let _keep_alive = (&state_back, &state_none);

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
    let list10: ID3D12GraphicsCommandList10 = list
        .cast()
        .map_err(|error| format!("command list10: {error}"))?;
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
            let clear = [0.1f32, 0.2, 0.3, 1.0];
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
                list.OMSetRenderTargets(1, Some(&rtvs[index]), false, Some(&dsv));
                list.ClearRenderTargetView(rtvs[index], &clear, None);
                list.ClearDepthStencilView(
                    dsv,
                    D3D12_CLEAR_FLAG_DEPTH | D3D12_CLEAR_FLAG_STENCIL,
                    1.0,
                    0,
                    None,
                );
                list.SetGraphicsRootSignature(&root);
                list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            }
            struct Draw<'a> {
                instance: u32,
                x: u32,
                y: u32,
                program: &'a D3D12_PROGRAM_IDENTIFIER,
                color: [f32; 4],
                z: f32,
                reversed: bool,
            }
            let draws = [
                Draw {
                    instance: 0,
                    x: 0,
                    y: 0,
                    program: &none,
                    color: [0.2, 0.3, 0.9, 1.0],
                    z: 0.25,
                    reversed: false,
                },
                Draw {
                    instance: 1,
                    x: 0,
                    y: 0,
                    program: &none,
                    color: [0.2, 0.9, 0.3, 1.0],
                    z: 0.75,
                    reversed: false,
                },
                Draw {
                    instance: 3,
                    x: 32,
                    y: 0,
                    program: &back,
                    color: [0.9, 0.2, 0.2, 1.0],
                    z: 0.4,
                    reversed: true,
                },
                Draw {
                    instance: 2,
                    x: 32,
                    y: 0,
                    program: &back,
                    color: [0.2, 0.9, 0.3, 1.0],
                    z: 0.3,
                    reversed: false,
                },
                Draw {
                    instance: 4,
                    x: 0,
                    y: 32,
                    program: &none,
                    color: [0.5, 0.25, 0.75, 0.5],
                    z: 0.5,
                    reversed: false,
                },
                Draw {
                    instance: 5,
                    x: 32,
                    y: 32,
                    program: &none,
                    color: [0.8, 0.6, 0.4, 1.0],
                    z: 0.5,
                    reversed: false,
                },
            ];
            for draw in draws {
                let program = D3D12_SET_PROGRAM_DESC {
                    Type: D3D12_PROGRAM_TYPE_GENERIC_PIPELINE,
                    Anonymous: D3D12_SET_PROGRAM_DESC_0 {
                        GenericPipeline: D3D12_SET_GENERIC_PIPELINE_DESC {
                            ProgramIdentifier: *draw.program,
                        },
                    },
                };
                let viewport = D3D12_VIEWPORT {
                    TopLeftX: draw.x as f32,
                    TopLeftY: draw.y as f32,
                    Width: (WIDTH / 2) as f32,
                    Height: (HEIGHT / 2) as f32,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                };
                let scissor = windows::Win32::Foundation::RECT {
                    left: draw.x as i32,
                    top: draw.y as i32,
                    right: (draw.x + WIDTH / 2) as i32,
                    bottom: (draw.y + HEIGHT / 2) as i32,
                };
                let params = [
                    draw.color[0].to_bits(),
                    draw.color[1].to_bits(),
                    draw.color[2].to_bits(),
                    draw.color[3].to_bits(),
                    draw.z.to_bits(),
                    u32::from(draw.reversed),
                    0,
                    0,
                ];
                unsafe {
                    list10.SetProgram(&program);
                    list.SetGraphicsRoot32BitConstants(0, 8, params.as_ptr().cast(), 0);
                    list.RSSetViewports(&[viewport]);
                    list.RSSetScissorRects(&[scissor]);
                    list.DrawInstanced(3, 1, 0, draw.instance);
                }
            }
            unsafe {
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
