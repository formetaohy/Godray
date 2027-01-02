use crate::d3d12_support::{
    barrier, create_command_queue, create_device, create_factory, create_render_target_views,
    create_swapchain, set_name, swapchain_targets, upload_buffer,
};
use crate::support::{Window, pump_messages, running};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{BOOL, Interface};

const WIDTH: u32 = 32;
const HEIGHT: u32 = 32;
const FRAMES: usize = 2;
const TILE_BYTES: u64 = 64 * 1024;

fn check_tiled(device: &ID3D12Device) -> Result<(), String> {
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
    unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS,
            (&mut options as *mut D3D12_FEATURE_DATA_D3D12_OPTIONS).cast(),
            std::mem::size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS>() as u32,
        )
    }
    .map_err(|error| format!("tiled resources feature query: {error}"))?;
    if options.TiledResourcesTier == D3D12_TILED_RESOURCES_TIER_NOT_SUPPORTED {
        return Err("tiled resources unsupported: device reports tier 0".to_owned());
    }
    Ok(())
}

fn create_tile_heap(device: &ID3D12Device, tiles: u32, name: &str) -> Result<ID3D12Heap, String> {
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: TILE_BYTES * u64::from(tiles),
        Properties: D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        },
        Alignment: u64::from(D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT),
        Flags: D3D12_HEAP_FLAG_NONE,
    };
    let mut heap: Option<ID3D12Heap> = None;
    unsafe { device.CreateHeap(&desc, &mut heap) }
        .map_err(|error| format!("{name} tile heap: {error}"))?;
    heap.ok_or_else(|| format!("{name} tile heap missing"))
}

fn create_reserved_texture(
    device: &ID3D12Device,
    width: u32,
    height: u32,
    mips: u16,
    name: &str,
) -> Result<ID3D12Resource, String> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: u64::from(width),
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: mips,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE,
        Flags: D3D12_RESOURCE_FLAG_NONE,
    };
    let mut resource: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateReservedResource(&desc, D3D12_RESOURCE_STATE_COMMON, None, &mut resource)
    }
    .map_err(|error| format!("{name} reserved texture: {error}"))?;
    let resource = resource.ok_or_else(|| format!("{name} reserved texture missing"))?;
    set_name(&resource, name);
    Ok(resource)
}

fn update_mappings(
    queue: &ID3D12CommandQueue,
    resource: &ID3D12Resource,
    heap: &ID3D12Heap,
    regions: &[(
        D3D12_TILED_RESOURCE_COORDINATE,
        D3D12_TILE_REGION_SIZE,
        u32,
        u32,
    )],
) {
    let coordinates: Vec<D3D12_TILED_RESOURCE_COORDINATE> =
        regions.iter().map(|entry| entry.0).collect();
    let sizes: Vec<D3D12_TILE_REGION_SIZE> = regions.iter().map(|entry| entry.1).collect();
    let flags = vec![D3D12_TILE_RANGE_FLAG_NONE; regions.len()];
    let offsets: Vec<u32> = regions.iter().map(|entry| entry.2).collect();
    let counts: Vec<u32> = regions.iter().map(|entry| entry.3).collect();
    unsafe {
        queue.UpdateTileMappings(
            resource,
            coordinates.len() as u32,
            Some(coordinates.as_ptr()),
            Some(sizes.as_ptr()),
            heap,
            flags.len() as u32,
            Some(flags.as_ptr()),
            Some(offsets.as_ptr()),
            Some(counts.as_ptr()),
            D3D12_TILE_MAPPING_FLAG_NONE,
        );
    }
}

fn coordinate(x: u32, y: u32, z: u32, subresource: u32) -> D3D12_TILED_RESOURCE_COORDINATE {
    D3D12_TILED_RESOURCE_COORDINATE {
        X: x,
        Y: y,
        Z: z,
        Subresource: subresource,
    }
}

fn box_region(width: u32, height: u16, depth: u16) -> D3D12_TILE_REGION_SIZE {
    D3D12_TILE_REGION_SIZE {
        NumTiles: width * u32::from(height) * u32::from(depth),
        UseBox: BOOL(1),
        Width: width,
        Height: height,
        Depth: depth,
    }
}

