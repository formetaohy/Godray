#![cfg(target_os = "windows")]

use std::mem::ManuallyDrop;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{
    CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, GENERIC_ALL, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, GetCurrentProcess, WaitForSingleObject};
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
            let class_name = wide("lampas-d3d12-multi-adapter-probe");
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
            let title = wide("lampas d3d12 multi adapter probe");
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
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: D3D12_RESOURCE_FLAG_NONE,
    }
}

fn create_device(adapter: &IDXGIAdapter1) -> windows::core::Result<ID3D12Device> {
    let mut device: Option<ID3D12Device> = None;
    unsafe {
        D3D12CreateDevice(adapter, D3D_FEATURE_LEVEL_11_0, &mut device)?;
    }
    device.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))
}

fn select_adapters(
    factory: &IDXGIFactory4,
) -> Result<(IDXGIAdapter1, u64, IDXGIAdapter1, u64), String> {
    let mut adapters = Vec::new();
    let mut index = 0u32;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(index) } {
        index += 1;
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        if create_device(&adapter).is_err() {
            continue;
        }
        let luid = (u64::from(desc.AdapterLuid.HighPart as u32) << 32)
            | u64::from(desc.AdapterLuid.LowPart);
        adapters.push((adapter, luid));
    }
    if adapters.len() < 2 {
        return Err(format!(
            "adapter: two Direct3D 12 adapters are required, found {}",
            adapters.len()
        ));
    }
    let (presenter, presenter_luid) = adapters.remove(0);
    let (producer, producer_luid) = adapters.remove(0);
    Ok((producer, producer_luid, presenter, presenter_luid))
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

fn wait_queue(device: &ID3D12Device, queue: &ID3D12CommandQueue) {
    unsafe {
        if let Ok(fence) = device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE)
            && let Ok(event) = CreateEventW(None, false, false, None)
        {
            let _ = queue.Signal(&fence, 1);
            if fence.GetCompletedValue() < 1 {
                let _ = fence.SetEventOnCompletion(1, event);
                WaitForSingleObject(event, 10_000);
            }
            let _ = CloseHandle(event);
        }
    }
}

fn shared_resource(device: &ID3D12Device) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let mut desc = texture_desc();
    desc.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    desc.Flags =
        D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER | D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS;
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_SHARED | D3D12_HEAP_FLAG_SHARED_CROSS_ADAPTER,
            &desc,
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut resource,
        )
    }
    .map_err(|error| format!("adapter: cross-adapter resource creation failed: {error}"))?;
    resource.ok_or_else(|| "adapter: cross-adapter resource is missing".to_owned())
}

const SHARED_WIDTH: u32 = 16;
const SHARED_HEIGHT: u32 = 16;
const SHARED_ROW_PITCH: u32 = 256;
const SHARED_HEAP_BYTES: u64 = (SHARED_ROW_PITCH * SHARED_HEIGHT) as u64;

fn placed_shared_buffer_desc() -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: SHARED_HEAP_BYTES,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER,
    }
}

fn upload_buffer(device: &ID3D12Device, data: &[u8]) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_UPLOAD,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: data.len() as u64,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_NONE,
    };
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_GENERIC_READ,
            None,
            &mut resource,
        )
    }
    .map_err(|error| format!("upload buffer: {error}"))?;
    let resource = resource.ok_or_else(|| "upload buffer missing".to_owned())?;
    let mut pointer: *mut std::ffi::c_void = std::ptr::null_mut();
    unsafe {
        resource
            .Map(0, None, Some(&mut pointer))
            .map_err(|error| format!("map upload buffer: {error}"))?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), pointer.cast::<u8>(), data.len());
        resource.Unmap(0, None);
    }
    Ok(resource)
}

