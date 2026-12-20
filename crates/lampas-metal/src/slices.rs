use lampas_image::{ImageAspect, ImageSlice, SliceData, SliceRange};
use lampas_model::metal as md;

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
            let parts = lampas_image::split_depth_stencil(format, extent, layout.row_bytes, bytes)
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

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_model::metal as md;

    fn texture_desc(pixel_format: u32, width: u32, height: u32) -> md::TextureDesc {
        md::TextureDesc {
            texture_type: crate::layout::TEXTURE_TYPE_2D,
            pixel_format,
            width,
            height,
            depth: 1,
            mipmap_level_count: 1,
            sample_count: 1,
            array_length: 1,
            usage: 5,
            options: 0,
        }
    }

    #[test]
    fn slices_packed_ycbcr_422_as_color_blocks() {
        for (code, format) in [
            (240, lampas_image::PixelFormat::G8B8G8R8422Unorm),
            (241, lampas_image::PixelFormat::B8G8R8G8422Unorm),
        ] {
            let desc = md::ResourceDesc {
                name: "yuv".to_owned(),
                kind: md::ResourceKind::Texture(texture_desc(code, 4, 2)),
            };
            let data = [
                16u8, 128, 235, 128, 16, 128, 235, 128, 16, 128, 235, 128, 16, 128, 235, 128,
            ];
            let slices = image_slices(&desc, &data).unwrap();
            assert_eq!(slices.len(), 1);
            let slice = &slices[0];
            assert_eq!(slice.aspect, ImageAspect::Color);
            assert_eq!(slice.format, format);
            assert_eq!(slice.mip_level, 0);
            assert_eq!(slice.array_layer, 0);
            assert_eq!(slice.sample, 0);
            assert_eq!(slice.extent, [4, 2, 1]);
            assert_eq!(slice.row_pitch, 8);
            assert_eq!(slice.data.bytes(), &data);
        }
    }

    #[test]
    fn pixel_format_maps_packed_and_pvrtc_formats() {
        for (code, format) in [
            (41, lampas_image::PixelFormat::A1B5G5R5UnormPack16Khr),
            (42, lampas_image::PixelFormat::A4B4G4R4UnormPack16),
            (43, lampas_image::PixelFormat::B5G5R5A1UnormPack16),
            (160, lampas_image::PixelFormat::PVRTC12BppUnormBlockImg),
            (161, lampas_image::PixelFormat::PVRTC12BppSrgbBlockImg),
            (162, lampas_image::PixelFormat::PVRTC14BppUnormBlockImg),
            (163, lampas_image::PixelFormat::PVRTC14BppSrgbBlockImg),
            (164, lampas_image::PixelFormat::PVRTC12BppUnormBlockImg),
            (165, lampas_image::PixelFormat::PVRTC12BppSrgbBlockImg),
            (166, lampas_image::PixelFormat::PVRTC14BppUnormBlockImg),
            (167, lampas_image::PixelFormat::PVRTC14BppSrgbBlockImg),
        ] {
            assert_eq!(crate::layout::pixel_format(code), Some(format));
        }
    }
}
