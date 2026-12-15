use lampas_core::ObjectId;
use lampas_direct3d::d3d11::{self, Capture};
use lampas_image::{ImageAspect, ImageView, PixelFormat};
use lampas_model::ContentStage;
use lampas_model::direct3d11 as md;
use lampas_query::HistoryReading;

use crate::Error;
use crate::io::d3d_error;
use crate::selection::{AspectChoice, Selection};

pub(crate) fn resource_format(kind: &md::ResourceKind) -> Option<PixelFormat> {
    let code = match kind {
        md::ResourceKind::Buffer(_) => return None,
        md::ResourceKind::Texture1D(texture) => texture.format,
        md::ResourceKind::Texture2D(texture) => texture.format,
        md::ResourceKind::Texture3D(texture) => texture.format,
    };
    PixelFormat::from_dxgi_code(code)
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
    if matches!(entry.resource.kind, md::ResourceKind::Buffer(_)) {
        return Err(d3d_error(format!(
            "Direct3D 11 resource {} is a buffer and has no pixels",
            resource.raw()
        )));
    }
    let Some(data) = capture.content(frame, resource, stage) else {
        return Ok(None);
    };
    let format = resource_format(&entry.resource.kind).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 11 texture format has no pixel decoder for resource {}",
            resource.raw()
        ))
    })?;
    let (bytes, aspect, extent, row_pitch) =
        sampled_view(entry, data, selection, format, resource)?;
    let view = ImageView::new(format, aspect, extent, row_pitch, bytes)
        .map_err(|error| d3d_error(format!("Direct3D 11 texture view failed: {error}")))?;
    let value = view
        .texel_rgba32f([x, y])
        .map_err(|error| d3d_error(format!("Direct3D 11 pixel read failed: {error}")))?;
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
    let format = resource_format(&entry.resource.kind).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 11 texture format has no pixel decoder for resource {}",
            resource.raw()
        ))
    })?;
    let samples = match &entry.resource.kind {
        md::ResourceKind::Texture2D(texture) => texture.sample_count.max(1),
        md::ResourceKind::Texture1D(_)
        | md::ResourceKind::Texture3D(_)
        | md::ResourceKind::Buffer(_) => 1,
    };
    let mut readings = Vec::with_capacity(samples as usize);
    for sample in 0..samples {
        let (bytes, aspect, extent, row_pitch) = sampled_view(
            entry,
            data,
            Selection {
                sample,
                ..selection
            },
            format,
            resource,
        )?;
        let layout = format.aspect_layout(aspect).ok_or_else(|| {
            d3d_error(format!(
                "Direct3D 11 format {format} has no {} aspect",
                aspect.name()
            ))
        })?;
        let window = layout.texel_window(aspect, extent, x, y).ok_or_else(|| {
            d3d_error(format!(
                "Direct3D 11 pixel {x},{y} lies outside {}x{}",
                extent[0], extent[1]
            ))
        })?;
        let offset = window
            .layer_offset(row_pitch)
            .ok_or_else(|| d3d_error("Direct3D 11 pixel offset overflow"))?;
        let start = usize::try_from(offset)
            .map_err(|_| d3d_error("Direct3D 11 pixel offset does not fit this host"))?;
        let end = start
            .checked_add(window.element_bytes as usize)
            .ok_or_else(|| d3d_error("Direct3D 11 pixel offset overflow"))?;
        let element = bytes
            .get(start..end)
            .ok_or_else(|| d3d_error("Direct3D 11 texture content is truncated for the pixel"))?;
        let reading = lampas_frame::history::Reading::of(resource, element, format, aspect, window)
            .map_err(|error| {
                d3d_error(format!("Direct3D 11 pixel history read failed: {error}"))
            })?;
        readings.push(HistoryReading::new(
            reading.bytes(),
            reading.value(),
            reading.channels(),
        ));
    }
    Ok(readings)
}

type SampledView<'a> = (&'a [u8], ImageAspect, [u32; 3], u32);

