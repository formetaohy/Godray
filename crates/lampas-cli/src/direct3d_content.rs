use std::path::Path;

use lampas_core::ObjectId;
use lampas_direct3d::file::{self, Capture};
use lampas_image::{
    ImageAspect, ImageView, PixelFormat, Ycbcr, encode_exr, encode_png, mip_extent, recombine,
};
use lampas_model::ContentStage;
use lampas_model::direct3d as md;

use crate::Error;
use crate::content::{AspectChoice, Exported, ExportedSet, Selection};

fn d3d_error(message: impl Into<String>) -> Error {
    Error::Direct3D(file::Error::Windows(message.into()))
}

enum Extension {
    Raw,
    Png,
    Exr,
}

impl Extension {
    fn parse(out: &Path) -> Result<Self, Error> {
        let extension = out
            .extension()
            .and_then(|value| value.to_str())
            .ok_or_else(|| Error::MissingExtension {
                path: out.to_path_buf(),
            })?
            .to_lowercase();
        match extension.as_str() {
            "raw" => Ok(Self::Raw),
            "png" => Ok(Self::Png),
            "exr" => Ok(Self::Exr),
            _ => Err(Error::UnsupportedExtension {
                path: out.to_path_buf(),
                extension,
            }),
        }
    }
}

struct TextureSlice<'a> {
    mip: u32,
    layer: u32,
    sample: u32,
    plane: u32,
    format: PixelFormat,
    aspect: ImageAspect,
    extent: [u32; 3],
    row_pitch: u32,
    data: &'a [u8],
}

