#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::mem::{align_of, size_of};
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
    SW_SHOWMINNOACTIVE, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WNDCLASSW, WS_POPUP,
};
use windows::core::{GUID, HRESULT, Interface, PCWSTR};

static KEEP_RUNNING: AtomicBool = AtomicBool::new(true);

const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
const FRAMES: usize = 2;
const D3D12_SDK_VERSION: u32 = 621;
const CLSID_STATE_OBJECT_FACTORY: GUID = GUID::from_u128(0x54e1_c9f3_1303_4112_bf8e_7bf2_bb60_6a73);
const IID_STATE_OBJECT_DATABASE_FACTORY1: GUID =
    GUID::from_u128(0x68a6_585d_0ac7_4fa4_ba33_e3bd_442f_2833);
const IID_STATE_OBJECT_DATABASE1: GUID = GUID::from_u128(0xc700_e43f_47a6_4ec6_ad83_f275_4002_31af);
const CLSID_STATE_OBJECT_DATABASE_CAPTURE: GUID =
    GUID::from_u128(0x2b6c_3e2f_eb8e_4db9_8cf4_1e04_7e67_1b7f);
const IID_STATE_OBJECT_DATABASE_CAPTURE: GUID =
    GUID::from_u128(0xd674_47bc_4d6c_4ca5_a2a8_deee_a4c1_45c4);

#[repr(transparent)]
pub struct SyncPtr(*const u8);
unsafe impl Sync for SyncPtr {}

static SDK_PATH: [u8; 9] = *b".\\D3D12\\\0";

#[unsafe(export_name = "D3D12SDKVersion")]
#[used]
pub static D3D12_SDK_VERSION_EXPORT: u32 = D3D12_SDK_VERSION;

#[unsafe(export_name = "D3D12SDKPath")]
#[used]
pub static D3D12_SDK_PATH_EXPORT: SyncPtr = SyncPtr(SDK_PATH.as_ptr());

#[repr(C)]
#[derive(Clone, Copy)]
struct StateObjectDatabaseDesc {
    flags: i32,
    journal_mode: i32,
    busy_timeout_ms: u32,
}

#[repr(C)]
struct ApplicationDesc {
    executable: *const u16,
    name: *const u16,
    version: u64,
    engine: *const u16,
    engine_version: u64,
}

#[repr(C)]
struct DatabaseGroupKey {
    key: *const c_void,
    key_size: u32,
}