fn shared_heap_buffer(
    producer: &ID3D12Device,
    presenter: &ID3D12Device,
) -> Result<(ID3D12Resource, ID3D12Resource), String> {
    let desc = placed_shared_buffer_desc();
    let allocation = unsafe { producer.GetResourceAllocationInfo(0, &[desc]) };
    if allocation.SizeInBytes == 0 || allocation.Alignment == 0 {
        return Err("adapter: shared heap allocation is empty".to_owned());
    }
    let heap_desc = D3D12_HEAP_DESC {
        SizeInBytes: allocation.SizeInBytes,
        Properties: D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        },
        Alignment: allocation.Alignment,
        Flags: D3D12_HEAP_FLAG_SHARED | D3D12_HEAP_FLAG_SHARED_CROSS_ADAPTER,
    };
    let mut heap_producer: Option<ID3D12Heap> = None;
    unsafe { producer.CreateHeap(&heap_desc, &mut heap_producer) }
        .map_err(|error| format!("adapter: shared heap creation failed: {error}"))?;
    let heap_producer = heap_producer.ok_or_else(|| "adapter: shared heap missing".to_owned())?;
    let handle = unsafe {
        heap_producer.cast::<ID3D12DeviceChild>().and_then(|child| {
            producer.CreateSharedHandle(&child, None, GENERIC_ALL.0, PCWSTR::null())
        })
    }
    .map_err(|error| format!("adapter: shared heap handle failed: {error}"))?;
    let mut heap_presenter: Option<ID3D12Heap> = None;
    unsafe { presenter.OpenSharedHandle(handle, &mut heap_presenter) }
        .map_err(|error| format!("adapter: open shared heap failed: {error}"))?;
    let _ = unsafe { CloseHandle(handle) };
    let heap_presenter = heap_presenter.ok_or_else(|| "adapter: shared heap missing".to_owned())?;
    let mut placed_producer: Option<ID3D12Resource> = None;
    unsafe {
        producer.CreatePlacedResource(
            &heap_producer,
            0,
            &desc,
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut placed_producer,
        )
    }
    .map_err(|error| format!("adapter: producer shared placed buffer failed: {error}"))?;
    let mut placed_presenter: Option<ID3D12Resource> = None;
    unsafe {
        presenter.CreatePlacedResource(
            &heap_presenter,
            0,
            &desc,
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut placed_presenter,
        )
    }
    .map_err(|error| format!("adapter: presenter shared placed buffer failed: {error}"))?;
    Ok((
        placed_producer
            .ok_or_else(|| "adapter: producer shared placed buffer missing".to_owned())?,
        placed_presenter
            .ok_or_else(|| "adapter: presenter shared placed buffer missing".to_owned())?,
    ))
}

fn open_external_shared_texture(
    producer: &ID3D12Device,
    presenter: &ID3D12Device,
) -> Result<ID3D12Resource, String> {
    let original = shared_resource(producer)?;
    let handle = unsafe {
        original.cast::<ID3D12DeviceChild>().and_then(|child| {
            producer.CreateSharedHandle(&child, None, GENERIC_ALL.0, PCWSTR::null())
        })
    }
    .map_err(|error| format!("adapter: external shared resource handle: {error}"))?;
    let process = unsafe { GetCurrentProcess() };
    let mut duplicated = Default::default();
    unsafe {
        DuplicateHandle(
            process,
            handle,
            process,
            &mut duplicated,
            0,
            false,
            DUPLICATE_SAME_ACCESS,
        )
    }
    .map_err(|error| format!("adapter: duplicate shared resource handle: {error}"))?;
    let _ = unsafe { CloseHandle(handle) };
    let mut opened: Option<ID3D12Resource> = None;
    let result = unsafe { presenter.OpenSharedHandle(duplicated, &mut opened) };
    let _ = unsafe { CloseHandle(duplicated) };
    result.map_err(|error| format!("adapter: open external shared texture: {error}"))?;
    opened.ok_or_else(|| "adapter: external shared texture missing".to_owned())
}

