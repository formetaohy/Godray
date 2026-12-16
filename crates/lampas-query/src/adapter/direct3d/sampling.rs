use crate::HistoryReading;
use lampas_core::ObjectId;
use lampas_direct3d::file::Capture;
use lampas_image::{ImageAspect, ImageView, PixelFormat, mip_extent};
use lampas_model::ContentStage;
use lampas_model::direct3d as md;

use crate::adapter::Error;
use crate::adapter::io::d3d_error;
use crate::adapter::selection::{AspectChoice, Selection};

pub struct TextureSlice<'a> {
    pub mip: u32,
    pub layer: u32,
    pub sample: u32,
    pub plane: u32,
    pub format: PixelFormat,
    pub aspect: ImageAspect,
    pub extent: [u32; 3],
    pub row_pitch: u32,
    pub data: &'a [u8],
}

impl<'a> TextureSlice<'a> {
    pub fn view(&self) -> Result<ImageView<'a>, Error> {
        ImageView::new(
            self.format,
            self.aspect,
            self.extent,
            self.row_pitch,
            self.data,
        )
        .map_err(|error| d3d_error(format!("Direct3D 12 texture view failed: {error}")))
    }
}

pub fn texture_slices<'a>(
    desc: &md::ResourceDesc,
    data: &'a [u8],
) -> Result<Vec<TextureSlice<'a>>, Error> {
    let md::ResourceKind::Texture(texture) = &desc.kind else {
        return Err(d3d_error("resource is not a texture"));
    };
    let format = desc.pixel_format().ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 12 texture format 0x{:x} has no pixel decoder",
            texture.format
        ))
    })?;
    if texture.sample_count > 1 {
        let layout = lampas_direct3d::layout::msaa_layout(desc).map_err(d3d_error)?;
        if data.len() as u64 != layout.total_bytes {
            return Err(d3d_error(format!(
                "Direct3D 12 multisampled texture content has {} bytes, expected {}",
                data.len(),
                layout.total_bytes
            )));
        }
        let mut slices = Vec::with_capacity(layout.slices.len());
        for slice in &layout.slices {
            let start = usize::try_from(slice.offset)
                .map_err(|_| d3d_error("Direct3D 12 multisample slice offset overflow"))?;
            let len = usize::try_from(slice.len)
                .map_err(|_| d3d_error("Direct3D 12 multisample slice size overflow"))?;
            let bytes = data.get(start..start + len).ok_or_else(|| {
                d3d_error(format!(
                    "Direct3D 12 multisampled texture content is truncated at sample {}",
                    slice.sample
                ))
            })?;
            slices.push(TextureSlice {
                mip: 0,
                layer: slice.layer,
                sample: slice.sample,
                plane: slice.plane,
                format,
                aspect: slice.aspect,
                extent: [layout.width, layout.height, 1],
                row_pitch: slice.row_bytes,
                data: bytes,
            });
        }
        return Ok(slices);
    }
    let planes = desc.plane_count();
    let mips = u32::from(texture.mip_levels.max(1));
    let layers = match texture.dimension {
        md::TextureDimension::Texture3D => 1,
        md::TextureDimension::Texture1D | md::TextureDimension::Texture2D => {
            u32::from(texture.depth_or_array_size.max(1))
        }
    };
    let base_extent = match texture.dimension {
        md::TextureDimension::Texture3D => [
            texture.width as u32,
            texture.height,
            texture.depth_or_array_size as u32,
        ],
        md::TextureDimension::Texture1D | md::TextureDimension::Texture2D => {
            [texture.width as u32, texture.height, 1]
        }
    };
    let mut slices = Vec::with_capacity((planes * layers * mips) as usize);
    let mut offset = 0usize;
    for plane in 0..planes {
        let aspect = if format.is_multiplanar() {
            match plane {
                0 => ImageAspect::Plane0,
                1 => ImageAspect::Plane1,
                2 => ImageAspect::Plane2,
                _ => return Err(d3d_error("unsupported plane index")),
            }
        } else if format.combines_depth_stencil() {
            match plane {
                0 => ImageAspect::Depth,
                1 => ImageAspect::Stencil,
                _ => return Err(d3d_error("unsupported depth-stencil plane index")),
            }
        } else if format.aspect_layout(ImageAspect::Color).is_some() {
            ImageAspect::Color
        } else if format.aspect_layout(ImageAspect::Depth).is_some() {
            ImageAspect::Depth
        } else if format.aspect_layout(ImageAspect::Stencil).is_some() {
            ImageAspect::Stencil
        } else {
            return Err(d3d_error(format!(
                "Direct3D 12 texture format {format} has no exportable aspect"
            )));
        };
        let layout = format.aspect_layout(aspect).ok_or_else(|| {
            d3d_error(format!(
                "Direct3D 12 texture format {format} has no {} aspect",
                aspect.name()
            ))
        })?;
        for layer in 0..layers {
            for mip in 0..mips {
                let extent = mip_extent(base_extent, mip);
                let geometry = layout.geometry(base_extent, mip);
                let size = geometry.bytes() as usize;
                let end = offset
                    .checked_add(size)
                    .ok_or_else(|| d3d_error("Direct3D 12 texture content offset overflow"))?;
                let slice = data.get(offset..end).ok_or_else(|| {
                    d3d_error(format!(
                        "Direct3D 12 texture content has {} bytes, needs at least {end}",
                        data.len()
                    ))
                })?;
                slices.push(TextureSlice {
                    mip,
                    layer,
                    sample: 0,
                    plane,
                    format,
                    aspect,
                    extent,
                    row_pitch: geometry.row_bytes,
                    data: slice,
                });
                offset = end;
            }
        }
    }
    if offset != data.len() {
        return Err(d3d_error(format!(
            "Direct3D 12 texture content has {} bytes, expected {offset}",
            data.len()
        )));
    }
    Ok(slices)
}

