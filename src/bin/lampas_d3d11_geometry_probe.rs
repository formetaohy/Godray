#![cfg(target_os = "windows")]

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_PRIMITIVE_TOPOLOGY,
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
};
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
            let class_name = wide("lampas-d3d11-geometry-probe");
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
            let title = wide("lampas d3d11 geometry probe");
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

fn create_buffer(
    device: &ID3D11Device,
    bytes: &[u8],
    bind: D3D11_BIND_FLAG,
    misc: D3D11_RESOURCE_MISC_FLAG,
) -> Result<ID3D11Buffer, String> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes.len() as u32,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: misc.0 as u32,
        StructureByteStride: 0,
    };
    let initial = D3D11_SUBRESOURCE_DATA {
        pSysMem: bytes.as_ptr().cast(),
        SysMemPitch: 0,
        SysMemSlicePitch: 0,
    };
    let mut out: Option<ID3D11Buffer> = None;
    unsafe { device.CreateBuffer(&desc, Some(&initial), Some(&mut out)) }
        .map_err(|error| format!("buffer: {error}"))?;
    out.ok_or_else(|| "buffer creation returned no buffer".to_owned())
}

struct Shaders {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    gs: Option<ID3D11GeometryShader>,
    hs: Option<ID3D11HullShader>,
    ds: Option<ID3D11DomainShader>,
    cs: Option<ID3D11ComputeShader>,
    auto_vs: Option<ID3D11VertexShader>,
    auto_draw_vs: Option<ID3D11VertexShader>,
    auto_ps: Option<ID3D11PixelShader>,
    auto_gs_so: Option<ID3D11GeometryShader>,
    auto_layout: Option<ID3D11InputLayout>,
}

