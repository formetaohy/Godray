use godray_core::ObjectId;
use godray_image::ImageAspect;
use godray_model::vulkan::{Content, ContentSnapshot};

use crate::adapter::Error;
use crate::adapter::selection::{AspectChoice, Selection};
use crate::history::HistoryReading;
use crate::texel::{TexelData, TexelRegion, TexelSample};

fn vulkan_error(message: impl Into<String>) -> Error {
    Error::UnsupportedQuery(message.into())
}

pub fn texel_data(
    content: &ContentSnapshot,
    resource: ObjectId,
    selection: Selection,
    region: TexelRegion,
) -> Result<TexelData, Error> {
    let Content::Image {
        image,
        format,
        extent,
        ..
    } = &content.content
    else {
        return Err(vulkan_error(format!(
            "Vulkan resource {} is not an image and has no texels",
            resource.raw()
        )));
    };
    if *image != resource {
        return Err(vulkan_error(format!(
            "Vulkan content belongs to resource {} instead of resource {}",
            image.raw(),
            resource.raw()
        )));
    }
    let aspects = content
        .content
        .aspects(selection.mip_level, selection.array_layer);
    let aspect = match selection.aspect {
        Some(AspectChoice::Aspect(aspect)) => aspect,
        Some(AspectChoice::Recombined) => {
            return Err(vulkan_error(format!(
                "Vulkan image {} must be read one plane at a time",
                resource.raw()
            )));
        }
        None => aspects
            .first()
            .copied()
            .or_else(|| format.is_multiplanar().then_some(ImageAspect::Plane0))
            .unwrap_or_else(|| {
                if format.is_depth() {
                    ImageAspect::Depth
                } else if format.aspect_layout(ImageAspect::Color).is_some() {
                    ImageAspect::Color
                } else if format.aspect_layout(ImageAspect::Stencil).is_some() {
                    ImageAspect::Stencil
                } else {
                    ImageAspect::Color
                }
            }),
    };
    let layer = content
        .content
        .layer_with_aspect(
            selection.mip_level,
            selection.array_layer,
            selection.sample,
            aspect,
        )
        .ok_or_else(|| {
            if aspects.is_empty() {
                Error::MissingSubresource {
                    id: resource.raw(),
                    mip: selection.mip_level,
                    layer: selection.array_layer,
                }
            } else {
                Error::MissingSubresourceAspect {
                    id: resource.raw(),
                    mip: selection.mip_level,
                    layer: selection.array_layer,
                    aspect: aspect.name(),
                }
            }
        })?;
    let extent = format.level_extent(*extent, selection.mip_level);
    let layout = format.aspect_layout(aspect).ok_or(Error::MissingAspect {
        id: resource.raw(),
        aspect: aspect.name(),
    })?;
    let (data, extent) = match selection.depth_slice {
        Some(index) => {
            if layout.element_depth > 1 {
                return Err(vulkan_error(format!(
                    "Vulkan compressed 3D image {} cannot be sliced by pixel depth",
                    resource.raw()
                )));
            }
            let depth = extent[2];
            if depth < 2 {
                return Err(vulkan_error(format!(
                    "Vulkan image {} is not volumetric: depth {depth}",
                    resource.raw()
                )));
            }
            if index >= depth {
                return Err(vulkan_error(format!(
                    "Vulkan image {} depth slice {index} is outside depth {depth}",
                    resource.raw()
                )));
            }
            let plane_bytes = u64::from(layer.row_pitch)
                .checked_mul(u64::from(layout.element_rows([extent[0], extent[1], 1])))
                .ok_or_else(|| vulkan_error("Vulkan texel plane offset overflow"))?;
            let start = usize::try_from(
                plane_bytes
                    .checked_mul(u64::from(index))
                    .ok_or_else(|| vulkan_error("Vulkan texel plane offset overflow"))?,
            )
            .map_err(|_| vulkan_error("Vulkan texel plane offset does not fit this host"))?;
            let len = usize::try_from(plane_bytes)
                .map_err(|_| vulkan_error("Vulkan texel plane size does not fit this host"))?;
            let end = start
                .checked_add(len)
                .ok_or_else(|| vulkan_error("Vulkan texel plane offset overflow"))?;
            let data = layer
                .data
                .get(start..end)
                .ok_or(Error::IncompleteContent(resource.raw()))?;
            (data, [extent[0], extent[1], 1])
        }
        None => (layer.data.as_slice(), extent),
    };
    let coordinates = region
        .coordinates(extent)
        .map_err(|error| vulkan_error(error.to_string()))?;
    let mut samples = Vec::with_capacity(coordinates.len());
    for (x, y) in coordinates {
        let window = layout.texel_window(aspect, extent, x, y).ok_or_else(|| {
            vulkan_error(format!(
                "Vulkan texel {x},{y} lies outside {}x{}",
                extent[0], extent[1]
            ))
        })?;
        let offset = window
            .layer_offset(layer.row_pitch)
            .ok_or_else(|| vulkan_error("Vulkan texel offset overflow"))?;
        let start = usize::try_from(offset)
            .map_err(|_| vulkan_error("Vulkan texel offset does not fit this host"))?;
        let end = start
            .checked_add(window.element_bytes as usize)
            .ok_or_else(|| vulkan_error("Vulkan texel offset overflow"))?;
        let element = data
            .get(start..end)
            .ok_or(Error::IncompleteContent(resource.raw()))?;
        let reading =
            godray_vulkan::frame::history::Reading::of(resource, element, *format, aspect, window)
                .map_err(|error| vulkan_error(format!("Vulkan texel read failed: {error}")))?;
        let reading = HistoryReading::new(reading.bytes(), reading.value(), reading.channels());
        samples.push(TexelSample::new(x, y, aspect, &reading));
    }
    Ok(TexelData {
        format: *format,
        aspect,
        extent,
        region: region.view(),
        samples,
    })
}
