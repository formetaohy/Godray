use godray_image::{ImageAspect, ImageSlice, PixelFormat, SliceData, SliceRange, mip_extent};
use godray_model::direct3d as md12;
use godray_model::direct3d11 as md11;

pub fn direct3d12<'a>(
    desc: &md12::ResourceDesc,
    data: &'a [u8],
) -> Result<Vec<ImageSlice<'a>>, String> {
    let md12::ResourceKind::Texture(texture) = &desc.kind else {
        return Err("resource is not a texture".to_owned());
    };
    let format = desc.pixel_format().ok_or_else(|| {
        format!(
            "Direct3D 12 texture format 0x{:x} has no pixel decoder",
            texture.format
        )
    })?;
    if texture.sample_count > 1 {
        let layout = crate::layout::msaa_layout(desc)?;
        if data.len() as u64 != layout.total_bytes {
            return Err(format!(
                "Direct3D 12 multisampled texture content has {} bytes, expected {}",
                data.len(),
                layout.total_bytes
            ));
        }
        let mut slices = Vec::with_capacity(layout.slices.len());
        for slice in &layout.slices {
            let start = usize::try_from(slice.offset)
                .map_err(|_| "Direct3D 12 multisample slice offset overflow".to_owned())?;
            let len = usize::try_from(slice.len)
                .map_err(|_| "Direct3D 12 multisample slice size overflow".to_owned())?;
            let bytes = data.get(start..start + len).ok_or_else(|| {
                format!(
                    "Direct3D 12 multisampled texture content is truncated at sample {}",
                    slice.sample
                )
            })?;
            slices.push(ImageSlice {
                aspect: slice.aspect,
                mip_level: 0,
                array_layer: slice.layer,
                sample: slice.sample,
                format,
                extent: [layout.width, layout.height, 1],
                row_pitch: slice.row_bytes,
                source: Some(SliceRange::new(slice.offset, slice.padded_len)),
                data: SliceData::Borrowed(bytes),
            });
        }
        return Ok(slices);
    }
    let planes = desc.plane_count();
    let mips = u32::from(texture.mip_levels.max(1));
    let layers = match texture.dimension {
        md12::TextureDimension::Texture3D => 1,
        md12::TextureDimension::Texture1D | md12::TextureDimension::Texture2D => {
            u32::from(texture.depth_or_array_size.max(1))
        }
    };
    let base_extent = match texture.dimension {
        md12::TextureDimension::Texture3D => [
            texture.width as u32,
            texture.height,
            texture.depth_or_array_size as u32,
        ],
        md12::TextureDimension::Texture1D | md12::TextureDimension::Texture2D => {
            [texture.width as u32, texture.height, 1]
        }
    };
    let mut slices = Vec::with_capacity((planes * layers * mips) as usize);
    let mut offset = 0usize;
    for plane in 0..planes {
        let aspect = plane_aspect(format, plane)?;
        let layout = format.aspect_layout(aspect).ok_or_else(|| {
            format!(
                "Direct3D 12 texture format {format} has no {} aspect",
                aspect.name()
            )
        })?;
        for layer in 0..layers {
            for mip in 0..mips {
                let extent = mip_extent(base_extent, mip);
                let geometry = layout.geometry(base_extent, mip);
                let size = geometry.bytes() as usize;
                let end = offset
                    .checked_add(size)
                    .ok_or_else(|| "Direct3D 12 texture content offset overflow".to_owned())?;
                let slice = data.get(offset..end).ok_or_else(|| {
                    format!(
                        "Direct3D 12 texture content has {} bytes, needs at least {end}",
                        data.len()
                    )
                })?;
                slices.push(ImageSlice {
                    aspect,
                    mip_level: mip,
                    array_layer: layer,
                    sample: 0,
                    format,
                    extent,
                    row_pitch: geometry.row_bytes,
                    source: Some(SliceRange::new(offset as u64, size as u64)),
                    data: SliceData::Borrowed(slice),
                });
                offset = end;
            }
        }
    }
    if offset != data.len() {
        return Err(format!(
            "Direct3D 12 texture content has {} bytes, expected {offset}",
            data.len()
        ));
    }
    Ok(slices)
}

fn plane_aspect(format: PixelFormat, plane: u32) -> Result<ImageAspect, String> {
    if format.is_multiplanar() {
        return match plane {
            0 => Ok(ImageAspect::Plane0),
            1 => Ok(ImageAspect::Plane1),
            2 => Ok(ImageAspect::Plane2),
            _ => Err("unsupported plane index".to_owned()),
        };
    }
    if format.combines_depth_stencil() {
        return match plane {
            0 => Ok(ImageAspect::Depth),
            1 => Ok(ImageAspect::Stencil),
            _ => Err("unsupported depth-stencil plane index".to_owned()),
        };
    }
    if format.aspect_layout(ImageAspect::Color).is_some() {
        Ok(ImageAspect::Color)
    } else if format.aspect_layout(ImageAspect::Depth).is_some() {
        Ok(ImageAspect::Depth)
    } else if format.aspect_layout(ImageAspect::Stencil).is_some() {
        Ok(ImageAspect::Stencil)
    } else {
        Err(format!(
            "Direct3D 12 texture format {format} has no exportable aspect"
        ))
    }
}

