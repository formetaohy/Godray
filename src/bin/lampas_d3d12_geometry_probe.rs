#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::{
    D3D_FEATURE_LEVEL_11_0, D3D_PRIMITIVE_TOPOLOGY, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
};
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
            let class_name = wide("lampas-d3d12-geometry-probe");
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW)
                    .map_err(|error| format!("cursor: {error}"))?,
                lpszClassName: windows::core::PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err("RegisterClassW failed".to_owned());
            }
            let title = wide("lampas d3d12 geometry probe");
            let handle = CreateWindowExW(
                Default::default(),
                windows::core::PCWSTR(class_name.as_ptr()),
                windows::core::PCWSTR(title.as_ptr()),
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

fn upload_buffer(device: &ID3D12Device, bytes: &[u8]) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_UPLOAD,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: (bytes.len() as u64).max(16),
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
    let mut buffer: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_GENERIC_READ,
            None,
            &mut buffer,
        )
    }
    .map_err(|error| format!("upload buffer: {error}"))?;
    let buffer = buffer.ok_or_else(|| "upload buffer missing".to_owned())?;
    let mut mapped: *mut c_void = std::ptr::null_mut();
    unsafe {
        buffer
            .Map(0, None, Some(&mut mapped))
            .map_err(|error| format!("upload map: {error}"))?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.cast::<u8>(), bytes.len());
        buffer.Unmap(0, None);
    }
    Ok(buffer)
}

fn bytecode(bytes: &[u8]) -> D3D12_SHADER_BYTECODE {
    D3D12_SHADER_BYTECODE {
        pShaderBytecode: if bytes.is_empty() {
            std::ptr::null()
        } else {
            bytes.as_ptr().cast()
        },
        BytecodeLength: bytes.len(),
    }
}

struct Shaders {
    vs: Vec<u8>,
    ps: Vec<u8>,
    gs: Vec<u8>,
    hs: Vec<u8>,
    ds: Vec<u8>,
    cs: Vec<u8>,
    libraries: Vec<Vec<u8>>,
}

fn load_shaders(directory: &Path, mode: &str) -> Result<Shaders, String> {
    let optional = |name: &str, required: bool| -> Result<Vec<u8>, String> {
        if !required {
            return Ok(Vec::new());
        }
        let path = directory.join(name);
        read_bytes(&path)
    };
    if mode.starts_with("generic_") {
        let names: &[&str] = match mode {
            "generic_vertex" => &["vs.cso", "ps.cso"],
            "generic_geometry" => &["vs.cso", "gs.cso", "ps.cso"],
            "generic_tess" | "generic_cage" => &["vs.cso", "hs.cso", "ds.cso", "ps.cso"],
            "generic_tess_geometry" => &["vs.cso", "hs.cso", "ds.cso", "gs.cso", "ps.cso"],
            other => return Err(format!("unknown generic probe mode {other}")),
        };
        let libraries = names
            .iter()
            .map(|name| read_bytes(&directory.join(name)))
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(Shaders {
            vs: Vec::new(),
            ps: Vec::new(),
            gs: Vec::new(),
            hs: Vec::new(),
            ds: Vec::new(),
            cs: Vec::new(),
            libraries,
        });
    }
    let geometry = mode == "geometry" || mode == "tess_geometry";
    let tessellation = mode == "tess" || mode == "tess_geometry";
    let compute = mode == "compute";
    Ok(Shaders {
        vs: optional("vs.cso", !compute)?,
        ps: optional("ps.cso", !compute)?,
        gs: optional("gs.cso", geometry)?,
        hs: optional("hs.cso", tessellation)?,
        ds: optional("ds.cso", tessellation)?,
        cs: optional("cs.cso", compute)?,
        libraries: Vec::new(),
    })
}

