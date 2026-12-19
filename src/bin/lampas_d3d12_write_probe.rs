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
use windows::core::Interface;

static KEEP_RUNNING: AtomicBool = AtomicBool::new(true);

const SWIZZLE_WIDTH: u32 = 64;
const SWIZZLE_HEIGHT: u32 = 64;
const SWIZZLE_ROW_BYTES: u32 = SWIZZLE_WIDTH * 4;
const SWIZZLE_CANONICAL_BYTES: usize = (SWIZZLE_ROW_BYTES * SWIZZLE_HEIGHT) as usize;
const FRAMES: usize = 2;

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
            let class_name = wide("lampas-d3d12-write-probe");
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
            let title = wide("lampas d3d12 write probe");
            let handle = CreateWindowExW(
                Default::default(),
                windows::core::PCWSTR(class_name.as_ptr()),
                windows::core::PCWSTR(title.as_ptr()),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                64,
                64,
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
    if linear.len() != SWIZZLE_CANONICAL_BYTES {
        return Err("swizzle source has an unexpected size".to_owned());
    }
    let x_bytes_mask = 0xAA8Fu32;
    let y_mask = (!x_bytes_mask) & 0xFFFF;
    let element_bytes = 4u32;
    let mut output = vec![0u8; 65536];
    for y in 0..SWIZZLE_HEIGHT {
        for x in 0..SWIZZLE_WIDTH {
            let tile_index = (y / 32) * 2 + (x / 32);
            let within = deposit_bits(x * element_bytes, x_bytes_mask) + deposit_bits(y, y_mask);
            let destination = (tile_index * 65536 + within) as usize;
            if destination + element_bytes as usize > output.len() {
                return Err("swizzle destination escaped the tile".to_owned());
            }
            let source = ((y * SWIZZLE_WIDTH + x) * element_bytes) as usize;
            output[destination..destination + element_bytes as usize]
                .copy_from_slice(&linear[source..source + element_bytes as usize]);
        }
    }
    Ok(output)
}

fn swizzle_pattern(frame: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity(SWIZZLE_CANONICAL_BYTES);
    for y in 0..SWIZZLE_HEIGHT {
        for x in 0..SWIZZLE_WIDTH {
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

fn texture_desc(
    width: u64,
    height: u32,
    format: DXGI_FORMAT,
    layout: D3D12_TEXTURE_LAYOUT,
    flags: D3D12_RESOURCE_FLAGS,
) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: width,
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: layout,
        Flags: flags,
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

fn box3d(left: u32, top: u32, right: u32, bottom: u32) -> D3D12_BOX {
    D3D12_BOX {
        left,
        top,
        front: 0,
        right,
        bottom,
        back: 1,
    }
}

fn write(
    resource: &ID3D12Resource,
    name: &str,
    subresource: u32,
    bounds: Option<&D3D12_BOX>,
    data: &[u8],
    row_pitch: u32,
    depth_pitch: u32,
) -> Result<(), String> {
    unsafe {
        resource.WriteToSubresource(
            subresource,
            bounds.map(std::ptr::from_ref),
            data.as_ptr().cast(),
            row_pitch,
            depth_pitch,
        )
    }
    .map_err(|error| format!("{name} WriteToSubresource subresource {subresource}: {error}"))
}

fn write_mapped(
    resource: &ID3D12Resource,
    name: &str,
    subresource: u32,
    bounds: Option<&D3D12_BOX>,
    data: &[u8],
    row_pitch: u32,
    depth_pitch: u32,
) -> Result<(), String> {
    unsafe {
        resource
            .Map(subresource, None, None)
            .map_err(|error| format!("{name} Map subresource {subresource}: {error}"))?;
    }
    let result = write(
        resource,
        name,
        subresource,
        bounds,
        data,
        row_pitch,
        depth_pitch,
    );
    unsafe { resource.Unmap(subresource, None) };
    result
}

fn create_texture(
    device: &ID3D12Device,
    desc: &D3D12_RESOURCE_DESC,
    clear: Option<&D3D12_CLEAR_VALUE>,
) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_CUSTOM,
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
        MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
    };
    let mut out: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            desc,
            D3D12_RESOURCE_STATE_COMMON,
            clear.map(std::ptr::from_ref),
            &mut out,
        )
    }
    .map_err(|error| format!("texture creation: {error}"))?;
    out.ok_or_else(|| "texture creation returned no resource".to_owned())
}