fn create_shaders(device: &ID3D11Device, directory: &Path, mode: &str) -> Result<Shaders, String> {
    let vs_bytes = read_bytes(&directory.join("vs.cso"))?;
    let ps_bytes = read_bytes(&directory.join("ps.cso"))?;
    let mut vs: Option<ID3D11VertexShader> = None;
    unsafe { device.CreateVertexShader(&vs_bytes, None, Some(&mut vs)) }
        .map_err(|error| format!("vertex shader: {error}"))?;
    let mut ps: Option<ID3D11PixelShader> = None;
    unsafe { device.CreatePixelShader(&ps_bytes, None, Some(&mut ps)) }
        .map_err(|error| format!("pixel shader: {error}"))?;
    let cs = if mode == "compute" {
        let bytes = read_bytes(&directory.join("cs.cso"))?;
        let mut shader: Option<ID3D11ComputeShader> = None;
        unsafe { device.CreateComputeShader(&bytes, None, Some(&mut shader)) }
            .map_err(|error| format!("compute shader: {error}"))?;
        Some(shader.ok_or_else(|| "compute shader creation returned no shader".to_owned())?)
    } else {
        None
    };
    let gs = if mode == "geometry" || mode == "tess_geometry" {
        let bytes = read_bytes(&directory.join("gs.cso"))?;
        let mut shader: Option<ID3D11GeometryShader> = None;
        unsafe { device.CreateGeometryShader(&bytes, None, Some(&mut shader)) }
            .map_err(|error| format!("geometry shader: {error}"))?;
        Some(shader.ok_or_else(|| "geometry shader creation returned no shader".to_owned())?)
    } else {
        None
    };
    let (hs, ds) = if mode == "tess" || mode == "tess_geometry" || mode == "command_list_tess" {
        let hs_bytes = read_bytes(&directory.join("hs.cso"))?;
        let ds_bytes = read_bytes(&directory.join("ds.cso"))?;
        let mut hs: Option<ID3D11HullShader> = None;
        unsafe { device.CreateHullShader(&hs_bytes, None, Some(&mut hs)) }
            .map_err(|error| format!("hull shader: {error}"))?;
        let mut ds: Option<ID3D11DomainShader> = None;
        unsafe { device.CreateDomainShader(&ds_bytes, None, Some(&mut ds)) }
            .map_err(|error| format!("domain shader: {error}"))?;
        (
            Some(hs.ok_or_else(|| "hull shader creation returned no shader".to_owned())?),
            Some(ds.ok_or_else(|| "domain shader creation returned no shader".to_owned())?),
        )
    } else {
        (None, None)
    };
    let mut auto_vs = None;
    let mut auto_draw_vs = None;
    let mut auto_ps = None;
    let mut auto_gs_so = None;
    let mut auto_layout = None;
    if mode == "draw_auto" {
        let vs_bytes = read_bytes(&directory.join("auto_vs.cso"))?;
        let draw_vs_bytes = read_bytes(&directory.join("auto_draw_vs.cso"))?;
        let ps_bytes = read_bytes(&directory.join("auto_ps.cso"))?;
        let gs_bytes = read_bytes(&directory.join("auto_gs.cso"))?;
        let position = std::ffi::CString::new("POSITION").unwrap();
        let color = std::ffi::CString::new("COLOR").unwrap();
        let input_elements = [
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: windows::core::PCSTR(position.as_ptr().cast()),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: windows::core::PCSTR(color.as_ptr().cast()),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 16,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
        ];
        let mut layout: Option<ID3D11InputLayout> = None;
        unsafe { device.CreateInputLayout(&input_elements, &draw_vs_bytes, Some(&mut layout)) }
            .map_err(|error| format!("auto input layout: {error}"))?;
        auto_layout = layout;
        let mut shader: Option<ID3D11VertexShader> = None;
        unsafe { device.CreateVertexShader(&vs_bytes, None, Some(&mut shader)) }
            .map_err(|error| format!("auto vertex shader: {error}"))?;
        auto_vs = shader;
        let mut shader: Option<ID3D11VertexShader> = None;
        unsafe { device.CreateVertexShader(&draw_vs_bytes, None, Some(&mut shader)) }
            .map_err(|error| format!("auto draw vertex shader: {error}"))?;
        auto_draw_vs = shader;
        let mut shader: Option<ID3D11PixelShader> = None;
        unsafe { device.CreatePixelShader(&ps_bytes, None, Some(&mut shader)) }
            .map_err(|error| format!("auto pixel shader: {error}"))?;
        auto_ps = shader;
        let position = std::ffi::CString::new("POSITION").unwrap();
        let color = std::ffi::CString::new("COLOR").unwrap();
        let entries = [
            D3D11_SO_DECLARATION_ENTRY {
                Stream: 0,
                SemanticName: windows::core::PCSTR(position.as_ptr().cast()),
                SemanticIndex: 0,
                StartComponent: 0,
                ComponentCount: 4,
                OutputSlot: 0,
            },
            D3D11_SO_DECLARATION_ENTRY {
                Stream: 0,
                SemanticName: windows::core::PCSTR(color.as_ptr().cast()),
                SemanticIndex: 0,
                StartComponent: 0,
                ComponentCount: 4,
                OutputSlot: 0,
            },
        ];
        let strides = [32u32];
        let mut shader: Option<ID3D11GeometryShader> = None;
        unsafe {
            device.CreateGeometryShaderWithStreamOutput(
                &gs_bytes,
                Some(&entries),
                Some(&strides),
                D3D11_SO_NO_RASTERIZED_STREAM,
                None::<&ID3D11ClassLinkage>,
                Some(&mut shader),
            )
        }
        .map_err(|error| format!("auto stream-output shader: {error}"))?;
        auto_gs_so = shader;
    }
    Ok(Shaders {
        vs: vs.ok_or_else(|| "vertex shader creation returned no shader".to_owned())?,
        ps: ps.ok_or_else(|| "pixel shader creation returned no shader".to_owned())?,
        gs,
        hs,
        ds,
        cs,
        auto_vs,
        auto_draw_vs,
        auto_ps,
        auto_gs_so,
        auto_layout,
    })
}

