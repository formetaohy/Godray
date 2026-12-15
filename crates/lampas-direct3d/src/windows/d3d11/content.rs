use std::ffi::c_void;
use std::mem::ManuallyDrop;

use lampas_model::direct3d::Box3D;
use lampas_model::direct3d11 as md;
use windows::Win32::Graphics::Direct3D11::*;
use windows::core::Interface;

use super::translate::{buffer_desc_to_windows, texture_desc_to_windows};
use crate::d3d11::texture2d_layout;

unsafe fn resource_view(pointer: *mut c_void) -> ManuallyDrop<ID3D11Resource> {
    ManuallyDrop::new(unsafe { ID3D11Resource::from_raw(pointer) })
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
        md::ResourceKind::Texture2D(texture) => {
            let mut staging = *texture;
            staging.usage = D3D11_USAGE_STAGING.0 as u32;
            staging.bind_flags = 0;
            staging.cpu_access_flags = D3D11_CPU_ACCESS_READ.0 as u32;
            staging.misc_flags = 0;
            (
                "texture2d",
                md::ResourceDesc {
                    kind: md::ResourceKind::Texture2D(staging),
                    initial: None,
                },
            )
        }
    }
}

unsafe fn create_staging(
    device: &ID3D11Device,
    desc: &md::ResourceDesc,
) -> Result<ID3D11Resource, String> {
    let (kind, staging) = staging_desc(desc);
    match &staging.kind {
        md::ResourceKind::Buffer(buffer) => {
            let windows_desc = buffer_desc_to_windows(buffer);
            let mut resource: Option<ID3D11Buffer> = None;
            unsafe {
                device
                    .CreateBuffer(&windows_desc, None, Some(&mut resource))
                    .map_err(|error| format!("CreateBuffer staging failed: {error}"))?;
            }
            let resource = resource.ok_or_else(|| "CreateBuffer returned no buffer".to_owned())?;
            Ok(ID3D11Resource::from(resource))
        }
        md::ResourceKind::Texture2D(texture) => {
            let windows_desc = texture_desc_to_windows(texture);
            let mut resource: Option<ID3D11Texture2D> = None;
            unsafe {
                device
                    .CreateTexture2D(&windows_desc, None, Some(&mut resource))
                    .map_err(|error| format!("CreateTexture2D {kind} staging failed: {error}"))?;
            }
            let resource =
                resource.ok_or_else(|| "CreateTexture2D returned no texture".to_owned())?;
            Ok(ID3D11Resource::from(resource))
        }
    }
}

pub(super) unsafe fn read_contents(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    resource: *mut c_void,
    desc: &md::ResourceDesc,
) -> Result<Vec<u8>, String> {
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
        md::ResourceKind::Texture2D(texture) => {
            let slices = texture2d_layout(texture)?;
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
                for row in 0..slice.rows as usize {
                    let destination = start + row * slice.row_bytes as usize;
                    let source_row = unsafe {
                        mapped
                            .pData
                            .cast::<u8>()
                            .add(row * mapped.RowPitch as usize)
                    };
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            source_row,
                            result.as_mut_ptr().add(destination),
                            slice.row_bytes as usize,
                        );
                    }
                }
                unsafe { context.Unmap(&staging, slice.subresource) };
            }
            Ok(result)
        }
    }
}

pub(super) unsafe fn write_contents(
    context: &ID3D11DeviceContext,
    resource: *mut c_void,
    desc: &md::ResourceDesc,
    data: &[u8],
) -> Result<(), String> {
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
        md::ResourceKind::Texture2D(texture) => {
            if texture.usage == D3D11_USAGE_IMMUTABLE.0 as u32 {
                return Ok(());
            }
            let slices = crate::d3d11::texture_slices(texture, data)?;
            for (slice, bytes) in slices {
                if texture.usage == D3D11_USAGE_DYNAMIC.0 as u32
                    || texture.usage == D3D11_USAGE_STAGING.0 as u32
                {
                    if texture.cpu_access_flags & D3D11_CPU_ACCESS_WRITE.0 as u32 == 0 {
                        continue;
                    }
                    let map_type = if texture.usage == D3D11_USAGE_DYNAMIC.0 as u32 {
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
                    for row in 0..slice.rows as usize {
                        let destination = unsafe {
                            mapped
                                .pData
                                .cast::<u8>()
                                .add(row * mapped.RowPitch as usize)
                        };
                        let source = &bytes
                            [row * slice.row_bytes as usize..(row + 1) * slice.row_bytes as usize];
                        unsafe {
                            std::ptr::copy_nonoverlapping(
                                source.as_ptr(),
                                destination,
                                slice.row_bytes as usize,
                            );
                        }
                    }
                    unsafe { context.Unmap(&*view, slice.subresource) };
                } else {
                    unsafe {
                        context.UpdateSubresource(
                            &*view,
                            slice.subresource,
                            None,
                            bytes.as_ptr().cast::<c_void>(),
                            slice.row_bytes,
                            slice.len as u32,
                        );
                    }
                }
            }
            Ok(())
        }
    }
}

