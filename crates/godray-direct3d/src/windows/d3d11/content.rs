use std::ffi::c_void;
use std::mem::ManuallyDrop;

use godray_image::PixelFormat;
use godray_model::direct3d::Box3D;
use godray_model::direct3d11 as md;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::{IDXGIKeyedMutex, IDXGIKeyedMutex_Vtbl};
use windows::core::{GUID, HRESULT, Interface};

use super::translate::{
    buffer_desc_to_windows, texture1d_desc_to_windows, texture2d_desc_to_windows,
    texture3d_desc_to_windows,
};
use crate::d3d11::{PlanarLayout, planar_layout, resource_layout, resource_slices};

unsafe fn resource_view(pointer: *mut c_void) -> ManuallyDrop<ID3D11Resource> {
    ManuallyDrop::new(unsafe { ID3D11Resource::from_raw(pointer) })
}

fn concrete_format(format: u32, depth_stencil: bool) -> u32 {
    if !PixelFormat::dxgi_code_is_typeless(format) {
        return format;
    }
    match format {
        39 if depth_stencil => 40,
        53 if depth_stencil => 55,
        other => PixelFormat::from_dxgi_code(other)
            .and_then(PixelFormat::dxgi_code)
            .unwrap_or(other),
    }
}

pub(super) fn staging_desc(desc: &md::ResourceDesc) -> (&'static str, md::ResourceDesc) {
    match &desc.kind {
        md::ResourceKind::Buffer(buffer) => {
            let mut staging = *buffer;
            staging.usage = D3D11_USAGE_STAGING.0 as u32;
            staging.bind_flags = 0;
            staging.cpu_access_flags = D3D11_CPU_ACCESS_READ.0 as u32;
            staging.misc_flags = 0;
            staging.structure_byte_stride = 0;
            (
                "buffer",
                md::ResourceDesc {
                    kind: md::ResourceKind::Buffer(staging),
                    initial: None,
                },
            )
        }
        md::ResourceKind::Texture1D(texture) => {
            let mut staging = *texture;
            staging.usage = D3D11_USAGE_STAGING.0 as u32;
            staging.bind_flags = 0;
            staging.cpu_access_flags = D3D11_CPU_ACCESS_READ.0 as u32;
            staging.misc_flags = 0;
            staging.format = concrete_format(texture.format, texture.bind_flags & 0x40 != 0);
            (
                "texture1d",
                md::ResourceDesc {
                    kind: md::ResourceKind::Texture1D(staging),
                    initial: None,
                },
            )
        }
        md::ResourceKind::Texture2D(texture) => {
            let mut staging = *texture;
            staging.usage = D3D11_USAGE_STAGING.0 as u32;
            staging.bind_flags = 0;
            staging.cpu_access_flags = D3D11_CPU_ACCESS_READ.0 as u32;
            staging.misc_flags = 0;
            staging.layout = md::TEXTURE_LAYOUT_UNDEFINED;
            staging.format = concrete_format(texture.format, texture.bind_flags & 0x40 != 0);
            (
                "texture2d",
                md::ResourceDesc {
                    kind: md::ResourceKind::Texture2D(staging),
                    initial: None,
                },
            )
        }
        md::ResourceKind::Texture3D(texture) => {
            let mut staging = *texture;
            staging.usage = D3D11_USAGE_STAGING.0 as u32;
            staging.bind_flags = 0;
            staging.cpu_access_flags = D3D11_CPU_ACCESS_READ.0 as u32;
            staging.misc_flags = 0;
            staging.layout = md::TEXTURE_LAYOUT_UNDEFINED;
            staging.format = concrete_format(texture.format, texture.bind_flags & 0x40 != 0);
            (
                "texture3d",
                md::ResourceDesc {
                    kind: md::ResourceKind::Texture3D(staging),
                    initial: None,
                },
            )
        }
    }
}

unsafe fn create_resource(
    device: &ID3D11Device,
    desc: &md::ResourceDesc,
) -> Result<ID3D11Resource, String> {
    match &desc.kind {
        md::ResourceKind::Buffer(buffer) => {
            let windows_desc = buffer_desc_to_windows(buffer);
            let mut resource: Option<ID3D11Buffer> = None;
            unsafe {
                device
                    .CreateBuffer(&windows_desc, None, Some(&mut resource))
                    .map_err(|error| format!("CreateBuffer failed: {error}"))?;
            }
            let resource = resource.ok_or_else(|| "CreateBuffer returned no buffer".to_owned())?;
            Ok(ID3D11Resource::from(resource))
        }
        md::ResourceKind::Texture1D(texture) => {
            let windows_desc = texture1d_desc_to_windows(texture);
            let mut resource: Option<ID3D11Texture1D> = None;
            unsafe {
                device
                    .CreateTexture1D(&windows_desc, None, Some(&mut resource))
                    .map_err(|error| format!("CreateTexture1D failed: {error}"))?;
            }
            let resource =
                resource.ok_or_else(|| "CreateTexture1D returned no texture".to_owned())?;
            Ok(ID3D11Resource::from(resource))
        }
        md::ResourceKind::Texture2D(texture) => {
            let windows_desc = texture2d_desc_to_windows(texture);
            let mut resource: Option<ID3D11Texture2D> = None;
            unsafe {
                device
                    .CreateTexture2D(&windows_desc, None, Some(&mut resource))
                    .map_err(|error| format!("CreateTexture2D failed: {error}"))?;
            }
            let resource =
                resource.ok_or_else(|| "CreateTexture2D returned no texture".to_owned())?;
            Ok(ID3D11Resource::from(resource))
        }
        md::ResourceKind::Texture3D(texture) => {
            let windows_desc = texture3d_desc_to_windows(texture);
            let mut resource: Option<ID3D11Texture3D> = None;
            unsafe {
                device
                    .CreateTexture3D(&windows_desc, None, Some(&mut resource))
                    .map_err(|error| format!("CreateTexture3D failed: {error}"))?;
            }
            let resource =
                resource.ok_or_else(|| "CreateTexture3D returned no texture".to_owned())?;
            Ok(ID3D11Resource::from(resource))
        }
    }
}

