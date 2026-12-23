use crate::HistoryReading;
use godray_core::ObjectId;
use godray_direct3d::file::Capture;
use godray_image::{ImageAspect, ImageView, PixelFormat, SliceData};
use godray_model::ContentStage;
use godray_model::direct3d as md;

use crate::adapter::Error;
use crate::adapter::io::d3d_error;
use crate::adapter::selection::{AspectChoice, Selection};
use crate::texel::{TexelData, TexelRegion, TexelSample};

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
    let slices = godray_direct3d::slices::direct3d12(desc, data).map_err(d3d_error)?;
    let mut output = Vec::with_capacity(slices.len());
    for slice in slices {
        let bytes = match slice.data {
            SliceData::Borrowed(bytes) => bytes,
            SliceData::Owned(_) => {
                return Err(d3d_error(
                    "Direct3D 12 texture content slicing produced an owned slice",
                ));
            }
        };
        output.push(TextureSlice {
            mip: slice.mip_level,
            layer: slice.array_layer,
            sample: slice.sample,
            plane: plane_index(slice.format, slice.aspect),
            format: slice.format,
            aspect: slice.aspect,
            extent: slice.extent,
            row_pitch: slice.row_pitch,
            data: bytes,
        });
    }
    Ok(output)
}

fn plane_index(format: PixelFormat, aspect: ImageAspect) -> u32 {
    match aspect {
        ImageAspect::Plane0 => 0,
        ImageAspect::Plane1 => 1,
        ImageAspect::Plane2 => 2,
        ImageAspect::Stencil if format.combines_depth_stencil() => 1,
        _ => 0,
    }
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
        readings.push(reading_at(
            resource,
            selected.format,
            selected.aspect,
            selected.extent,
            selected.row_pitch,
            selected.data,
            x,
            y,
        )?);
    }
    Ok(readings)
}

fn reading_at(
    resource: ObjectId,
    format: PixelFormat,
    aspect: ImageAspect,
    extent: [u32; 3],
    row_pitch: u32,
    data: &[u8],
    x: u32,
    y: u32,
) -> Result<HistoryReading, Error> {
    let layout = format.aspect_layout(aspect).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 12 format {format} has no {} aspect",
            aspect.name()
        ))
    })?;
    let window = layout.texel_window(aspect, extent, x, y).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 12 pixel {x},{y} lies outside {}x{}",
            extent[0], extent[1]
        ))
    })?;
    let offset = window
        .layer_offset(row_pitch)
        .ok_or_else(|| d3d_error("Direct3D 12 pixel offset overflow"))?;
    let start = usize::try_from(offset)
        .map_err(|_| d3d_error("Direct3D 12 pixel offset does not fit this host"))?;
    let end = start
        .checked_add(window.element_bytes as usize)
        .ok_or_else(|| d3d_error("Direct3D 12 pixel offset overflow"))?;
    let bytes = data
        .get(start..end)
        .ok_or_else(|| d3d_error("Direct3D 12 texture content is truncated for the pixel"))?;
    let reading = godray_frame::history::Reading::of(resource, bytes, format, aspect, window)
        .map_err(|error| d3d_error(format!("Direct3D 12 pixel read failed: {error}")))?;
    Ok(HistoryReading::new(
        reading.bytes(),
        reading.value(),
        reading.channels(),
    ))
}

pub fn texel_data(
    capture: &Capture,
    resource: ObjectId,
    data: &[u8],
    selection: Selection,
    region: TexelRegion,
) -> Result<TexelData, Error> {
    let entry = capture.resource(resource)?;
    if !matches!(entry.resource.kind, md::ResourceKind::Texture(_)) {
        return Err(d3d_error(format!(
            "Direct3D 12 resource {} is not a texture and has no texels",
            resource.raw()
        )));
    }
    let slices = texture_slices(&entry.resource, data)?;
    let selected = select_slice(&slices, resource.raw(), selection)?;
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
    let (selected_data, extent) = match selection.depth_slice {
        Some(index) => {
            if layout.element_depth > 1 {
                return Err(d3d_error(format!(
                    "Direct3D 12 compressed 3D texture {} cannot be sliced by pixel depth",
                    resource.raw()
                )));
            }
            let depth = selected.extent[2];
            if depth < 2 {
                return Err(d3d_error(format!(
                    "Direct3D 12 texture is not volumetric: depth {depth}"
                )));
            }
            if index >= depth {
                return Err(d3d_error(format!(
                    "Direct3D 12 depth slice {index} is outside depth {depth}"
                )));
            }
            let plane_bytes = u64::from(selected.row_pitch)
                .checked_mul(u64::from(layout.element_rows([
                    selected.extent[0],
                    selected.extent[1],
                    1,
                ])))
                .ok_or_else(|| d3d_error("Direct3D 12 depth slice offset overflow"))?;
            let start = usize::try_from(
                plane_bytes
                    .checked_mul(u64::from(index))
                    .ok_or_else(|| d3d_error("Direct3D 12 depth slice offset overflow"))?,
            )
            .map_err(|_| d3d_error("Direct3D 12 depth slice offset does not fit this host"))?;
            let len = usize::try_from(plane_bytes)
                .map_err(|_| d3d_error("Direct3D 12 depth slice size does not fit this host"))?;
            let end = start
                .checked_add(len)
                .ok_or_else(|| d3d_error("Direct3D 12 depth slice offset overflow"))?;
            let bytes = selected
                .data
                .get(start..end)
                .ok_or_else(|| d3d_error("Direct3D 12 depth slice is truncated"))?;
            (bytes, [selected.extent[0], selected.extent[1], 1])
        }
        None => (selected.data, selected.extent),
    };
    let coordinates = region
        .coordinates(extent)
        .map_err(|error| d3d_error(error.to_string()))?;
    let mut samples = Vec::with_capacity(coordinates.len());
    for (x, y) in coordinates {
        let reading = reading_at(
            resource,
            selected.format,
            selected.aspect,
            extent,
            selected.row_pitch,
            selected_data,
            x,
            y,
        )?;
        samples.push(TexelSample::new(x, y, selected.aspect, &reading));
    }
    Ok(TexelData {
        format: selected.format,
        aspect: selected.aspect,
        extent,
        region: region.view(),
        samples,
    })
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
