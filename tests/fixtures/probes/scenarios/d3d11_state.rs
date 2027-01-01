use crate::shader;
use crate::support::{Window, pump_messages, running};
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;

fn constant_buffer(device: &ID3D11Device, draw: &Draw) -> Result<ID3D11Buffer, String> {
    let params: [u32; 8] = [
        draw.color[0].to_bits(),
        draw.color[1].to_bits(),
        draw.color[2].to_bits(),
        draw.color[3].to_bits(),
        draw.z.to_bits(),
        u32::from(draw.reversed),
        0,
        0,
    ];
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: std::mem::size_of_val(&params) as u32,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let initial = D3D11_SUBRESOURCE_DATA {
        pSysMem: params.as_ptr().cast(),
        SysMemPitch: 0,
        SysMemSlicePitch: 0,
    };
    let mut buffer: Option<ID3D11Buffer> = None;
    unsafe { device.CreateBuffer(&desc, Some(&initial), Some(&mut buffer)) }
        .map_err(|error| format!("constant buffer: {error}"))?;
    buffer.ok_or_else(|| "CreateBuffer returned no buffer".to_owned())
}

fn rasterizer_state(
    device: &ID3D11Device,
    cull: D3D11_CULL_MODE,
) -> Result<ID3D11RasterizerState, String> {
    let desc = D3D11_RASTERIZER_DESC {
        FillMode: D3D11_FILL_SOLID,
        CullMode: cull,
        FrontCounterClockwise: windows::core::BOOL(0),
        DepthBias: 0,
        DepthBiasClamp: 0.0,
        SlopeScaledDepthBias: 0.0,
        DepthClipEnable: windows::core::BOOL(1),
        ScissorEnable: windows::core::BOOL(1),
        MultisampleEnable: windows::core::BOOL(0),
        AntialiasedLineEnable: windows::core::BOOL(0),
    };
    let mut state: Option<ID3D11RasterizerState> = None;
    unsafe { device.CreateRasterizerState(&desc, Some(&mut state)) }
        .map_err(|error| format!("rasterizer state: {error}"))?;
    state.ok_or_else(|| "CreateRasterizerState returned no state".to_owned())
}

fn blend_state(device: &ID3D11Device) -> Result<ID3D11BlendState, String> {
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0].BlendEnable = windows::core::BOOL(1);
    desc.RenderTarget[0].SrcBlend = D3D11_BLEND_SRC_ALPHA;
    desc.RenderTarget[0].DestBlend = D3D11_BLEND_INV_SRC_ALPHA;
    desc.RenderTarget[0].BlendOp = D3D11_BLEND_OP_ADD;
    desc.RenderTarget[0].SrcBlendAlpha = D3D11_BLEND_ONE;
    desc.RenderTarget[0].DestBlendAlpha = D3D11_BLEND_INV_SRC_ALPHA;
    desc.RenderTarget[0].BlendOpAlpha = D3D11_BLEND_OP_ADD;
    desc.RenderTarget[0].RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8;
    let mut state: Option<ID3D11BlendState> = None;
    unsafe { device.CreateBlendState(&desc, Some(&mut state)) }
        .map_err(|error| format!("blend state: {error}"))?;
    state.ok_or_else(|| "CreateBlendState returned no state".to_owned())
}

fn depth_stencil_state_with(
    device: &ID3D11Device,
    func: D3D11_COMPARISON_FUNC,
) -> Result<ID3D11DepthStencilState, String> {
    let stencil_op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_KEEP,
        StencilFunc: D3D11_COMPARISON_ALWAYS,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: windows::core::BOOL(1),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL,
        DepthFunc: func,
        StencilEnable: windows::core::BOOL(0),
        StencilReadMask: 0xff,
        StencilWriteMask: 0xff,
        FrontFace: stencil_op,
        BackFace: stencil_op,
    };
    let mut state: Option<ID3D11DepthStencilState> = None;
    unsafe { device.CreateDepthStencilState(&desc, Some(&mut state)) }
        .map_err(|error| format!("depth stencil state: {error}"))?;
    state.ok_or_else(|| "CreateDepthStencilState returned no state".to_owned())
}

fn depth_stencil_state(device: &ID3D11Device) -> Result<ID3D11DepthStencilState, String> {
    depth_stencil_state_with(device, D3D11_COMPARISON_LESS)
}