fn create_pipeline(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    shaders: &Shaders,
    mode: &str,
) -> Result<ID3D12PipelineState, String> {
    if mode == "compute" {
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: ManuallyDrop::new(Some(root.clone())),
            CS: bytecode(&shaders.cs),
            NodeMask: 0,
            CachedPSO: D3D12_CACHED_PIPELINE_STATE::default(),
            Flags: D3D12_PIPELINE_STATE_FLAG_NONE,
        };
        return unsafe { device.CreateComputePipelineState(&desc) }
            .map_err(|error| format!("compute pipeline: {error}"));
    }
    let mut blend = D3D12_BLEND_DESC {
        AlphaToCoverageEnable: windows::core::BOOL(0),
        IndependentBlendEnable: windows::core::BOOL(0),
        RenderTarget: [D3D12_RENDER_TARGET_BLEND_DESC {
            BlendEnable: windows::core::BOOL(0),
            LogicOpEnable: windows::core::BOOL(0),
            SrcBlend: D3D12_BLEND_ONE,
            DestBlend: D3D12_BLEND_ZERO,
            BlendOp: D3D12_BLEND_OP_ADD,
            SrcBlendAlpha: D3D12_BLEND_ONE,
            DestBlendAlpha: D3D12_BLEND_ZERO,
            BlendOpAlpha: D3D12_BLEND_OP_ADD,
            LogicOp: D3D12_LOGIC_OP_NOOP,
            RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8,
        }; 8],
    };
    for target in &mut blend.RenderTarget {
        target.RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
    }
    let tessellation = mode == "tess" || mode == "tess_geometry";
    let mut rtv = [DXGI_FORMAT_UNKNOWN; 8];
    rtv[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
    let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
        pRootSignature: ManuallyDrop::new(Some(root.clone())),
        VS: bytecode(&shaders.vs),
        PS: bytecode(&shaders.ps),
        DS: bytecode(&shaders.ds),
        HS: bytecode(&shaders.hs),
        GS: bytecode(&shaders.gs),
        StreamOutput: D3D12_STREAM_OUTPUT_DESC::default(),
        BlendState: blend,
        SampleMask: u32::MAX,
        RasterizerState: D3D12_RASTERIZER_DESC {
            FillMode: D3D12_FILL_MODE_SOLID,
            CullMode: D3D12_CULL_MODE_NONE,
            FrontCounterClockwise: windows::core::BOOL(0),
            DepthBias: 0,
            DepthBiasClamp: 0.0,
            SlopeScaledDepthBias: 0.0,
            DepthClipEnable: windows::core::BOOL(1),
            MultisampleEnable: windows::core::BOOL(0),
            AntialiasedLineEnable: windows::core::BOOL(0),
            ForcedSampleCount: 0,
            ConservativeRaster: D3D12_CONSERVATIVE_RASTERIZATION_MODE_OFF,
        },
        DepthStencilState: D3D12_DEPTH_STENCIL_DESC {
            DepthEnable: windows::core::BOOL(0),
            DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ZERO,
            DepthFunc: D3D12_COMPARISON_FUNC_ALWAYS,
            StencilEnable: windows::core::BOOL(0),
            StencilReadMask: 0xff,
            StencilWriteMask: 0xff,
            FrontFace: D3D12_DEPTH_STENCILOP_DESC::default(),
            BackFace: D3D12_DEPTH_STENCILOP_DESC::default(),
        },
        InputLayout: D3D12_INPUT_LAYOUT_DESC {
            pInputElementDescs: std::ptr::null(),
            NumElements: 0,
        },
        IBStripCutValue: if mode == "strip" {
            D3D12_INDEX_BUFFER_STRIP_CUT_VALUE_0xFFFF
        } else {
            D3D12_INDEX_BUFFER_STRIP_CUT_VALUE_DISABLED
        },
        PrimitiveTopologyType: if tessellation {
            D3D12_PRIMITIVE_TOPOLOGY_TYPE_PATCH
        } else {
            D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE
        },
        NumRenderTargets: 1,
        RTVFormats: rtv,
        DSVFormat: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        NodeMask: 0,
        CachedPSO: D3D12_CACHED_PIPELINE_STATE::default(),
        Flags: D3D12_PIPELINE_STATE_FLAG_NONE,
    };
    unsafe { device.CreateGraphicsPipelineState(&desc) }
        .map_err(|error| format!("pipeline: {error}"))
}