pub(super) fn box_for_subresource(
    desc: &md::ResourceDesc,
    subresource: u32,
    destination_box: Option<&Box3D>,
) -> Result<(D3D11_BOX, [u32; 3], u32), String> {
    match &desc.kind {
        md::ResourceKind::Buffer(buffer) => {
            if destination_box.is_some() {
                return Err("Direct3D 11 buffer UpdateSubresource cannot carry a box".to_owned());
            }
            Ok((
                D3D11_BOX {
                    left: 0,
                    top: 0,
                    front: 0,
                    right: buffer.byte_width,
                    bottom: 1,
                    back: 1,
                },
                [buffer.byte_width, 1, 1],
                0,
            ))
        }
        md::ResourceKind::Texture2D(texture) => {
            let slices = texture2d_layout(texture)?;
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
                None => (0, 0, 0, slice.width, slice.height, 1),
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

pub(super) fn format_row_bytes(format: u32, width: u32) -> Result<u32, String> {
    let pixel = lampas_image::PixelFormat::from_dxgi_code(format)
        .ok_or_else(|| format!("Direct3D 11 texture format 0x{format:x} has no pixel layout"))?;
    let block = pixel.block();
    width
        .div_ceil(block.width)
        .checked_mul(block.bytes)
        .ok_or_else(|| "Direct3D 11 row size overflow".to_owned())
}

pub(super) fn format_rows(format: u32, height: u32) -> Result<u32, String> {
    let pixel = lampas_image::PixelFormat::from_dxgi_code(format)
        .ok_or_else(|| format!("Direct3D 11 texture format 0x{format:x} has no pixel layout"))?;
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
    match &desc.kind {
        md::ResourceKind::Buffer(_) => {
            if destination_box.is_some() {
                return Err("Direct3D 11 buffer UpdateSubresource cannot carry a box".to_owned());
            }
            unsafe {
                context.UpdateSubresource(&*view, 0, None, data.as_ptr().cast::<c_void>(), 0, 0);
            }
            Ok(())
        }
        md::ResourceKind::Texture2D(texture) => {
            let (rect, extent, _) = box_for_subresource(desc, subresource, destination_box)?;
            let row_bytes = format_row_bytes(texture.format, extent[0])?;
            let rows = format_rows(texture.format, extent[1])?;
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

pub(super) unsafe fn apply_map_write(
    context: &ID3D11DeviceContext,
    resource: *mut c_void,
    desc: &md::ResourceDesc,
    subresource: u32,
    map_type: u32,
    data: &[u8],
) -> Result<(), String> {
    let view = unsafe { resource_view(resource) };
    let map = D3D11_MAP(map_type as i32);
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context
            .Map(&*view, subresource, map, 0, Some(&mut mapped))
            .map_err(|error| format!("Direct3D 11 Map({map_type}) failed: {error}"))?;
    }
    let result = (|| -> Result<(), String> {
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
            md::ResourceKind::Texture2D(texture) => {
                let slices = texture2d_layout(texture)?;
                let slice = slices
                    .iter()
                    .find(|slice| slice.subresource == subresource)
                    .ok_or_else(|| {
                        format!("Direct3D 11 subresource {subresource} is out of range")
                    })?;
                if data.len() as u64 != slice.len {
                    return Err(format!(
                        "Direct3D 11 texture write has {} bytes, expected {}",
                        data.len(),
                        slice.len
                    ));
                }
                for row in 0..slice.rows as usize {
                    let source =
                        &data[row * slice.row_bytes as usize..(row + 1) * slice.row_bytes as usize];
                    let destination = unsafe {
                        mapped
                            .pData
                            .cast::<u8>()
                            .add(row * mapped.RowPitch as usize)
                    };
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            source.as_ptr(),
                            destination,
                            slice.row_bytes as usize,
                        );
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
