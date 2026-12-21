use crate::support::{Window, pump_messages, running};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;

fn pattern(len: usize, seed: u32) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9e37_79b9) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 24) as u8
        })
        .collect()
}

fn run() -> Result<(), String> {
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
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 16,
        Height: 16,
        MipLevels: 3,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let initial: Vec<Vec<u8>> = vec![pattern(1024, 151), pattern(256, 152), pattern(64, 153)];
    let initial_data: Vec<D3D11_SUBRESOURCE_DATA> = initial
        .iter()
        .zip([64usize, 32, 16])
        .map(|(data, pitch)| D3D11_SUBRESOURCE_DATA {
            pSysMem: data.as_ptr().cast(),
            SysMemPitch: pitch as u32,
            SysMemSlicePitch: 0,
        })
        .collect();
    let mut texture: Option<ID3D11Texture2D> = None;
    unsafe { device.CreateTexture2D(&desc, Some(initial_data.as_ptr()), Some(&mut texture)) }
        .map_err(|error| format!("texture: {error}"))?;
    let texture = texture.ok_or_else(|| "CreateTexture2D returned no texture".to_owned())?;
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    while running() {
        pump_messages();
        let color = [0.25f32, 0.5, 0.75, 1.0];
        unsafe {
            context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            context.ClearRenderTargetView(&rtv, &color);
        }
        let frame = frames + 1;
        let mip0 = pattern(1024, 200 + frame);
        unsafe {
            context.UpdateSubresource(&texture, 0, None, mip0.as_ptr().cast(), 64, 1024);
        }
        let result = unsafe { swapchain.Present(1, DXGI_PRESENT(0)) };
        if result.is_err() {
            return Err(format!("present: {result:?}"));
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