fn run() -> Result<(), String> {
    let _window = Window::create()?;
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
        .map_err(|error| format!("dxgi factory: {error}"))?;
    let (producer_adapter, producer_luid, presenter_adapter, presenter_luid) =
        select_adapters(&factory)?;
    println!("producer adapter luid {producer_luid:#018x}");
    println!("presenter adapter luid {presenter_luid:#018x}");
    let producer = create_device(&producer_adapter)
        .map_err(|error| format!("adapter: producer device: {error}"))?;
    let presenter = create_device(&presenter_adapter)
        .map_err(|error| format!("adapter: presenter device: {error}"))?;

    let queue_desc = D3D12_COMMAND_QUEUE_DESC {
        Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
        ..Default::default()
    };
    let producer_queue: ID3D12CommandQueue = unsafe { producer.CreateCommandQueue(&queue_desc) }
        .map_err(|error| format!("producer queue: {error}"))?;
    let presenter_queue: ID3D12CommandQueue = unsafe { presenter.CreateCommandQueue(&queue_desc) }
        .map_err(|error| format!("presenter queue: {error}"))?;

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
        factory.CreateSwapChainForHwnd(
            &presenter_queue,
            _window.handle,
            &swapchain_desc,
            None,
            None,
        )
    }
    .map_err(|error| format!("adapter: presenter swapchain: {error}"))?;
    let swapchain3: IDXGISwapChain3 = swapchain
        .cast()
        .map_err(|error| format!("swapchain3: {error}"))?;
    let mut targets: Vec<ID3D12Resource> = Vec::new();
    for index in 0..FRAMES {
        let target: ID3D12Resource = unsafe { swapchain3.GetBuffer(index) }
            .map_err(|error| format!("back buffer: {error}"))?;
        targets.push(target);
    }

    let local_heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let mut local_desc = texture_desc();
    local_desc.Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    let mut local_target: Option<ID3D12Resource> = None;
    unsafe {
        producer.CreateCommittedResource(
            &local_heap,
            D3D12_HEAP_FLAG_NONE,
            &local_desc,
            D3D12_RESOURCE_STATE_RENDER_TARGET,
            None,
            &mut local_target,
        )
    }
    .map_err(|error| format!("local target: {error}"))?;
    let local_target = local_target.ok_or_else(|| "local target missing".to_owned())?;
    let rtv_heap: ID3D12DescriptorHeap = unsafe {
        producer.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
            NumDescriptors: 1,
            ..Default::default()
        })
    }
    .map_err(|error| format!("rtv heap: {error}"))?;
    let rtv = unsafe { rtv_heap.GetCPUDescriptorHandleForHeapStart() };
    unsafe { producer.CreateRenderTargetView(&local_target, None, rtv) };

    let shared_producer = shared_resource(&producer)?;
    let shared_handle = unsafe {
        shared_producer
            .cast::<ID3D12DeviceChild>()
            .and_then(|child| {
                producer.CreateSharedHandle(&child, None, GENERIC_ALL.0, PCWSTR::null())
            })
    }
    .map_err(|error| format!("shared resource handle: {error}"))?;
    let mut shared_presenter: Option<ID3D12Resource> = None;
    unsafe { presenter.OpenSharedHandle(shared_handle, &mut shared_presenter) }
        .map_err(|error| format!("open shared resource: {error}"))?;
    let _ = unsafe { CloseHandle(shared_handle) };
    let shared_presenter = shared_presenter.ok_or_else(|| "shared resource missing".to_owned())?;

    let (placed_producer, placed_presenter) = shared_heap_buffer(&producer, &presenter)?;
    let mut placed_pixels = vec![0u8; SHARED_HEAP_BYTES as usize];
    for row in 0..SHARED_HEIGHT as usize {
        for column in 0..SHARED_WIDTH as usize {
            let offset = row * SHARED_ROW_PITCH as usize + column * 4;
            placed_pixels[offset..offset + 4].copy_from_slice(&[32, 160, 64, 255]);
        }
    }
    let placed_upload = upload_buffer(&producer, &placed_pixels)?;

    let external_presenter = open_external_shared_texture(&producer, &presenter)?;
    let mut external_source_desc = texture_desc();
    external_source_desc.Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    let mut external_source: Option<ID3D12Resource> = None;
    unsafe {
        presenter.CreateCommittedResource(
            &D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_DEFAULT,
                ..Default::default()
            },
            D3D12_HEAP_FLAG_NONE,
            &external_source_desc,
            D3D12_RESOURCE_STATE_RENDER_TARGET,
            None,
            &mut external_source,
        )
    }
    .map_err(|error| format!("external source: {error}"))?;
    let external_source = external_source.ok_or_else(|| "external source missing".to_owned())?;
    let external_rtv_heap: ID3D12DescriptorHeap = unsafe {
        presenter.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
            NumDescriptors: 1,
            ..Default::default()
        })
    }
    .map_err(|error| format!("external rtv heap: {error}"))?;
    let external_rtv = unsafe { external_rtv_heap.GetCPUDescriptorHandleForHeapStart() };
    unsafe { presenter.CreateRenderTargetView(&external_source, None, external_rtv) };

    let fence_flags = D3D12_FENCE_FLAG_SHARED | D3D12_FENCE_FLAG_SHARED_CROSS_ADAPTER;
    let producer_fence: ID3D12Fence = unsafe { producer.CreateFence(0, fence_flags) }
        .map_err(|error| format!("producer fence: {error}"))?;
    let fence_handle = unsafe {
        producer_fence
            .cast::<ID3D12DeviceChild>()
            .and_then(|child| {
                producer.CreateSharedHandle(&child, None, GENERIC_ALL.0, PCWSTR::null())
            })
    }
    .map_err(|error| format!("fence handle: {error}"))?;
    let mut presenter_fence: Option<ID3D12Fence> = None;
    unsafe { presenter.OpenSharedHandle(fence_handle, &mut presenter_fence) }
        .map_err(|error| format!("open shared fence: {error}"))?;
    let _ = unsafe { CloseHandle(fence_handle) };
    let presenter_fence = presenter_fence.ok_or_else(|| "shared fence missing".to_owned())?;

    let producer_allocator: ID3D12CommandAllocator =
        unsafe { producer.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }
            .map_err(|error| format!("producer allocator: {error}"))?;
    let producer_list: ID3D12GraphicsCommandList = unsafe {
        producer.CreateCommandList(
            0,
            D3D12_COMMAND_LIST_TYPE_DIRECT,
            &producer_allocator,
            None::<&ID3D12PipelineState>,
        )
    }
    .map_err(|error| format!("producer list: {error}"))?;
    unsafe { producer_list.Close() }.map_err(|error| format!("producer close: {error}"))?;
    let presenter_allocator: ID3D12CommandAllocator =
        unsafe { presenter.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }
            .map_err(|error| format!("presenter allocator: {error}"))?;
    let presenter_list: ID3D12GraphicsCommandList = unsafe {
        presenter.CreateCommandList(
            0,
            D3D12_COMMAND_LIST_TYPE_DIRECT,
            &presenter_allocator,
            None::<&ID3D12PipelineState>,
        )
    }
    .map_err(|error| format!("presenter list: {error}"))?;
    unsafe { presenter_list.Close() }.map_err(|error| format!("presenter close: {error}"))?;

    let color = [64.0 / 255.0, 128.0 / 255.0, 192.0 / 255.0, 1.0];
    let fence_event =
        unsafe { CreateEventW(None, false, false, None) }.map_err(|e| format!("event: {e}"))?;
    let mut value = 0u64;
    let limit = std::env::var("LAMPAS_PROBE_FRAMES")
        .ok()
        .and_then(|value| value.parse::<u32>().ok());
    let mut frames = 0u32;
    while KEEP_RUNNING.load(Ordering::SeqCst) {
        pump_messages();
        value += 1;
        let back = unsafe { swapchain3.GetCurrentBackBufferIndex() } as usize;
        unsafe {
            producer_allocator
                .Reset()
                .map_err(|e| format!("producer reset: {e}"))?;
            producer_list
                .Reset(&producer_allocator, None::<&ID3D12PipelineState>)
                .map_err(|e| format!("producer list reset: {e}"))?;
            producer_list.ClearRenderTargetView(rtv, &color, None);
            producer_list.ResourceBarrier(&[barrier(
                &local_target,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            producer_list.ResourceBarrier(&[barrier(
                &shared_producer,
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )]);
            producer_list.CopyResource(&shared_producer, &local_target);
            producer_list.ResourceBarrier(&[barrier(
                &shared_producer,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_COMMON,
            )]);
            producer_list.ResourceBarrier(&[barrier(
                &local_target,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            )]);
            producer_list.CopyBufferRegion(
                &placed_producer,
                0,
                &placed_upload,
                0,
                SHARED_HEAP_BYTES,
            );
            producer_list
                .Close()
                .map_err(|e| format!("producer close: {e}"))?;
        }
        let producer_command_list: ID3D12CommandList = producer_list
            .cast()
            .map_err(|error| format!("producer cast: {error}"))?;
        unsafe {
            producer_queue.ExecuteCommandLists(&[Some(producer_command_list)]);
            producer_queue
                .Signal(&producer_fence, value)
                .map_err(|e| format!("producer signal: {e}"))?;
        }
        unsafe {
            presenter_allocator
                .Reset()
                .map_err(|e| format!("presenter reset: {e}"))?;
            presenter_list
                .Reset(&presenter_allocator, None::<&ID3D12PipelineState>)
                .map_err(|e| format!("presenter list reset: {e}"))?;
            presenter_list.ResourceBarrier(&[barrier(
                &targets[back],
                D3D12_RESOURCE_STATE_PRESENT,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )]);
            presenter_list.ResourceBarrier(&[barrier(
                &shared_presenter,
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            let destination = D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(targets[back].clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: 0,
                },
            };
            let source = D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(shared_presenter.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: 0,
                },
            };
            presenter_list.CopyTextureRegion(&destination, 0, 0, 0, &source, None);
            let placed_source = D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(placed_presenter.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                            Width: SHARED_WIDTH,
                            Height: SHARED_HEIGHT,
                            Depth: 1,
                            RowPitch: SHARED_ROW_PITCH,
                        },
                    },
                },
            };
            presenter_list.CopyTextureRegion(&destination, 16, 16, 0, &placed_source, None);
            let external_color = [180.0 / 255.0, 40.0 / 255.0, 120.0 / 255.0, 1.0];
            presenter_list.ClearRenderTargetView(external_rtv, &external_color, None);
            presenter_list.ResourceBarrier(&[barrier(
                &external_source,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            presenter_list.ResourceBarrier(&[barrier(
                &external_presenter,
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )]);
            let external_destination = D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(external_presenter.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: 0,
                },
            };
            let external_local_source = D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(external_source.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: 0,
                },
            };
            presenter_list.CopyTextureRegion(
                &external_destination,
                0,
                0,
                0,
                &external_local_source,
                None,
            );
            presenter_list.ResourceBarrier(&[barrier(
                &external_presenter,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            let external_box = D3D12_BOX {
                left: 0,
                top: 0,
                front: 0,
                right: 16,
                bottom: 16,
                back: 1,
            };
            presenter_list.CopyTextureRegion(
                &destination,
                16,
                0,
                0,
                &external_destination,
                Some(&external_box),
            );
            presenter_list.ResourceBarrier(&[barrier(
                &external_presenter,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
                D3D12_RESOURCE_STATE_COMMON,
            )]);
            presenter_list.ResourceBarrier(&[barrier(
                &external_source,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            )]);
            presenter_list.ResourceBarrier(&[barrier(
                &shared_presenter,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
                D3D12_RESOURCE_STATE_COMMON,
            )]);
            presenter_list.ResourceBarrier(&[barrier(
                &targets[back],
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_PRESENT,
            )]);
            presenter_list
                .Close()
                .map_err(|e| format!("presenter close: {e}"))?;
        }
        let presenter_command_list: ID3D12CommandList = presenter_list
            .cast()
            .map_err(|error| format!("presenter cast: {error}"))?;
        unsafe {
            presenter_queue
                .Wait(&presenter_fence, value)
                .map_err(|e| format!("presenter wait: {e}"))?;
            presenter_queue.ExecuteCommandLists(&[Some(presenter_command_list)]);
            let result = swapchain3.Present(1, DXGI_PRESENT(0));
            if result.is_err() {
                return Err(format!("adapter: present failed: {result:?}"));
            }
            if presenter_fence.GetCompletedValue() < value {
                presenter_fence
                    .SetEventOnCompletion(value, fence_event)
                    .map_err(|e| format!("presenter fence wait: {e}"))?;
                WaitForSingleObject(fence_event, 10_000);
            }
        }
        frames += 1;
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    wait_queue(&producer, &producer_queue);
    wait_queue(&presenter, &presenter_queue);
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
