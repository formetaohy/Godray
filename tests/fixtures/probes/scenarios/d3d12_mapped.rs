use crate::support::{Window, pump_messages, running, wide};
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, PCWSTR};

const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
const FRAMES: usize = 2;
const BUFFER_BYTES: usize = 4096;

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

fn buffer_desc() -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: BUFFER_BYTES as u64,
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
    }
}

fn create_buffer(
    device: &ID3D12Device,
    heap_type: D3D12_HEAP_TYPE,
    state: D3D12_RESOURCE_STATES,
) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: heap_type,
        ..Default::default()
    };
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &buffer_desc(),
            state,
            None,
            &mut resource,
        )
    }
    .map_err(|error| format!("buffer: {error}"))?;
    resource.ok_or_else(|| "buffer creation returned no resource".to_owned())
}

fn fill(data: &mut [u8], frame: u32) {
    for (index, byte) in data.iter_mut().enumerate() {
        *byte = ((index * 31 + frame as usize * 7) % 251) as u8;
    }
    data[..4].copy_from_slice(&frame.to_le_bytes());
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
        .map_err(|error| format!("dxgi factory: {error}"))?;
    let mut device_out: Option<ID3D12Device> = None;
    unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device_out) }
        .map_err(|error| format!("device: {error}"))?;
    let device = device_out.ok_or_else(|| "D3D12CreateDevice returned no device".to_owned())?;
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
        factory.CreateSwapChainForHwnd(&queue, window.windows_handle(), &swapchain_desc, None, None)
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
    let upload = create_buffer(
        &device,
        D3D12_HEAP_TYPE_UPLOAD,
        D3D12_RESOURCE_STATE_GENERIC_READ,
    )?;
    let upload_name = wide("upload-source");
    unsafe { upload.SetName(PCWSTR(upload_name.as_ptr())) }
        .map_err(|error| format!("upload name: {error}"))?;
    let destination = create_buffer(
        &device,
        D3D12_HEAP_TYPE_DEFAULT,
        D3D12_RESOURCE_STATE_COMMON,
    )?;
    let read_range = D3D12_RANGE { Begin: 0, End: 0 };
    let mut upload_pointer: *mut c_void = std::ptr::null_mut();
    unsafe {
        upload
            .Map(0, Some(&read_range), Some(&mut upload_pointer))
            .map_err(|error| format!("upload map: {error}"))?;
    }
    if upload_pointer.is_null() {
        return Err("upload map returned a null pointer".to_owned());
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
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    let result = (|| -> Result<(), String> {
        while running() {
            pump_messages();
            let mut data = vec![0u8; BUFFER_BYTES];
            fill(&mut data, frames + 1);
            unsafe {
                std::ptr::copy_nonoverlapping(
                    data.as_ptr(),
                    upload_pointer.cast::<u8>(),
                    BUFFER_BYTES,
                );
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
                    &destination,
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                )]);
                list.CopyBufferRegion(&destination, 0, &upload, 0, BUFFER_BYTES as u64);
                list.ResourceBarrier(&[barrier(
                    &destination,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_COMMON,
                )]);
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
        upload.Unmap(0, Some(&read_range));
        let _ = CloseHandle(fence_event);
    }
    result
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