fn run(mode: &str, directory: &Path) -> Result<(), String> {
    let instances = std::env::var("LAMPAS_PROBE_INSTANCES")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(3);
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
    let flags = if std::env::var_os("LAMPAS_PROBE_DEBUG_LAYER").is_some() {
        D3D11_CREATE_DEVICE_DEBUG
    } else {
        D3D11_CREATE_DEVICE_FLAG(0)
    };
    let levels = [D3D_FEATURE_LEVEL_11_0];
    unsafe {
        D3D11CreateDeviceAndSwapChain(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            windows::Win32::Foundation::HMODULE::default(),
            flags,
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
    let shaders = create_shaders(&device, directory, mode)?;
    let index_buffer = if mode == "strip" || mode == "indirect" {
        let indices: Vec<u16> = match mode {
            "strip" => vec![0, 1, 2, 3, 0xffff, 2, 3, 4, 5, 6, 0xffff, 1, 3, 5, 2, 4],
            _ => vec![0, 1, 2, 2, 3, 4, 1, 2, 3, 3, 4, 5, 0, 2, 4, 1, 3, 5],
        };
        let bytes: Vec<u8> = indices
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        Some(create_buffer(
            &device,
            &bytes,
            D3D11_BIND_INDEX_BUFFER,
            D3D11_RESOURCE_MISC_FLAG(0),
        )?)
    } else {
        None
    };
    let indirect_arguments = if mode == "indirect" {
        let words: [u32; 5] = [9, instances, 3, 1, 1];
        let bytes: Vec<u8> = words.iter().flat_map(|value| value.to_le_bytes()).collect();
        Some(create_buffer(
            &device,
            &bytes,
            D3D11_BIND_FLAG(0),
            D3D11_RESOURCE_MISC_DRAWINDIRECT_ARGS,
        )?)
    } else {
        None
    };
    let context_raw = windows::core::Interface::as_raw(&context);
    let viewport = D3D11_VIEWPORT {
        TopLeftX: 0.0,
        TopLeftY: 0.0,
        Width: WIDTH as f32,
        Height: HEIGHT as f32,
        MinDepth: 0.0,
        MaxDepth: 1.0,
    };
    let deferred = if mode == "command_list" || mode == "command_list_tess" {
        let mut context: Option<ID3D11DeviceContext> = None;
        unsafe { device.CreateDeferredContext(0, Some(&mut context)) }
            .map_err(|error| format!("deferred context: {error}"))?;
        Some(context.ok_or_else(|| "deferred context creation returned no context".to_owned())?)
    } else {
        None
    };
    let auto_buffer = if mode == "draw_auto" {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: 1024,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_VERTEX_BUFFER.0 | D3D11_BIND_STREAM_OUTPUT.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut buffer: Option<ID3D11Buffer> = None;
        unsafe { device.CreateBuffer(&desc, None, Some(&mut buffer)) }
            .map_err(|error| format!("auto buffer: {error}"))?;
        Some(buffer.ok_or_else(|| "auto buffer creation returned no buffer".to_owned())?)
    } else {
        None
    };
    while KEEP_RUNNING.load(Ordering::SeqCst) {
        pump_messages();
        unsafe {
            context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            context.RSSetViewports(Some(&[viewport]));
            context.RSSetScissorRects(Some(&[windows::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: WIDTH as i32,
                bottom: HEIGHT as i32,
            }]));
            context.ClearRenderTargetView(&rtv, &[0.0, 0.0, 0.0, 1.0]);
            if let Some(deferred) = &deferred {
                deferred.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
                deferred.RSSetViewports(Some(&[viewport]));
                deferred.VSSetShader(&shaders.vs, None);
                deferred.PSSetShader(&shaders.ps, None);
                deferred.GSSetShader(None, None);
                if mode == "command_list_tess" {
                    deferred.HSSetShader(shaders.hs.as_ref().unwrap(), None);
                    deferred.DSSetShader(shaders.ds.as_ref().unwrap(), None);
                    deferred.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(36));
                    deferred.DrawInstanced(16, instances, 0, 0);
                } else {
                    deferred.HSSetShader(None, None);
                    deferred.DSSetShader(None, None);
                    deferred.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                    deferred.DrawInstanced(6, instances, 2, 1);
                    deferred.DrawInstanced(6, instances, 0, 0);
                }
                let mut list: Option<ID3D11CommandList> = None;
                deferred
                    .FinishCommandList(false, Some(&mut list))
                    .map_err(|error| format!("finish command list: {error}"))?;
                let list =
                    list.ok_or_else(|| "finish command list returned no command list".to_owned())?;
                context.ExecuteCommandList(&list, false);
            } else if let Some(cs) = &shaders.cs {
                context.CSSetShader(cs, None);
                context.Dispatch(2, 1, 1);
            } else if mode == "draw_auto" {
                let auto_vs = shaders.auto_vs.as_ref().unwrap();
                let auto_draw_vs = shaders.auto_draw_vs.as_ref().unwrap();
                let auto_ps = shaders.auto_ps.as_ref().unwrap();
                let auto_gs_so = shaders.auto_gs_so.as_ref().unwrap();
                let buffer = auto_buffer.as_ref().unwrap();
                context.VSSetShader(auto_vs, None);
                context.PSSetShader(auto_ps, None);
                context.GSSetShader(auto_gs_so, None);
                context.HSSetShader(None, None);
                context.DSSetShader(None, None);
                context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                let targets = [Some(buffer.clone())];
                let offsets = [0u32];
                context.SOSetTargets(1, Some(targets.as_ptr()), Some(offsets.as_ptr()));
                context.DrawInstanced(6, 1, 0, 0);
                context.SOSetTargets(0, None, None);
                context.GSSetShader(None, None);
                context.VSSetShader(auto_draw_vs, None);
                context.IASetInputLayout(shaders.auto_layout.as_ref().unwrap());
                let buffers = [Some(buffer.clone())];
                let strides = [32u32];
                let offsets = [0u32];
                context.IASetVertexBuffers(
                    0,
                    1,
                    Some(buffers.as_ptr()),
                    Some(strides.as_ptr()),
                    Some(offsets.as_ptr()),
                );
                context.DrawAuto();
            } else {
                context.VSSetShader(&shaders.vs, None);
                context.PSSetShader(&shaders.ps, None);
                match &shaders.gs {
                    Some(gs) => context.GSSetShader(gs, None),
                    None => context.GSSetShader(None, None),
                }
                match &shaders.hs {
                    Some(hs) => context.HSSetShader(hs, None),
                    None => context.HSSetShader(None, None),
                }
                match &shaders.ds {
                    Some(ds) => context.DSSetShader(ds, None),
                    None => context.DSSetShader(None, None),
                }
                match mode {
                    "vertex" => {
                        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        context.DrawInstanced(6, instances, 2, 1);
                    }
                    "strip" => {
                        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                        context.IASetIndexBuffer(index_buffer.as_ref(), DXGI_FORMAT_R16_UINT, 0);
                        context.DrawIndexedInstanced(15, instances, 1, 1, 0);
                    }
                    "indirect" => {
                        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        context.IASetIndexBuffer(index_buffer.as_ref(), DXGI_FORMAT_R16_UINT, 0);
                        context
                            .DrawIndexedInstancedIndirect(indirect_arguments.as_ref().unwrap(), 0);
                    }
                    "geometry" => {
                        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        context.DrawInstanced(6, instances, 1, 0);
                    }
                    "tess" | "tess_geometry" => {
                        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(36));
                        context.DrawInstanced(16, instances, 0, 0);
                    }
                    "markers" => {
                        let annotation: ID3DUserDefinedAnnotation =
                            windows::core::Interface::cast(&context)
                                .map_err(|error| format!("annotation: {error}"))?;
                        let begin = wide("frame pass");
                        let before = wide("before draw");
                        let after = wide("after draw");
                        let _ = annotation.BeginEvent(windows::core::PCWSTR(begin.as_ptr()));
                        annotation.SetMarker(windows::core::PCWSTR(before.as_ptr()));
                        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        context.DrawInstanced(6, instances, 2, 1);
                        annotation.SetMarker(windows::core::PCWSTR(after.as_ptr()));
                        let _ = annotation.EndEvent();
                    }
                    other => return Err(format!("unknown probe mode {other}")),
                }
            }
            let _ = context_raw;
            let _ = rtv;
            let result = swapchain.Present(1, DXGI_PRESENT(0));
            if result.is_err() {
                return Err(format!("present: {result:?}"));
            }
        }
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
