#![cfg(target_os = "windows")]

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateEventW;
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, IDC_ARROW,
    LoadCursorW, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, RegisterClassW, SW_HIDE,
    SW_SHOWMINNOACTIVE, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WNDCLASSW,
    WS_OVERLAPPEDWINDOW,
};
use windows::core::{BOOL, Interface, PCWSTR};

static KEEP_RUNNING: AtomicBool = AtomicBool::new(true);

const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
const TILE_BYTES: u32 = 65536;
const POOL_BUFFER_TILES: u32 = 8;
const TILED_BUFFER_TILES: u32 = 4;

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
            let class_name = wide("lampas-d3d11-sparse-probe");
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
            let title = wide("lampas d3d11 sparse probe");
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

fn tile_coordinate(x: u32, subresource: u32) -> D3D11_TILED_RESOURCE_COORDINATE {
    D3D11_TILED_RESOURCE_COORDINATE {
        X: x,
        Y: 0,
        Z: 0,
        Subresource: subresource,
    }
}

fn tile_region(tiles: u32) -> D3D11_TILE_REGION_SIZE {
    D3D11_TILE_REGION_SIZE {
        NumTiles: tiles,
        bUseBox: BOOL(0),
        Width: 0,
        Height: 0,
        Depth: 0,
    }
}

fn create_tiled_buffer(device: &ID3D11Device, tiles: u32) -> Result<ID3D11Buffer, String> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: tiles * TILE_BYTES,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: (D3D11_RESOURCE_MISC_TILED.0 | D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS.0)
            as u32,
        StructureByteStride: 0,
    };
    let mut buffer: Option<ID3D11Buffer> = None;
    unsafe { device.CreateBuffer(&desc, None, Some(&mut buffer)) }
        .map_err(|error| format!("tiled buffer: {error}"))?;
    buffer.ok_or_else(|| "tiled buffer creation returned no buffer".to_owned())
}

fn create_plain_buffer(device: &ID3D11Device, bytes: u32) -> Result<ID3D11Buffer, String> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: 0,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut buffer: Option<ID3D11Buffer> = None;
    unsafe { device.CreateBuffer(&desc, None, Some(&mut buffer)) }
        .map_err(|error| format!("plain buffer: {error}"))?;
    buffer.ok_or_else(|| "plain buffer creation returned no buffer".to_owned())
}

fn create_tile_pool(device: &ID3D11Device, tiles: u32) -> Result<ID3D11Buffer, String> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: tiles * TILE_BYTES,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: 0,
        CPUAccessFlags: 0,
        MiscFlags: D3D11_RESOURCE_MISC_TILE_POOL.0 as u32,
        StructureByteStride: 0,
    };
    let mut buffer: Option<ID3D11Buffer> = None;
    unsafe { device.CreateBuffer(&desc, None, Some(&mut buffer)) }
        .map_err(|error| format!("tile pool: {error}"))?;
    buffer.ok_or_else(|| "tile pool creation returned no buffer".to_owned())
}

fn create_tiled_texture(device: &ID3D11Device) -> Result<ID3D11Texture2D, String> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 256,
        Height: 256,
        MipLevels: 3,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: D3D11_RESOURCE_MISC_TILED.0 as u32,
    };
    let mut texture: Option<ID3D11Texture2D> = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) }
        .map_err(|error| format!("tiled texture: {error}"))?;
    texture.ok_or_else(|| "tiled texture creation returned no texture".to_owned())
}