unsafe fn create_staging(
    device: &ID3D11Device,
    desc: &md::ResourceDesc,
) -> Result<ID3D11Resource, String> {
    let (_, staging) = staging_desc(desc);
    unsafe { create_resource(device, &staging) }
}

pub(super) fn content_readable(desc: &md::ResourceDesc) -> bool {
    !is_tile_pool(desc)
}

pub(super) fn is_tile_pool(desc: &md::ResourceDesc) -> bool {
    matches!(
        &desc.kind,
        md::ResourceKind::Buffer(buffer)
            if buffer.misc_flags & D3D11_RESOURCE_MISC_TILE_POOL.0 as u32 != 0
    )
}

pub(super) fn snapshot_supported(desc: &md::ResourceDesc) -> bool {
    content_readable(desc) || is_tile_pool(desc)
}

const TILE_BYTES: u64 = 65536;
const POOL_SNAPSHOT_TILES: u32 = 32;

fn resource_misc_flags(desc: &md::ResourceDesc) -> u32 {
    match &desc.kind {
        md::ResourceKind::Buffer(value) => value.misc_flags,
        md::ResourceKind::Texture1D(value) => value.misc_flags,
        md::ResourceKind::Texture2D(value) => value.misc_flags,
        md::ResourceKind::Texture3D(value) => value.misc_flags,
    }
}

fn query_keyed_mutex(inner: *mut c_void) -> Option<IDXGIKeyedMutex> {
    let original = unsafe { *(inner as *const *const usize) };
    let query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
        unsafe { std::mem::transmute(*original) };
    let mut output: *mut c_void = std::ptr::null_mut();
    let result = unsafe { query(inner, &IDXGIKeyedMutex::IID, &mut output) };
    if result.0 < 0 || output.is_null() {
        None
    } else {
        Some(unsafe { IDXGIKeyedMutex::from_raw(output) })
    }
}

fn create_raw_buffer(
    device: &ID3D11Device,
    desc: &D3D11_BUFFER_DESC,
    what: &str,
) -> Result<ID3D11Buffer, String> {
    let mut buffer: Option<ID3D11Buffer> = None;
    unsafe { device.CreateBuffer(desc, None, Some(&mut buffer)) }
        .map_err(|error| format!("Direct3D 11 {what} creation failed: {error}"))?;
    buffer.ok_or_else(|| format!("Direct3D 11 {what} creation returned no buffer"))
}

fn tile_pool_tiles(byte_width: u64, what: &str) -> Result<u32, String> {
    if !byte_width.is_multiple_of(TILE_BYTES) {
        return Err(format!(
            "Direct3D 11 tile pool {what} {byte_width} is not a multiple of {TILE_BYTES}"
        ));
    }
    u32::try_from(byte_width / TILE_BYTES)
        .map_err(|_| format!("Direct3D 11 tile pool {what} has too many tiles"))
}

unsafe fn map_snapshot_mirror(
    context_raw: *mut c_void,
    vtable: &ID3D11DeviceContext2_Vtbl,
    mirror: *mut c_void,
    pool: *mut c_void,
    pool_tile_start: u32,
    tile_count: u32,
) -> Result<(), String> {
    let start = D3D11_TILED_RESOURCE_COORDINATE {
        X: 0,
        Y: 0,
        Z: 0,
        Subresource: 0,
    };
    let size = D3D11_TILE_REGION_SIZE {
        NumTiles: tile_count,
        bUseBox: windows::core::BOOL(0),
        Width: 0,
        Height: 0,
        Depth: 0,
    };
    let result = unsafe {
        (vtable.UpdateTileMappings)(
            context_raw,
            mirror,
            1,
            &start,
            &size,
            pool,
            1,
            std::ptr::null(),
            &pool_tile_start,
            &tile_count,
            0,
        )
    };
    if result.0 < 0 {
        return Err(format!(
            "Direct3D 11 tile pool snapshot mapping failed with 0x{:08x}",
            result.0
        ));
    }
    Ok(())
}

