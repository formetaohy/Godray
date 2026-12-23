use godray_image::{ImageAspect, PixelFormat};
use godray_model::direct3d as md;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MsaaPlaneLayout {
    pub aspect: ImageAspect,
    pub element_bytes: u32,
    pub slice_bytes: u64,
    pub padded_slice_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MsaaSliceLayout {
    pub plane: u32,
    pub aspect: ImageAspect,
    pub layer: u32,
    pub sample: u32,
    pub offset: u64,
    pub len: u64,
    pub padded_len: u64,
    pub element_bytes: u32,
    pub row_bytes: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MsaaLayout {
    pub width: u32,
    pub height: u32,
    pub sample_count: u32,
    pub layers: u32,
    pub planes: Vec<MsaaPlaneLayout>,
    pub slices: Vec<MsaaSliceLayout>,
    pub total_bytes: u64,
}

fn texture_planes(
    desc: &md::ResourceDesc,
    format: PixelFormat,
) -> Result<Vec<ImageAspect>, String> {
    if let Some(planes) = format.plane_count() {
        return Ok((0..planes)
            .filter_map(|plane| match plane {
                0 => Some(ImageAspect::Plane0),
                1 => Some(ImageAspect::Plane1),
                2 => Some(ImageAspect::Plane2),
                _ => None,
            })
            .collect());
    }
    if format.combines_depth_stencil() {
        return Ok(vec![ImageAspect::Depth, ImageAspect::Stencil]);
    }
    let md::ResourceKind::Texture(texture) = &desc.kind else {
        return Err("resource is not a texture".to_owned());
    };
    if format.aspect_layout(ImageAspect::Color).is_some() && !format.is_depth() {
        return Ok(vec![ImageAspect::Color]);
    }
    if format.aspect_layout(ImageAspect::Depth).is_some() {
        return Ok(vec![ImageAspect::Depth]);
    }
    if format.aspect_layout(ImageAspect::Stencil).is_some() {
        return Ok(vec![ImageAspect::Stencil]);
    }
    Err(format!(
        "Direct3D 12 texture format 0x{:x} has no capturable aspect",
        texture.format
    ))
}

pub fn msaa_layout(desc: &md::ResourceDesc) -> Result<MsaaLayout, String> {
    let md::ResourceKind::Texture(texture) = &desc.kind else {
        return Err("resource is not a texture".to_owned());
    };
    if texture.dimension != md::TextureDimension::Texture2D {
        return Err(format!(
            "multisampled direct3d texture dimension {} is not supported",
            texture.dimension.name()
        ));
    }
    if texture.mip_levels > 1 {
        return Err(format!(
            "multisampled direct3d texture has {} mip levels",
            texture.mip_levels
        ));
    }
    let sample_count = texture.sample_count;
    if sample_count <= 1 {
        return Err("texture is not multisampled".to_owned());
    }
    let format = desc
        .pixel_format()
        .ok_or_else(|| format!("unknown Direct3D 12 format 0x{:x}", texture.format))?;
    if format.is_compressed() || format.is_multiplanar() {
        return Err(format!(
            "multisampled Direct3D 12 format {} is not capturable",
            format
        ));
    }
    let width = u32::try_from(texture.width)
        .map_err(|_| format!("Direct3D 12 texture width {} exceeds u32", texture.width))?;
    let height = texture.height;
    let layers = u32::from(texture.depth_or_array_size.max(1));
    let aspects = texture_planes(desc, format)?;
    let mut planes = Vec::with_capacity(aspects.len());
    for (plane, aspect) in aspects.into_iter().enumerate() {
        let layout = format.aspect_layout(aspect).ok_or_else(|| {
            format!(
                "Direct3D 12 format {format} has no {} aspect layout",
                aspect.name()
            )
        })?;
        if layout.subsample_width != 1 || layout.subsample_height != 1 || layout.element_depth != 1
        {
            return Err(format!(
                "multisampled Direct3D 12 format {format} has subsampling not supported for plane {plane}"
            ));
        }
        let element_bytes = layout.element_bytes;
        if element_bytes == 0 || !matches!(element_bytes, 1 | 2 | 4 | 8 | 16) {
            return Err(format!(
                "multisampled Direct3D 12 format {format} has unsupported element size {element_bytes}"
            ));
        }
        let slice_bytes = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|value| value.checked_mul(u64::from(element_bytes)))
            .ok_or_else(|| "Direct3D 12 multisample slice size overflow".to_owned())?;
        let padded_slice_bytes = slice_bytes.div_ceil(4) * 4;
        planes.push(MsaaPlaneLayout {
            aspect,
            element_bytes,
            slice_bytes,
            padded_slice_bytes,
        });
    }
    let mut slices = Vec::with_capacity(planes.len() * layers as usize * sample_count as usize);
    let mut offset = 0u64;
    for (plane, info) in planes.iter().enumerate() {
        let row_bytes = width
            .checked_mul(info.element_bytes)
            .ok_or_else(|| "Direct3D 12 multisample row size overflow".to_owned())?;
        for layer in 0..layers {
            for sample in 0..sample_count {
                let end = offset
                    .checked_add(info.padded_slice_bytes)
                    .ok_or_else(|| "Direct3D 12 multisample content size overflow".to_owned())?;
                slices.push(MsaaSliceLayout {
                    plane: plane as u32,
                    aspect: info.aspect,
                    layer,
                    sample,
                    offset,
                    len: info.slice_bytes,
                    padded_len: info.padded_slice_bytes,
                    element_bytes: info.element_bytes,
                    row_bytes,
                });
                offset = end;
            }
        }
    }
    Ok(MsaaLayout {
        width,
        height,
        sample_count,
        layers,
        planes,
        slices,
        total_bytes: offset,
    })
}

pub fn msaa_slice_base(layout: &MsaaLayout, plane: u32, layer: u32) -> Option<u64> {
    layout
        .slices
        .iter()
        .find(|slice| slice.plane == plane && slice.layer == layer && slice.sample == 0)
        .map(|slice| slice.offset)
}

pub fn msaa_layout11(desc: &godray_model::direct3d11::Texture2DDesc) -> Result<MsaaLayout, String> {
    if desc.mip_levels > 1 {
        return Err(format!(
            "multisampled direct3d texture has {} mip levels",
            desc.mip_levels
        ));
    }
    let sample_count = desc.sample_count;
    if sample_count <= 1 {
        return Err("texture is not multisampled".to_owned());
    }
    let format = PixelFormat::from_dxgi_resource_code(desc.format, desc.bind_flags & 64 != 0)
        .ok_or_else(|| format!("unknown Direct3D 11 format 0x{:x}", desc.format))?;
    if format.is_compressed() || format.is_multiplanar() {
        return Err(format!(
            "multisampled Direct3D 11 format {} is not capturable",
            format
        ));
    }
    let width = desc.width;
    let height = desc.height;
    let layers = desc.array_size.max(1);
    let mut aspects = Vec::new();
    if format.combines_depth_stencil() {
        aspects.push(ImageAspect::Depth);
        aspects.push(ImageAspect::Stencil);
    } else if format.is_depth() {
        aspects.push(ImageAspect::Depth);
    } else if format.aspect_layout(ImageAspect::Color).is_some() {
        aspects.push(ImageAspect::Color);
    } else if format.aspect_layout(ImageAspect::Depth).is_some() {
        aspects.push(ImageAspect::Depth);
    } else if format.aspect_layout(ImageAspect::Stencil).is_some() {
        aspects.push(ImageAspect::Stencil);
    } else {
        return Err(format!(
            "Direct3D 11 texture format {format} has no capturable aspect"
        ));
    }
    let mut planes = Vec::with_capacity(aspects.len());
    for (plane, aspect) in aspects.into_iter().enumerate() {
        let layout = format.aspect_layout(aspect).ok_or_else(|| {
            format!(
                "Direct3D 11 format {format} has no {} aspect layout",
                aspect.name()
            )
        })?;
        if layout.subsample_width != 1 || layout.subsample_height != 1 || layout.element_depth != 1
        {
            return Err(format!(
                "multisampled Direct3D 11 format {format} has subsampling not supported for plane {plane}"
            ));
        }
        let element_bytes = layout.element_bytes;
        if element_bytes == 0 || !matches!(element_bytes, 1 | 2 | 4 | 8 | 16) {
            return Err(format!(
                "multisampled Direct3D 11 format {format} has unsupported element size {element_bytes}"
            ));
        }
        let slice_bytes = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|value| value.checked_mul(u64::from(element_bytes)))
            .ok_or_else(|| "Direct3D 11 multisample slice size overflow".to_owned())?;
        let padded_slice_bytes = slice_bytes.div_ceil(4) * 4;
        planes.push(MsaaPlaneLayout {
            aspect,
            element_bytes,
            slice_bytes,
            padded_slice_bytes,
        });
    }
    let mut slices = Vec::with_capacity(planes.len() * layers as usize * sample_count as usize);
    let mut offset = 0u64;
    for (plane, info) in planes.iter().enumerate() {
        let row_bytes = width
            .checked_mul(info.element_bytes)
            .ok_or_else(|| "Direct3D 11 multisample row size overflow".to_owned())?;
        for layer in 0..layers {
            for sample in 0..sample_count {
                let end = offset
                    .checked_add(info.padded_slice_bytes)
                    .ok_or_else(|| "Direct3D 11 multisample content size overflow".to_owned())?;
                slices.push(MsaaSliceLayout {
                    plane: plane as u32,
                    aspect: info.aspect,
                    layer,
                    sample,
                    offset,
                    len: info.slice_bytes,
                    padded_len: info.padded_slice_bytes,
                    element_bytes: info.element_bytes,
                    row_bytes,
                });
                offset = end;
            }
        }
    }
    Ok(MsaaLayout {
        width,
        height,
        sample_count,
        layers,
        planes,
        slices,
        total_bytes: offset,
    })
}
