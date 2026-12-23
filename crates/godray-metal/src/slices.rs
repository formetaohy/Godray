use godray_image::{ImageAspect, ImageSlice, SliceData, SliceRange};
use godray_model::metal as md;

pub fn image_slices<'a>(
    desc: &md::ResourceDesc,
    data: &'a [u8],
) -> Result<Vec<ImageSlice<'a>>, String> {
    let md::ResourceKind::Texture(texture) = &desc.kind else {
        return Err("Metal resource is not a texture".to_owned());
    };
    let format = crate::layout::pixel_format(texture.pixel_format).ok_or_else(|| {
        format!(
            "Metal texture pixel format {} has no pixel layout",
            texture.pixel_format
        )
    })?;
    if format.is_multiplanar() {
        return Err("Metal planar texture content slicing is unsupported".to_owned());
    }
    let layouts = crate::layout::texture_layout(texture)?;
    let expected_bytes = layouts
        .last()
        .map_or(0, |layout| layout.offset + layout.len);
    if expected_bytes != data.len() as u64 {
        return Err(format!(
            "Metal texture content has {} bytes, expected {expected_bytes}",
            data.len()
        ));
    }
    if format.combines_depth_stencil() {
        let mut output = Vec::with_capacity(layouts.len() * 2);
        for layout in layouts {
            let start = usize::try_from(layout.offset)
                .map_err(|_| "Metal texture slice offset overflow".to_owned())?;
            let len = usize::try_from(layout.len)
                .map_err(|_| "Metal texture slice size overflow".to_owned())?;
            let bytes = start
                .checked_add(len)
                .and_then(|end| data.get(start..end))
                .ok_or_else(|| "Metal texture content is truncated".to_owned())?;
            let extent = [layout.width, layout.height, layout.depth];
            let parts = godray_image::split_depth_stencil(format, extent, layout.row_bytes, bytes)
                .map_err(|error| error.to_string())?;
            for (aspect, aspect_data, row_pitch) in [
                (ImageAspect::Depth, parts.depth, parts.depth_row_pitch),
                (ImageAspect::Stencil, parts.stencil, parts.stencil_row_pitch),
            ] {
                output.push(ImageSlice {
                    aspect,
                    mip_level: layout.mip,
                    array_layer: layout.layer,
                    sample: layout.sample,
                    format,
                    extent,
                    row_pitch,
                    source: None,
                    data: SliceData::Owned(aspect_data),
                });
            }
        }
        return Ok(output);
    }
    let aspect = crate::layout::primary_aspect(format)
        .ok_or_else(|| format!("Metal texture format {format} has no exportable aspect"))?;
    let mut output = Vec::with_capacity(layouts.len());
    for layout in layouts {
        let start = usize::try_from(layout.offset)
            .map_err(|_| "Metal texture slice offset overflow".to_owned())?;
        let len = usize::try_from(layout.len)
            .map_err(|_| "Metal texture slice size overflow".to_owned())?;
        let bytes = start
            .checked_add(len)
            .and_then(|end| data.get(start..end))
            .ok_or_else(|| "Metal texture content is truncated".to_owned())?;
        output.push(ImageSlice {
            aspect,
            mip_level: layout.mip,
            array_layer: layout.layer,
            sample: layout.sample,
            format,
            extent: [layout.width, layout.height, layout.depth],
            row_pitch: layout.row_bytes,
            source: Some(SliceRange::new(layout.offset, layout.len)),
            data: SliceData::Borrowed(bytes),
        });
    }
    Ok(output)
}
