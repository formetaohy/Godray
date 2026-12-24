use std::path::Path;

use godray_core::ObjectId;
use godray_direct3d::file::{self, Capture};
use godray_model::ContentStage;
use godray_model::direct3d as md;

use crate::Error;
use crate::content::{AspectChoice, Exported, ExportedSet, Selection};
use godray_query::adapter::direct3d::sampling::texture_slices;
use godray_query::statistics::{Statistics, StatisticsData, buffer_statistics};

fn d3d_error(message: impl Into<String>) -> Error {
    Error::Direct3D(file::Error::Windows(message.into()))
}

pub(crate) fn describe_data(
    capture: &Capture,
    resource: ObjectId,
    data: &[u8],
    selection: Selection,
) -> Result<Option<crate::content::ImageSummary>, Error> {
    let entry = capture.resource(resource)?;
    if entry.resource.is_buffer() || selection.aspect == Some(AspectChoice::Recombined) {
        return Ok(None);
    }
    let slices = texture_slices(&entry.resource, data)?;
    Ok(Some(crate::image_content::describe_image(
        "Direct3D 12",
        resource.raw(),
        &slices,
        selection,
    )?))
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
    let extension = crate::content::ExportExtension::parse(out)?;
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
        if !matches!(extension, crate::content::ExportExtension::Raw) {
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
        let format = entry.resource.pixel_format().ok_or_else(|| {
            d3d_error(format!(
                "Direct3D 12 texture format has no pixel decoder for resource {}",
                resource.raw()
            ))
        })?;
        return crate::image_content::export_recombined(
            "Direct3D 12",
            resource,
            format,
            &slices,
            selection,
            extension,
            out,
            force,
        );
    }
    crate::image_content::export_slice(
        "Direct3D 12",
        resource.raw(),
        &slices,
        selection,
        extension,
        out,
        force,
    )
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
            let (statistics, image) = crate::image_content::statistics_slices(
                "Direct3D 12",
                resource.raw(),
                &slices,
                selection,
                overlay,
            )?;
            overlay_image = image;
            statistics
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
    let exported = crate::image_content::export_all_slices(
        resource.raw(),
        &slices,
        multisampled,
        aspect,
        directory,
        force,
    )?;
    if exported.files.is_empty() {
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
    Ok(exported)
}