fn create_generic_program(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    libraries: &[Vec<u8>],
    mode: &str,
) -> Result<(ID3D12StateObject, D3D12_PROGRAM_IDENTIFIER), String> {
    let device5: ID3D12Device5 = device
        .cast()
        .map_err(|error| format!("device5 (generic program) unsupported: {error}"))?;
    let tessellation = matches!(
        mode,
        "generic_tess" | "generic_cage" | "generic_tess_geometry"
    );
    let export_names: Vec<&str> = match mode {
        "generic_vertex" => vec!["vs_main", "ps_main"],
        "generic_geometry" => vec!["vs_main", "gs_main", "ps_main"],
        "generic_tess" | "generic_cage" => vec!["vs_main", "hs_main", "ds_main", "ps_main"],
        "generic_tess_geometry" => vec!["vs_main", "hs_main", "ds_main", "gs_main", "ps_main"],
        other => return Err(format!("unknown generic probe mode {other}")),
    };
    let program_name = wide("GeometryProgram");
    let export_names: Vec<Vec<u16>> = export_names.into_iter().map(wide).collect();
    let export_ptrs: Vec<PCWSTR> = export_names
        .iter()
        .map(|name| PCWSTR(name.as_ptr()))
        .collect();
    let global_root = D3D12_GLOBAL_ROOT_SIGNATURE {
        pGlobalRootSignature: ManuallyDrop::new(Some(root.clone())),
    };
    let library_descs: Vec<D3D12_DXIL_LIBRARY_DESC> = libraries
        .iter()
        .map(|library| D3D12_DXIL_LIBRARY_DESC {
            DXILLibrary: D3D12_SHADER_BYTECODE {
                pShaderBytecode: library.as_ptr().cast(),
                BytecodeLength: library.len(),
            },
            NumExports: 0,
            pExports: std::ptr::null(),
        })
        .collect();
    let mut formats = [DXGI_FORMAT_UNKNOWN; 8];
    formats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
    let render_targets = D3D12_RT_FORMAT_ARRAY {
        RTFormats: formats,
        NumRenderTargets: 1,
    };
    let primitive_topology = if tessellation {
        D3D12_PRIMITIVE_TOPOLOGY_TYPE_PATCH
    } else {
        D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE
    };
    let rasterizer = D3D12_RASTERIZER_DESC {
        FillMode: D3D12_FILL_MODE_SOLID,
        CullMode: D3D12_CULL_MODE_NONE,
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
    let mut blend = D3D12_BLEND_DESC::default();
    for target in &mut blend.RenderTarget {
        target.RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
    }
    let depth_stencil = D3D12_DEPTH_STENCIL_DESC {
        DepthEnable: windows::core::BOOL(0),
        DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: D3D12_COMPARISON_FUNC_ALWAYS,
        StencilEnable: windows::core::BOOL(0),
        StencilReadMask: 0xff,
        StencilWriteMask: 0xff,
        FrontFace: D3D12_DEPTH_STENCILOP_DESC::default(),
        BackFace: D3D12_DEPTH_STENCILOP_DESC::default(),
    };
    let depth_format = DXGI_FORMAT_D32_FLOAT;
    let sample_desc = DXGI_SAMPLE_DESC {
        Count: 1,
        Quality: 0,
    };
    let mut subobjects = Vec::with_capacity(2 + library_descs.len() + 7 + 1);
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_GLOBAL_ROOT_SIGNATURE,
        pDesc: std::ptr::from_ref(&global_root).cast(),
    });
    for library in &library_descs {
        subobjects.push(D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_DXIL_LIBRARY,
            pDesc: std::ptr::from_ref(library).cast(),
        });
    }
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
    let mut program_subobject_ptrs: Vec<*const D3D12_STATE_SUBOBJECT> =
        Vec::with_capacity(graphics_start - render_targets_index);
    program_subobject_ptrs.push(unsafe { subobjects.as_ptr().add(render_targets_index) });
    for index in graphics_start..subobjects.len() {
        program_subobject_ptrs.push(unsafe { subobjects.as_ptr().add(index) });
    }
    let program = D3D12_GENERIC_PROGRAM_DESC {
        ProgramName: PCWSTR(program_name.as_ptr()),
        NumExports: export_ptrs.len() as u32,
        pExports: export_ptrs.as_ptr(),
        NumSubobjects: program_subobject_ptrs.len() as u32,
        ppSubobjects: program_subobject_ptrs.as_ptr(),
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
            read_debug_messages(device);
            return Err(format!("generic program state object failed: {error}"));
        }
    };
    let properties: ID3D12StateObjectProperties1 = state_object
        .cast()
        .map_err(|error| format!("generic program properties: {error}"))?;
    let identifier = unsafe { properties.GetProgramIdentifier(PCWSTR(program_name.as_ptr())) };
    if identifier.OpaqueData.iter().all(|word| *word == 0) {
        return Err("generic program unsupported: program identifier is empty".to_owned());
    }
    Ok((state_object, identifier))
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

