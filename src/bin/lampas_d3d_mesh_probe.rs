#![cfg(target_os = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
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
            let class_name = wide("lampas-d3d-mesh-probe");
            let class = WNDCLASSW {
                style: Default::default(),
                lpfnWndProc: Some(window_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: instance.into(),
                hIcon: Default::default(),
                hCursor: LoadCursorW(None, IDC_ARROW)
                    .map_err(|error| format!("cursor: {error}"))?,
                hbrBackground: Default::default(),
                lpszMenuName: windows::core::PCWSTR::null(),
                lpszClassName: windows::core::PCWSTR(class_name.as_ptr()),
            };
            if RegisterClassW(&class) == 0 {
                return Err("RegisterClassW failed".to_owned());
            }
            let title = wide("lampas d3d mesh probe");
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

struct StreamWriter {
    bytes: Vec<u8>,
}

impl StreamWriter {
    fn new() -> Self {
        Self { bytes: Vec::new() }
    }

    fn write_at<T: Copy>(&mut self, offset: usize, value: &T) {
        let bytes = unsafe {
            std::slice::from_raw_parts((value as *const T).cast::<u8>(), std::mem::size_of::<T>())
        };
        if self.bytes.len() < offset + bytes.len() {
            self.bytes.resize(offset + bytes.len(), 0);
        }
        self.bytes[offset..offset + bytes.len()].copy_from_slice(bytes);
    }

    fn push<T: Copy>(&mut self, kind: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE, value: &T) {
        let header = self.bytes.len();
        let alignment = std::mem::align_of::<T>().max(4);
        let value_offset = (header + 4).div_ceil(alignment) * alignment;
        if self.bytes.len() < value_offset {
            self.bytes.resize(value_offset, 0);
        }
        self.write_at(header, &kind.0);
        self.write_at(value_offset, value);
        while !self.bytes.len().is_multiple_of(8) {
            self.bytes.push(0);
        }
    }

    fn root_signature(&mut self, root: &ID3D12RootSignature) {
        self.push(
            D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_ROOT_SIGNATURE,
            &root.as_raw(),
        );
    }

    fn shader(&mut self, kind: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE, bytecode: &[u8]) {
        self.push(
            kind,
            &D3D12_SHADER_BYTECODE {
                pShaderBytecode: bytecode.as_ptr().cast(),
                BytecodeLength: bytecode.len(),
            },
        );
    }

    fn render_target_formats(&mut self, formats: &[DXGI_FORMAT]) {
        let mut array = [DXGI_FORMAT_UNKNOWN; 8];
        for (index, format) in formats.iter().enumerate() {
            array[index] = *format;
        }
        self.push(
            D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RENDER_TARGET_FORMATS,
            &D3D12_RT_FORMAT_ARRAY {
                RTFormats: array,
                NumRenderTargets: formats.len() as u32,
            },
        );
    }

    fn sample_desc(&mut self) {
        self.push(
            D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_DESC,
            &DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
        );
    }

    fn rasterizer(&mut self) {
        let object = D3D12_RASTERIZER_DESC {
            FillMode: D3D12_FILL_MODE_SOLID,
            CullMode: D3D12_CULL_MODE_NONE,
            DepthClipEnable: windows::core::BOOL(1),
            ..Default::default()
        };
        self.push(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RASTERIZER, &object);
    }

    fn blend(&mut self) {
        let mut object = D3D12_BLEND_DESC::default();
        for target in &mut object.RenderTarget {
            target.RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
        }
        self.push(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_BLEND, &object);
    }

    fn primitive_topology(&mut self) {
        self.push(
            D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PRIMITIVE_TOPOLOGY,
            &D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
        );
    }

    fn depth_stencil_format(&mut self) {
        self.push(
            D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL_FORMAT,
            &DXGI_FORMAT_UNKNOWN,
        );
    }

    fn sample_mask(&mut self) {
        self.push(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_MASK, &u32::MAX);
    }

    fn depth_stencil(&mut self) {
        self.push(
            D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL,
            &D3D12_DEPTH_STENCIL_DESC::default(),
        );
    }
}

fn create_generic_state_object(
    device: &ID3D12Device,
    mesh_bytes: &[u8],
    pixel_bytes: Option<&[u8]>,
    task_bytes: Option<&[u8]>,
    root: &ID3D12RootSignature,
    mesh_entry: &str,
    task_entry: &str,
    history: bool,
) -> Result<(ID3D12StateObject, D3D12_PROGRAM_IDENTIFIER), String> {
    let device5: ID3D12Device5 = device
        .cast()
        .map_err(|error| format!("device5 (generic program) unsupported: {error}"))?;
    let program_name = wide("MeshProgram");
    let mesh_name = wide(mesh_entry);
    let task_name = wide(task_entry);
    let global_root = D3D12_GLOBAL_ROOT_SIGNATURE {
        pGlobalRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
    };
    let mesh_library = D3D12_DXIL_LIBRARY_DESC {
        DXILLibrary: D3D12_SHADER_BYTECODE {
            pShaderBytecode: mesh_bytes.as_ptr().cast(),
            BytecodeLength: mesh_bytes.len(),
        },
        NumExports: 0,
        pExports: std::ptr::null(),
    };
    let task_library = task_bytes.map(|bytes| D3D12_DXIL_LIBRARY_DESC {
        DXILLibrary: D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytes.as_ptr().cast(),
            BytecodeLength: bytes.len(),
        },
        NumExports: 0,
        pExports: std::ptr::null(),
    });
    let pixel_library = pixel_bytes.map(|bytes| D3D12_DXIL_LIBRARY_DESC {
        DXILLibrary: D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytes.as_ptr().cast(),
            BytecodeLength: bytes.len(),
        },
        NumExports: 0,
        pExports: std::ptr::null(),
    });
    let mut formats = [DXGI_FORMAT_UNKNOWN; 8];
    formats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
    let render_targets = D3D12_RT_FORMAT_ARRAY {
        RTFormats: formats,
        NumRenderTargets: 1,
    };
    let depth_stencil_state = D3D12_DEPTH_STENCIL_DESC {
        DepthEnable: windows::core::BOOL(1),
        DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL,
        DepthFunc: D3D12_COMPARISON_FUNC_LESS,
        StencilEnable: windows::core::BOOL(0),
        ..Default::default()
    };
    let rasterizer_state = D3D12_RASTERIZER_DESC {
        FillMode: D3D12_FILL_MODE_SOLID,
        CullMode: D3D12_CULL_MODE_NONE,
        DepthClipEnable: windows::core::BOOL(1),
        ..Default::default()
    };
    let mut blend_state = D3D12_BLEND_DESC::default();
    for target in &mut blend_state.RenderTarget {
        target.RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
    }
    let depth_format = DXGI_FORMAT_D32_FLOAT;
    let sample_desc = DXGI_SAMPLE_DESC {
        Count: 1,
        Quality: 0,
    };
    let render_targets_subobject = D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_RENDER_TARGET_FORMATS,
        pDesc: (&render_targets as *const D3D12_RT_FORMAT_ARRAY).cast(),
    };
    let root_subobject = D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_GLOBAL_ROOT_SIGNATURE,
        pDesc: (&global_root as *const D3D12_GLOBAL_ROOT_SIGNATURE).cast(),
    };
    let mesh_subobject = D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_DXIL_LIBRARY,
        pDesc: (&mesh_library as *const D3D12_DXIL_LIBRARY_DESC).cast(),
    };
    let task_subobject = task_library.as_ref().map(|library| D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_DXIL_LIBRARY,
        pDesc: (library as *const D3D12_DXIL_LIBRARY_DESC).cast(),
    });
    let mut subobjects = Vec::with_capacity(12);
    subobjects.push(root_subobject);
    subobjects.push(render_targets_subobject);
    subobjects.push(mesh_subobject);
    if let Some(subobject) = task_subobject {
        subobjects.push(subobject);
    }
    let pixel_subobject = pixel_library.as_ref().map(|library| D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_DXIL_LIBRARY,
        pDesc: (library as *const D3D12_DXIL_LIBRARY_DESC).cast(),
    });
    if let Some(subobject) = pixel_subobject {
        subobjects.push(subobject);
    }
    let state_subobject_count = if history { 5 } else { 0 };
    let state_subobject_start = subobjects.len();
    if history {
        subobjects.push(D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL,
            pDesc: (&depth_stencil_state as *const D3D12_DEPTH_STENCIL_DESC).cast(),
        });
        subobjects.push(D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_RASTERIZER,
            pDesc: (&rasterizer_state as *const D3D12_RASTERIZER_DESC).cast(),
        });
        subobjects.push(D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_BLEND,
            pDesc: (&blend_state as *const D3D12_BLEND_DESC).cast(),
        });
        subobjects.push(D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL_FORMAT,
            pDesc: (&depth_format as *const DXGI_FORMAT).cast(),
        });
        subobjects.push(D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_SAMPLE_DESC,
            pDesc: (&sample_desc as *const DXGI_SAMPLE_DESC).cast(),
        });
    }
    let pixel_name = wide("PSMain");
    let mut export_names: Vec<PCWSTR> = vec![PCWSTR(mesh_name.as_ptr())];
    if task_bytes.is_some() {
        export_names.push(PCWSTR(task_name.as_ptr()));
    }
    if pixel_bytes.is_some() {
        export_names.push(PCWSTR(pixel_name.as_ptr()));
    }
    let mut program_subobjects: Vec<*const D3D12_STATE_SUBOBJECT> =
        Vec::with_capacity(1 + state_subobject_count);
    program_subobjects.push(std::ptr::from_ref(&subobjects[1]));
    for subobject in subobjects
        .iter()
        .skip(state_subobject_start)
        .take(state_subobject_count)
    {
        program_subobjects.push(std::ptr::from_ref(subobject));
    }
    let program = D3D12_GENERIC_PROGRAM_DESC {
        ProgramName: PCWSTR(program_name.as_ptr()),
        NumExports: export_names.len() as u32,
        pExports: export_names.as_ptr(),
        NumSubobjects: program_subobjects.len() as u32,
        ppSubobjects: program_subobjects.as_ptr(),
    };
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_GENERIC_PROGRAM,
        pDesc: (&program as *const D3D12_GENERIC_PROGRAM_DESC).cast(),
    });
    let desc = D3D12_STATE_OBJECT_DESC {
        Type: D3D12_STATE_OBJECT_TYPE_EXECUTABLE,
        NumSubobjects: subobjects.len() as u32,
        pSubobjects: subobjects.as_ptr(),
    };
    let state_object: ID3D12StateObject = match unsafe { device5.CreateStateObject(&desc) } {
        Ok(object) => object,
        Err(error) => {
            let mut detail = format!("generic program state object failed: {error}");
            if let Ok(queue) = device.cast::<ID3D12InfoQueue>() {
                let count = unsafe { queue.GetNumStoredMessages() };
                for index in 0..count.min(8) {
                    let mut size = 0usize;
                    if unsafe { queue.GetMessage(index, None, &mut size) }.is_ok() && size > 0 {
                        let mut storage = vec![0u8; size];
                        let message = storage.as_mut_ptr().cast::<D3D12_MESSAGE>();
                        if unsafe { queue.GetMessage(index, Some(message), &mut size) }.is_ok() {
                            let message = unsafe { &*message };
                            let text = unsafe {
                                std::slice::from_raw_parts(
                                    message.pDescription,
                                    message.DescriptionByteLength,
                                )
                            };
                            let text = String::from_utf8_lossy(text).trim().to_owned();
                            detail.push_str(&format!("; {text}"));
                        }
                    }
                }
            }
            return Err(detail);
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

fn create_stream_pipeline(
    device: &ID3D12Device2,
    mesh_bytes: &[u8],
    task_bytes: Option<&[u8]>,
    root: &ID3D12RootSignature,
) -> Result<ID3D12PipelineState, String> {
    let mut stream = StreamWriter::new();
    stream.root_signature(root);
    if let Some(task) = task_bytes {
        stream.shader(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_AS, task);
    }
    stream.shader(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_MS, mesh_bytes);
    stream.blend();
    stream.sample_mask();
    stream.rasterizer();
    stream.depth_stencil();
    stream.primitive_topology();
    stream.render_target_formats(&[DXGI_FORMAT_R8G8B8A8_UNORM]);
    stream.depth_stencil_format();
    stream.sample_desc();
    let desc = D3D12_PIPELINE_STATE_STREAM_DESC {
        SizeInBytes: stream.bytes.len(),
        pPipelineStateSubobjectStream: stream.bytes.as_ptr().cast::<std::ffi::c_void>() as *mut _,
    };
    if let Ok(dir) = std::env::var("LAMPAS_PROBE_SHADER_DIR") {
        std::fs::write(std::path::Path::new(&dir).join("stream.bin"), &stream.bytes).ok();
    }
    unsafe { device.CreatePipelineState(&desc) }.map_err(|error| format!("pipeline: {error}"))
}

fn read_bytes(path: &std::path::Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|error| format!("reading {}: {error}", path.display()))
}

fn pipeline_self_test(mesh_path: &std::path::Path) -> Result<(), String> {
    let mesh_bytes = read_bytes(mesh_path)?;
    let mut device_out: Option<ID3D12Device> = None;
    unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device_out) }
        .map_err(|error| format!("device: {error}"))?;
    let device = device_out.ok_or_else(|| "no device".to_owned())?;
    let device2: ID3D12Device2 = device.cast().map_err(|error| format!("device2: {error}"))?;
    let param = D3D12_ROOT_PARAMETER1 {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
        Anonymous: D3D12_ROOT_PARAMETER1_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                ShaderRegister: 7,
                RegisterSpace: 0,
                Flags: D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE,
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    };
    let params = [param];
    let desc1 = D3D12_ROOT_SIGNATURE_DESC1 {
        NumParameters: 1,
        pParameters: params.as_ptr(),
        NumStaticSamplers: 0,
        pStaticSamplers: std::ptr::null(),
        Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
    };
    let versioned = D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
        Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
        Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 { Desc_1_1: desc1 },
    };
    let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
    let mut error_blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
    unsafe {
        D3D12SerializeVersionedRootSignature(&versioned, &mut blob, Some(&mut error_blob))
            .map_err(|error| format!("serialize: {error}"))?;
    }
    let blob = blob.ok_or_else(|| "no blob".to_owned())?;
    let blob_bytes = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    };
    let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, blob_bytes) }
        .map_err(|error| format!("root: {error}"))?;
    let pipeline = if std::env::var_os("LAMPAS_PROBE_SERIALIZED_ROOT").is_some() {
        let mut stream = StreamWriter::new();
        stream.shader(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_MS, &mesh_bytes);
        stream.blend();
        stream.sample_mask();
        stream.rasterizer();
        stream.depth_stencil();
        stream.primitive_topology();
        stream.render_target_formats(&[DXGI_FORMAT_R8G8B8A8_UNORM]);
        stream.depth_stencil_format();
        stream.sample_desc();
        let pointer = blob_bytes.as_ptr().cast::<std::ffi::c_void>();
        let pair = [pointer, blob_bytes.len() as *const std::ffi::c_void];
        stream.push(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE(23), &pair);
        let desc = D3D12_PIPELINE_STATE_STREAM_DESC {
            SizeInBytes: stream.bytes.len(),
            pPipelineStateSubobjectStream: stream.bytes.as_ptr().cast::<std::ffi::c_void>()
                as *mut _,
        };
        unsafe { device2.CreatePipelineState(&desc) }.map_err(|error| format!("pipeline: {error}"))
    } else {
        create_stream_pipeline(&device2, &mesh_bytes, None, &root)
    };
    let _ = &root;
    match pipeline {
        Ok(_) => {
            println!("pipeline creation succeeded");
            Ok(())
        }
        Err(error) => Err(format!("pipeline creation failed: {error}")),
    }
}