unsafe fn clear_snapshot_mirror(
    context_raw: *mut c_void,
    vtable: &ID3D11DeviceContext2_Vtbl,
    mirror: *mut c_void,
) -> Result<(), String> {
    let null_range = D3D11_TILE_RANGE_NULL.0 as u32;
    let result = unsafe {
        (vtable.UpdateTileMappings)(
            context_raw,
            mirror,
            1,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            1,
            &null_range,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    if result.0 < 0 {
        return Err(format!(
            "Direct3D 11 tile pool snapshot cleanup failed with 0x{:08x}",
            result.0
        ));
    }
    Ok(())
}

pub(super) unsafe fn read_tile_pool(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    resource: *mut c_void,
    byte_width: u64,
) -> Result<Vec<u8>, String> {
    let total_tiles = tile_pool_tiles(byte_width, "size")?;
    if total_tiles == 0 {
        return Ok(Vec::new());
    }
    let context2 = context.cast::<ID3D11DeviceContext2>().map_err(|error| {
        format!("Direct3D 11 tile pool snapshot requires ID3D11DeviceContext2: {error}")
    })?;
    let context_raw = Interface::as_raw(&context2);
    let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext2_Vtbl) };
    let context_vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
    let chunk_tiles = total_tiles.min(POOL_SNAPSHOT_TILES);
    let chunk_bytes = chunk_tiles * TILE_BYTES as u32;
    let staging = create_raw_buffer(
        device,
        &D3D11_BUFFER_DESC {
            ByteWidth: chunk_bytes,
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
            StructureByteStride: 0,
        },
        "tile pool staging buffer",
    )?;
    let mirror = create_raw_buffer(
        device,
        &D3D11_BUFFER_DESC {
            ByteWidth: chunk_bytes,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_TILED.0 | D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS.0)
                as u32,
            StructureByteStride: 0,
        },
        "tile pool mirror buffer",
    )?;
    let staging_resource = unsafe { resource_view(Interface::as_raw(&staging)) };
    let mut data = vec![
        0u8;
        usize::try_from(byte_width).map_err(|_| {
            "Direct3D 11 tile pool snapshot size does not fit this host".to_owned()
        })?
    ];
    let outcome = (|| -> Result<(), String> {
        let mut tile = 0u32;
        while tile < total_tiles {
            let count = (total_tiles - tile).min(chunk_tiles);
            unsafe {
                map_snapshot_mirror(
                    context_raw,
                    vtable,
                    Interface::as_raw(&mirror),
                    resource,
                    tile,
                    count,
                )?;
                (context_vtable.CopyResource)(
                    context_raw,
                    Interface::as_raw(&*staging_resource),
                    Interface::as_raw(&mirror),
                );
            }
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe {
                context
                    .Map(&*staging_resource, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .map_err(|error| {
                        format!("Direct3D 11 tile pool staging buffer Map failed: {error}")
                    })?;
            }
            let bytes = usize::try_from(u64::from(count) * TILE_BYTES)
                .map_err(|_| "Direct3D 11 tile pool snapshot chunk overflow".to_owned())?;
            let start = usize::try_from(u64::from(tile) * TILE_BYTES)
                .map_err(|_| "Direct3D 11 tile pool snapshot offset overflow".to_owned())?;
            if mapped.pData.is_null() {
                unsafe { context.Unmap(&*staging_resource, 0) };
                return Err("Direct3D 11 tile pool staging buffer Map returned null".to_owned());
            }
            let source = unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), bytes) };
            data[start..start + bytes].copy_from_slice(source);
            unsafe { context.Unmap(&*staging_resource, 0) };
            tile += count;
        }
        Ok(())
    })();
    let cleanup = unsafe { clear_snapshot_mirror(context_raw, vtable, Interface::as_raw(&mirror)) };
    outcome?;
    cleanup?;
    Ok(data)
}

pub(super) unsafe fn write_tile_pool(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    resource: *mut c_void,
    byte_width: u64,
    data: &[u8],
) -> Result<(), String> {
    if data.len() as u64 != byte_width {
        return Err(format!(
            "Direct3D 11 tile pool content has {} bytes, expected {byte_width}",
            data.len()
        ));
    }
    let total_tiles = tile_pool_tiles(byte_width, "size")?;
    if total_tiles == 0 {
        return Ok(());
    }
    let context2 = context.cast::<ID3D11DeviceContext2>().map_err(|error| {
        format!("Direct3D 11 tile pool restore requires ID3D11DeviceContext2: {error}")
    })?;
    let context_raw = Interface::as_raw(&context2);
    let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext2_Vtbl) };
    let chunk_tiles = total_tiles.min(POOL_SNAPSHOT_TILES);
    let chunk_bytes = chunk_tiles * TILE_BYTES as u32;
    let mirror = create_raw_buffer(
        device,
        &D3D11_BUFFER_DESC {
            ByteWidth: chunk_bytes,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_TILED.0 | D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS.0)
                as u32,
            StructureByteStride: 0,
        },
        "tile pool restore buffer",
    )?;
    let outcome = (|| -> Result<(), String> {
        let mut tile = 0u32;
        while tile < total_tiles {
            let count = (total_tiles - tile).min(chunk_tiles);
            unsafe {
                map_snapshot_mirror(
                    context_raw,
                    vtable,
                    Interface::as_raw(&mirror),
                    resource,
                    tile,
                    count,
                )?;
            }
            let start_byte = usize::try_from(u64::from(tile) * TILE_BYTES)
                .map_err(|_| "Direct3D 11 tile pool restore offset overflow".to_owned())?;
            let bytes = usize::try_from(u64::from(count) * TILE_BYTES)
                .map_err(|_| "Direct3D 11 tile pool restore chunk overflow".to_owned())?;
            let start = D3D11_TILED_RESOURCE_COORDINATE {
                X: 0,
                Y: 0,
                Z: 0,
                Subresource: 0,
            };
            let size = D3D11_TILE_REGION_SIZE {
                NumTiles: count,
                bUseBox: windows::core::BOOL(0),
                Width: 0,
                Height: 0,
                Depth: 0,
            };
            unsafe {
                (vtable.UpdateTiles)(
                    context_raw,
                    Interface::as_raw(&mirror),
                    &start,
                    &size,
                    data[start_byte..start_byte + bytes].as_ptr().cast(),
                    0,
                );
            }
            tile += count;
        }
        Ok(())
    })();
    let cleanup = unsafe { clear_snapshot_mirror(context_raw, vtable, Interface::as_raw(&mirror)) };
    outcome?;
    cleanup?;
    Ok(())
}