fn tile_pattern(tag: u8) -> Vec<u8> {
    let mut data = vec![0u8; TILE_BYTES as usize];
    for (index, byte) in data.iter_mut().enumerate() {
        *byte = tag
            .wrapping_mul(31)
            .wrapping_add((index % 251) as u8)
            .wrapping_add((index / 997) as u8);
    }
    data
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
        OutputWindow: window.handle,
        Windowed: BOOL(1),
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
    let device2: ID3D11Device2 = device.cast().map_err(|error| format!("device2: {error}"))?;
    let context2: ID3D11DeviceContext2 = context
        .cast()
        .map_err(|error| format!("context2: {error}"))?;
    let mut options = D3D11_FEATURE_DATA_D3D11_OPTIONS1::default();
    unsafe {
        device2.CheckFeatureSupport(
            D3D11_FEATURE_D3D11_OPTIONS1,
            (&raw mut options).cast(),
            std::mem::size_of::<D3D11_FEATURE_DATA_D3D11_OPTIONS1>() as u32,
        )
    }
    .map_err(|error| format!("feature support: {error}"))?;
    if options.TiledResourcesTier.0 < 1 {
        return Err("tiled resources unsupported".to_owned());
    }

    let tiled_buffer = create_tiled_buffer(&device, TILED_BUFFER_TILES)?;
    let tiled_texture = create_tiled_texture(&device)?;
    let readback = create_plain_buffer(&device, TILE_BYTES)?;
    let pool_buffer = create_tile_pool(&device, 2)?;
    let mut texture_tiles = 0u32;
    unsafe {
        device2.GetResourceTiling(
            &tiled_texture,
            Some(&mut texture_tiles),
            None,
            None,
            None,
            0,
            std::ptr::null_mut(),
        );
    }
    if texture_tiles == 0 {
        return Err("tiled texture reports zero tiles".to_owned());
    }
    let pool_texture = create_tile_pool(&device, 1)?;

    unsafe {
        context2
            .ResizeTilePool(
                &pool_buffer,
                u64::from(POOL_BUFFER_TILES) * u64::from(TILE_BYTES),
            )
            .map_err(|error| format!("resize buffer tile pool: {error}"))?;
        context2
            .ResizeTilePool(
                &pool_texture,
                u64::from(texture_tiles) * u64::from(TILE_BYTES),
            )
            .map_err(|error| format!("resize texture tile pool: {error}"))?;
        context2
            .UpdateTileMappings(
                &tiled_buffer,
                1,
                None,
                None,
                &pool_buffer,
                1,
                None,
                Some(&0u32),
                None,
                0,
            )
            .map_err(|error| format!("map tiled buffer: {error}"))?;
        context2
            .UpdateTileMappings(
                &tiled_texture,
                1,
                None,
                None,
                &pool_texture,
                1,
                None,
                Some(&0u32),
                None,
                0,
            )
            .map_err(|error| format!("map tiled texture: {error}"))?;
    }

    let mut buffer_initial = Vec::with_capacity(TILED_BUFFER_TILES as usize * TILE_BYTES as usize);
    for tag in 0..TILED_BUFFER_TILES as u8 {
        buffer_initial.extend_from_slice(&tile_pattern(tag));
    }
    let visible_pattern = tile_pattern(0x5a);
    let frame_pattern = tile_pattern(0xc3);
    unsafe {
        let start = tile_coordinate(0, 0);
        let size = tile_region(TILED_BUFFER_TILES);
        context2.UpdateTiles(
            &tiled_buffer,
            &start,
            &size,
            buffer_initial.as_ptr().cast(),
            0,
        );
        let remap_start = tile_coordinate(2, 0);
        let remap_size = tile_region(1);
        let hidden_pool_tile = 5u32;
        context2
            .UpdateTileMappings(
                &tiled_buffer,
                1,
                Some(&remap_start),
                Some(&remap_size),
                &pool_buffer,
                1,
                None,
                Some(&hidden_pool_tile),
                None,
                0,
            )
            .map_err(|error| format!("remap tiled buffer tile: {error}"))?;
        context2.UpdateTiles(
            &tiled_buffer,
            &remap_start,
            &remap_size,
            visible_pattern.as_ptr().cast(),
            0,
        );
    }
    let texture_row: Vec<u8> = (0..256u32)
        .flat_map(|x| [0x20u8.wrapping_add(x as u8), 0x40, 0x60, 0xff])
        .collect();
    let mut texture_data = Vec::with_capacity(256 * 256 * 4);
    for _ in 0..256 {
        texture_data.extend_from_slice(&texture_row);
    }
    unsafe {
        context.UpdateSubresource(
            &tiled_texture,
            0,
            None,
            texture_data.as_ptr().cast(),
            256 * 4,
            0,
        );
    }

    let buffer_child: ID3D11DeviceChild = tiled_buffer
        .cast()
        .map_err(|error| format!("buffer child: {error}"))?;
    let texture_child: ID3D11DeviceChild = tiled_texture
        .cast()
        .map_err(|error| format!("texture child: {error}"))?;
    let back: ID3D11Texture2D =
        unsafe { swapchain.GetBuffer(0) }.map_err(|error| format!("back buffer: {error}"))?;
    let mut rtv: Option<ID3D11RenderTargetView> = None;
    unsafe { device.CreateRenderTargetView(&back, None, Some(&mut rtv)) }
        .map_err(|error| format!("render target view: {error}"))?;
    let rtv = rtv.ok_or_else(|| "render target view creation returned no view".to_owned())?;
    let device4: ID3D11Device4 = device.cast().map_err(|error| format!("device4: {error}"))?;
    let removed_event = unsafe { CreateEventW(None, true, false, None) }
        .map_err(|error| format!("device removed event: {error}"))?;
    let removed_cookie = unsafe { device4.RegisterDeviceRemovedEvent(removed_event) }
        .map_err(|error| format!("register device removed: {error}"))?;
    let viewport = D3D11_VIEWPORT {
        TopLeftX: 0.0,
        TopLeftY: 0.0,
        Width: WIDTH as f32,
        Height: HEIGHT as f32,
        MinDepth: 0.0,
        MaxDepth: 1.0,
    };

    use std::io::Write as _;
    println!("probe ready");
    let _ = std::io::stdout().flush();
    while KEEP_RUNNING.load(Ordering::SeqCst) {
        pump_messages();
        unsafe {
            context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            context.RSSetViewports(Some(&[viewport]));
            context.ClearRenderTargetView(&rtv, &[0.0, 0.0, 0.0, 1.0]);
            context2
                .ResizeTilePool(
                    &pool_buffer,
                    u64::from(POOL_BUFFER_TILES) * u64::from(TILE_BYTES),
                )
                .map_err(|error| format!("frame resize tile pool: {error}"))?;
            let expose_start = tile_coordinate(2, 0);
            let expose_size = tile_region(1);
            let hidden_pool_tile = 2u32;
            context2
                .UpdateTileMappings(
                    &tiled_buffer,
                    1,
                    Some(&expose_start),
                    Some(&expose_size),
                    &pool_buffer,
                    1,
                    None,
                    Some(&hidden_pool_tile),
                    None,
                    0,
                )
                .map_err(|error| format!("frame expose tiled buffer tile: {error}"))?;
            let copy_start = tile_coordinate(2, 0);
            let copy_size = tile_region(1);
            context2.CopyTiles(
                &tiled_buffer,
                &copy_start,
                &copy_size,
                &readback,
                0,
                D3D11_TILE_COPY_SWIZZLED_TILED_RESOURCE_TO_LINEAR_BUFFER.0 as u32,
            );
            let copy_dest = tile_coordinate(0, 0);
            let copy_src = tile_coordinate(1, 0);
            let copy_region = tile_region(1);
            context2
                .CopyTileMappings(
                    &tiled_buffer,
                    &copy_dest,
                    &tiled_buffer,
                    &copy_src,
                    &copy_region,
                    0,
                )
                .map_err(|error| format!("frame copy tile mappings: {error}"))?;
            let update_start = tile_coordinate(3, 0);
            let update_size = tile_region(1);
            context2.UpdateTiles(
                &tiled_buffer,
                &update_start,
                &update_size,
                frame_pattern.as_ptr().cast(),
                0,
            );
            let hide_start = tile_coordinate(2, 0);
            let hide_size = tile_region(1);
            let visible_pool_tile = 5u32;
            context2
                .UpdateTileMappings(
                    &tiled_buffer,
                    1,
                    Some(&hide_start),
                    Some(&hide_size),
                    &pool_buffer,
                    1,
                    None,
                    Some(&visible_pool_tile),
                    None,
                    0,
                )
                .map_err(|error| format!("frame hide tiled buffer tile: {error}"))?;
            context2.TiledResourceBarrier(&buffer_child, &texture_child);
            let _ = context2.IsAnnotationEnabled();
            let _ = device4.GetDeviceRemovedReason();
            let result = swapchain.Present(1, DXGI_PRESENT(0));
            if result.is_err() {
                return Err(format!("present: {result:?}"));
            }
        }
    }
    unsafe { device4.UnregisterDeviceRemoved(removed_cookie) };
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