impl<'a> TextureSlice<'a> {
    fn view(&self) -> Result<ImageView<'a>, Error> {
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

fn texture_slices<'a>(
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

pub(crate) fn sample_pixel(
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

pub(crate) fn export(
    capture: &Capture,
    resource: ObjectId,
    stage: ContentStage,
    frame: u32,
    selection: Selection,
    out: &Path,
    force: bool,
) -> Result<Exported, Error> {
    let entry = capture.resource(resource)?;
    let extension = Extension::parse(out)?;
    if entry.resource.is_buffer() {
        if selection.mip_level != 0
            || selection.array_layer != 0
            || selection.sample != 0
            || selection.depth_slice.is_some()
            || selection.aspect.is_some()
        {
            return Err(d3d_error(format!(
                "Direct3D 12 resource {} is a buffer and has no subresources",
                resource.raw()
            )));
        }
        let data = capture.content(frame, resource, stage).ok_or_else(|| {
            d3d_error(format!(
                "resource {} has no {} content",
                resource.raw(),
                match stage {
                    ContentStage::Start => "start",
                    ContentStage::End => "end",
                }
            ))
        })?;
        if !matches!(extension, Extension::Raw) {
            return Err(Error::UnsupportedExtension {
                path: out.to_path_buf(),
                extension: out
                    .extension()
                    .and_then(|value| value.to_str())
                    .unwrap_or_default()
                    .to_owned(),
            });
        }
        crate::content::write_file(out, data, force)?;
        return Ok(Exported {
            bytes: data.len() as u64,
            format: "buffer",
        });
    }
    let data = capture.content(frame, resource, stage).ok_or_else(|| {
        d3d_error(format!(
            "resource {} has no {} content",
            resource.raw(),
            match stage {
                ContentStage::Start => "start",
                ContentStage::End => "end",
            }
        ))
    })?;
    let slices = texture_slices(&entry.resource, data)?;
    if selection.aspect == Some(AspectChoice::Recombined) {
        return export_recombined(
            resource,
            &entry.resource,
            &slices,
            selection,
            extension,
            out,
            force,
        );
    }
    let selected = select_slice(&slices, resource.raw(), selection)?;
    write_slice(selected, extension, selection.depth_slice, out, force)
}

fn export_recombined(
    resource: ObjectId,
    desc: &md::ResourceDesc,
    slices: &[TextureSlice<'_>],
    selection: Selection,
    extension: Extension,
    out: &Path,
    force: bool,
) -> Result<Exported, Error> {
    let format = desc.pixel_format().ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 12 texture format has no pixel decoder for resource {}",
            resource.raw()
        ))
    })?;
    if format.plane_count().is_none() {
        return Err(Error::MissingAspect {
            id: resource.raw(),
            aspect: "plane",
        });
    }
    if selection.depth_slice.is_some() {
        return Err(Error::NotImage);
    }
    let find = |aspect: ImageAspect| {
        slices.iter().find(|slice| {
            slice.mip == selection.mip_level
                && slice.layer == selection.array_layer
                && slice.sample == selection.sample
                && slice.aspect == aspect
        })
    };
    let plane = |aspect: ImageAspect, name: &'static str| -> Result<ImageView<'_>, Error> {
        let slice = find(aspect).ok_or(Error::MissingSubresourceAspect {
            id: resource.raw(),
            mip: selection.mip_level,
            layer: selection.array_layer,
            aspect: name,
        })?;
        ImageView::new(format, aspect, slice.extent, slice.row_pitch, slice.data)
            .map_err(|error| d3d_error(format!("Direct3D 12 texture view failed: {error}")))
    };
    let luma = plane(ImageAspect::Plane0, "plane 0")?;
    let blue = plane(ImageAspect::Plane1, "plane 1")?;
    let red = match find(ImageAspect::Plane2) {
        Some(slice) => ImageView::new(
            format,
            ImageAspect::Plane2,
            slice.extent,
            slice.row_pitch,
            slice.data,
        )
        .map_err(|error| d3d_error(format!("Direct3D 12 texture view failed: {error}")))?,
        None if format.plane_count() == Some(3) => {
            return Err(Error::MissingSubresourceAspect {
                id: resource.raw(),
                mip: selection.mip_level,
                layer: selection.array_layer,
                aspect: "plane 2",
            });
        }
        None => plane(ImageAspect::Plane1, "plane 1")?,
    };
    let converted = recombine(&luma, &blue, &red, Ycbcr::default())?;
    match extension {
        Extension::Raw => {
            let bytes = rgba8(&converted);
            crate::content::write_file(out, &bytes, force)?;
            Ok(Exported {
                bytes: bytes.len() as u64,
                format: "image",
            })
        }
        Extension::Png => {
            let encoded = encode_png(converted.width, converted.height, &rgba8(&converted))?;
            crate::content::write_file(out, &encoded, force)?;
            Ok(Exported {
                bytes: encoded.len() as u64,
                format: "png",
            })
        }
        Extension::Exr => {
            let encoded = encode_exr(converted.width, converted.height, &converted.pixels)?;
            crate::content::write_file(out, &encoded, force)?;
            Ok(Exported {
                bytes: encoded.len() as u64,
                format: "exr",
            })
        }
    }
}

fn rgba8(image: &lampas_image::FloatImage) -> Vec<u8> {
    image
        .pixels
        .iter()
        .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect()
}