fn main() -> ExitCode {
    if let Ok(test) = std::env::var("LAMPAS_PROBE_PIPELINE_TEST") {
        return match pipeline_self_test(std::path::Path::new(&test)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("probe error: {message}");
                ExitCode::FAILURE
            }
        };
    }
    let mode = std::env::var("LAMPAS_PROBE_MODE").unwrap_or_else(|_| "direct".to_owned());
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
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: std::mem::ManuallyDrop::new(Some(resource.clone())),
                StateBefore: before,
                StateAfter: after,
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
            }),
        },
    }
}

fn run(mode: &str, directory: &std::path::Path) -> Result<(), String> {
    let window = Window::create()?;
    let history = mode == "generic_history";
    let generic = mode == "generic" || mode == "generic_task" || history;
    let mesh_bytes = read_bytes(&directory.join("mesh.cso"))?;
    let task_bytes = match mode {
        "task" | "indirect_task" | "generic_task" => Some(read_bytes(&directory.join("task.cso"))?),
        _ => None,
    };
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
        .map_err(|error| format!("dxgi factory: {error}"))?;
    if std::env::var_os("LAMPAS_PROBE_DEBUG_LAYER").is_some() {
        let mut debug: Option<ID3D12Debug1> = None;
        if unsafe { D3D12GetDebugInterface(&mut debug) }.is_ok()
            && let Some(debug) = debug
        {
            unsafe { debug.EnableDebugLayer() };
        }
    }
    let mut device_out: Option<ID3D12Device> = None;
    unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device_out) }
        .map_err(|error| format!("device: {error}"))?;
    let device = device_out.ok_or_else(|| "D3D12CreateDevice returned no device".to_owned())?;
    let mut options7 = D3D12_FEATURE_DATA_D3D12_OPTIONS7::default();
    unsafe {
        device
            .CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS7,
                (&mut options7 as *mut D3D12_FEATURE_DATA_D3D12_OPTIONS7).cast(),
                std::mem::size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS7>() as u32,
            )
            .map_err(|error| format!("feature check: {error}"))?;
    }
    if options7.MeshShaderTier == D3D12_MESH_SHADER_TIER_NOT_SUPPORTED {
        return Err("mesh_shader unsupported on this device".to_owned());
    }
    let mut shader_model = D3D12_FEATURE_DATA_SHADER_MODEL {
        HighestShaderModel: D3D_SHADER_MODEL_6_8,
    };
    unsafe {
        device
            .CheckFeatureSupport(
                D3D12_FEATURE_SHADER_MODEL,
                (&mut shader_model as *mut D3D12_FEATURE_DATA_SHADER_MODEL).cast(),
                std::mem::size_of::<D3D12_FEATURE_DATA_SHADER_MODEL>() as u32,
            )
            .map_err(|error| format!("shader model check: {error}"))?;
    }
    if generic && shader_model.HighestShaderModel.0 < D3D_SHADER_MODEL_6_8.0 {
        return Err("generic program unsupported: shader model 6.8 is not available".to_owned());
    }
    let device2: ID3D12Device2 = device.cast().map_err(|error| format!("device2: {error}"))?;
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
        .map_err(|error| format!("root signature serialize: {error}"))?;
    }
    let blob = blob.ok_or_else(|| "root signature blob missing".to_owned())?;
    let blob_bytes = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    };
    let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, blob_bytes) }
        .map_err(|error| format!("root signature: {error}"))?;
    let pixel_bytes = if history {
        Some(read_bytes(&directory.join("ps.cso"))?)
    } else {
        None
    };
    let generic_program = if generic {
        Some(create_generic_state_object(
            &device,
            &mesh_bytes,
            pixel_bytes.as_deref(),
            task_bytes.as_deref(),
            &root,
            "MeshMain",
            "TaskMain",
            history,
        )?)
    } else {
        None
    };
    let pipeline = if generic {
        None
    } else {
        Some(create_stream_pipeline(
            &device2,
            &mesh_bytes,
            task_bytes.as_deref(),
            &root,
        )?)
    };
    let indirect = if mode.starts_with("indirect") {
        let size = 256u64;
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
        let mut buffer_out: Option<ID3D12Resource> = None;
        unsafe {
            device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_GENERIC_READ,
                None,
                &mut buffer_out,
            )
        }
        .map_err(|error| format!("indirect argument buffer: {error}"))?;
        let buffer = buffer_out.ok_or_else(|| "indirect argument buffer missing".to_owned())?;
        let mut segments = [0u32; 64];
        let alternating = mode == "indirect_frames";
        let values: &[u32] = if mode == "indirect_zero" {
            &[2, 1, 1, 0, 0, 0, 1, 1, 1]
        } else if alternating {
            &[
                1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 2, 1, 1, 0, 0, 0, 0, 0, 0,
            ]
        } else {
            &[2, 1, 1, 1, 1, 1]
        };
        segments[..values.len()].copy_from_slice(values);
        let mut mapped: *mut std::ffi::c_void = std::ptr::null_mut();
        unsafe {
            buffer
                .Map(0, None, Some(&mut mapped))
                .map_err(|error| format!("indirect map: {error}"))?;
            std::ptr::copy_nonoverlapping(
                segments.as_ptr().cast::<u8>(),
                mapped.cast::<u8>(),
                values.len() * 4,
            );
        }
        let argument = D3D12_INDIRECT_ARGUMENT_DESC {
            Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH,
            ..Default::default()
        };
        let arguments = [argument];
        let signature_desc = D3D12_COMMAND_SIGNATURE_DESC {
            ByteStride: 12,
            NumArgumentDescs: arguments.len() as u32,
            pArgumentDescs: arguments.as_ptr(),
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
        let count_buffer = if mode.ends_with("_count") {
            let mut count_out: Option<ID3D12Resource> = None;
            unsafe {
                device.CreateCommittedResource(
                    &heap,
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    D3D12_RESOURCE_STATE_GENERIC_READ,
                    None,
                    &mut count_out,
                )
            }
            .map_err(|error| format!("indirect count buffer: {error}"))?;
            let count_buffer =
                count_out.ok_or_else(|| "indirect count buffer missing".to_owned())?;
            unsafe {
                let mut pointer: *mut std::ffi::c_void = std::ptr::null_mut();
                count_buffer
                    .Map(0, None, Some(&mut pointer))
                    .map_err(|error| format!("indirect count map: {error}"))?;
                std::ptr::copy_nonoverlapping(
                    (&1u32 as *const u32).cast::<u8>(),
                    pointer.cast::<u8>(),
                    4,
                );
                count_buffer.Unmap(0, None);
            }
            Some(count_buffer)
        } else {
            None
        };
        Some((buffer, count_buffer, signature, mapped, alternating))
    } else {
        None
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
            pipeline.as_ref(),
        )
    }
    .map_err(|error| format!("command list: {error}"))?;
    let history_depth = if history {
        let dsv_heap_desc = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_DSV,
            NumDescriptors: 1,
            ..Default::default()
        };
        let dsv_heap: ID3D12DescriptorHeap = unsafe { device.CreateDescriptorHeap(&dsv_heap_desc) }
            .map_err(|error| format!("dsv heap: {error}"))?;
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Alignment: 0,
            Width: u64::from(WIDTH),
            Height: HEIGHT,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_D32_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
        };
        let clear = D3D12_CLEAR_VALUE {
            Format: DXGI_FORMAT_D32_FLOAT,
            Anonymous: D3D12_CLEAR_VALUE_0 {
                DepthStencil: D3D12_DEPTH_STENCIL_VALUE {
                    Depth: 0.5,
                    Stencil: 0,
                },
            },
        };
        let mut depth_out: Option<ID3D12Resource> = None;
        unsafe {
            device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_DEPTH_WRITE,
                Some(&clear),
                &mut depth_out,
            )
        }
        .map_err(|error| format!("depth resource: {error}"))?;
        let depth = depth_out.ok_or_else(|| "depth resource missing".to_owned())?;
        let dsv = unsafe { dsv_heap.GetCPUDescriptorHandleForHeapStart() };
        unsafe { device.CreateDepthStencilView(&depth, None, dsv) };
        Some((depth, dsv_heap, dsv))
    } else {
        None
    };
    let list4: Option<ID3D12GraphicsCommandList4> = if history {
        Some(
            list.cast()
                .map_err(|error| format!("command list4 (state object) unsupported: {error}"))?,
        )
    } else {
        None
    };
    let list6: ID3D12GraphicsCommandList6 = list
        .cast()
        .map_err(|error| format!("command list6 (mesh dispatch) unsupported: {error}"))?;
    let list10: ID3D12GraphicsCommandList10 = list
        .cast()
        .map_err(|error| format!("command list10 (generic program) unsupported: {error}"))?;
    unsafe { list.Close() }.map_err(|error| format!("close: {error}"))?;
    let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
        .map_err(|error| format!("fence: {error}"))?;
    let fence_event = unsafe { CreateEventW(None, false, false, None) }
        .map_err(|error| format!("fence event: {error}"))?;
    let mut fence_value = 0u64;
    let _ = D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
    while KEEP_RUNNING.load(Ordering::SeqCst) {
        pump_messages();
        let index = unsafe { swapchain3.GetCurrentBackBufferIndex() };
        let allocator = &allocators[index as usize];
        unsafe {
            allocator
                .Reset()
                .map_err(|error| format!("allocator reset: {error}"))?;
            list.Reset(allocator, pipeline.as_ref())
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
            if let Some((_, _, dsv)) = &history_depth {
                list.ClearRenderTargetView(handle, &[0.0, 0.0, 0.0, 1.0], None);
                list.ClearDepthStencilView(*dsv, D3D12_CLEAR_FLAG_DEPTH, 0.5, 0, None);
                list.OMSetRenderTargets(1, Some(&handle), false, Some(dsv));
            } else {
                list.OMSetRenderTargets(1, Some(&handle), false, None);
            }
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
            if let Some((state_object, identifier)) = &generic_program {
                if let Some(list4) = &list4 {
                    list4.SetPipelineState1(state_object);
                }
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
                match &indirect {
                    Some((buffer, count_buffer, signature, _, alternating)) => {
                        let stride = if *alternating || mode == "indirect_zero" {
                            3
                        } else {
                            2
                        };
                        let argument_offset = if *alternating {
                            u64::from(index) * 128
                        } else {
                            0
                        };
                        list.ExecuteIndirect(
                            signature,
                            stride,
                            buffer,
                            argument_offset,
                            count_buffer.as_ref(),
                            0,
                        );
                    }
                    None => list6.DispatchMesh(if history { 1 } else { 2 }, 1, 1),
                }
            } else {
                let pipeline = pipeline.as_ref().expect("stream pipeline exists");
                list.SetPipelineState(pipeline);
                list.SetGraphicsRootSignature(&root);
                match &indirect {
                    Some((buffer, count_buffer, signature, _, alternating)) => {
                        let stride = if *alternating || mode == "indirect_zero" {
                            3
                        } else {
                            2
                        };
                        let argument_offset = if *alternating {
                            u64::from(index) * 128
                        } else {
                            0
                        };
                        list.ExecuteIndirect(
                            signature,
                            stride,
                            buffer,
                            argument_offset,
                            count_buffer.as_ref(),
                            0,
                        );
                    }
                    None => list6.DispatchMesh(2, 1, 1),
                }
            }
        }
        let to_present = barrier(
            &targets[index as usize],
            D3D12_RESOURCE_STATE_RENDER_TARGET,
            D3D12_RESOURCE_STATE_PRESENT,
        );
        unsafe {
            list.ResourceBarrier(&[to_present]);
            list.Close().map_err(|error| format!("close: {error}"))?;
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
            let result = swapchain3.Present(1, DXGI_PRESENT(0));
            if result.is_err() {
                return Err(format!("present: {result:?}"));
            }
        }
    }
    wait_gpu(&device, &queue);
    unsafe {
        let _ = CloseHandle(fence_event);
    }
    Ok(())
}
