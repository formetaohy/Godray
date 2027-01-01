use crate::HistoryReading;
use godray_core::ObjectId;
use godray_direct3d::d3d12::Capture;
use godray_image::{ImageAspect, PixelFormat};
use godray_model::ContentStage;
use godray_model::d3d12 as md;

use crate::adapter::Error;
use crate::adapter::io::d3d_error;
use crate::adapter::selection::Selection;
use crate::adapter::texture::TextureSlice;
use crate::texel::{TexelData, TexelRegion, TexelSample};

pub fn texture_slices<'a>(
    desc: &md::ResourceDesc,
    data: &'a [u8],
) -> Result<Vec<TextureSlice<'a>>, Error> {
    crate::adapter::texture::direct3d12(desc, data)
}

pub fn select_slice<'a, 'b>(
    slices: &'b [TextureSlice<'a>],
    id: u32,
    selection: Selection,
) -> Result<&'b TextureSlice<'a>, Error> {
    crate::adapter::texture::select_slice(slices, id, selection, "Direct3D 12")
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
            selected.data.as_ref(),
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
    let reading =
        godray_vulkan::frame::history::Reading::of(resource, bytes, format, aspect, window)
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
        None => (selected.data.as_ref(), selected.extent),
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