fn sampled_view<'a>(
    entry: &d3d11::Resource,
    data: &'a [u8],
    selection: Selection,
    format: PixelFormat,
    resource: ObjectId,
) -> Result<SampledView<'a>, Error> {
    if let md::ResourceKind::Texture2D(texture) = &entry.resource.kind
        && texture.sample_count > 1
    {
        let layout = lampas_direct3d::layout::msaa_layout11(texture).map_err(d3d_error)?;
        if selection.mip_level != 0
            || selection.array_layer >= layout.layers
            || selection.sample >= layout.sample_count
        {
            return Err(Error::MissingSubresource {
                id: resource.raw(),
                mip: selection.mip_level,
                layer: selection.array_layer,
            });
        }
        let aspect = match selection.aspect {
            Some(AspectChoice::Aspect(aspect)) => aspect,
            Some(AspectChoice::Recombined) => {
                return Err(d3d_error(
                    "Direct3D 11 recombined plane export is not supported yet",
                ));
            }
            None => default_aspect(format),
        };
        let slice = layout
            .slices
            .iter()
            .find(|slice| {
                slice.aspect == aspect
                    && slice.layer == selection.array_layer
                    && slice.sample == selection.sample
            })
            .ok_or_else(|| {
                d3d_error(format!(
                    "Direct3D 11 multisampled texture has no {} plane for sample {}",
                    aspect.name(),
                    selection.sample
                ))
            })?;
        let start = usize::try_from(slice.offset)
            .map_err(|_| d3d_error("Direct3D 11 multisample slice offset overflow"))?;
        let len = usize::try_from(slice.len)
            .map_err(|_| d3d_error("Direct3D 11 multisample slice size overflow"))?;
        let bytes = data
            .get(start..start + len)
            .ok_or_else(|| d3d_error("Direct3D 11 multisampled texture content is truncated"))?;
        return Ok((
            bytes,
            aspect,
            [layout.width, layout.height, 1],
            slice.row_bytes,
        ));
    }
    if let Some(layout) = d3d11::planar_layout(&entry.resource.kind).map_err(d3d_error)? {
        if selection.mip_level != 0
            || selection.array_layer >= layout.layers
            || selection.sample != 0
        {
            return Err(Error::MissingSubresource {
                id: resource.raw(),
                mip: selection.mip_level,
                layer: selection.array_layer,
            });
        }
        let aspect = match selection.aspect {
            Some(AspectChoice::Aspect(aspect)) => aspect,
            Some(AspectChoice::Recombined) => {
                return Err(d3d_error(
                    "Direct3D 11 recombined plane export must select a plane image",
                ));
            }
            None => default_aspect(format),
        };
        let slice = layout
            .slices
            .iter()
            .find(|slice| slice.layer == selection.array_layer && slice.aspect == aspect)
            .ok_or(Error::MissingSubresourceAspect {
                id: resource.raw(),
                mip: selection.mip_level,
                layer: selection.array_layer,
                aspect: aspect.name(),
            })?;
        let start = usize::try_from(slice.offset)
            .map_err(|_| d3d_error("Direct3D 11 planar slice offset overflow"))?;
        let len = usize::try_from(slice.len)
            .map_err(|_| d3d_error("Direct3D 11 planar slice size overflow"))?;
        let bytes = data
            .get(start..start + len)
            .ok_or_else(|| d3d_error("Direct3D 11 planar texture content is truncated"))?;
        return Ok((bytes, aspect, slice.extent, slice.row_bytes));
    }
    if selection.sample != 0 {
        return Err(d3d_error(format!(
            "Direct3D 11 resource {resource} has no captured sample {}",
            selection.sample
        )));
    }
    let slices = d3d11::resource_slices(&entry.resource.kind, data).map_err(d3d_error)?;
    let (slice, bytes) = slices
        .iter()
        .find(|(slice, _)| slice.mip == selection.mip_level && slice.layer == selection.array_layer)
        .ok_or(Error::MissingSubresource {
            id: resource.raw(),
            mip: selection.mip_level,
            layer: selection.array_layer,
        })?;
    let aspect = match selection.aspect {
        Some(AspectChoice::Aspect(aspect)) => aspect,
        Some(AspectChoice::Recombined) => {
            return Err(d3d_error(
                "Direct3D 11 recombined plane export is not supported yet",
            ));
        }
        None => default_aspect(format),
    };
    let layout = format.aspect_layout(aspect).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 11 format {format} has no {} aspect",
            aspect.name()
        ))
    })?;
    if layout.element_bytes != format.block().bytes {
        return Err(d3d_error(format!(
            "Direct3D 11 format {format} cannot read {} independently from its packed storage",
            aspect.name()
        )));
    }
    Ok((
        bytes,
        aspect,
        [slice.width, slice.height, slice.depth],
        slice.row_bytes,
    ))
}

fn default_aspect(format: PixelFormat) -> ImageAspect {
    if format.is_multiplanar() {
        ImageAspect::Plane0
    } else if format.is_depth() {
        ImageAspect::Depth
    } else {
        ImageAspect::Color
    }
}
