#![cfg(target_os = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, IDC_ARROW,
    LoadCursorW, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, RegisterClassW, SW_HIDE,
    SW_SHOWMINNOACTIVE, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WNDCLASSW,
    WS_OVERLAPPEDWINDOW,
};

static KEEP_RUNNING: AtomicBool = AtomicBool::new(true);

const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;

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
            let class_name = wide("lampas-d3d11-access-probe");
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
            let title = wide("lampas d3d11 access probe");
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

fn load_shader() -> Result<Vec<u8>, String> {
    let directory = std::env::var_os("LAMPAS_PROBE_SHADER_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| "LAMPAS_PROBE_SHADER_DIR is not set".to_owned())?;
    let path = directory.join("d3d11_access_probe.dxbc");
    std::fs::read(&path).map_err(|error| format!("reading {}: {error}", path.display()))
}

fn create_constant_buffer(device: &ID3D11Device, bytes: &[u8]) -> Result<ID3D11Buffer, String> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes.len() as u32,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let initial = D3D11_SUBRESOURCE_DATA {
        pSysMem: bytes.as_ptr().cast(),
        SysMemPitch: 0,
        SysMemSlicePitch: 0,
    };
    let mut buffer: Option<ID3D11Buffer> = None;
    unsafe { device.CreateBuffer(&desc, Some(&initial as *const _), Some(&mut buffer)) }
        .map_err(|error| format!("constant buffer: {error}"))?;
    buffer.ok_or_else(|| "CreateBuffer returned no constant buffer".to_owned())
}

fn create_texture(
    device: &ID3D11Device,
    pixels: Option<&[u8]>,
    bind_flags: u32,
) -> Result<ID3D11Texture2D, String> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 2,
        Height: 2,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind_flags,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let initial = pixels.map(|pixels| D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr().cast(),
        SysMemPitch: 8,
        SysMemSlicePitch: 0,
    });
    let mut texture: Option<ID3D11Texture2D> = None;
    unsafe {
        device.CreateTexture2D(
            &desc,
            initial.as_ref().map(|data| data as *const _),
            Some(&mut texture),
        )
    }
    .map_err(|error| format!("texture: {error}"))?;
    texture.ok_or_else(|| "CreateTexture2D returned no texture".to_owned())
}

fn create_srv(
    device: &ID3D11Device,
    texture: &ID3D11Texture2D,
) -> Result<ID3D11ShaderResourceView, String> {
    let mut view: Option<ID3D11ShaderResourceView> = None;
    unsafe { device.CreateShaderResourceView(texture, None, Some(&mut view)) }
        .map_err(|error| format!("shader resource view: {error}"))?;
    view.ok_or_else(|| "CreateShaderResourceView returned no view".to_owned())
}

fn create_output_views(
    device: &ID3D11Device,
    target: &ID3D11Texture2D,
) -> Result<
    (
        ID3D11UnorderedAccessView,
        ID3D11Buffer,
        ID3D11UnorderedAccessView,
    ),
    String,
> {
    let mut target_desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        ViewDimension: D3D11_UAV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };
    target_desc.Anonymous.Texture2D.MipSlice = 0;
    let mut target_view: Option<ID3D11UnorderedAccessView> = None;
    unsafe { device.CreateUnorderedAccessView(target, Some(&target_desc), Some(&mut target_view)) }
        .map_err(|error| format!("target uav: {error}"))?;
    let target_view = target_view
        .ok_or_else(|| "CreateUnorderedAccessView returned no target view".to_owned())?;
    let buffer_desc = D3D11_BUFFER_DESC {
        ByteWidth: 16,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_UNORDERED_ACCESS.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
        StructureByteStride: 4,
    };
    let mut buffer: Option<ID3D11Buffer> = None;
    unsafe { device.CreateBuffer(&buffer_desc, None, Some(&mut buffer)) }
        .map_err(|error| format!("output buffer: {error}"))?;
    let buffer = buffer.ok_or_else(|| "CreateBuffer returned no output buffer".to_owned())?;
    let mut output_desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
        Format: DXGI_FORMAT_UNKNOWN,
        ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
        ..Default::default()
    };
    output_desc.Anonymous.Buffer.FirstElement = 0;
    output_desc.Anonymous.Buffer.NumElements = 4;
    output_desc.Anonymous.Buffer.Flags = 0;
    let mut output_view: Option<ID3D11UnorderedAccessView> = None;
    unsafe {
        device.CreateUnorderedAccessView(&buffer, Some(&output_desc), Some(&mut output_view))
    }
    .map_err(|error| format!("output uav: {error}"))?;
    let output_view = output_view
        .ok_or_else(|| "CreateUnorderedAccessView returned no output view".to_owned())?;
    Ok((target_view, buffer, output_view))
}

