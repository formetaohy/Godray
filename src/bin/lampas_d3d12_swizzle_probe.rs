#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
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
const FRAMES: usize = 2;
const ROW_BYTES: u32 = WIDTH * 4;
const CANONICAL_BYTES: usize = (ROW_BYTES * HEIGHT) as usize;
const SWIZZLED_BYTES: usize = 65536;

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
            let class_name = wide("lampas-d3d12-swizzle-probe");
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
            let title = wide("lampas d3d12 swizzle probe");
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

fn popcount(value: u32) -> u32 {
    value.count_ones()
}

fn deposit_bits(value: u32, mut mask: u32) -> u32 {
    let mut result = 0u32;
    let mut bit = 1u32;
    while mask != 0 {
        if value & bit != 0 {
            result |= 1u32 << mask.trailing_zeros();
        }
        mask &= mask - 1;
        bit = bit.wrapping_shl(1);
    }
    result
}

fn swizzle_linear(linear: &[u8]) -> Result<Vec<u8>, String> {
    if linear.len() != CANONICAL_BYTES {
        return Err(format!(
            "linear input has {} bytes, expected {CANONICAL_BYTES}",
            linear.len()
        ));
    }
    let element = 4usize;
    let x_mask = 0xAA8Fu32;
    let y_mask = (!x_mask) & 0xFFFF;
    let tile_width = 1u32 << (popcount(x_mask) - 2);
    let tile_height = 1u32 << popcount(y_mask);
    let mut output = vec![0u8; SWIZZLED_BYTES];
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let tile_x = x / tile_width;
            let tile_y = y / tile_height;
            let local_x = x % tile_width;
            let local_y = y % tile_height;
            let within = deposit_bits(local_x * 4, x_mask) | deposit_bits(local_y, y_mask);
            let tiles_x = WIDTH.div_ceil(tile_width);
            let tile_index = tile_y * tiles_x + tile_x;
            let destination = (tile_index * 65536 + within) as usize;
            let source = ((y * WIDTH + x) * 4) as usize;
            output[destination..destination + element]
                .copy_from_slice(&linear[source..source + element]);
        }
    }
    Ok(output)
}

fn texture_desc() -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: WIDTH as u64,
        Height: HEIGHT,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE,
        Flags: D3D12_RESOURCE_FLAG_NONE,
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

fn pattern(frame: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity(CANONICAL_BYTES);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            data.extend_from_slice(&[
                (x * 3 + frame) as u8,
                (y * 5) as u8,
                ((x ^ y) + frame * 17) as u8,
                255,
            ]);
        }
    }
    data
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
        .map_err(|error| format!("dxgi factory: {error}"))?;
    let mut device_out: Option<ID3D12Device> = None;
    unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device_out) }
        .map_err(|error| format!("device: {error}"))?;
    let device = device_out.ok_or_else(|| "D3D12CreateDevice returned no device".to_owned())?;
    {
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
        unsafe {
            device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS,
                (&mut options as *mut D3D12_FEATURE_DATA_D3D12_OPTIONS).cast(),
                std::mem::size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS>() as u32,
            )
        }
        .map_err(|error| format!("feature options: {error}"))?;
        if options.StandardSwizzle64KBSupported.0 == 0 {
            return Err(
                "standard swizzle unsupported: device reports StandardSwizzle64KBSupported false"
                    .to_owned(),
            );
        }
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
    let mut targets = Vec::new();
    for index in 0..FRAMES as u32 {
        let target: ID3D12Resource = unsafe { swapchain3.GetBuffer(index) }
            .map_err(|error| format!("back buffer: {error}"))?;
        targets.push(target);
    }
    let rtv_heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
            NumDescriptors: FRAMES as u32,
            ..Default::default()
        })
    }
    .map_err(|error| format!("rtv heap: {error}"))?;
    let rtv_size =
        unsafe { device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) } as usize;
    let mut rtvs = Vec::new();
    for (index, target) in targets.iter().enumerate() {
        let mut handle = unsafe { rtv_heap.GetCPUDescriptorHandleForHeapStart() };
        handle.ptr += index * rtv_size;
        unsafe { device.CreateRenderTargetView(target, None, handle) };
        rtvs.push(handle);
    }

    let default_heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let mut texture_out: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &default_heap,
            D3D12_HEAP_FLAG_NONE,
            &texture_desc(),
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut texture_out,
        )
    }
    .map_err(|error| format!("swizzle texture: {error}"))?;
    let texture = texture_out.ok_or_else(|| "swizzle texture missing".to_owned())?;
    {
        let initial = pattern(0);
        let mut pointer: *mut c_void = std::ptr::null_mut();
        unsafe {
            texture
                .Map(0, None, Some(&mut pointer))
                .map_err(|error| format!("initial map: {error}"))?;
            if pointer.is_null() {
                return Err("initial map returned a null pointer".to_owned());
            }
            let swizzled = swizzle_linear(&initial)?;
            std::ptr::copy_nonoverlapping(swizzled.as_ptr(), pointer.cast::<u8>(), swizzled.len());
            texture.Unmap(0, None);
        }
    }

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
    while KEEP_RUNNING.load(Ordering::SeqCst) {
        pump_messages();
        let canonical = pattern(frames + 1);
        let swizzled = swizzle_linear(&canonical)?;
        unsafe {
            let mut pointer: *mut c_void = std::ptr::null_mut();
            texture
                .Map(0, None, Some(&mut pointer))
                .map_err(|error| format!("map: {error}"))?;
            if pointer.is_null() {
                return Err("map returned a null pointer".to_owned());
            }
            std::ptr::copy_nonoverlapping(swizzled.as_ptr(), pointer.cast::<u8>(), swizzled.len());
            texture.Unmap(0, None);
        }
        let index = unsafe { swapchain3.GetCurrentBackBufferIndex() } as usize;
        let allocator = &allocators[index];
        let color = [0.25f32, 0.5, 0.75, 1.0];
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
        }
        unsafe {
            let result = swapchain3.Present(1, DXGI_PRESENT(0));
            if result.is_err() {
                return Err(format!("present: {result:?}"));
            }
        }
        frames += 1;
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    unsafe {
        let _ = CloseHandle(fence_event);
    }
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
