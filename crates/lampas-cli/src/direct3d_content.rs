use std::path::Path;

use lampas_core::ObjectId;
use lampas_direct3d::file::{self, Capture};
use lampas_image::{ImageAspect, ImageView, PixelFormat, Ycbcr, encode_exr, encode_png, recombine};
use lampas_model::ContentStage;
use lampas_model::direct3d as md;

use crate::Error;
use crate::content::{AspectChoice, Exported, ExportedSet, Selection};
use lampas_query::adapter::direct3d::sampling::{TextureSlice, select_slice, texture_slices};
use lampas_query::statistics::{Statistics, StatisticsData, buffer_statistics};

pub(crate) fn aspect_choice(value: crate::AspectArg) -> AspectChoice {
    match value {
        crate::AspectArg::Color => AspectChoice::Aspect(ImageAspect::Color),
        crate::AspectArg::Depth => AspectChoice::Aspect(ImageAspect::Depth),
        crate::AspectArg::Stencil => AspectChoice::Aspect(ImageAspect::Stencil),
        crate::AspectArg::Plane0 => AspectChoice::Aspect(ImageAspect::Plane0),
        crate::AspectArg::Plane1 => AspectChoice::Aspect(ImageAspect::Plane1),
        crate::AspectArg::Plane2 => AspectChoice::Aspect(ImageAspect::Plane2),
        crate::AspectArg::Planes => AspectChoice::Recombined,
    }
}

fn d3d_error(message: impl Into<String>) -> Error {
    Error::Direct3D(file::Error::Windows(message.into()))
}

enum Extension {
    Raw,
    Png,
    Exr,
    Dds,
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
            "dds" => Ok(Self::Dds),
            _ => Err(Error::UnsupportedExtension {
                path: out.to_path_buf(),
                extension,
            }),
        }
    }
}

pub(crate) struct ImageSummary {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub aspect: ImageAspect,
}

pub(crate) fn describe_data(
    capture: &Capture,
    resource: ObjectId,
    data: &[u8],
    selection: Selection,
) -> Result<Option<ImageSummary>, Error> {
    let entry = capture.resource(resource)?;
    if entry.resource.is_buffer() || selection.aspect == Some(AspectChoice::Recombined) {
        return Ok(None);
    }
    let slices = texture_slices(&entry.resource, data)?;
    let selected = select_slice(&slices, resource.raw(), selection)?;
    Ok(Some(ImageSummary {
        width: selected.extent[0],
        height: selected.extent[1],
        format: selected.format,
        aspect: selected.aspect,
    }))
}

pub(crate) fn export_data(
    capture: &Capture,
    resource: ObjectId,
    data: &[u8],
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

pub(crate) fn statistics(
    capture: &Capture,
    resource: ObjectId,
    stage: ContentStage,
    frame: u32,
    selection: Selection,
    overlay: bool,
) -> Result<Statistics, Error> {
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
    statistics_data(capture, resource, data, stage, None, selection, overlay)
}

pub(crate) fn statistics_data(
    capture: &Capture,
    resource: ObjectId,
    data: &[u8],
    stage: ContentStage,
    event: Option<u32>,
    selection: Selection,
    overlay: bool,
) -> Result<Statistics, Error> {
    let entry = capture.resource(resource)?;
    let kind = entry.resource.kind.kind_name().to_owned();
    let name = entry.name.clone();
    let mut overlay_image = None;
    let content = match &entry.resource.kind {
        md::ResourceKind::Buffer { .. } => {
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
            StatisticsData::Buffer(buffer_statistics(data))
        }
        md::ResourceKind::Texture(_) => {
            if selection.aspect == Some(AspectChoice::Recombined) {
                return Err(d3d_error(
                    "Direct3D 12 recombined plane content has no numeric statistics",
                ));
            }
            let slices = texture_slices(&entry.resource, data)?;
            let selected = select_slice(&slices, resource.raw(), selection)?;
            let view = selected.view()?;
            let depth = selected.extent[2];
            let view = match selection.depth_slice {
                Some(_) if depth < 2 => return Err(Error::NotVolumetric { depth }),
                Some(index) => view.plane(index).map_err(|error| {
                    d3d_error(format!("Direct3D 12 depth slice selection failed: {error}"))
                })?,
                None => view,
            };
            if overlay {
                let (statistics, image) = view.statistics_with_overlay()?;
                overlay_image = Some(image);
                StatisticsData::Image(Box::new(statistics))
            } else {
                StatisticsData::Image(Box::new(view.statistics()?))
            }
        }
    };
    Ok(Statistics {
        resource,
        kind,
        name,
        stage,
        event,
        selection,
        data: content,
        overlay: overlay_image,
    })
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
    if entry.resource.is_buffer()
        && (selection.mip_level != 0
            || selection.array_layer != 0
            || selection.sample != 0
            || selection.depth_slice.is_some()
            || selection.aspect.is_some())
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
    export_data(capture, resource, data, selection, out, force)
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
        Extension::Dds => crate::content::write_dds_rgba8(
            converted.width,
            converted.height,
            &rgba8(&converted),
            out,
            force,
        ),
    }
}

fn rgba8(image: &lampas_image::FloatImage) -> Vec<u8> {
    image
        .pixels
        .iter()
        .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect()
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
        Extension::Dds => crate::content::write_dds_view(&selected, out, force),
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
    export_all_data(capture, resource, data, stage, aspect, directory, force)
}

pub(crate) fn export_all_data(
    capture: &Capture,
    resource: ObjectId,
    data: &[u8],
    stage: ContentStage,
    aspect: Option<AspectChoice>,
    directory: &Path,
    force: bool,
) -> Result<ExportedSet, Error> {
    let entry = capture.resource(resource)?;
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
