use std::path::Path;

use godray_core::ObjectId;
use godray_image::{ImageAspect, ImageView, PixelFormat, RgbaImage, Ycbcr, recombine};
use godray_query::adapter::texture::{TextureSlice, select_slice};
use godray_query::statistics::StatisticsData;

use crate::Error;
use crate::content::{
    AspectChoice, ExportExtension, Exported, ExportedSet, ImageSummary, Selection,
};

fn d3d_error(message: impl Into<String>) -> Error {
    Error::Direct3D(godray_direct3d::file::Error::Windows(message.into()))
}

pub(crate) fn describe_image(
    api: &'static str,
    resource: u32,
    slices: &[TextureSlice<'_>],
    selection: Selection,
) -> Result<ImageSummary, Error> {
    let selected = select_slice(slices, resource, selection, api)?;
    Ok(ImageSummary {
        width: selected.extent[0],
        height: selected.extent[1],
        format: selected.format,
        aspect: selected.aspect,
    })
}

pub(crate) fn write_slice(
    slice: &TextureSlice<'_>,
    extension: ExportExtension,
    depth_slice: Option<u32>,
    resource: u32,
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
    if depth_slice.is_none()
        && depth > 1
        && !matches!(extension, ExportExtension::Raw | ExportExtension::Dds)
    {
        return Err(Error::MultiSlice {
            id: resource,
            slices: depth,
            path: out.to_path_buf(),
        });
    }
    crate::content::write_view(&selected, extension, out, force)
}

pub(crate) fn export_slice(
    api: &'static str,
    resource: u32,
    slices: &[TextureSlice<'_>],
    selection: Selection,
    extension: ExportExtension,
    out: &Path,
    force: bool,
) -> Result<Exported, Error> {
    let selected = select_slice(slices, resource, selection, api)?;
    write_slice(
        selected,
        extension,
        selection.depth_slice,
        resource,
        out,
        force,
    )
}

pub(crate) fn export_recombined(
    api: &'static str,
    resource: ObjectId,
    format: PixelFormat,
    slices: &[TextureSlice<'_>],
    selection: Selection,
    extension: ExportExtension,
    out: &Path,
    force: bool,
) -> Result<Exported, Error> {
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
        ImageView::new(
            format,
            aspect,
            slice.extent,
            slice.row_pitch,
            slice.data.as_ref(),
        )
        .map_err(|error| d3d_error(format!("{api} texture view failed: {error}")))
    };
    let luma = plane(ImageAspect::Plane0, "plane 0")?;
    let blue = plane(ImageAspect::Plane1, "plane 1")?;
    let red = match find(ImageAspect::Plane2) {
        Some(slice) => ImageView::new(
            format,
            ImageAspect::Plane2,
            slice.extent,
            slice.row_pitch,
            slice.data.as_ref(),
        )
        .map_err(|error| d3d_error(format!("{api} texture view failed: {error}")))?,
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
    crate::content::write_recombined_image(&converted, extension, out, force)
}

pub(crate) fn statistics_slices(
    api: &'static str,
    resource: u32,
    slices: &[TextureSlice<'_>],
    selection: Selection,
    overlay: bool,
) -> Result<(StatisticsData, Option<RgbaImage>), Error> {
    let selected = select_slice(slices, resource, selection, api)?;
    let view = selected.view()?;
    let depth = selected.extent[2];
    let view = match selection.depth_slice {
        Some(_) if depth < 2 => return Err(Error::NotVolumetric { depth }),
        Some(index) => view
            .plane(index)
            .map_err(|error| d3d_error(format!("{api} depth slice selection failed: {error}")))?,
        None => view,
    };
    if overlay {
        let (statistics, image) = view.statistics_with_overlay()?;
        Ok((StatisticsData::Image(Box::new(statistics)), Some(image)))
    } else {
        Ok((StatisticsData::Image(Box::new(view.statistics()?)), None))
    }
}

pub(crate) fn export_all_slices(
    resource: u32,
    slices: &[TextureSlice<'_>],
    multisampled: bool,
    aspect: Option<AspectChoice>,
    directory: &Path,
    force: bool,
) -> Result<ExportedSet, Error> {
    let mut files = Vec::new();
    let mut bytes = 0u64;
    for slice in slices {
        if let Some(AspectChoice::Aspect(chosen)) = aspect
            && slice.aspect != chosen
        {
            continue;
        }
        let stem = if multisampled {
            format!(
                "{resource}-mip{}-layer{}-sample{}-plane{}-{}",
                slice.mip,
                slice.layer,
                slice.sample,
                slice.plane,
                slice.aspect.name()
            )
        } else {
            format!(
                "{resource}-mip{}-layer{}-plane{}-{}",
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
            crate::content::write_file(&path, slice.data.as_ref(), force)?;
            bytes += slice.data.len() as u64;
            files.push(path);
        }
    }
    Ok(ExportedSet { files, bytes })
}