fn tiles_region(count: u32) -> D3D12_TILE_REGION_SIZE {
    D3D12_TILE_REGION_SIZE {
        NumTiles: count,
        UseBox: BOOL(0),
        Width: 0,
        Height: 0,
        Depth: 0,
    }
}

fn pattern(size: u64, seed: u32) -> Vec<u8> {
    (0..size as usize)
        .map(|index| ((index.wrapping_mul(17) + seed as usize * 131 + 7) % 251) as u8)
        .collect()
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
    let factory = create_factory()?;
    let device = create_device()?;
    check_tiled(&device)?;
    let queue = create_command_queue(&device)?;
    let swapchain3 = create_swapchain(&factory, &queue, &window, WIDTH, HEIGHT, FRAMES as u32)?;
    let targets = swapchain_targets(&swapchain3, FRAMES as u32)?;
    let (_rtv_heap, rtvs) = create_render_target_views(&device, &targets)?;

    let main_texture = create_reserved_texture(&device, 512, 512, 1, "sparse-main")?;
    let main_heap = create_tile_heap(&device, 8, "sparse-main-heap")?;
    update_mappings(
        &queue,
        &main_texture,
        &main_heap,
        &[(coordinate(0, 0, 0, 0), box_region(4, 2, 1), 0, 8)],
    );

    let mip_texture = create_reserved_texture(&device, 512, 512, 5, "sparse-mips")?;
    let mip_heap = create_tile_heap(&device, 22, "sparse-mips-heap")?;
    update_mappings(
        &queue,
        &mip_texture,
        &mip_heap,
        &[
            (coordinate(0, 0, 0, 0), box_region(4, 4, 1), 0, 16),
            (coordinate(0, 0, 0, 1), box_region(2, 2, 1), 16, 4),
            (coordinate(0, 0, 0, 2), box_region(1, 1, 1), 20, 1),
            (coordinate(0, 0, 0, 3), tiles_region(1), 21, 1),
        ],
    );

    let main_upload = upload_buffer(&device, &pattern(TILE_BYTES * 8, 1), "sparse-main-upload")?;
    let frame_upload_a = upload_buffer(&device, &pattern(TILE_BYTES, 2), "sparse-frame-upload-a")?;
    let frame_upload_b = upload_buffer(&device, &pattern(TILE_BYTES, 5), "sparse-frame-upload-b")?;
    let mip_upload = upload_buffer(&device, &pattern(TILE_BYTES * 21, 3), "sparse-mip-upload")?;
    let mip_geometry = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: 512,
        Height: 512,
        DepthOrArraySize: 1,
        MipLevels: 5,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE,
        Flags: D3D12_RESOURCE_FLAG_NONE,
    };
    let mut packed_footprints = [D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); 2];
    let mut packed_rows = [0u32; 2];
    let mut packed_row_sizes = [0u64; 2];
    let mut packed_total = 0u64;
    unsafe {
        device.GetCopyableFootprints(
            &mip_geometry,
            3,
            2,
            0,
            Some(packed_footprints.as_mut_ptr()),
            Some(packed_rows.as_mut_ptr()),
            Some(packed_row_sizes.as_mut_ptr()),
            Some(&mut packed_total),
        );
    }
    if packed_total == u64::MAX {
        return Err("GetCopyableFootprints rejected the reserved texture mip tail".to_owned());
    }
    let packed_upload = upload_buffer(&device, &pattern(packed_total, 4), "sparse-packed-upload")?;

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
    unsafe { list.Close() }.map_err(|error| format!("initial close: {error}"))?;
    let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
        .map_err(|error| format!("fence: {error}"))?;
    let fence_event = unsafe { CreateEventW(None, false, false, None) }
        .map_err(|error| format!("event: {error}"))?;
    let mut fence_value = 0u64;
    let wait = |fence_value: u64| -> Result<(), String> {
        unsafe {
            queue
                .Signal(&fence, fence_value)
                .map_err(|error| format!("signal: {error}"))?;
            if fence.GetCompletedValue() < fence_value {
                fence
                    .SetEventOnCompletion(fence_value, fence_event)
                    .map_err(|error| format!("fence wait: {error}"))?;
                WaitForSingleObject(fence_event, 10_000);
            }
        }
        Ok(())
    };

    unsafe {
        list.Reset(&allocators[0], None::<&ID3D12PipelineState>)
            .map_err(|error| format!("list reset: {error}"))?;
        list.ResourceBarrier(&[barrier(
            &main_texture,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_STATE_COPY_DEST,
        )]);
        list.CopyTiles(
            &main_texture,
            &coordinate(0, 0, 0, 0),
            &box_region(4, 2, 1),
            &main_upload,
            0,
            D3D12_TILE_COPY_FLAG_LINEAR_BUFFER_TO_SWIZZLED_TILED_RESOURCE,
        );
        list.ResourceBarrier(&[barrier(
            &main_texture,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_COMMON,
        )]);
        list.ResourceBarrier(&[barrier(
            &mip_texture,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_STATE_COPY_DEST,
        )]);
        list.CopyTiles(
            &mip_texture,
            &coordinate(0, 0, 0, 0),
            &box_region(4, 4, 1),
            &mip_upload,
            0,
            D3D12_TILE_COPY_FLAG_LINEAR_BUFFER_TO_SWIZZLED_TILED_RESOURCE,
        );
        list.CopyTiles(
            &mip_texture,
            &coordinate(0, 0, 0, 1),
            &box_region(2, 2, 1),
            &mip_upload,
            16 * TILE_BYTES,
            D3D12_TILE_COPY_FLAG_LINEAR_BUFFER_TO_SWIZZLED_TILED_RESOURCE,
        );
        list.CopyTiles(
            &mip_texture,
            &coordinate(0, 0, 0, 2),
            &box_region(1, 1, 1),
            &mip_upload,
            20 * TILE_BYTES,
            D3D12_TILE_COPY_FLAG_LINEAR_BUFFER_TO_SWIZZLED_TILED_RESOURCE,
        );
        for (index, footprint) in packed_footprints.iter().enumerate() {
            let mut destination = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::ManuallyDrop::new(Some(mip_texture.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                ..Default::default()
            };
            destination.Anonymous.SubresourceIndex = 3 + index as u32;
            let mut source = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::ManuallyDrop::new(Some(packed_upload.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                ..Default::default()
            };
            source.Anonymous.PlacedFootprint = *footprint;
            list.CopyTextureRegion(&destination, 0, 0, 0, &source, None);
        }
        list.ResourceBarrier(&[barrier(
            &mip_texture,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_COMMON,
        )]);
        list.Close()
            .map_err(|error| format!("close setup: {error}"))?;
        let command_list: ID3D12CommandList = list
            .cast()
            .map_err(|error| format!("cast setup: {error}"))?;
        queue.ExecuteCommandLists(&[Some(command_list)]);
    }
    fence_value += 1;
    wait(fence_value)?;

    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    let result = (|| -> Result<(), String> {
        while running() {
            pump_messages();
            let index = unsafe { swapchain3.GetCurrentBackBufferIndex() } as usize;
            let allocator = &allocators[index];
            let clear = [0.1f32, 0.4, 0.7, 1.0];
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
                list.ClearRenderTargetView(rtvs[index], &clear, None);
                list.ResourceBarrier(&[barrier(
                    &targets[index],
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    D3D12_RESOURCE_STATE_PRESENT,
                )]);
                list.ResourceBarrier(&[barrier(
                    &main_texture,
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                )]);
                let frame_upload = if frames.is_multiple_of(2) {
                    &frame_upload_a
                } else {
                    &frame_upload_b
                };
                list.CopyTiles(
                    &main_texture,
                    &coordinate(0, 0, 0, 0),
                    &tiles_region(1),
                    frame_upload,
                    0,
                    D3D12_TILE_COPY_FLAG_LINEAR_BUFFER_TO_SWIZZLED_TILED_RESOURCE,
                );
                list.ResourceBarrier(&[barrier(
                    &main_texture,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_COMMON,
                )]);
                list.Close().map_err(|error| format!("close: {error}"))?;
                let command_list: ID3D12CommandList =
                    list.cast().map_err(|error| format!("cast: {error}"))?;
                queue.ExecuteCommandLists(&[Some(command_list)]);
            }
            fence_value += 1;
            wait(fence_value)?;
            let present = unsafe { swapchain3.Present(1, DXGI_PRESENT(0)) };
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
    unsafe {
        let _ = CloseHandle(fence_event);
    }
    result
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
