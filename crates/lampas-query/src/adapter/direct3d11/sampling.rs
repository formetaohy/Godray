use crate::HistoryReading;
use lampas_core::ObjectId;
use lampas_direct3d::d3d11::{self, Capture};
use lampas_image::{ImageAspect, PixelFormat};
use lampas_model::ContentStage;
use lampas_model::direct3d11 as md;

use crate::adapter::Error;
use crate::adapter::io::d3d_error;
use crate::adapter::selection::{AspectChoice, Selection};
use crate::texel::{TexelData, TexelRegion, TexelSample};

pub(crate) fn resource_format(kind: &md::ResourceKind) -> Option<PixelFormat> {
    kind.pixel_format()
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
    let readings = pixel_readings(capture, resource, data, selection, x, y)?;
    Ok(readings.first().map(|reading| {
        let value = reading.value();
        [
            value[0] as f32,
            value[1] as f32,
            value[2] as f32,
            value[3] as f32,
        ]
    }))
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
        let view = sampled_view(
            entry,
            data,
            Selection {
                sample,
                ..selection
            },
            format,
            resource,
        )?;
        let reading = view.reading(resource, format, x, y)?;
        readings.push(reading);
    }
    Ok(readings)
}

pub fn texel_data(
    capture: &Capture,
    resource: ObjectId,
    data: &[u8],
    selection: Selection,
    region: TexelRegion,
) -> Result<TexelData, Error> {
    let entry = capture.resource(resource)?;
    if matches!(entry.resource.kind, md::ResourceKind::Buffer(_)) {
        return Err(d3d_error(format!(
            "Direct3D 11 resource {} is not a texture and has no texels",
            resource.raw()
        )));
    }
    let format = resource_format(&entry.resource.kind).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 11 texture format has no pixel decoder for resource {}",
            resource.raw()
        ))
    })?;
    let view = sampled_view(entry, data, selection, format, resource)?;
    let coordinates = region
        .coordinates(view.extent)
        .map_err(|error| d3d_error(error.to_string()))?;
    let mut samples = Vec::with_capacity(coordinates.len());
    for (x, y) in coordinates {
        let reading = view.reading(resource, format, x, y)?;
        samples.push(TexelSample::new(x, y, view.aspect, &reading));
    }
    Ok(TexelData {
        format,
        aspect: view.aspect,
        extent: view.extent,
        region: region.view(),
        samples,
    })
}

struct SampledView<'a> {
    bytes: &'a [u8],
    aspect: ImageAspect,
    extent: [u32; 3],
    row_pitch: u32,
    texel_stride: u32,
    value_offset: u32,
    value_bytes: u32,
}

