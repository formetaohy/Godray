use crate::support::{Window, pump_messages, running};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
const BUFFER_BYTES: usize = 1024;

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
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: BUFFER_BYTES as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let initial = pattern(BUFFER_BYTES, 1);
    let initial_data = D3D11_SUBRESOURCE_DATA {
        pSysMem: initial.as_ptr().cast(),
        SysMemPitch: 0,
        SysMemSlicePitch: 0,
    };
    let mut buffer: Option<ID3D11Buffer> = None;
    unsafe { device.CreateBuffer(&desc, Some(&initial_data), Some(&mut buffer)) }
        .map_err(|error| format!("buffer: {error}"))?;
    let buffer = buffer.ok_or_else(|| "CreateBuffer returned no buffer".to_owned())?;
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context.Map(
            &buffer,
            0,
            D3D11_MAP_WRITE_NO_OVERWRITE,
            0,
            Some(&mut mapped),
        )
    }
    .map_err(|error| format!("map: {error}"))?;
    if mapped.pData.is_null() {
        return Err("mapped pointer is null".to_owned());
    }
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    let result = (|| -> Result<(), String> {
        while running() {
            pump_messages();
            let frame = frames + 1;
            let data = pattern(BUFFER_BYTES, 100 + frame);
            unsafe {
                std::ptr::copy_nonoverlapping(
                    data.as_ptr(),
                    mapped.pData.cast::<u8>(),
                    BUFFER_BYTES,
                );
            }
            let color = [0.25f32, 0.5, 0.75, 1.0];
            unsafe {
                context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
                context.ClearRenderTargetView(&rtv, &color);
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
    })();
    unsafe { context.Unmap(&buffer, 0) };
    result
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