pub fn sample_pixel(
    capture: &Capture,
    resource: ObjectId,
    stage: ContentStage,
    frame: u32,
    selection: Selection,
    x: u32,
    y: u32,
) -> Result<Option<[f32; 4]>, Error> {
    let entry = capture.resource(resource)?;
    if entry.resource.is_buffer() {
        return Err(d3d_error(format!(
            "Direct3D 12 resource {} is a buffer and has no pixels",
            resource.raw()
        )));
    }
    let Some(data) = capture.content(frame, resource, stage) else {
        return Ok(None);
    };
    let slices = texture_slices(&entry.resource, data)?;
    let selected = select_slice(&slices, resource.raw(), selection)?;
    if x >= selected.extent[0] || y >= selected.extent[1] {
        return Err(d3d_error(format!(
            "pixel {},{} is outside {}x{}",
            x, y, selected.extent[0], selected.extent[1]
        )));
    }
    let view = selected.view()?;
    let value = view
        .texel_rgba32f([x, y])
        .map_err(|error| d3d_error(format!("Direct3D 12 pixel read failed: {error}")))?;
    Ok(Some(value))
}

pub fn pixel_readings(
    capture: &Capture,
    resource: ObjectId,
    data: &[u8],
    selection: Selection,
    x: u32,
    y: u32,
) -> Result<Vec<HistoryReading>, Error> {
    let entry = capture.resource(resource)?;
    let md::ResourceKind::Texture(texture) = &entry.resource.kind else {
        return Err(d3d_error(format!(
            "Direct3D 12 resource {} is a buffer and has no pixels",
            resource.raw()
        )));
    };
    let slices = texture_slices(&entry.resource, data)?;
    let samples = texture.sample_count.max(1);
    let mut readings = Vec::with_capacity(samples as usize);
    for sample in 0..samples {
        let selected = select_slice(
            &slices,
            resource.raw(),
            Selection {
                sample,
                ..selection
            },
        )?;
        let layout = selected
            .format
            .aspect_layout(selected.aspect)
            .ok_or_else(|| {
                d3d_error(format!(
                    "Direct3D 12 format {} has no {} aspect",
                    selected.format,
                    selected.aspect.name()
                ))
            })?;
        let window = layout
            .texel_window(selected.aspect, selected.extent, x, y)
            .ok_or_else(|| {
                d3d_error(format!(
                    "Direct3D 12 pixel {x},{y} lies outside {}x{}",
                    selected.extent[0], selected.extent[1]
                ))
            })?;
        let offset = window
            .layer_offset(selected.row_pitch)
            .ok_or_else(|| d3d_error("Direct3D 12 pixel offset overflow"))?;
        let start = usize::try_from(offset)
            .map_err(|_| d3d_error("Direct3D 12 pixel offset does not fit this host"))?;
        let end = start
            .checked_add(window.element_bytes as usize)
            .ok_or_else(|| d3d_error("Direct3D 12 pixel offset overflow"))?;
        let bytes = selected
            .data
            .get(start..end)
            .ok_or_else(|| d3d_error("Direct3D 12 texture content is truncated for the pixel"))?;
        let reading = lampas_frame::history::Reading::of(
            resource,
            bytes,
            selected.format,
            selected.aspect,
            window,
        )
        .map_err(|error| d3d_error(format!("Direct3D 12 pixel history read failed: {error}")))?;
        readings.push(HistoryReading::new(
            reading.bytes(),
            reading.value(),
            reading.channels(),
        ));
    }
    Ok(readings)
}

pub fn select_slice<'a, 'b>(
    slices: &'b [TextureSlice<'a>],
    id: u32,
    selection: Selection,
) -> Result<&'b TextureSlice<'a>, Error> {
    let matching: Vec<&TextureSlice<'a>> = slices
        .iter()
        .filter(|slice| {
            slice.mip == selection.mip_level
                && slice.layer == selection.array_layer
                && slice.sample == selection.sample
                && match selection.aspect {
                    Some(AspectChoice::Aspect(aspect)) => slice.aspect == aspect,
                    Some(AspectChoice::Recombined) => false,
                    None => true,
                }
        })
        .collect();
    if let Some(slice) = matching.first() {
        return Ok(slice);
    }
    if selection.sample != 0 {
        return Err(d3d_error(format!(
            "Direct3D 12 resource {id} has no captured sample {}",
            selection.sample
        )));
    }
    if let Some(AspectChoice::Recombined) = selection.aspect {
        return Err(d3d_error(
            "Direct3D 12 recombined plane export is not supported yet",
        ));
    }
    let any_subresource = slices
        .iter()
        .any(|slice| slice.mip == selection.mip_level && slice.layer == selection.array_layer);
    if let Some(AspectChoice::Aspect(aspect)) = selection.aspect
        && any_subresource
    {
        return Err(Error::MissingSubresourceAspect {
            id,
            mip: selection.mip_level,
            layer: selection.array_layer,
            aspect: aspect.name(),
        });
    }
    Err(Error::MissingSubresource {
        id,
        mip: selection.mip_level,
        layer: selection.array_layer,
    })
}