fn select_slice<'a, 'b>(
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

fn write_slice(
    slice: &TextureSlice<'_>,
    extension: Extension,
    depth_slice: Option<u32>,
    out: &Path,
    force: bool,
) -> Result<Exported, Error> {
    let view = slice.view()?;
    let depth = slice.extent[2];
    let selected = match depth_slice {
        Some(_) if depth < 2 => {
            return Err(Error::NotVolumetric { depth });
        }
        Some(index) => view.plane(index)?,
        None => view,
    };
    match extension {
        Extension::Raw => {
            let bytes = selected.tight_bytes();
            crate::content::write_file(out, &bytes, force)?;
            Ok(Exported {
                bytes: bytes.len() as u64,
                format: "image",
            })
        }
        Extension::Png => {
            if depth_slice.is_none() && depth > 1 {
                return Err(Error::MultiSlice {
                    id: 0,
                    slices: depth,
                    path: out.to_path_buf(),
                });
            }
            let image = selected
                .to_rgba8()
                .map_err(|error| d3d_error(format!("Direct3D 12 PNG decode failed: {error}")))?;
            let encoded = encode_png(image.width, image.height, &image.pixels)?;
            crate::content::write_file(out, &encoded, force)?;
            Ok(Exported {
                bytes: encoded.len() as u64,
                format: "png",
            })
        }
        Extension::Exr => {
            if depth_slice.is_none() && depth > 1 {
                return Err(Error::MultiSlice {
                    id: 0,
                    slices: depth,
                    path: out.to_path_buf(),
                });
            }
            let image = selected
                .to_rgba32f()
                .map_err(|error| d3d_error(format!("Direct3D 12 EXR decode failed: {error}")))?;
            let encoded = encode_exr(image.width, image.height, &image.pixels)?;
            crate::content::write_file(out, &encoded, force)?;
            Ok(Exported {
                bytes: encoded.len() as u64,
                format: "exr",
            })
        }
    }
}

pub(crate) fn export_all(
    capture: &Capture,
    resource: ObjectId,
    stage: ContentStage,
    frame: u32,
    aspect: Option<AspectChoice>,
    directory: &Path,
    force: bool,
) -> Result<ExportedSet, Error> {
    let entry = capture.resource(resource)?;
    let data = capture.content(frame, resource, stage).ok_or_else(|| {
        d3d_error(format!(
            "resource {} has no {} content",
            resource.raw(),
            match stage {
                ContentStage::Start => "start",
                ContentStage::End => "end",
            }
        ))
    })?;
    std::fs::create_dir_all(directory)?;
    if entry.resource.is_buffer() {
        let path = directory.join(format!("{}-buffer.raw", resource.raw()));
        crate::content::write_file(&path, data, force)?;
        return Ok(ExportedSet {
            files: vec![path],
            bytes: data.len() as u64,
        });
    }
    let slices = texture_slices(&entry.resource, data)?;
    let multisampled = entry.resource.sample_count() > 1;
    let mut files = Vec::new();
    let mut bytes = 0u64;
    for slice in &slices {
        if let Some(AspectChoice::Aspect(chosen)) = aspect
            && slice.aspect != chosen
        {
            continue;
        }
        let stem = if multisampled {
            format!(
                "{}-mip{}-layer{}-sample{}-plane{}-{}",
                resource.raw(),
                slice.mip,
                slice.layer,
                slice.sample,
                slice.plane,
                slice.aspect.name()
            )
        } else {
            format!(
                "{}-mip{}-layer{}-plane{}-{}",
                resource.raw(),
                slice.mip,
                slice.layer,
                slice.plane,
                slice.aspect.name()
            )
        };
        if slice.extent[2] > 1 {
            let view = slice.view()?;
            for index in 0..slice.extent[2] {
                let path = directory.join(format!("{stem}-slice{index}.raw"));
                let data = view.plane(index)?.tight_bytes();
                crate::content::write_file(&path, &data, force)?;
                bytes += data.len() as u64;
                files.push(path);
            }
        } else {
            let path = directory.join(format!("{stem}.raw"));
            crate::content::write_file(&path, slice.data, force)?;
            bytes += slice.data.len() as u64;
            files.push(path);
        }
    }
    if files.is_empty() {
        if let Some(AspectChoice::Aspect(chosen)) = aspect {
            return Err(Error::MissingAspect {
                id: resource.raw(),
                aspect: chosen.name(),
            });
        }
        return Err(d3d_error(format!(
            "resource {} has no {} content",
            resource.raw(),
            match stage {
                ContentStage::Start => "start",
                ContentStage::End => "end",
            }
        )));
    }
    Ok(ExportedSet { files, bytes })
}
