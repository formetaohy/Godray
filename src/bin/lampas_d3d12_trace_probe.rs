#![cfg(target_os = "windows")]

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
            let class_name = wide("lampas-d3d12-trace-probe");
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
            let title = wide("lampas d3d12 trace probe");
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

fn create_buffer(device: &ID3D12Device, size: u64, name: &str) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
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
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
    };
    let mut buffer: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut buffer,
        )
    }
    .map_err(|error| format!("{name} buffer: {error}"))?;
    let buffer = buffer.ok_or_else(|| format!("{name} buffer missing"))?;
    set_name(&buffer, name);
    Ok(buffer)
}

fn create_root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature, String> {
    let parameters = [D3D12_ROOT_PARAMETER {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR {
                ShaderRegister: 0,
                RegisterSpace: 0,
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

fn create_pipeline(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    bytecode: &[u8],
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
    unsafe { device.CreateComputePipelineState(&desc) }
        .map_err(|error| format!("compute pipeline: {error}"))
}

fn load_shader() -> Result<Vec<u8>, String> {
    let directory = std::env::var_os("LAMPAS_PROBE_SHADER_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| "LAMPAS_PROBE_SHADER_DIR is not set".to_owned())?;
    let path = directory.join("workgroup_trace_cs60.dxil");
    std::fs::read(&path).map_err(|error| format!("reading {}: {error}", path.display()))
}

fn run() -> Result<(), String> {
    let bytecode = load_shader()?;
    let window = Window::create()?;
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
        .map_err(|error| format!("dxgi factory: {error}"))?;
    let mut device_out: Option<ID3D12Device> = None;
    unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device_out) }
        .map_err(|error| format!("device: {error}"))?;
    let device = device_out.ok_or_else(|| "D3D12CreateDevice returned no device".to_owned())?;
    let mut shader_model = D3D12_FEATURE_DATA_SHADER_MODEL {
        HighestShaderModel: D3D_SHADER_MODEL_6_0,
    };
    unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_SHADER_MODEL,
            (&mut shader_model as *mut D3D12_FEATURE_DATA_SHADER_MODEL).cast(),
            std::mem::size_of::<D3D12_FEATURE_DATA_SHADER_MODEL>() as u32,
        )
    }
    .map_err(|error| format!("shader model query: {error}"))?;
    if shader_model.HighestShaderModel.0 < D3D_SHADER_MODEL_6_0.0 {
        return Err(format!(
            "trace unsupported: device shader model {:#x}",
            shader_model.HighestShaderModel.0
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
    let root = create_root_signature(&device)?;
    let pipeline = create_pipeline(&device, &root, &bytecode)?;
    let output = create_buffer(&device, 16, "trace-output")?;
    let output_address = unsafe { output.GetGPUVirtualAddress() };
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
            unsafe {
                allocator
                    .Reset()
                    .map_err(|error| format!("allocator reset: {error}"))?;
                list.Reset(allocator, Some(&pipeline))
                    .map_err(|error| format!("list reset: {error}"))?;
                list.SetComputeRootSignature(&root);
                list.SetComputeRootUnorderedAccessView(0, output_address);
                list.Dispatch(2, 1, 1);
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