struct Draw {
    instance: u32,
    x: u32,
    y: u32,
    cull: D3D11_CULL_MODE,
    color: [f32; 4],
    z: f32,
    reversed: bool,
}

fn run() -> Result<(), String> {
    let scenario = std::env::var("GODRAY_PROBE_SCENARIO").unwrap_or_default();
    let vs_bytes = shader::bytecode("d3d11_state_vs")?;
    let ps_bytes = if scenario == "msaa-mrt" {
        shader::bytecode("d3d11_state_mrt_ps")?
    } else {
        shader::bytecode("d3d11_state_ps")?
    };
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
        OutputWindow: window.windows_handle(),
        Windowed: windows::core::BOOL(1),
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        Flags: 0,
    };
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    let mut swapchain: Option<IDXGISwapChain> = None;
    let flags = if std::env::var_os("GODRAY_PROBE_DEBUG_LAYER").is_some() {
        D3D11_CREATE_DEVICE_DEBUG
    } else {
        D3D11_CREATE_DEVICE_FLAG(0)
    };
    let levels = [D3D_FEATURE_LEVEL_11_0];
    unsafe {
        D3D11CreateDeviceAndSwapChain(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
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
    let context =
        context.ok_or_else(|| "D3D11CreateDeviceAndSwapChain returned no context".to_owned())?;
    let swapchain = swapchain
        .ok_or_else(|| "D3D11CreateDeviceAndSwapChain returned no swapchain".to_owned())?;
    let back: ID3D11Texture2D =
        unsafe { swapchain.GetBuffer(0) }.map_err(|error| format!("back buffer: {error}"))?;
    let mut rtv: Option<ID3D11RenderTargetView> = None;
    unsafe { device.CreateRenderTargetView(&back, None, Some(&mut rtv)) }
        .map_err(|error| format!("render target view: {error}"))?;
    let rtv = rtv.ok_or_else(|| "CreateRenderTargetView returned no view".to_owned())?;
    let depth_desc = D3D11_TEXTURE2D_DESC {
        Width: WIDTH,
        Height: HEIGHT,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_DEPTH_STENCIL.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut depth: Option<ID3D11Texture2D> = None;
    unsafe { device.CreateTexture2D(&depth_desc, None, Some(&mut depth)) }
        .map_err(|error| format!("depth texture: {error}"))?;
    let depth = depth.ok_or_else(|| "CreateTexture2D returned no depth texture".to_owned())?;
    let mut dsv: Option<ID3D11DepthStencilView> = None;
    unsafe { device.CreateDepthStencilView(&depth, None, Some(&mut dsv)) }
        .map_err(|error| format!("depth stencil view: {error}"))?;
    let dsv = dsv.ok_or_else(|| "CreateDepthStencilView returned no view".to_owned())?;
    let mut vs: Option<ID3D11VertexShader> = None;
    unsafe { device.CreateVertexShader(&vs_bytes, None, Some(&mut vs)) }
        .map_err(|error| format!("vertex shader: {error}"))?;
    let vs = vs.ok_or_else(|| "CreateVertexShader returned no shader".to_owned())?;
    let mut ps: Option<ID3D11PixelShader> = None;
    unsafe { device.CreatePixelShader(&ps_bytes, None, Some(&mut ps)) }
        .map_err(|error| format!("pixel shader: {error}"))?;
    let ps = ps.ok_or_else(|| "CreatePixelShader returned no shader".to_owned())?;
    if scenario == "msaa-mrt" {
        return run_msaa_mrt(&device, &context, &swapchain, &back, &vs, &ps);
    }
    if scenario == "msaa-depth" {
        return run_msaa_depth(&device, &context, &swapchain, &back, &vs, &ps);
    }
    let blend = blend_state(&device)?;
    let depth_state = depth_stencil_state(&device)?;
    let cull_none = rasterizer_state(&device, D3D11_CULL_NONE)?;
    let cull_back = rasterizer_state(&device, D3D11_CULL_BACK)?;
    let draws = [
        Draw {
            instance: 0,
            x: 0,
            y: 0,
            cull: D3D11_CULL_NONE,
            color: [0.2, 0.3, 0.9, 1.0],
            z: 0.25,
            reversed: false,
        },
        Draw {
            instance: 1,
            x: 0,
            y: 0,
            cull: D3D11_CULL_NONE,
            color: [0.2, 0.9, 0.3, 1.0],
            z: 0.75,
            reversed: false,
        },
        Draw {
            instance: 3,
            x: 32,
            y: 0,
            cull: D3D11_CULL_BACK,
            color: [0.9, 0.2, 0.2, 1.0],
            z: 0.4,
            reversed: true,
        },
        Draw {
            instance: 2,
            x: 32,
            y: 0,
            cull: D3D11_CULL_BACK,
            color: [0.2, 0.9, 0.3, 1.0],
            z: 0.3,
            reversed: false,
        },
        Draw {
            instance: 4,
            x: 0,
            y: 32,
            cull: D3D11_CULL_NONE,
            color: [0.5, 0.25, 0.75, 0.5],
            z: 0.5,
            reversed: false,
        },
        Draw {
            instance: 5,
            x: 32,
            y: 32,
            cull: D3D11_CULL_NONE,
            color: [0.8, 0.6, 0.4, 1.0],
            z: 0.5,
            reversed: false,
        },
    ];
    let buffers = draws
        .iter()
        .map(|draw| constant_buffer(&device, draw))
        .collect::<Result<Vec<_>, _>>()?;
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    while running() {
        pump_messages();
        unsafe {
            context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), Some(&dsv));
            context.ClearRenderTargetView(&rtv, &[0.1, 0.2, 0.3, 1.0]);
            context.ClearDepthStencilView(
                &dsv,
                (D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL).0,
                1.0,
                0,
            );
            let viewport = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: WIDTH as f32,
                Height: HEIGHT as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            context.RSSetViewports(Some(&[viewport]));
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.IASetInputLayout(None);
            context.VSSetShader(&vs, None);
            context.PSSetShader(&ps, None);
            context.OMSetBlendState(&blend, Some(&[0.0, 0.0, 0.0, 0.0]), 0xffffffff);
            context.OMSetDepthStencilState(&depth_state, 0);
        }
        for (draw, buffer) in draws.iter().zip(buffers.iter()) {
            let viewport = D3D11_VIEWPORT {
                TopLeftX: draw.x as f32,
                TopLeftY: draw.y as f32,
                Width: (WIDTH / 2) as f32,
                Height: (HEIGHT / 2) as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            let scissor = RECT {
                left: draw.x as i32,
                top: draw.y as i32,
                right: (draw.x + WIDTH / 2) as i32,
                bottom: (draw.y + HEIGHT / 2) as i32,
            };
            let rasterizer = if draw.cull == D3D11_CULL_BACK {
                &cull_back
            } else {
                &cull_none
            };
            unsafe {
                context.RSSetViewports(Some(&[viewport]));
                context.RSSetScissorRects(Some(&[scissor]));
                context.RSSetState(rasterizer);
                context.VSSetConstantBuffers(0, Some(&[Some(buffer.clone())]));
                context.DrawInstanced(3, 1, 0, draw.instance);
            }
        }
        let bulk_draws = match std::env::var("GODRAY_PROBE_BULK_DRAWS") {
            Ok(value) => value
                .parse::<u32>()
                .map_err(|_| format!("bulk draw count {value:?} is not a number"))?,
            Err(_) => 0,
        };
        for _ in 0..bulk_draws {
            unsafe {
                context.DrawInstanced(3, 1, 0, 0);
            }
        }
        let present = unsafe { swapchain.Present(1, DXGI_PRESENT(0)) };
        if present.is_err() {
            return Err(format!("present: {present:?}"));
        }
        frames += 1;
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    Ok(())
}

fn run_msaa_mrt(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    swapchain: &IDXGISwapChain,
    back: &ID3D11Texture2D,
    vs: &ID3D11VertexShader,
    ps: &ID3D11PixelShader,
) -> Result<(), String> {
    let color_desc = D3D11_TEXTURE2D_DESC {
        Width: WIDTH,
        Height: HEIGHT,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 4,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let texture = |desc: &D3D11_TEXTURE2D_DESC| -> Result<ID3D11Texture2D, String> {
        let mut texture: Option<ID3D11Texture2D> = None;
        unsafe { device.CreateTexture2D(desc, None, Some(&mut texture)) }
            .map_err(|error| format!("msaa texture: {error}"))?;
        texture.ok_or_else(|| "CreateTexture2D returned no msaa texture".to_owned())
    };
    let color0 = texture(&color_desc)?;
    let color1 = texture(&color_desc)?;
    let view = |texture: &ID3D11Texture2D| -> Result<ID3D11RenderTargetView, String> {
        let mut view: Option<ID3D11RenderTargetView> = None;
        unsafe { device.CreateRenderTargetView(texture, None, Some(&mut view)) }
            .map_err(|error| format!("msaa render target view: {error}"))?;
        view.ok_or_else(|| "CreateRenderTargetView returned no msaa view".to_owned())
    };
    let rtv0 = view(&color0)?;
    let rtv1 = view(&color1)?;
    let resolve_desc = D3D11_TEXTURE2D_DESC {
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        ..color_desc
    };
    let resolve1 = texture(&resolve_desc)?;
    let depth_desc = D3D11_TEXTURE2D_DESC {
        Width: WIDTH,
        Height: HEIGHT,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 4,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_DEPTH_STENCIL.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let depth = texture(&depth_desc)?;
    let mut dsv: Option<ID3D11DepthStencilView> = None;
    unsafe { device.CreateDepthStencilView(&depth, None, Some(&mut dsv)) }
        .map_err(|error| format!("msaa depth stencil view: {error}"))?;
    let dsv = dsv.ok_or_else(|| "CreateDepthStencilView returned no msaa view".to_owned())?;
    let mut blend_desc = D3D11_BLEND_DESC {
        IndependentBlendEnable: windows::core::BOOL(1),
        ..Default::default()
    };
    for target in &mut blend_desc.RenderTarget[..2] {
        target.BlendEnable = windows::core::BOOL(1);
        target.SrcBlend = D3D11_BLEND_SRC_ALPHA;
        target.DestBlend = D3D11_BLEND_INV_SRC_ALPHA;
        target.BlendOp = D3D11_BLEND_OP_ADD;
        target.SrcBlendAlpha = D3D11_BLEND_ONE;
        target.DestBlendAlpha = D3D11_BLEND_INV_SRC_ALPHA;
        target.BlendOpAlpha = D3D11_BLEND_OP_ADD;
        target.RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8;
    }
    let mut blend: Option<ID3D11BlendState> = None;
    unsafe { device.CreateBlendState(&blend_desc, Some(&mut blend)) }
        .map_err(|error| format!("msaa blend state: {error}"))?;
    let blend = blend.ok_or_else(|| "CreateBlendState returned no msaa state".to_owned())?;
    let depth_state = depth_stencil_state(device)?;
    let cull_none = rasterizer_state(device, D3D11_CULL_NONE)?;
    let draw = Draw {
        instance: 0,
        x: 0,
        y: 0,
        cull: D3D11_CULL_NONE,
        color: [0.5, 0.25, 0.75, 0.5],
        z: 0.5,
        reversed: false,
    };
    let buffer = constant_buffer(device, &draw)?;
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    while running() {
        pump_messages();
        unsafe {
            let targets = [Some(rtv0.clone()), Some(rtv1.clone())];
            context.OMSetRenderTargets(Some(&targets), Some(&dsv));
            let clear = [0.1, 0.2, 0.3, 1.0];
            context.ClearRenderTargetView(&rtv0, &clear);
            context.ClearRenderTargetView(&rtv1, &clear);
            context.ClearDepthStencilView(
                &dsv,
                (D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL).0,
                1.0,
                0,
            );
            let viewport = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: WIDTH as f32,
                Height: HEIGHT as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            let scissor = RECT {
                left: 0,
                top: 0,
                right: WIDTH as i32,
                bottom: HEIGHT as i32,
            };
            context.RSSetViewports(Some(&[viewport]));
            context.RSSetScissorRects(Some(&[scissor]));
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.IASetInputLayout(None);
            context.VSSetShader(vs, None);
            context.PSSetShader(ps, None);
            context.OMSetBlendState(&blend, Some(&[0.0; 4]), 0xffffffff);
            context.OMSetDepthStencilState(&depth_state, 0);
            context.RSSetState(&cull_none);
            context.VSSetConstantBuffers(0, Some(&[Some(buffer.clone())]));
            context.DrawInstanced(3, 1, 0, 0);
            context.ResolveSubresource(back, 0, &color0, 0, DXGI_FORMAT_R8G8B8A8_UNORM);
            context.ResolveSubresource(&resolve1, 0, &color1, 0, DXGI_FORMAT_R8G8B8A8_UNORM);
            let source = D3D11_BOX {
                left: WIDTH / 2,
                top: 0,
                front: 0,
                right: WIDTH,
                bottom: HEIGHT,
                back: 1,
            };
            context.CopySubresourceRegion(back, 0, WIDTH / 2, 0, 0, &resolve1, 0, Some(&source));
            let present = swapchain.Present(1, DXGI_PRESENT(0));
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
}

fn run_msaa_depth(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    swapchain: &IDXGISwapChain,
    back: &ID3D11Texture2D,
    vs: &ID3D11VertexShader,
    ps: &ID3D11PixelShader,
) -> Result<(), String> {
    let color_desc = D3D11_TEXTURE2D_DESC {
        Width: WIDTH,
        Height: HEIGHT,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 4,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let depth_desc = D3D11_TEXTURE2D_DESC {
        Width: WIDTH,
        Height: HEIGHT,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 4,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_DEPTH_STENCIL.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut color: Option<ID3D11Texture2D> = None;
    unsafe { device.CreateTexture2D(&color_desc, None, Some(&mut color)) }
        .map_err(|error| format!("msaa color: {error}"))?;
    let color = color.ok_or_else(|| "CreateTexture2D returned no color".to_owned())?;
    let mut depth: Option<ID3D11Texture2D> = None;
    unsafe { device.CreateTexture2D(&depth_desc, None, Some(&mut depth)) }
        .map_err(|error| format!("msaa depth: {error}"))?;
    let depth = depth.ok_or_else(|| "CreateTexture2D returned no depth".to_owned())?;
    let mut rtv: Option<ID3D11RenderTargetView> = None;
    unsafe { device.CreateRenderTargetView(&color, None, Some(&mut rtv)) }
        .map_err(|error| format!("msaa color view: {error}"))?;
    let rtv = rtv.ok_or_else(|| "CreateRenderTargetView returned no view".to_owned())?;
    let mut dsv: Option<ID3D11DepthStencilView> = None;
    unsafe { device.CreateDepthStencilView(&depth, None, Some(&mut dsv)) }
        .map_err(|error| format!("msaa depth view: {error}"))?;
    let dsv = dsv.ok_or_else(|| "CreateDepthStencilView returned no view".to_owned())?;
    let blend = blend_state(device)?;
    let depth_state = depth_stencil_state_with(device, D3D11_COMPARISON_LESS_EQUAL)?;
    let cull_none = rasterizer_state(device, D3D11_CULL_NONE)?;
    let draws = [
        Draw {
            instance: 0,
            x: 0,
            y: 0,
            cull: D3D11_CULL_NONE,
            color: [1.0, 0.0, 0.0, 1.0],
            z: 0.5,
            reversed: false,
        },
        Draw {
            instance: 0,
            x: 0,
            y: 0,
            cull: D3D11_CULL_NONE,
            color: [0.0, 1.0, 0.0, 1.0],
            z: 0.5,
            reversed: false,
        },
    ];
    let buffers = draws
        .iter()
        .map(|draw| constant_buffer(device, draw))
        .collect::<Result<Vec<_>, _>>()?;
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    while running() {
        pump_messages();
        unsafe {
            context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), Some(&dsv));
            context.ClearRenderTargetView(&rtv, &[0.1, 0.2, 0.3, 1.0]);
            if frames == 0 {
                context.ClearDepthStencilView(&dsv, D3D11_CLEAR_DEPTH.0, 1.0, 0);
            }
            let viewport = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: WIDTH as f32,
                Height: HEIGHT as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            let scissor = RECT {
                left: 0,
                top: 0,
                right: WIDTH as i32,
                bottom: HEIGHT as i32,
            };
            context.RSSetViewports(Some(&[viewport]));
            context.RSSetScissorRects(Some(&[scissor]));
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.IASetInputLayout(None);
            context.VSSetShader(vs, None);
            context.PSSetShader(ps, None);
            context.OMSetBlendState(&blend, Some(&[0.0; 4]), 0xffffffff);
            context.OMSetDepthStencilState(&depth_state, 0);
            context.RSSetState(&cull_none);
            let buffer = &buffers[usize::from(frames > 0)];
            context.VSSetConstantBuffers(0, Some(&[Some(buffer.clone())]));
            context.DrawInstanced(3, 1, 0, 0);
            context.ResolveSubresource(back, 0, &color, 0, DXGI_FORMAT_R8G8B8A8_UNORM);
            let present = swapchain.Present(1, DXGI_PRESENT(0));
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
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