pub(super) unsafe fn read_contents_keyed(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    resource: *mut c_void,
    desc: &md::ResourceDesc,
    key: u64,
    held: bool,
) -> Result<Vec<u8>, String> {
    let has_keyed_mutex =
        resource_misc_flags(desc) & D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX.0 as u32 != 0;
    let mutex = if has_keyed_mutex && !held {
        query_keyed_mutex(resource)
    } else {
        None
    };
    let Some(mutex) = mutex else {
        return unsafe { read_contents(device, context, resource, desc) };
    };
    let raw = Interface::as_raw(&mutex);
    let vtable = unsafe { &**(raw as *const *const IDXGIKeyedMutex_Vtbl) };
    let acquired = unsafe { (vtable.AcquireSync)(raw, key, 0) };
    if acquired.0 < 0 {
        return Err(format!(
            "Direct3D 11 could not acquire keyed mutex key {key} to read content: 0x{:08x}",
            acquired.0
        ));
    }
    let outcome = unsafe { read_contents(device, context, resource, desc) };
    let released = unsafe { (vtable.ReleaseSync)(raw, key) };
    if released.0 < 0 && outcome.is_ok() {
        return Err(format!(
            "Direct3D 11 could not release keyed mutex key {key} after reading content: 0x{:08x}",
            released.0
        ));
    }
    outcome
}

unsafe fn read_planar_contents(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    resource: *mut c_void,
    desc: &md::ResourceDesc,
    layout: &PlanarLayout,
) -> Result<Vec<u8>, String> {
    let staging = unsafe { create_staging(device, desc)? };
    let source = unsafe { resource_view(resource) };
    unsafe { context.CopyResource(&staging, &*source) };
    let total = usize::try_from(layout.total_bytes)
        .map_err(|_| "Direct3D 11 planar content size does not fit this host".to_owned())?;
    let mut result = vec![0u8; total];
    for layer in 0..layout.layers {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            context
                .Map(&staging, layer, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|error| {
                    format!("Direct3D 11 planar staging layer {layer} Map failed: {error}")
                })?;
        }
        let outcome = if mapped.pData.is_null() {
            Err(format!(
                "Direct3D 11 planar staging layer {layer} Map returned a null pointer"
            ))
        } else {
            layout
                .native_layer_size(mapped.RowPitch)
                .and_then(|needed| {
                    let mapped_data =
                        unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), needed) };
                    layout.pack_layer(layer, mapped_data, mapped.RowPitch, &mut result)
                })
        };
        unsafe { context.Unmap(&staging, layer) };
        outcome?;
    }
    Ok(result)
}

unsafe fn write_planar_contents(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    resource: *mut c_void,
    desc: &md::ResourceDesc,
    layout: &PlanarLayout,
    data: &[u8],
) -> Result<(), String> {
    if data.len() as u64 != layout.total_bytes {
        return Err(format!(
            "Direct3D 11 planar texture content has {} bytes, expected {}",
            data.len(),
            layout.total_bytes
        ));
    }
    let md::ResourceKind::Texture2D(texture) = &desc.kind else {
        return Err("Direct3D 11 planar resource is not a texture2d".to_owned());
    };
    let view = unsafe { resource_view(resource) };
    if texture.usage == D3D11_USAGE_IMMUTABLE.0 as u32 {
        return Ok(());
    }
    if texture.usage == D3D11_USAGE_DYNAMIC.0 as u32
        || texture.usage == D3D11_USAGE_STAGING.0 as u32
    {
        if texture.cpu_access_flags & D3D11_CPU_ACCESS_WRITE.0 as u32 == 0 {
            return Ok(());
        }
        let map_type = if texture.usage == D3D11_USAGE_DYNAMIC.0 as u32 {
            D3D11_MAP_WRITE_DISCARD
        } else {
            D3D11_MAP_WRITE
        };
        for layer in 0..layout.layers {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe {
                context
                    .Map(&*view, layer, map_type, 0, Some(&mut mapped))
                    .map_err(|error| {
                        format!("Direct3D 11 planar layer {layer} Map failed: {error}")
                    })?;
            }
            let outcome = if mapped.pData.is_null() {
                Err(format!(
                    "Direct3D 11 planar layer {layer} Map returned a null pointer"
                ))
            } else {
                layout
                    .native_layer_size(mapped.RowPitch)
                    .and_then(|needed| {
                        let mapped_data = unsafe {
                            std::slice::from_raw_parts_mut(mapped.pData.cast::<u8>(), needed)
                        };
                        layout.unpack_layer(layer, data, mapped.RowPitch, mapped_data)
                    })
            };
            unsafe { context.Unmap(&*view, layer) };
            outcome?;
        }
        return Ok(());
    }
    let mut staging_desc = *texture;
    staging_desc.usage = D3D11_USAGE_STAGING.0 as u32;
    staging_desc.bind_flags = 0;
    staging_desc.cpu_access_flags = D3D11_CPU_ACCESS_WRITE.0 as u32;
    staging_desc.misc_flags = 0;
    staging_desc.layout = md::TEXTURE_LAYOUT_UNDEFINED;
    let windows_desc = texture2d_desc_to_windows(&staging_desc);
    let mut staging: Option<ID3D11Texture2D> = None;
    unsafe {
        device
            .CreateTexture2D(&windows_desc, None, Some(&mut staging))
            .map_err(|error| format!("CreateTexture2D planar staging failed: {error}"))?;
    }
    let staging =
        staging.ok_or_else(|| "CreateTexture2D planar staging returned no texture".to_owned())?;
    let staging_resource = ID3D11Resource::from(staging);
    for layer in 0..layout.layers {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            context
                .Map(
                    &staging_resource,
                    layer,
                    D3D11_MAP_WRITE,
                    0,
                    Some(&mut mapped),
                )
                .map_err(|error| {
                    format!("Direct3D 11 planar staging layer {layer} Map failed: {error}")
                })?;
        }
        let outcome = if mapped.pData.is_null() {
            Err(format!(
                "Direct3D 11 planar staging layer {layer} Map returned a null pointer"
            ))
        } else {
            layout
                .native_layer_size(mapped.RowPitch)
                .and_then(|needed| {
                    let mapped_data = unsafe {
                        std::slice::from_raw_parts_mut(mapped.pData.cast::<u8>(), needed)
                    };
                    layout.unpack_layer(layer, data, mapped.RowPitch, mapped_data)
                })
        };
        unsafe { context.Unmap(&staging_resource, layer) };
        outcome?;
    }
    unsafe { context.CopyResource(&*view, &staging_resource) };
    Ok(())
}