pub fn direct3d11<'a>(
    desc: &md11::ResourceDesc,
    data: &'a [u8],
) -> Result<Vec<ImageSlice<'a>>, String> {
    let format = desc
        .kind
        .pixel_format()
        .ok_or_else(|| "Direct3D 11 resource has no pixel format".to_owned())?;
    if let Ok(Some(layout)) = crate::d3d11::planar_layout(&desc.kind) {
        if data.len() as u64 != layout.total_bytes {
            return Err("Direct3D 11 planar content size mismatch".to_owned());
        }
        let mut output = Vec::with_capacity(layout.slices.len());
        for slice in &layout.slices {
            let start = usize::try_from(slice.offset)
                .map_err(|_| "Direct3D 11 planar slice offset overflow".to_owned())?;
            let len = usize::try_from(slice.len)
                .map_err(|_| "Direct3D 11 planar slice size overflow".to_owned())?;
            let bytes = start
                .checked_add(len)
                .and_then(|end| data.get(start..end))
                .ok_or_else(|| "Direct3D 11 planar content is truncated".to_owned())?;
            output.push(ImageSlice {
                aspect: slice.aspect,
                mip_level: 0,
                array_layer: slice.layer,
                sample: 0,
                format,
                extent: slice.extent,
                row_pitch: slice.row_bytes,
                source: Some(SliceRange::new(slice.offset, slice.len)),
                data: SliceData::Borrowed(bytes),
            });
        }
        return Ok(output);
    }
    if let md11::ResourceKind::Texture2D(texture) = &desc.kind
        && texture.sample_count > 1
    {
        let layout = crate::layout::msaa_layout11(texture)?;
        if data.len() as u64 != layout.total_bytes {
            return Err("Direct3D 11 multisampled content size mismatch".to_owned());
        }
        let mut output = Vec::with_capacity(layout.slices.len());
        for slice in &layout.slices {
            let start = usize::try_from(slice.offset)
                .map_err(|_| "Direct3D 11 multisample slice offset overflow".to_owned())?;
            let len = usize::try_from(slice.len)
                .map_err(|_| "Direct3D 11 multisample slice size overflow".to_owned())?;
            let bytes = start
                .checked_add(len)
                .and_then(|end| data.get(start..end))
                .ok_or_else(|| "Direct3D 11 multisampled content is truncated".to_owned())?;
            output.push(ImageSlice {
                aspect: slice.aspect,
                mip_level: 0,
                array_layer: slice.layer,
                sample: slice.sample,
                format,
                extent: [layout.width, layout.height, 1],
                row_pitch: slice.row_bytes,
                source: Some(SliceRange::new(slice.offset, slice.padded_len)),
                data: SliceData::Borrowed(bytes),
            });
        }
        return Ok(output);
    }
    if format.combines_depth_stencil() {
        let slices = crate::d3d11::resource_slices(&desc.kind, data)?;
        let mut output = Vec::with_capacity(slices.len() * 2);
        for (layout, bytes) in slices {
            let extent = [layout.width, layout.height, layout.depth];
            let parts = godray_image::split_depth_stencil(format, extent, layout.row_bytes, bytes)
                .map_err(|error| error.to_string())?;
            for (aspect, aspect_data, row_pitch) in [
                (ImageAspect::Depth, parts.depth, parts.depth_row_pitch),
                (ImageAspect::Stencil, parts.stencil, parts.stencil_row_pitch),
            ] {
                output.push(ImageSlice {
                    aspect,
                    mip_level: layout.mip,
                    array_layer: layout.layer,
                    sample: 0,
                    format,
                    extent,
                    row_pitch,
                    source: None,
                    data: SliceData::Owned(aspect_data),
                });
            }
        }
        return Ok(output);
    }
    let aspect = if format.aspect_layout(ImageAspect::Color).is_some() {
        ImageAspect::Color
    } else if format.aspect_layout(ImageAspect::Depth).is_some() {
        ImageAspect::Depth
    } else if format.aspect_layout(ImageAspect::Stencil).is_some() {
        ImageAspect::Stencil
    } else {
        return Err(format!(
            "Direct3D 11 texture format {format} has no exportable aspect"
        ));
    };
    let slices = crate::d3d11::resource_slices(&desc.kind, data)?;
    let mut output = Vec::with_capacity(slices.len());
    for (layout, bytes) in slices {
        output.push(ImageSlice {
            aspect,
            mip_level: layout.mip,
            array_layer: layout.layer,
            sample: 0,
            format,
            extent: [layout.width, layout.height, layout.depth],
            row_pitch: layout.row_bytes,
            source: Some(SliceRange::new(layout.offset, layout.len)),
            data: SliceData::Borrowed(bytes),
        });
    }
    Ok(output)
}
