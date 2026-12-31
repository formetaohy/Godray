use godray_core::ObjectId;
use godray_direct3d::opengl::Capture;
use godray_image::{ImageAspect, PixelFormat};
use godray_model::ContentStage;
use godray_model::opengl as md;

use crate::adapter::Error;
use crate::adapter::selection::{AspectChoice, Selection};
use crate::adapter::texture::TextureSlice;
use crate::history::HistoryReading;
use crate::texel::{TexelData, TexelRegion, TexelSample};

pub(crate) fn resource_format(desc: &md::ResourceDesc) -> Option<PixelFormat> {
    desc.pixel_format()
}

pub fn texture_slices<'a>(
    desc: &md::ResourceDesc,
    data: &'a [u8],
) -> Result<Vec<TextureSlice<'a>>, Error> {
    crate::adapter::texture::opengl(desc, data)
}

fn opengl_error(message: impl Into<String>) -> Error {
    Error::UnsupportedQuery(message.into())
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
            opengl_error(format!(
                "OpenGL format {format} has no {} aspect",
                aspect.name()
            ))
        })?;
        let window = layout
            .texel_window(aspect, self.extent, x, y)
            .ok_or_else(|| {
                opengl_error(format!(
                    "OpenGL pixel {x},{y} lies outside {}x{}",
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
            .ok_or_else(|| opengl_error("OpenGL pixel offset overflow"))?;
        let start = usize::try_from(offset)
            .map_err(|_| opengl_error("OpenGL pixel offset does not fit this host"))?;
        let end = start
            .checked_add(self.value_bytes as usize)
            .ok_or_else(|| opengl_error("OpenGL pixel offset overflow"))?;
        let element = self
            .bytes
            .get(start..end)
            .ok_or_else(|| opengl_error("OpenGL texture content is truncated for the pixel"))?;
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
        let reading = godray_frame::history::Reading::of(resource, element, format, aspect, window)
            .map_err(|error| opengl_error(format!("OpenGL pixel read failed: {error}")))?;
        Ok(HistoryReading::new(
            reading.bytes(),
            reading.value(),
            reading.channels(),
        ))
    }
}

fn sampled_view<'a>(
    capture: &Capture,
    resource: ObjectId,
    data: &'a [u8],
    selection: Selection,
) -> Result<SampledView<'a>, Error> {
    let entry = capture.resource(resource)?;
    if matches!(entry.resource.kind, md::ResourceKind::Buffer(_)) {
        return Err(opengl_error(format!(
            "OpenGL resource {} is a buffer and has no pixels",
            resource.raw()
        )));
    }
    let format = resource_format(&entry.resource).ok_or_else(|| {
        opengl_error(format!(
            "OpenGL texture has no pixel format for resource {}",
            resource.raw()
        ))
    })?;
    if selection.depth_slice.is_some() {
        return Err(opengl_error("OpenGL depth slice sampling is not supported"));
    }
    let slices =
        godray_direct3d::opengl::resource_slices(&entry.resource, data).map_err(opengl_error)?;
    let aspect = match selection.aspect {
        Some(AspectChoice::Aspect(aspect)) => aspect,
        Some(AspectChoice::Recombined) => {
            return Err(opengl_error(
                "OpenGL recombined planes cannot be sampled as a single pixel",
            ));
        }
        None => format.default_aspect(),
    };
    let slice = slices
        .iter()
        .find(|slice| {
            slice.mip_level == selection.mip_level
                && slice.array_layer == selection.array_layer
                && slice.aspect == aspect
        })
        .ok_or(Error::MissingSubresource {
            id: resource.raw(),
            mip: selection.mip_level,
            layer: selection.array_layer,
        })?;
    let layout = format.aspect_layout(aspect).ok_or_else(|| {
        opengl_error(format!(
            "OpenGL format {format} has no {} aspect",
            aspect.name()
        ))
    })?;
    let bytes = match slice.data {
        godray_image::SliceData::Borrowed(bytes) => bytes,
        godray_image::SliceData::Owned(_) => {
            return Err(opengl_error("OpenGL slice data must be borrowed"));
        }
    };
    let value_bytes = layout.element_bytes;
    let texel_stride = format.block().bytes.max(value_bytes);
    Ok(SampledView {
        bytes,
        aspect,
        extent: slice.extent,
        row_pitch: slice.row_pitch,
        texel_stride,
        value_offset: 0,
        value_bytes,
    })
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
    let format = resource_format(&entry.resource).ok_or_else(|| {
        opengl_error(format!(
            "OpenGL texture format has no pixel decoder for resource {}",
            resource.raw()
        ))
    })?;
    let view = sampled_view(capture, resource, data, selection)?;
    let reading = view.reading(resource, format, x, y)?;
    Ok(vec![reading])
}

pub fn pixel_readings_from_element(
    capture: &Capture,
    resource: ObjectId,
    element: &[u8],
    aspect: ImageAspect,
    _mip: u32,
    _layer: u32,
    _x: u32,
    _y: u32,
) -> Result<Vec<HistoryReading>, Error> {
    let entry = capture.resource(resource)?;
    let format = resource_format(&entry.resource).ok_or_else(|| {
        opengl_error(format!(
            "OpenGL texture format has no pixel decoder for resource {}",
            resource.raw()
        ))
    })?;
    let reading =
        godray_image::ImageView::new(format, aspect, [1, 1, 1], element.len() as u32, element)
            .and_then(|view| view.texel_rgba32f([0, 0]))
            .map_err(|error| opengl_error(format!("OpenGL pixel read failed: {error}")))?;
    let mut value = [0.0f64; 4];
    for (slot, source) in value.iter_mut().zip(reading.iter()) {
        *slot = f64::from(*source);
    }
    Ok(vec![HistoryReading::new(element, value, 4)])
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
        return Err(opengl_error(format!(
            "OpenGL resource {} is a buffer and has no pixels",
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

pub fn texel_data(
    capture: &Capture,
    resource: ObjectId,
    data: &[u8],
    selection: Selection,
    region: TexelRegion,
) -> Result<TexelData, Error> {
    let entry = capture.resource(resource)?;
    if matches!(entry.resource.kind, md::ResourceKind::Buffer(_)) {
        return Err(opengl_error(format!(
            "OpenGL resource {} is not a texture and has no texels",
            resource.raw()
        )));
    }
    let format = resource_format(&entry.resource).ok_or_else(|| {
        opengl_error(format!(
            "OpenGL texture format has no pixel decoder for resource {}",
            resource.raw()
        ))
    })?;
    let view = sampled_view(capture, resource, data, selection)?;
    let coordinates = region
        .coordinates(view.extent)
        .map_err(|error| opengl_error(error.to_string()))?;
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