pub(super) unsafe fn read_pixel(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    resource: *mut c_void,
    desc: &md::ResourceDesc,
    subresource: u32,
    x: u32,
    y: u32,
) -> Result<Vec<u8>, String> {
    let md::ResourceKind::Texture2D(texture) = &desc.kind else {
        return Err("Direct3D 11 pixel probe requires a 2D texture".to_owned());
    };
    if texture.sample_count > 1 {
        return Err("Direct3D 11 pixel probe does not support multisampled textures".to_owned());
    }
    if planar_layout(&desc.kind)?.is_some() {
        return Err("Direct3D 11 pixel probe does not support planar textures".to_owned());
    }
    let format = desc
        .kind
        .pixel_format()
        .ok_or_else(|| "Direct3D 11 pixel probe format has no pixel layout".to_owned())?;
    let block = format.block();
    if block.width != 1 || block.height != 1 {
        return Err("Direct3D 11 pixel probe does not support block compressed formats".to_owned());
    }
    let slices = resource_layout(&desc.kind)?;
    let slice = slices
        .iter()
        .find(|slice| slice.subresource == subresource)
        .ok_or_else(|| format!("Direct3D 11 subresource {subresource} is out of range"))?;
    if x >= slice.width || y >= slice.height {
        return Err(format!(
            "Direct3D 11 pixel {x},{y} lies outside {}x{}",
            slice.width, slice.height
        ));
    }
    let (_, mut probe) = staging_desc(desc);
    let md::ResourceKind::Texture2D(probe_texture) = &mut probe.kind else {
        unreachable!("staging texture stays a 2D texture")
    };
    probe_texture.width = 1;
    probe_texture.height = 1;
    probe_texture.mip_levels = 1;
    probe_texture.array_size = 1;
    let staging = unsafe { create_resource(device, &probe)? };
    let source = unsafe { resource_view(resource) };
    let region = D3D11_BOX {
        left: x,
        top: y,
        front: 0,
        right: x + 1,
        bottom: y + 1,
        back: 1,
    };
    unsafe {
        context.CopySubresourceRegion(&staging, 0, 0, 0, 0, &*source, subresource, Some(&region));
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|error| format!("pixel staging Map failed: {error}"))?;
    }
    let bytes = format_row_bytes(&desc.kind, 1)? as usize;
    let data = unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), bytes) }.to_vec();
    unsafe { context.Unmap(&staging, 0) };
    Ok(data)
}

pub(super) unsafe fn read_contents(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    resource: *mut c_void,
    desc: &md::ResourceDesc,
) -> Result<Vec<u8>, String> {
    if let md::ResourceKind::Texture2D(texture) = &desc.kind
        && texture.sample_count > 1
    {
        return super::msaa::read_contents(device, context, resource, desc);
    }
    if let Some(layout) = planar_layout(&desc.kind)? {
        return unsafe { read_planar_contents(device, context, resource, desc, &layout) };
    }
    let staging = unsafe { create_staging(device, desc)? };
    let source = unsafe { resource_view(resource) };
    match &desc.kind {
        md::ResourceKind::Buffer(buffer) => {
            unsafe { context.CopyResource(&staging, &*source) };
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe {
                context
                    .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .map_err(|error| format!("staging buffer Map failed: {error}"))?;
            }
            let data = if buffer.byte_width == 0 {
                Vec::new()
            } else {
                unsafe {
                    std::slice::from_raw_parts(
                        mapped.pData.cast::<u8>(),
                        buffer.byte_width as usize,
                    )
                }
                .to_vec()
            };
            unsafe { context.Unmap(&staging, 0) };
            Ok(data)
        }
        kind => {
            let slices = resource_layout(kind)?;
            let total = slices
                .last()
                .map_or(0, |slice| (slice.offset + slice.len) as usize);
            let mut result = vec![0u8; total];
            for slice in &slices {
                unsafe {
                    context.CopySubresourceRegion(
                        &staging,
                        slice.subresource,
                        0,
                        0,
                        0,
                        &*source,
                        slice.subresource,
                        None,
                    );
                }
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                unsafe {
                    context
                        .Map(
                            &staging,
                            slice.subresource,
                            D3D11_MAP_READ,
                            0,
                            Some(&mut mapped),
                        )
                        .map_err(|error| {
                            format!(
                                "staging texture subresource {} Map failed: {error}",
                                slice.subresource
                            )
                        })?;
                }
                let start = slice.offset as usize;
                for layer in 0..slice.depth as usize {
                    for row in 0..slice.rows as usize {
                        let destination =
                            start + (layer * slice.rows as usize + row) * slice.row_bytes as usize;
                        let source_row = unsafe {
                            mapped.pData.cast::<u8>().add(
                                layer * mapped.DepthPitch as usize + row * mapped.RowPitch as usize,
                            )
                        };
                        unsafe {
                            std::ptr::copy_nonoverlapping(
                                source_row,
                                result.as_mut_ptr().add(destination),
                                slice.row_bytes as usize,
                            );
                        }
                    }
                }
                unsafe { context.Unmap(&staging, slice.subresource) };
            }
            Ok(result)
        }
    }
}