impl SampledView<'_> {
    fn reading(
        &self,
        resource: ObjectId,
        format: PixelFormat,
        x: u32,
        y: u32,
    ) -> Result<HistoryReading, Error> {
        let aspect = self.aspect;
        let layout = format.aspect_layout(aspect).ok_or_else(|| {
            d3d_error(format!(
                "Direct3D 11 format {format} has no {} aspect",
                aspect.name()
            ))
        })?;
        let window = layout
            .texel_window(aspect, self.extent, x, y)
            .ok_or_else(|| {
                d3d_error(format!(
                    "Direct3D 11 pixel {x},{y} lies outside {}x{}",
                    self.extent[0], self.extent[1]
                ))
            })?;
        let offset = u64::from(window.element[1])
            .checked_mul(u64::from(self.row_pitch))
            .and_then(|value| {
                value.checked_add(
                    u64::from(window.element[0]).checked_mul(u64::from(self.texel_stride))?,
                )
            })
            .and_then(|value| value.checked_add(u64::from(self.value_offset)))
            .ok_or_else(|| d3d_error("Direct3D 11 pixel offset overflow"))?;
        let start = usize::try_from(offset)
            .map_err(|_| d3d_error("Direct3D 11 pixel offset does not fit this host"))?;
        let end = start
            .checked_add(self.value_bytes as usize)
            .ok_or_else(|| d3d_error("Direct3D 11 pixel offset overflow"))?;
        let element = self
            .bytes
            .get(start..end)
            .ok_or_else(|| d3d_error("Direct3D 11 texture content is truncated for the pixel"))?;
        let mut masked = [0u8; 4];
        let element = if format == PixelFormat::D24UnormS8Uint
            && aspect == ImageAspect::Depth
            && element.len() == masked.len()
        {
            masked.copy_from_slice(element);
            masked[3] = 0;
            &masked[..]
        } else {
            element
        };
        let reading = lampas_frame::history::Reading::of(resource, element, format, aspect, window)
            .map_err(|error| d3d_error(format!("Direct3D 11 pixel read failed: {error}")))?;
        Ok(HistoryReading::new(
            reading.bytes(),
            reading.value(),
            reading.channels(),
        ))
    }
}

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
        if selection.depth_slice.is_some() {
            return Err(d3d_error(
                "Direct3D 11 multisampled texture is not volumetric: depth 1",
            ));
        }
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
                    "Direct3D 11 recombined planes cannot be sampled as a single pixel",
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
        return Ok(SampledView {
            bytes,
            aspect,
            extent: [layout.width, layout.height, 1],
            row_pitch: slice.row_bytes,
            texel_stride: slice.element_bytes,
            value_offset: 0,
            value_bytes: slice.element_bytes,
        });
    }
    if let Some(layout) = d3d11::planar_layout(&entry.resource.kind).map_err(d3d_error)? {
        if selection.depth_slice.is_some() {
            return Err(d3d_error(
                "Direct3D 11 planar texture is not volumetric: depth 1",
            ));
        }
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
                    "Direct3D 11 recombined planes cannot be sampled as a single pixel",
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
        let plane_layout = format.aspect_layout(aspect).ok_or_else(|| {
            d3d_error(format!(
                "Direct3D 11 format {format} has no {} aspect",
                aspect.name()
            ))
        })?;
        return Ok(SampledView {
            bytes,
            aspect,
            extent: slice.extent,
            row_pitch: slice.row_bytes,
            texel_stride: plane_layout.element_bytes,
            value_offset: 0,
            value_bytes: plane_layout.element_bytes,
        });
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
                "Direct3D 11 recombined planes cannot be sampled as a single pixel",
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
    let mut extent = [slice.width, slice.height, slice.depth];
    let mut bytes: &[u8] = bytes;
    if let Some(index) = selection.depth_slice {
        if layout.element_depth > 1 {
            return Err(d3d_error(format!(
                "Direct3D 11 compressed 3D texture {} cannot be sliced by pixel depth",
                resource.raw()
            )));
        }
        let depth = slice.depth;
        if depth < 2 {
            return Err(d3d_error(format!(
                "Direct3D 11 texture is not volumetric: depth {depth}"
            )));
        }
        if index >= depth {
            return Err(d3d_error(format!(
                "Direct3D 11 depth slice {index} is outside depth {depth}"
            )));
        }
        let rows = layout.element_rows([slice.width, slice.height, 1]);
        let plane_bytes = u64::from(slice.row_bytes)
            .checked_mul(u64::from(rows))
            .ok_or_else(|| d3d_error("Direct3D 11 depth slice offset overflow"))?;
        let start = usize::try_from(
            plane_bytes
                .checked_mul(u64::from(index))
                .ok_or_else(|| d3d_error("Direct3D 11 depth slice offset overflow"))?,
        )
        .map_err(|_| d3d_error("Direct3D 11 depth slice offset does not fit this host"))?;
        let len = usize::try_from(plane_bytes)
            .map_err(|_| d3d_error("Direct3D 11 depth slice size does not fit this host"))?;
        let end = start
            .checked_add(len)
            .ok_or_else(|| d3d_error("Direct3D 11 depth slice offset overflow"))?;
        bytes = bytes
            .get(start..end)
            .ok_or_else(|| d3d_error("Direct3D 11 depth slice content is truncated"))?;
        extent = [slice.width, slice.height, 1];
    }
    let block_bytes = format.block().bytes;
    let (texel_stride, value_offset, value_bytes) = if format.combines_depth_stencil() {
        let offset = match aspect {
            ImageAspect::Depth => 0,
            ImageAspect::Stencil => match format {
                PixelFormat::D24UnormS8Uint => 3,
                PixelFormat::D32SfloatS8Uint => 4,
                _ => {
                    return Err(d3d_error(format!(
                        "Direct3D 11 format {format} has no packed stencil byte layout"
                    )));
                }
            },
            _ => {
                return Err(d3d_error(format!(
                    "Direct3D 11 format {format} has no {} aspect",
                    aspect.name()
                )));
            }
        };
        (block_bytes, offset, layout.element_bytes)
    } else {
        if layout.element_bytes != block_bytes {
            return Err(d3d_error(format!(
                "Direct3D 11 format {format} cannot read {} independently from its packed storage",
                aspect.name()
            )));
        }
        (block_bytes, 0, layout.element_bytes)
    };
    Ok(SampledView {
        bytes,
        aspect,
        extent,
        row_pitch: slice.row_bytes,
        texel_stride,
        value_offset,
        value_bytes,
    })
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

#[cfg(test)]
mod tests {
    use lampas_core::ObjectId;
    use lampas_direct3d::d3d11;
    use lampas_image::{ImageAspect, PixelFormat};
    use lampas_model::direct3d11 as md;

    use super::sampled_view;
    use crate::adapter::selection::{AspectChoice, Selection};

    fn depth_stencil_resource(format: PixelFormat) -> d3d11::Resource {
        d3d11::Resource {
            id: ObjectId::from_raw(3),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Texture2D(md::Texture2DDesc {
                    width: 2,
                    height: 2,
                    mip_levels: 1,
                    array_size: 1,
                    format: format.dxgi_code().unwrap(),
                    sample_count: 1,
                    sample_quality: 0,
                    usage: 0,
                    bind_flags: 0,
                    cpu_access_flags: 0,
                    misc_flags: 0,

                    layout: 0,
                }),
                initial: None,
            },
        }
    }

    fn selection(aspect: ImageAspect) -> Selection {
        Selection {
            mip_level: 0,
            array_layer: 0,
            sample: 0,
            aspect: Some(AspectChoice::Aspect(aspect)),
            depth_slice: None,
        }
    }

    #[test]
    fn packed_d24s8_samples_depth_and_stencil_planes() {
        let format = PixelFormat::D24UnormS8Uint;
        let entry = depth_stencil_resource(format);
        let mut data = Vec::new();
        for value in 0..4u32 {
            let depth = 0x10_0000 + value;
            let stencil = 0x40 + value as u8;
            data.extend_from_slice(&depth.to_le_bytes());
            let last = data.len() - 1;
            data[last] = stencil;
        }
        let depth = sampled_view(
            &entry,
            &data,
            selection(ImageAspect::Depth),
            format,
            entry.id,
        )
        .unwrap();
        assert_eq!(depth.aspect, ImageAspect::Depth);
        assert_eq!(depth.row_pitch, 8);
        assert_eq!(depth.texel_stride, 4);
        assert_eq!(depth.value_offset, 0);
        assert_eq!(depth.value_bytes, 4);
        let stencil = sampled_view(
            &entry,
            &data,
            selection(ImageAspect::Stencil),
            format,
            entry.id,
        )
        .unwrap();
        assert_eq!(stencil.aspect, ImageAspect::Stencil);
        assert_eq!(stencil.row_pitch, 8);
        assert_eq!(stencil.texel_stride, 4);
        assert_eq!(stencil.value_offset, 3);
        assert_eq!(stencil.value_bytes, 1);
        let layout = format.aspect_layout(ImageAspect::Stencil).unwrap();
        let window = layout
            .texel_window(ImageAspect::Stencil, stencil.extent, 1, 0)
            .unwrap();
        let start = window.element[1] as usize * stencil.row_pitch as usize
            + window.element[0] as usize * stencil.texel_stride as usize
            + stencil.value_offset as usize;
        let reading = lampas_frame::history::Reading::of(
            entry.id,
            &stencil.bytes[start..start + stencil.value_bytes as usize],
            format,
            ImageAspect::Stencil,
            window,
        )
        .unwrap();
        assert_eq!(reading.bytes(), &[0x41]);
    }

    #[test]
    fn packed_d32s8_stencil_uses_high_stencil_byte() {
        let format = PixelFormat::D32SfloatS8Uint;
        let entry = depth_stencil_resource(format);
        let mut data = Vec::new();
        for value in 0..4u32 {
            data.extend_from_slice(&(f32::from(value as u8) + 0.5).to_le_bytes());
            data.extend_from_slice(&[0x90 + value as u8, 0, 0, 0]);
        }
        let stencil = sampled_view(
            &entry,
            &data,
            selection(ImageAspect::Stencil),
            format,
            entry.id,
        )
        .unwrap();
        assert_eq!(stencil.texel_stride, 8);
        assert_eq!(stencil.value_offset, 4);
        assert_eq!(stencil.value_bytes, 1);
        assert_eq!(stencil.bytes[12], 0x91);
        let depth = sampled_view(
            &entry,
            &data,
            selection(ImageAspect::Depth),
            format,
            entry.id,
        )
        .unwrap();
        assert_eq!(depth.texel_stride, 8);
        assert_eq!(depth.value_offset, 0);
        assert_eq!(depth.value_bytes, 4);
    }
}