fn read_debug_messages(device: &ID3D12Device) {
    if let Ok(info) = device.cast::<ID3D12InfoQueue>() {
        let count = unsafe { info.GetNumStoredMessages() };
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
}

fn run(mode: &str, directory: &Path) -> Result<(), String> {
    let trace_env = std::env::var_os("LAMPAS_PROBE_TRACE").is_some();
    if trace_env {
        eprintln!("start");
    }
    let instances = std::env::var("LAMPAS_PROBE_INSTANCES")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(3);
    let window = Window::create()?;
    let shaders = load_shaders(directory, mode)?;
    if std::env::var_os("LAMPAS_PROBE_DEBUG_LAYER").is_some() {
        let mut debug: Option<ID3D12Debug1> = None;
        if unsafe { D3D12GetDebugInterface(&mut debug) }.is_ok()
            && let Some(debug) = debug
        {
            unsafe { debug.EnableDebugLayer() };
        }
    }
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
        .map_err(|error| format!("dxgi factory: {error}"))?;
    let mut device_out: Option<ID3D12Device> = None;
    unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device_out) }
        .map_err(|error| format!("device: {error}"))?;
    let device = device_out.ok_or_else(|| "D3D12CreateDevice returned no device".to_owned())?;
    if trace_env {
        eprintln!("device");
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
    let rtv_desc = D3D12_DESCRIPTOR_HEAP_DESC {
        Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
        NumDescriptors: FRAMES,
        ..Default::default()
    };
    let rtv_heap: ID3D12DescriptorHeap = unsafe { device.CreateDescriptorHeap(&rtv_desc) }
        .map_err(|error| format!("rtv heap: {error}"))?;
    let mut targets: Vec<ID3D12Resource> = Vec::new();
    for index in 0..FRAMES {
        let target: ID3D12Resource = unsafe { swapchain3.GetBuffer(index) }
            .map_err(|error| format!("back buffer: {error}"))?;
        let mut handle = unsafe { rtv_heap.GetCPUDescriptorHandleForHeapStart() };
        handle.ptr += index as usize * rtv_increment as usize;
        unsafe { device.CreateRenderTargetView(&target, None, handle) };
        targets.push(target);
    }
    let root_desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: 0,
        pParameters: std::ptr::null(),
        NumStaticSamplers: 0,
        pStaticSamplers: std::ptr::null(),
        Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
    };
    let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
    let mut error_blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
    unsafe {
        D3D12SerializeRootSignature(
            &root_desc,
            D3D_ROOT_SIGNATURE_VERSION_1,
            &mut blob,
            Some(&mut error_blob),
        )
    }
    .map_err(|error| format!("root signature serialize: {error}"))?;
    let blob = blob.ok_or_else(|| "root signature blob missing".to_owned())?;
    let blob_bytes = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    };
    let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, blob_bytes) }
        .map_err(|error| format!("root signature: {error}"))?;
    if trace_env {
        eprintln!("root signature");
    }
    let trace = std::env::var_os("LAMPAS_PROBE_TRACE").is_some();
    let generic_mode = mode.starts_with("generic_");
    let pipeline = if generic_mode {
        None
    } else {
        Some(match create_pipeline(&device, &root, &shaders, mode) {
            Ok(pipeline) => pipeline,
            Err(message) => {
                read_debug_messages(&device);
                return Err(message);
            }
        })
    };
    let generic_program = if generic_mode {
        Some(create_generic_program(
            &device,
            &root,
            &shaders.libraries,
            mode,
        )?)
    } else {
        None
    };
    let index_buffer = if mode == "strip" || mode == "indirect" {
        let indices: Vec<u16> = match mode {
            "strip" => vec![0, 1, 2, 3, 0xffff, 2, 3, 4, 5, 6, 0xffff, 1, 3, 5, 2, 4],
            _ => vec![0, 1, 2, 2, 3, 4, 1, 2, 3, 3, 4, 5, 0, 2, 4, 1, 3, 5],
        };
        let bytes: Vec<u8> = indices
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        Some(upload_buffer(&device, &bytes)?)
    } else {
        None
    };
    let indirect = if mode == "indirect" {
        let words: [u32; 5] = [9, instances, 3, 1, 1];
        let bytes: Vec<u8> = words.iter().flat_map(|value| value.to_le_bytes()).collect();
        let arguments = upload_buffer(&device, &bytes)?;
        let argument = D3D12_INDIRECT_ARGUMENT_DESC {
            Type: D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED,
            ..Default::default()
        };
        let arguments_desc = [argument];
        let signature_desc = D3D12_COMMAND_SIGNATURE_DESC {
            ByteStride: 20,
            NumArgumentDescs: 1,
            pArgumentDescs: arguments_desc.as_ptr(),
            NodeMask: 0,
        };
        let mut signature_out: Option<ID3D12CommandSignature> = None;
        unsafe {
            device.CreateCommandSignature(
                &signature_desc,
                None::<&ID3D12RootSignature>,
                &mut signature_out,
            )
        }
        .map_err(|error| format!("command signature: {error}"))?;
        let signature = signature_out.ok_or_else(|| "command signature missing".to_owned())?;
        Some((arguments, signature))
    } else {
        None
    };
    let allocators: Vec<ID3D12CommandAllocator> = (0..FRAMES)
        .map(|_| {
            unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }
                .map_err(|error| format!("allocator: {error}"))
        })
        .collect::<Result<_, String>>()?;
    if trace {
        eprintln!("allocators done");
    }
    let list: ID3D12GraphicsCommandList = unsafe {
        device.CreateCommandList(
            0,
            D3D12_COMMAND_LIST_TYPE_DIRECT,
            &allocators[0],
            pipeline.as_ref(),
        )
    }
    .map_err(|error| format!("command list: {error}"))?;
    let list10: Option<ID3D12GraphicsCommandList10> = if generic_program.is_some() {
        Some(
            list.cast()
                .map_err(|error| format!("command list10: {error}"))?,
        )
    } else {
        None
    };
    if trace {
        eprintln!("list done");
    }
    unsafe { list.Close() }.map_err(|error| format!("close: {error}"))?;
    let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
        .map_err(|error| format!("fence: {error}"))?;
    let fence_event = unsafe { CreateEventW(None, false, false, None) }
        .map_err(|error| format!("fence event: {error}"))?;
    let mut fence_value = 0u64;
    if trace {
        eprintln!("setup complete");
    }
    let limit = std::env::var("LAMPAS_PROBE_FRAMES")
        .ok()
        .and_then(|value| value.parse::<u32>().ok());
    let mut frames = 0u32;
    while KEEP_RUNNING.load(Ordering::SeqCst) {
        if trace {
            eprintln!("loop frame {frames}");
        }
        pump_messages();
        let index = unsafe { swapchain3.GetCurrentBackBufferIndex() };
        let allocator = &allocators[index as usize];
        unsafe {
            allocator
                .Reset()
                .map_err(|error| format!("allocator reset: {error}"))?;
            if trace {
                eprintln!("allocator reset");
            }
            list.Reset(allocator, pipeline.as_ref())
                .map_err(|error| format!("list reset: {error}"))?;
            if trace {
                eprintln!("list reset");
            }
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
            if let Some((_state_object, identifier)) = &generic_program {
                let list10 = list10.as_ref().expect("generic command list10");
                list.SetGraphicsRootSignature(&root);
                let program = D3D12_SET_PROGRAM_DESC {
                    Type: D3D12_PROGRAM_TYPE_GENERIC_PIPELINE,
                    Anonymous: D3D12_SET_PROGRAM_DESC_0 {
                        GenericPipeline: D3D12_SET_GENERIC_PIPELINE_DESC {
                            ProgramIdentifier: *identifier,
                        },
                    },
                };
                list10.SetProgram(&program);
                if trace {
                    eprintln!("drawing generic");
                }
                match mode {
                    "generic_vertex" => {
                        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        list.DrawInstanced(6, instances, 2, 1);
                    }
                    "generic_geometry" => {
                        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        list.DrawInstanced(6, instances, 1, 0);
                    }
                    "generic_tess" | "generic_cage" | "generic_tess_geometry" => {
                        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(36));
                        list.DrawInstanced(16, instances, 0, 0);
                    }
                    other => return Err(format!("unknown probe mode {other}")),
                }
            } else if mode == "compute" {
                let pipeline = pipeline.as_ref().expect("compute pipeline");
                list.SetPipelineState(pipeline);
                list.SetComputeRootSignature(&root);
                list.Dispatch(2, 1, 1);
            } else {
                let pipeline = pipeline.as_ref().expect("graphics pipeline");
                list.SetPipelineState(pipeline);
                list.SetGraphicsRootSignature(&root);
                if trace {
                    eprintln!("drawing");
                }
                match mode {
                    "vertex" => {
                        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        list.DrawInstanced(6, instances, 2, 1);
                    }
                    "strip" => {
                        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                        let buffer = index_buffer.as_ref().expect("index buffer");
                        let view = D3D12_INDEX_BUFFER_VIEW {
                            BufferLocation: buffer.GetGPUVirtualAddress(),
                            SizeInBytes: 32,
                            Format: DXGI_FORMAT_R16_UINT,
                        };
                        list.IASetIndexBuffer(Some(&view));
                        list.DrawIndexedInstanced(15, instances, 1, 1, 0);
                    }
                    "indirect" => {
                        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        let buffer = index_buffer.as_ref().expect("index buffer");
                        let view = D3D12_INDEX_BUFFER_VIEW {
                            BufferLocation: buffer.GetGPUVirtualAddress(),
                            SizeInBytes: 36,
                            Format: DXGI_FORMAT_R16_UINT,
                        };
                        list.IASetIndexBuffer(Some(&view));
                        let (arguments, signature) = indirect.as_ref().expect("indirect arguments");
                        list.ExecuteIndirect(signature, 1, arguments, 0, None, 0);
                    }
                    "geometry" => {
                        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        list.DrawInstanced(6, instances, 1, 0);
                    }
                    "tess" | "tess_geometry" => {
                        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(36));
                        list.DrawInstanced(16, instances, 0, 0);
                    }
                    other => return Err(format!("unknown probe mode {other}")),
                }
            }
        }
        let to_present = barrier(
            &targets[index as usize],
            D3D12_RESOURCE_STATE_RENDER_TARGET,
            D3D12_RESOURCE_STATE_PRESENT,
        );
        if trace {
            eprintln!("closing");
        }
        unsafe {
            list.ResourceBarrier(&[to_present]);
            if let Err(error) = list.Close() {
                read_debug_messages(&device);
                return Err(format!("close: {error}"));
            }
            if trace {
                eprintln!("closed");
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
            if trace {
                eprintln!("presenting");
            }
            let result = swapchain3.Present(1, DXGI_PRESENT(0));
            if result.is_err() {
                return Err(format!("present: {result:?}"));
            }
            if trace {
                eprintln!("presented");
            }
        }
        frames += 1;
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    wait_gpu(&device, &queue);
    unsafe {
        let _ = CloseHandle(fence_event);
    }
    Ok(())
}

fn main() -> ExitCode {
    let mode = std::env::var("LAMPAS_PROBE_MODE").unwrap_or_else(|_| "vertex".to_owned());
    let directory = std::env::var("LAMPAS_PROBE_SHADER_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));
    match run(&mode, &directory) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("probe error: {message}");
            ExitCode::FAILURE
        }
    }
}