#[link(name = "d3d12")]
unsafe extern "system" {
    fn D3D12GetInterface(clsid: *const GUID, iid: *const GUID, output: *mut *mut c_void)
    -> HRESULT;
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
            let class_name = wide("lampas-d3d12-sodb-probe");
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
            let title = wide("lampas d3d12 sodb probe");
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

fn probe_directory() -> Result<PathBuf, String> {
    std::env::var_os("LAMPAS_PROBE_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| "LAMPAS_PROBE_DIR is not set".to_owned())
}

fn compute_root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature, String> {
    let parameters = [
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
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 1,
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

struct StreamWriter {
    words: Vec<u64>,
    len: usize,
}

impl StreamWriter {
    fn new() -> Self {
        Self {
            words: Vec::new(),
            len: 0,
        }
    }

    fn push<T>(&mut self, kind: i32, value: T) {
        let alignment = align_of::<T>();
        let size = size_of::<T>();
        let align_up = |value: usize, alignment: usize| value.div_ceil(alignment) * alignment;
        let data_offset = align_up(self.len + 4, alignment);
        let end = align_up(data_offset + size, 8);
        let words = end.div_ceil(8);
        if self.words.len() < words {
            self.words.resize(words, 0);
        }
        let base = self.words.as_mut_ptr().cast::<u8>();
        unsafe {
            std::ptr::write(base.add(self.len).cast::<i32>(), kind);
            std::ptr::copy_nonoverlapping(
                std::ptr::from_ref(&value).cast::<u8>(),
                base.add(data_offset),
                size,
            );
        }
        self.len = end;
    }

    fn desc(&mut self) -> D3D12_PIPELINE_STATE_STREAM_DESC {
        D3D12_PIPELINE_STATE_STREAM_DESC {
            SizeInBytes: self.len,
            pPipelineStateSubobjectStream: self.words.as_mut_ptr().cast(),
        }
    }
}

fn stream_pipeline(
    root: &ID3D12RootSignature,
    shader: &[u8],
) -> (StreamWriter, D3D12_PIPELINE_STATE_STREAM_DESC) {
    let mut writer = StreamWriter::new();
    writer.push(0, Interface::as_raw(root));
    writer.push(
        6,
        D3D12_SHADER_BYTECODE {
            pShaderBytecode: shader.as_ptr().cast(),
            BytecodeLength: shader.len(),
        },
    );
    writer.push(18, 0u32);
    writer.push(20, D3D12_PIPELINE_STATE_FLAGS(0));
    let desc = writer.desc();
    (writer, desc)
}

fn generic_root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature, String> {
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
    .map_err(|error| format!("state root signature serialize: {error}"))?;
    let blob = blob.ok_or_else(|| "state root signature blob missing".to_owned())?;
    let bytes = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    };
    unsafe { device.CreateRootSignature(0, bytes) }
        .map_err(|error| format!("state root signature: {error}"))
}

fn with_generic_program(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    vs: &[u8],
    ps: &[u8],
    apply: impl FnOnce(&ID3D12StateObject, &D3D12_STATE_OBJECT_DESC) -> Result<(), String>,
) -> Result<(), String> {
    let device5: ID3D12Device5 = device
        .cast()
        .map_err(|error| format!("device5 (generic program) unsupported: {error}"))?;
    let program_name = wide("SodbProbeProgram");
    let global_root = D3D12_GLOBAL_ROOT_SIGNATURE {
        pGlobalRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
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
    formats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
    let render_targets = D3D12_RT_FORMAT_ARRAY {
        RTFormats: formats,
        NumRenderTargets: 1,
    };
    let primitive_topology = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE;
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
    blend.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
    let depth_stencil = D3D12_DEPTH_STENCIL_DESC {
        DepthEnable: windows::core::BOOL(1),
        DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL,
        DepthFunc: D3D12_COMPARISON_FUNC_LESS,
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
    let ps_name = wide("ps_main");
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
    let state_object: ID3D12StateObject = unsafe { device5.CreateStateObject(&desc) }
        .map_err(|error| format!("generic program state object failed: {error}"))?;
    apply(&state_object, &desc)
}

fn check_hr(what: &str, result: HRESULT) -> Result<(), String> {
    if result.0 < 0 {
        Err(format!("{what} failed: 0x{:08x}", result.0))
    } else {
        Ok(())
    }
}

unsafe fn call_application(
    database: *mut c_void,
    executable: &[u16],
    name: &[u16],
    engine: &[u16],
) -> HRESULT {
    let desc = ApplicationDesc {
        executable: executable.as_ptr(),
        name: name.as_ptr(),
        version: 0x0001_0000_0000_0000,
        engine: engine.as_ptr(),
        engine_version: 0x0002_0000_0000_0000,
    };
    let function: unsafe extern "system" fn(*mut c_void, *const ApplicationDesc) -> HRESULT =
        unsafe { std::mem::transmute(object_slot(database, 3)) };
    unsafe { function(database, &desc) }
}

unsafe fn call_application1(
    database: *mut c_void,
    executable: &[u16],
    name: &[u16],
    engine: &[u16],
    app_id: &GUID,
) -> HRESULT {
    let desc = ApplicationDesc {
        executable: executable.as_ptr(),
        name: name.as_ptr(),
        version: 0x0001_0000_0000_0000,
        engine: engine.as_ptr(),
        engine_version: 0x0002_0000_0000_0000,
    };
    let function: unsafe extern "system" fn(
        *mut c_void,
        *const ApplicationDesc,
        *const GUID,
    ) -> HRESULT = unsafe { std::mem::transmute(object_slot(database, 13)) };
    unsafe { function(database, &desc, app_id) }
}

unsafe fn call_store_pipeline(
    database: *mut c_void,
    key: &[u8],
    version: u32,
    desc: &D3D12_PIPELINE_STATE_STREAM_DESC,
) -> HRESULT {
    let function: unsafe extern "system" fn(
        *mut c_void,
        *const c_void,
        u32,
        u32,
        *const D3D12_PIPELINE_STATE_STREAM_DESC,
    ) -> HRESULT = unsafe { std::mem::transmute(object_slot(database, 5)) };
    unsafe {
        function(
            database,
            key.as_ptr().cast(),
            key.len() as u32,
            version,
            desc,
        )
    }
}

unsafe fn call_store_pipeline1(
    database: *mut c_void,
    keys: &[&[u8]],
    versions: &[u32],
    desc: &D3D12_PIPELINE_STATE_STREAM_DESC,
) -> HRESULT {
    let group_keys = keys
        .iter()
        .map(|key| DatabaseGroupKey {
            key: key.as_ptr().cast(),
            key_size: key.len() as u32,
        })
        .collect::<Vec<_>>();
    let function: unsafe extern "system" fn(
        *mut c_void,
        *const DatabaseGroupKey,
        *const u32,
        u32,
        *const D3D12_PIPELINE_STATE_STREAM_DESC,
    ) -> HRESULT = unsafe { std::mem::transmute(object_slot(database, 24)) };
    unsafe {
        function(
            database,
            group_keys.as_ptr(),
            versions.as_ptr(),
            group_keys.len() as u32,
            desc,
        )
    }
}

unsafe fn call_store_state_object(
    database: *mut c_void,
    key: &[u8],
    version: u32,
    desc: &D3D12_STATE_OBJECT_DESC,
    parent: Option<&[u8]>,
) -> HRESULT {
    let (parent_pointer, parent_size) = match parent {
        Some(parent) => (parent.as_ptr().cast(), parent.len() as u32),
        None => (std::ptr::null(), 0),
    };
    let function: unsafe extern "system" fn(
        *mut c_void,
        *const c_void,
        u32,
        u32,
        *const D3D12_STATE_OBJECT_DESC,
        *const c_void,
        u32,
    ) -> HRESULT = unsafe { std::mem::transmute(object_slot(database, 7)) };
    unsafe {
        function(
            database,
            key.as_ptr().cast(),
            key.len() as u32,
            version,
            desc,
            parent_pointer,
            parent_size,
        )
    }
}

unsafe fn call_store_state_object1(
    database: *mut c_void,
    keys: &[&[u8]],
    versions: &[u32],
    desc: &D3D12_STATE_OBJECT_DESC,
    parent_group: Option<&[u8]>,
) -> HRESULT {
    let group_keys = keys
        .iter()
        .map(|key| DatabaseGroupKey {
            key: key.as_ptr().cast(),
            key_size: key.len() as u32,
        })
        .collect::<Vec<_>>();
    let parent = parent_group.map(|key| DatabaseGroupKey {
        key: key.as_ptr().cast(),
        key_size: key.len() as u32,
    });
    let parent_pointer = parent.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
    let function: unsafe extern "system" fn(
        *mut c_void,
        *const DatabaseGroupKey,
        *const u32,
        u32,
        *const D3D12_STATE_OBJECT_DESC,
        *const DatabaseGroupKey,
        *mut c_void,
        *mut c_void,
    ) -> HRESULT = unsafe { std::mem::transmute(object_slot(database, 25)) };
    unsafe {
        function(
            database,
            group_keys.as_ptr(),
            versions.as_ptr(),
            group_keys.len() as u32,
            desc,
            parent_pointer,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    }
}

unsafe fn call_transaction(database: *mut c_void, slot: usize) -> HRESULT {
    let function: unsafe extern "system" fn(*mut c_void) -> HRESULT =
        unsafe { std::mem::transmute(object_slot(database, slot)) };
    unsafe { function(database) }
}

unsafe fn call_begin_transaction(database: *mut c_void, kind: i32) -> HRESULT {
    let function: unsafe extern "system" fn(*mut c_void, i32) -> HRESULT =
        unsafe { std::mem::transmute(object_slot(database, 19)) };
    unsafe { function(database, kind) }
}

unsafe fn call_checkpoint(database: *mut c_void, mode: i32, journal_mode: i32) -> HRESULT {
    let function: unsafe extern "system" fn(*mut c_void, i32, i32, *mut i32) -> HRESULT =
        unsafe { std::mem::transmute(object_slot(database, 23)) };
    let mut previous = 0i32;
    unsafe { function(database, mode, journal_mode, &mut previous) }
}

struct DatabaseGuard {
    database: *mut c_void,
}

impl Drop for DatabaseGuard {
    fn drop(&mut self) {
        unsafe { release(self.database) };
    }
}

fn setup_database(
    pipeline: &D3D12_PIPELINE_STATE_STREAM_DESC,
    state_object: &D3D12_STATE_OBJECT_DESC,
) -> Result<DatabaseGuard, String> {
    let directory = probe_directory()?;
    let database_path = directory.join("probe.sodb");
    let _ = std::fs::remove_file(&database_path);
    let path = wide(&database_path.to_string_lossy());

    let mut factory: *mut c_void = std::ptr::null_mut();
    let result = unsafe {
        D3D12GetInterface(
            &CLSID_STATE_OBJECT_FACTORY,
            &IID_STATE_OBJECT_DATABASE_FACTORY1,
            &mut factory,
        )
    };
    check_hr("D3D12GetInterface state object database factory", result)?;
    if factory.is_null() {
        return Err("D3D12GetInterface returned no state object database factory".to_owned());
    }
    let mut database: *mut c_void = std::ptr::null_mut();
    let desc = StateObjectDatabaseDesc {
        flags: 0,
        journal_mode: 0,
        busy_timeout_ms: 5000,
    };
    let create: unsafe extern "system" fn(
        *mut c_void,
        PCWSTR,
        *const StateObjectDatabaseDesc,
        *mut c_void,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT = unsafe { std::mem::transmute(object_slot(factory, 4)) };
    let result = unsafe {
        create(
            factory,
            PCWSTR(path.as_ptr()),
            &desc,
            std::ptr::null_mut(),
            &IID_STATE_OBJECT_DATABASE1,
            &mut database,
        )
    };
    if result.0 < 0 || database.is_null() {
        unsafe { release(factory) };
        return Err(format!(
            "CreateStateObjectDatabaseFromFile1 failed: 0x{:08x}",
            result.0
        ));
    }
    let executable = wide("sodb_probe.exe");
    let name = wide("Lampas SODB Probe");
    let engine = wide("Lampas");
    let result = (|| -> Result<(), String> {
        check_hr("SetApplicationDesc", unsafe {
            call_application(database, &executable, &name, &engine)
        })?;
        check_hr("StorePipelineStateDesc", unsafe {
            call_store_pipeline(database, b"compute-pso", 1, pipeline)
        })?;
        check_hr("BeginTransaction", unsafe {
            call_begin_transaction(database, 0)
        })?;
        check_hr("StorePipelineStateDesc deferred", unsafe {
            call_store_pipeline(database, b"compute-deferred", 1, pipeline)
        })?;
        check_hr("CommitTransaction", unsafe {
            call_transaction(database, 20)
        })?;
        check_hr("BeginTransaction rollback", unsafe {
            call_begin_transaction(database, 0)
        })?;
        check_hr("StorePipelineStateDesc rollback", unsafe {
            call_store_pipeline(database, b"compute-rollback", 1, pipeline)
        })?;
        check_hr("RollbackTransaction", unsafe {
            call_transaction(database, 21)
        })?;
        check_hr("StorePipelineStateDesc1", unsafe {
            call_store_pipeline1(
                database,
                &[b"gpu-a".as_slice(), b"gpu-b".as_slice()],
                &[1, 2],
                pipeline,
            )
        })?;
        check_hr("StoreStateObjectDesc", unsafe {
            call_store_state_object(database, b"generic-state-object", 1, state_object, None)
        })?;
        check_hr("StoreStateObjectDesc1", unsafe {
            call_store_state_object1(
                database,
                &[b"so-gpu-a".as_slice(), b"so-gpu-b".as_slice()],
                &[3, 4],
                state_object,
                None,
            )
        })?;
        check_hr("SetApplicationDesc1", unsafe {
            call_application1(
                database,
                &executable,
                &name,
                &engine,
                &GUID::from_u128(0x1234_5678_9abc_def0_1122_3344_5566_7788),
            )
        })?;
        check_hr("Checkpoint", unsafe { call_checkpoint(database, 0, 0) })?;
        Ok(())
    })();
    unsafe {
        release(factory);
    }
    if let Err(message) = result {
        unsafe { release(database) };
        return Err(message);
    }
    let guard = DatabaseGuard { database };

    let capture_path = directory.join("capture.sodb");
    let capture_wide = wide(&capture_path.to_string_lossy());
    let mut capture: *mut c_void = std::ptr::null_mut();
    let result = unsafe {
        D3D12GetInterface(
            &CLSID_STATE_OBJECT_DATABASE_CAPTURE,
            &IID_STATE_OBJECT_DATABASE_CAPTURE,
            &mut capture,
        )
    };
    check_hr("D3D12GetInterface state object database capture", result)?;
    if capture.is_null() {
        return Err("D3D12GetInterface returned no state object database capture".to_owned());
    }
    let enable: unsafe extern "system" fn(*mut c_void, windows::core::BOOL, PCWSTR) =
        unsafe { std::mem::transmute(object_slot(capture, 3)) };
    unsafe {
        enable(
            capture,
            windows::core::BOOL::from(true),
            PCWSTR(capture_wide.as_ptr()),
        );
        release(capture);
    }
    Ok(guard)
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
    let compute_shader = load_shader("sodb_cs.cso")?;
    let vs = load_shader("state_vs.cso")?;
    let ps = load_shader("state_ps.cso")?;
    let window = Window::create()?;
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
        .map_err(|error| format!("dxgi factory: {error}"))?;
    let mut device_out: Option<ID3D12Device> = None;
    unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device_out) }
        .map_err(|error| format!("device: {error}"))?;
    let device = device_out.ok_or_else(|| "D3D12CreateDevice returned no device".to_owned())?;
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

    let compute_root = compute_root_signature(&device)?;
    let (_stream, stream_desc) = stream_pipeline(&compute_root, &compute_shader);
    let state_root = generic_root_signature(&device)?;
    let mut database_guard: Option<DatabaseGuard> = None;
    with_generic_program(
        &device,
        &state_root,
        &vs,
        &ps,
        |_state_object, state_desc| {
            database_guard = Some(setup_database(&stream_desc, state_desc)?);
            Ok(())
        },
    )?;
    let _database_guard = database_guard.expect("state object callback runs");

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