pub(super) unsafe fn write_contents(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    resource: *mut c_void,
    desc: &md::ResourceDesc,
    data: &[u8],
) -> Result<(), String> {
    let (usage, cpu_access_flags) = usage_of(&desc.kind);
    if usage == D3D11_USAGE_STAGING.0 as u32
        && cpu_access_flags & D3D11_CPU_ACCESS_WRITE.0 as u32 == 0
    {
        let mut source_desc = desc.clone();
        set_usage(&mut source_desc.kind, D3D11_USAGE_DEFAULT.0 as u32);
        let source = unsafe { create_resource(device, &source_desc)? };
        unsafe {
            write_contents(
                device,
                context,
                Interface::as_raw(&source),
                &source_desc,
                data,
            )?
        };
        let destination = unsafe { resource_view(resource) };
        let source_view = unsafe { resource_view(Interface::as_raw(&source)) };
        unsafe { context.CopyResource(&*destination, &*source_view) };
        return Ok(());
    }
    if let md::ResourceKind::Texture2D(texture) = &desc.kind
        && texture.sample_count > 1
    {
        return super::msaa::write_contents(device, context, resource, desc, data);
    }
    if let Some(layout) = planar_layout(&desc.kind)? {
        return unsafe { write_planar_contents(device, context, resource, desc, &layout, data) };
    }
    let view = unsafe { resource_view(resource) };
    match &desc.kind {
        md::ResourceKind::Buffer(buffer) => {
            if buffer.byte_width as usize != data.len() {
                return Err(format!(
                    "Direct3D 11 buffer content has {} bytes, expected {}",
                    data.len(),
                    buffer.byte_width
                ));
            }
            if buffer.usage == D3D11_USAGE_IMMUTABLE.0 as u32 {
                return Ok(());
            }
            if buffer.usage == D3D11_USAGE_DYNAMIC.0 as u32 {
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                unsafe {
                    context
                        .Map(&*view, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
                        .map_err(|error| format!("dynamic buffer Map failed: {error}"))?;
                }
                if !data.is_empty() {
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            data.as_ptr(),
                            mapped.pData.cast::<u8>(),
                            data.len(),
                        );
                    }
                }
                unsafe { context.Unmap(&*view, 0) };
                return Ok(());
            }
            if buffer.usage == D3D11_USAGE_STAGING.0 as u32 {
                let map_type = if buffer.cpu_access_flags & D3D11_CPU_ACCESS_WRITE.0 as u32 != 0 {
                    D3D11_MAP_WRITE
                } else {
                    return Ok(());
                };
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                unsafe {
                    context
                        .Map(&*view, 0, map_type, 0, Some(&mut mapped))
                        .map_err(|error| format!("staging buffer Map failed: {error}"))?;
                }
                if !data.is_empty() {
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            data.as_ptr(),
                            mapped.pData.cast::<u8>(),
                            data.len(),
                        );
                    }
                }
                unsafe { context.Unmap(&*view, 0) };
                return Ok(());
            }
            unsafe {
                context.UpdateSubresource(&*view, 0, None, data.as_ptr().cast::<c_void>(), 0, 0);
            }
            Ok(())
        }
        kind => {
            let (usage, cpu_access_flags) = usage_of(kind);
            if usage == D3D11_USAGE_IMMUTABLE.0 as u32 {
                return Ok(());
            }
            let slices = resource_slices(kind, data)?;
            for (slice, bytes) in slices {
                if usage == D3D11_USAGE_DYNAMIC.0 as u32 || usage == D3D11_USAGE_STAGING.0 as u32 {
                    if cpu_access_flags & D3D11_CPU_ACCESS_WRITE.0 as u32 == 0 {
                        continue;
                    }
                    let map_type = if usage == D3D11_USAGE_DYNAMIC.0 as u32 {
                        D3D11_MAP_WRITE_DISCARD
                    } else {
                        D3D11_MAP_WRITE
                    };
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    unsafe {
                        context
                            .Map(&*view, slice.subresource, map_type, 0, Some(&mut mapped))
                            .map_err(|error| {
                                format!(
                                    "staging subresource {} Map failed: {error}",
                                    slice.subresource
                                )
                            })?;
                    }
                    for layer in 0..slice.depth as usize {
                        for row in 0..slice.rows as usize {
                            let destination = unsafe {
                                mapped.pData.cast::<u8>().add(
                                    layer * mapped.DepthPitch as usize
                                        + row * mapped.RowPitch as usize,
                                )
                            };
                            let source = &bytes[(layer * slice.rows as usize + row)
                                * slice.row_bytes as usize
                                ..(layer * slice.rows as usize + row + 1)
                                    * slice.row_bytes as usize];
                            unsafe {
                                std::ptr::copy_nonoverlapping(
                                    source.as_ptr(),
                                    destination,
                                    slice.row_bytes as usize,
                                );
                            }
                        }
                    }
                    unsafe { context.Unmap(&*view, slice.subresource) };
                } else {
                    let depth_pitch = slice
                        .row_bytes
                        .checked_mul(slice.rows)
                        .ok_or_else(|| "Direct3D 11 depth pitch overflow".to_owned())?;
                    unsafe {
                        context.UpdateSubresource(
                            &*view,
                            slice.subresource,
                            None,
                            bytes.as_ptr().cast::<c_void>(),
                            slice.row_bytes,
                            depth_pitch,
                        );
                    }
                }
            }
            Ok(())
        }
    }
}