fn run() -> Result<(), String> {
    let bytecode = load_shader()?;
    let window = Window::create()?;
    let swap_desc = DXGI_SWAP_CHAIN_DESC {
        BufferDesc: DXGI_MODE_DESC {
            Width: WIDTH,
            Height: HEIGHT,
            RefreshRate: DXGI_RATIONAL {
                Numerator: 60,
                Denominator: 1,
            },
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            ScanlineOrdering: DXGI_MODE_SCANLINE_ORDER_UNSPECIFIED,
            Scaling: DXGI_MODE_SCALING_UNSPECIFIED,
        },
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        OutputWindow: window.handle,
        Windowed: windows::core::BOOL(1),
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        Flags: 0,
    };
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    let mut swapchain: Option<IDXGISwapChain> = None;
    let levels = [D3D_FEATURE_LEVEL_11_0];
    unsafe {
        D3D11CreateDeviceAndSwapChain(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            windows::Win32::Foundation::HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&swap_desc),
            Some(&mut swapchain),
            Some(&mut device),
            None,
            Some(&mut context),
        )
    }
    .map_err(|error| format!("device: {error}"))?;
    let device =
        device.ok_or_else(|| "D3D11CreateDeviceAndSwapChain returned no device".to_owned())?;
    let context = context.ok_or_else(|| "D3D11CreateDevice returned no context".to_owned())?;
    let swapchain =
        swapchain.ok_or_else(|| "D3D11CreateDevice returned no swapchain".to_owned())?;
    let back: ID3D11Texture2D =
        unsafe { swapchain.GetBuffer(0) }.map_err(|error| format!("back buffer: {error}"))?;
    let mut rtv: Option<ID3D11RenderTargetView> = None;
    unsafe { device.CreateRenderTargetView(&back, None, Some(&mut rtv)) }
        .map_err(|error| format!("render target view: {error}"))?;
    let rtv = rtv.ok_or_else(|| "render target view creation returned no view".to_owned())?;
    let mut shader: Option<ID3D11ComputeShader> = None;
    unsafe { device.CreateComputeShader(&bytecode, None, Some(&mut shader)) }
        .map_err(|error| format!("compute shader: {error}"))?;
    let shader = shader.ok_or_else(|| "CreateComputeShader returned no shader".to_owned())?;
    let input0 = create_texture(
        &device,
        Some(&[
            25, 51, 102, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255,
        ]),
        D3D11_BIND_SHADER_RESOURCE.0 as u32,
    )?;
    let input1 = create_texture(
        &device,
        Some(&[
            10, 20, 30, 255, 255, 255, 0, 255, 255, 255, 0, 255, 255, 255, 0, 255,
        ]),
        D3D11_BIND_SHADER_RESOURCE.0 as u32,
    )?;
    let target0 = create_texture(
        &device,
        None,
        (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
    )?;
    let srv0 = create_srv(&device, &input0)?;
    let srv1 = create_srv(&device, &input1)?;
    let (uav_target, output, uav_output) = create_output_views(&device, &target0)?;
    let params_data: Vec<u8> = [1.0f32, 0.0, 0.0, 0.0]
        .into_iter()
        .chain([0.0f32; 12])
        .flat_map(f32::to_le_bytes)
        .collect();
    let control0: Vec<u8> = [0u32, 0, 0, 0]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let control1: Vec<u8> = [1u32, 0, 0, 0]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let extra_data: Vec<u8> = [0.25f32, 0.5, 0.75, 1.0]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    let params = create_constant_buffer(&device, &params_data)?;
    let control0 = create_constant_buffer(&device, &control0)?;
    let control1 = create_constant_buffer(&device, &control1)?;
    let extra = create_constant_buffer(&device, &extra_data)?;
    let limit = std::env::var("LAMPAS_PROBE_FRAMES")
        .ok()
        .and_then(|value| value.parse::<u32>().ok());
    let mut frames = 0u32;
    while KEEP_RUNNING.load(Ordering::SeqCst) {
        pump_messages();
        let color = [0.25f32, 0.5, 0.75, 1.0];
        unsafe {
            context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            context.ClearRenderTargetView(&rtv, &color);
            context.CSSetShader(Some(&shader), None);
            context.CSSetConstantBuffers(
                0,
                Some(&[
                    Some(params.clone()),
                    Some(control0.clone()),
                    Some(extra.clone()),
                ]),
            );
            context.CSSetShaderResources(0, Some(&[Some(srv0.clone()), Some(srv1.clone())]));
            let uavs = [Some(uav_target.clone()), Some(uav_output.clone())];
            context.CSSetUnorderedAccessViews(0, 2, Some(uavs.as_ptr()), None);
            context.Dispatch(1, 1, 1);
            context.CSSetConstantBuffers(1, Some(&[Some(control1.clone())]));
            context.Dispatch(1, 1, 1);
        }
        let result = unsafe { swapchain.Present(1, DXGI_PRESENT(0)) };
        if result.is_err() {
            return Err(format!("present: {result:?}"));
        }
        if std::env::var_os("LAMPAS_PROBE_VIEW_EACH_FRAME").is_some() {
            let back: ID3D11Texture2D = unsafe { swapchain.GetBuffer(0) }
                .map_err(|error| format!("back buffer: {error}"))?;
            let mut view: Option<ID3D11RenderTargetView> = None;
            unsafe { device.CreateRenderTargetView(&back, None, Some(&mut view)) }
                .map_err(|error| format!("post view: {error}"))?;
            drop(view);
            drop(back);
        }
        frames += 1;
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    drop(output);
    Ok(())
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
