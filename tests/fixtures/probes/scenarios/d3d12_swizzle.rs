use crate::d3d12_support::{
    barrier, create_command_queue, create_device, create_factory, create_render_target_views,
    create_swapchain, swapchain_targets,
};
use crate::support::{Window, pump_messages, running};
use std::ffi::c_void;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::Interface;

const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
const FRAMES: usize = 2;
const ROW_BYTES: u32 = WIDTH * 4;
const CANONICAL_BYTES: usize = (ROW_BYTES * HEIGHT) as usize;
const SWIZZLED_BYTES: usize = 65536;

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
    let factory = create_factory()?;
    let device = create_device()?;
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
    let queue = create_command_queue(&device)?;
    let swapchain3 = create_swapchain(&factory, &queue, &window, WIDTH, HEIGHT, FRAMES as u32)?;
    let targets = swapchain_targets(&swapchain3, FRAMES as u32)?;
    let (_rtv_heap, rtvs) = create_render_target_views(&device, &targets)?;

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
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    while running() {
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

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