fn usage_of(kind: &md::ResourceKind) -> (u32, u32) {
    match kind {
        md::ResourceKind::Buffer(buffer) => (buffer.usage, buffer.cpu_access_flags),
        md::ResourceKind::Texture1D(texture) => (texture.usage, texture.cpu_access_flags),
        md::ResourceKind::Texture2D(texture) => (texture.usage, texture.cpu_access_flags),
        md::ResourceKind::Texture3D(texture) => (texture.usage, texture.cpu_access_flags),
    }
}

fn set_usage(kind: &mut md::ResourceKind, usage: u32) {
    match kind {
        md::ResourceKind::Buffer(buffer) => {
            buffer.usage = usage;
            buffer.cpu_access_flags = 0;
            buffer.misc_flags = 0;
        }
        md::ResourceKind::Texture1D(texture) => {
            texture.usage = usage;
            texture.cpu_access_flags = 0;
            texture.misc_flags = 0;
        }
        md::ResourceKind::Texture2D(texture) => {
            texture.usage = usage;
            texture.cpu_access_flags = 0;
            texture.misc_flags = 0;
            texture.layout = md::TEXTURE_LAYOUT_UNDEFINED;
        }
        md::ResourceKind::Texture3D(texture) => {
            texture.usage = usage;
            texture.cpu_access_flags = 0;
            texture.misc_flags = 0;
            texture.layout = md::TEXTURE_LAYOUT_UNDEFINED;
        }
    }
}

pub(super) fn format_of(kind: &md::ResourceKind) -> Option<u32> {
    match kind {
        md::ResourceKind::Buffer(_) => None,
        md::ResourceKind::Texture1D(texture) => Some(texture.format),
        md::ResourceKind::Texture2D(texture) => Some(texture.format),
        md::ResourceKind::Texture3D(texture) => Some(texture.format),
    }
}

pub(super) fn box_for_subresource(
    desc: &md::ResourceDesc,
    subresource: u32,
    destination_box: Option<&Box3D>,
) -> Result<(D3D11_BOX, [u32; 3], u32), String> {
    match &desc.kind {
        md::ResourceKind::Buffer(buffer) => {
            let (left, right) = match destination_box {
                Some(rect) => {
                    if rect.right <= rect.left || rect.right > buffer.byte_width {
                        return Err(format!(
                            "Direct3D 11 buffer box [{}, {}) is outside the {}-byte buffer",
                            rect.left, rect.right, buffer.byte_width
                        ));
                    }
                    (rect.left, rect.right)
                }
                None => (0, buffer.byte_width),
            };
            Ok((
                D3D11_BOX {
                    left,
                    top: 0,
                    front: 0,
                    right,
                    bottom: 1,
                    back: 1,
                },
                [right - left, 1, 1],
                0,
            ))
        }
        kind => {
            let slices = resource_layout(kind)?;
            let slice = slices
                .iter()
                .find(|slice| slice.subresource == subresource)
                .ok_or_else(|| format!("Direct3D 11 subresource {subresource} is out of range"))?;
            let (left, top, front, right, bottom, back) = match destination_box {
                Some(rect) => (
                    rect.left,
                    rect.top,
                    rect.front,
                    rect.right,
                    rect.bottom,
                    rect.back,
                ),
                None => (0, 0, 0, slice.width, slice.height, slice.depth),
            };
            if right <= left || bottom <= top || back <= front {
                return Err("Direct3D 11 subresource box is empty".to_owned());
            }
            Ok((
                D3D11_BOX {
                    left,
                    top,
                    front,
                    right,
                    bottom,
                    back,
                },
                [right - left, bottom - top, back - front],
                slice.row_bytes,
            ))
        }
    }
}

pub(super) fn format_row_bytes(kind: &md::ResourceKind, width: u32) -> Result<u32, String> {
    let pixel = kind.pixel_format().ok_or_else(|| {
        let format = format_of(kind).unwrap_or(0);
        format!("Direct3D 11 texture format 0x{format:x} has no pixel layout")
    })?;
    let block = pixel.block();
    width
        .div_ceil(block.width)
        .checked_mul(block.bytes)
        .ok_or_else(|| "Direct3D 11 row size overflow".to_owned())
}

pub(super) fn format_rows(kind: &md::ResourceKind, height: u32) -> Result<u32, String> {
    let pixel = kind.pixel_format().ok_or_else(|| {
        let format = format_of(kind).unwrap_or(0);
        format!("Direct3D 11 texture format 0x{format:x} has no pixel layout")
    })?;
    let block = pixel.block();
    Ok(height.div_ceil(block.height))
}