fn print_debug(device: &ID3D12Device) {
    if let Ok(info) = device.cast::<ID3D12InfoQueue>() {
        let count = unsafe { info.GetNumStoredMessages() };
        for index in 0..count {
            let mut size = 0usize;
            let _ = unsafe { info.GetMessage(index, None, &mut size) };
            let mut bytes = vec![0u64; size.div_ceil(8)];
            let message = bytes.as_mut_ptr().cast::<D3D12_MESSAGE>();
            if unsafe { info.GetMessage(index, Some(message), &mut size) }.is_ok() {
                let text =
                    unsafe { std::ffi::CStr::from_ptr((*message).pDescription.cast::<i8>()) };
                eprintln!("debug layer: {}", text.to_string_lossy());
            }
        }
    }
}

fn frame_bytes(frame: u32, len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|index| (index as u32 * 7 + frame * 29 + u32::from(seed)).wrapping_add(1) as u8)
        .collect()
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    if std::env::var_os("LAMPAS_PROBE_DEBUG_LAYER").is_some() {
        let mut debug: Option<ID3D12Debug1> = None;
        if unsafe { D3D12GetDebugInterface(&mut debug) }.is_ok()
            && let Some(debug) = debug
        {
            unsafe { debug.EnableDebugLayer() };
        }
    }
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
        .map_err(|error| format!("dxgi factory: {error}"))?;
    let mut device_out: Option<ID3D12Device> = None;
    unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device_out) }
        .map_err(|error| format!("device: {error}"))?;
    let device = device_out.ok_or_else(|| "D3D12CreateDevice returned no device".to_owned())?;
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
    unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS,
            (&mut options as *mut D3D12_FEATURE_DATA_D3D12_OPTIONS).cast(),
            std::mem::size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS>() as u32,
        )
    }
    .map_err(|error| format!("feature options: {error}"))?;
    let standard_swizzle = options.StandardSwizzle64KBSupported.0 != 0;
    let queue: ID3D12CommandQueue =
        unsafe { device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()) }
            .map_err(|error| format!("queue: {error}"))?;
    let swapchain_desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: 64,
        Height: 64,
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
    let dsv_heap: ID3D12DescriptorHeap = unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_DSV,
            NumDescriptors: 1,
            ..Default::default()
        })
    }
    .map_err(|error| format!("dsv heap: {error}"))?;

    let bc_desc = texture_desc(
        8,
        8,
        DXGI_FORMAT_BC1_UNORM,
        D3D12_TEXTURE_LAYOUT_UNKNOWN,
        D3D12_RESOURCE_FLAG_NONE,
    );
    let bc = create_texture(&device, &bc_desc, None)?;
    let nv12_desc = texture_desc(
        8,
        8,
        DXGI_FORMAT_NV12,
        D3D12_TEXTURE_LAYOUT_UNKNOWN,
        D3D12_RESOURCE_FLAG_NONE,
    );
    let nv12 = create_texture(&device, &nv12_desc, None)?;
    let depth_desc = texture_desc(
        8,
        8,
        DXGI_FORMAT_D24_UNORM_S8_UINT,
        D3D12_TEXTURE_LAYOUT_UNKNOWN,
        D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
    );
    let depth_clear = D3D12_CLEAR_VALUE {
        Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
        Anonymous: D3D12_CLEAR_VALUE_0 {
            DepthStencil: D3D12_DEPTH_STENCIL_VALUE {
                Depth: 1.0,
                Stencil: 0,
            },
        },
    };
    let depth = create_texture(&device, &depth_desc, Some(&depth_clear))?;
    let dsv = unsafe { dsv_heap.GetCPUDescriptorHandleForHeapStart() };
    unsafe { device.CreateDepthStencilView(&depth, None, dsv) };
    let swizzle_desc = texture_desc(
        SWIZZLE_WIDTH as u64,
        SWIZZLE_HEIGHT,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        D3D12_TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE,
        D3D12_RESOURCE_FLAG_NONE,
    );
    let swizzle = if standard_swizzle {
        Some(create_texture(&device, &swizzle_desc, None)?)
    } else {
        None
    };
    let mut partial_desc = texture_desc(
        16,
        16,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        D3D12_TEXTURE_LAYOUT_UNKNOWN,
        D3D12_RESOURCE_FLAG_NONE,
    );
    partial_desc.MipLevels = 3;
    let partial = create_texture(&device, &partial_desc, None)?;

    let bc_initial = frame_bytes(0, 32, 11);
    if let Err(error) = write_mapped(&bc, "bc", 0, None, &bc_initial, 16, 32) {
        print_debug(&device);
        return Err(error);
    }
    let nv12_plane0_initial = frame_bytes(0, 64, 23);
    write_mapped(&nv12, "nv12", 0, None, &nv12_plane0_initial, 8, 64)?;
    let nv12_plane1_initial = frame_bytes(0, 32, 37);
    write_mapped(&nv12, "nv12", 1, None, &nv12_plane1_initial, 8, 32)?;
    for (subresource, len, row_pitch) in [(0u32, 1024usize, 64u32), (1, 256, 32), (2, 64, 16)] {
        let initial = frame_bytes(0, len, 151 + subresource as u8);
        write_mapped(
            &partial,
            "partial",
            subresource,
            None,
            &initial,
            row_pitch,
            len as u32,
        )?;
    }
    if let Some(swizzle) = &swizzle {
        let initial = swizzle_pattern(0);
        let mut pointer: *mut c_void = std::ptr::null_mut();
        unsafe {
            swizzle
                .Map(0, None, Some(&mut pointer))
                .map_err(|error| format!("swizzle initial map: {error}"))?;
            if pointer.is_null() {
                return Err("swizzle initial map returned a null pointer".to_owned());
            }
            let swizzled = swizzle_linear(&initial)?;
            std::ptr::copy_nonoverlapping(swizzled.as_ptr(), pointer.cast::<u8>(), swizzled.len());
            swizzle.Unmap(0, None);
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
                &depth,
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_DEPTH_WRITE,
            )]);
            list.ClearDepthStencilView(
                dsv,
                D3D12_CLEAR_FLAG_DEPTH | D3D12_CLEAR_FLAG_STENCIL,
                0.25 + f32::from((frames % 4) as u16) * 0.125,
                (frames % 251) as u8,
                None,
            );
            list.ResourceBarrier(&[barrier(
                &depth,
                D3D12_RESOURCE_STATE_DEPTH_WRITE,
                D3D12_RESOURCE_STATE_COMMON,
            )]);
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
        let frame = frames + 1;
        let bc_region = frame_bytes(frame, 8, 67);
        write_mapped(&bc, "bc", 0, Some(&box3d(4, 4, 8, 8)), &bc_region, 8, 8)?;
        let nv12_plane0 = frame_bytes(frame, 16, 71);
        write_mapped(
            &nv12,
            "nv12",
            0,
            Some(&box3d(2, 2, 6, 6)),
            &nv12_plane0,
            4,
            16,
        )?;
        let nv12_plane1 = frame_bytes(frame, 8, 83);
        write_mapped(
            &nv12,
            "nv12",
            1,
            Some(&box3d(1, 1, 3, 3)),
            &nv12_plane1,
            4,
            8,
        )?;
        if let Some(swizzle) = &swizzle {
            let swizzle_region = frame_bytes(frame, 16 * 4 * 8, 113);
            let mut pointer: *mut c_void = std::ptr::null_mut();
            unsafe {
                swizzle
                    .Map(0, None, Some(&mut pointer))
                    .map_err(|error| format!("swizzle map: {error}"))?;
            }
            write(
                swizzle,
                "swizzle",
                0,
                Some(&box3d(8, 8, 24, 16)),
                &swizzle_region,
                64,
                512,
            )?;
            unsafe { swizzle.Unmap(0, None) };
        }
        let partial_region = frame_bytes(frame, 1024, 137);
        write_mapped(&partial, "partial", 0, None, &partial_region, 64, 1024)?;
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