pub(super) unsafe fn apply_update(
    context: &ID3D11DeviceContext,
    resource: *mut c_void,
    desc: &md::ResourceDesc,
    subresource: u32,
    destination_box: Option<&Box3D>,
    data: &[u8],
) -> Result<(), String> {
    let view = unsafe { resource_view(resource) };
    if let Some(layout) = planar_layout(&desc.kind)? {
        if destination_box.is_some() {
            return Err(
                "Direct3D 11 planar UpdateSubresource cannot carry a destination box".to_owned(),
            );
        }
        if subresource >= layout.layers {
            return Err(format!(
                "Direct3D 11 planar subresource {subresource} is out of range"
            ));
        }
        let pitch = layout.native_pitch()?;
        let size = layout.native_layer_size(pitch)?;
        let mut native = vec![0u8; size];
        layout.unpack_layer_subresource(subresource, data, pitch, &mut native)?;
        let depth_pitch = u32::try_from(size)
            .map_err(|_| "Direct3D 11 planar depth pitch exceeds u32".to_owned())?;
        unsafe {
            context.UpdateSubresource(
                &*view,
                subresource,
                None,
                native.as_ptr().cast::<c_void>(),
                pitch,
                depth_pitch,
            );
        }
        return Ok(());
    }
    match &desc.kind {
        md::ResourceKind::Buffer(_) => {
            let (rect, extent, _) = box_for_subresource(desc, subresource, destination_box)?;
            let expected = extent[0] as usize;
            if data.len() != expected {
                return Err(format!(
                    "Direct3D 11 buffer UpdateSubresource has {} bytes, expected {expected}",
                    data.len()
                ));
            }
            let box_pointer = match destination_box {
                Some(_) => &rect as *const D3D11_BOX,
                None => std::ptr::null(),
            };
            unsafe {
                context.UpdateSubresource(
                    &*view,
                    0,
                    Some(box_pointer),
                    data.as_ptr().cast::<c_void>(),
                    0,
                    0,
                );
            }
            Ok(())
        }
        kind => {
            let (rect, extent, _) = box_for_subresource(desc, subresource, destination_box)?;
            let row_bytes = format_row_bytes(kind, extent[0])?;
            let rows = format_rows(kind, extent[1])?;
            let expected = row_bytes as usize * rows as usize * extent[2] as usize;
            if data.len() != expected {
                return Err(format!(
                    "Direct3D 11 UpdateSubresource has {} bytes, expected {expected} for {}x{}x{}",
                    data.len(),
                    extent[0],
                    extent[1],
                    extent[2]
                ));
            }
            let depth_pitch = row_bytes
                .checked_mul(rows)
                .ok_or_else(|| "Direct3D 11 depth pitch overflow".to_owned())?;
            unsafe {
                context.UpdateSubresource(
                    &*view,
                    subresource,
                    Some(&rect),
                    data.as_ptr().cast::<c_void>(),
                    row_bytes,
                    depth_pitch,
                );
            }
            Ok(())
        }
    }
}

fn must_upload_with_update(kind: &md::ResourceKind) -> bool {
    let (layout, usage, cpu_access_flags) = match kind {
        md::ResourceKind::Buffer(_) => return false,
        md::ResourceKind::Texture1D(_) => return false,
        md::ResourceKind::Texture2D(texture) => {
            (texture.layout, texture.usage, texture.cpu_access_flags)
        }
        md::ResourceKind::Texture3D(texture) => {
            (texture.layout, texture.usage, texture.cpu_access_flags)
        }
    };
    layout == md::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE
        || (usage == D3D11_USAGE_DEFAULT.0 as u32
            && cpu_access_flags & D3D11_CPU_ACCESS_WRITE.0 as u32 == 0)
}

pub(super) unsafe fn apply_map_write(
    context: &ID3D11DeviceContext,
    resource: *mut c_void,
    desc: &md::ResourceDesc,
    subresource: u32,
    map_type: u32,
    data: &[u8],
) -> Result<(), String> {
    if must_upload_with_update(&desc.kind) {
        return unsafe { apply_update(context, resource, desc, subresource, None, data) };
    }
    let view = unsafe { resource_view(resource) };
    let map = D3D11_MAP(map_type as i32);
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context
            .Map(&*view, subresource, map, 0, Some(&mut mapped))
            .map_err(|error| format!("Direct3D 11 Map({map_type}) failed: {error}"))?;
    }
    let result = (|| -> Result<(), String> {
        if let Some(layout) = planar_layout(&desc.kind)? {
            if mapped.pData.is_null() {
                return Err(format!(
                    "Direct3D 11 planar Map({map_type}) returned a null pointer"
                ));
            }
            let needed = layout.native_layer_size(mapped.RowPitch)?;
            let mapped_data =
                unsafe { std::slice::from_raw_parts_mut(mapped.pData.cast::<u8>(), needed) };
            return layout.unpack_layer_subresource(
                subresource,
                data,
                mapped.RowPitch,
                mapped_data,
            );
        }
        match &desc.kind {
            md::ResourceKind::Buffer(buffer) => {
                if buffer.byte_width as usize != data.len() {
                    return Err(format!(
                        "Direct3D 11 buffer write has {} bytes, expected {}",
                        data.len(),
                        buffer.byte_width
                    ));
                }
                if !data.is_empty() {
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            data.as_ptr(),
                            mapped.pData.cast::<u8>(),
                            data.len(),
                        );
                    }
                }
                Ok(())
            }
            kind => {
                let slices = resource_slices(kind, data)?;
                let slice = slices
                    .iter()
                    .map(|(layout, _)| layout)
                    .find(|slice| slice.subresource == subresource)
                    .ok_or_else(|| {
                        format!("Direct3D 11 subresource {subresource} is out of range")
                    })?;
                for layer in 0..slice.depth as usize {
                    for row in 0..slice.rows as usize {
                        let offset = (layer * slice.rows as usize + row) * slice.row_bytes as usize;
                        let source = &data[offset..offset + slice.row_bytes as usize];
                        let destination = unsafe {
                            mapped.pData.cast::<u8>().add(
                                layer * mapped.DepthPitch as usize + row * mapped.RowPitch as usize,
                            )
                        };
                        unsafe {
                            std::ptr::copy_nonoverlapping(
                                source.as_ptr(),
                                destination,
                                slice.row_bytes as usize,
                            );
                        }
                    }
                }
                Ok(())
            }
        }
    })();
    unsafe { context.Unmap(&*view, subresource) };
    result
}

pub(super) fn copy_box(box_: &Box3D) -> D3D11_BOX {
    D3D11_BOX {
        left: box_.left,
        top: box_.top,
        front: box_.front,
        right: box_.right,
        bottom: box_.bottom,
        back: box_.back,
    }
}
