use std::io::Cursor;
use std::path::Path;

use exr::prelude::{ReadChannels, ReadLayers};

use crate::PixelFormat;
use crate::error::{Error, Result};
use crate::format::{FormatKind, NumericKind, Role};
use crate::pixel::ImageAspect;
use crate::view::{FloatImage, RgbaImage};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentFileKind {
    Png,
    Exr,
    Dds,
}

impl ContentFileKind {
    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "png" => Some(Self::Png),
            "exr" => Some(Self::Exr),
            "dds" => Some(Self::Dds),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ImportedSurface {
    pub mip_level: u32,
    pub array_layer: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub pixels: Vec<f32>,
}

#[derive(Clone, Debug)]
pub struct ImportedImage {
    pub kind: ContentFileKind,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub mip_levels: u32,
    pub array_layers: u32,
    pub surfaces: Vec<ImportedSurface>,
}

#[derive(Clone, Copy, Debug)]
pub struct TargetSurface {
    pub aspect: ImageAspect,
    pub mip_level: u32,
    pub array_layer: u32,
    pub sample: u32,
    pub offset: u64,
    pub row_pitch: u32,
}

impl TargetSurface {
    pub fn new(
        aspect: ImageAspect,
        mip_level: u32,
        array_layer: u32,
        sample: u32,
        offset: u64,
        row_pitch: u32,
    ) -> Self {
        Self {
            aspect,
            mip_level,
            array_layer,
            sample,
            offset,
            row_pitch,
        }
    }
}

impl ImportedImage {
    pub fn single_surface(
        pixels: Vec<f32>,
        width: u32,
        height: u32,
        kind: ContentFileKind,
    ) -> Self {
        Self {
            kind,
            width,
            height,
            depth: 1,
            mip_levels: 1,
            array_layers: 1,
            surfaces: vec![ImportedSurface {
                mip_level: 0,
                array_layer: 0,
                width,
                height,
                depth: 1,
                pixels,
            }],
        }
    }
}

pub fn decode_png(bytes: &[u8]) -> Result<RgbaImage> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|error| Error::Import(format!("png header: {error}")))?;
    let mut buffer = vec![
        0u8;
        reader.output_buffer_size().ok_or_else(|| {
            Error::Import("png image dimensions overflow host address space".to_owned())
        })?
    ];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|error| Error::Import(format!("png decode: {error}")))?;
    let width = info.width;
    let height = info.height;
    let bytes = &buffer[..info.buffer_size()];
    let mut pixels = Vec::with_capacity((width as usize) * (height as usize) * 4);
    match info.color_type {
        png::ColorType::Rgba => pixels.extend_from_slice(bytes),
        png::ColorType::Rgb => {
            for pixel in bytes.as_chunks::<3>().0 {
                pixels.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
            }
        }
        png::ColorType::Grayscale => {
            for &value in bytes {
                pixels.extend_from_slice(&[value, value, value, 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for pixel in bytes.as_chunks::<2>().0 {
                let value = pixel[0];
                pixels.extend_from_slice(&[value, value, value, pixel[1]]);
            }
        }
        png::ColorType::Indexed => {
            return Err(Error::Import(
                "png indexed colour data could not be expanded".to_owned(),
            ));
        }
    }
    validate_pixels(width, height, 1, &pixels)?;
    Ok(RgbaImage {
        width,
        height,
        pixels,
    })
}

pub fn decode_exr(bytes: &[u8]) -> Result<FloatImage> {
    let image = exr::prelude::read()
        .no_deep_data()
        .largest_resolution_level()
        .rgba_channels(
            |resolution, _| vec![vec![0.0f32; resolution.width() * 4]; resolution.height()],
            |pixels: &mut Vec<Vec<f32>>,
             position: exr::prelude::Vec2<usize>,
             (r, g, b, a): (f32, f32, f32, f32)| {
                if let Some(row) = pixels.get_mut(position.y())
                    && let Some(pixel) = row.get_mut(position.x() * 4..position.x() * 4 + 4)
                {
                    pixel[0] = r;
                    pixel[1] = g;
                    pixel[2] = b;
                    pixel[3] = a;
                }
            },
        )
        .first_valid_layer()
        .all_attributes()
        .from_buffered(Cursor::new(bytes))
        .map_err(|error| Error::Import(format!("exr decode: {error}")))?;
    let width = u32::try_from(image.layer_data.size.width())
        .map_err(|_| Error::Import("exr width exceeds u32".to_owned()))?;
    let height = u32::try_from(image.layer_data.size.height())
        .map_err(|_| Error::Import("exr height exceeds u32".to_owned()))?;
    let pixels: Vec<f32> = image
        .layer_data
        .channel_data
        .pixels
        .into_iter()
        .flatten()
        .collect();
    validate_floats(width, height, 1, &pixels)?;
    Ok(FloatImage {
        width,
        height,
        pixels,
    })
}

pub fn decode_dds(bytes: &[u8]) -> Result<ImportedImage> {
    let view = rusty_dds::DdsView::parse(bytes)
        .map_err(|error| Error::Import(format!("dds header: {error}")))?;
    let width = view.get_width();
    let height = view.get_height();
    let depth = view.get_depth().max(1);
    let mip_levels = view.get_num_mipmap_levels().max(1);
    let layer_count = view.subresource_layer_count().max(1);
    let face_count = view.subresource_face_count().max(1);
    let array_layers = layer_count
        .checked_mul(face_count)
        .ok_or_else(|| Error::Import("dds array layer count overflow".to_owned()))?;
    let mut surfaces =
        Vec::with_capacity((mip_levels as usize).saturating_mul(array_layers as usize));
    for layer in 0..layer_count {
        for face in 0..face_count {
            for mip in 0..mip_levels {
                let decoded = view
                    .decode_rgba_f32(rusty_dds::SubresourceId::new(mip, layer, face))
                    .map_err(|error| Error::Import(format!("dds decode: {error}")))?;
                validate_floats(
                    decoded.width,
                    decoded.height,
                    decoded.depth.max(1),
                    &decoded.pixels,
                )?;
                surfaces.push(ImportedSurface {
                    mip_level: mip,
                    array_layer: layer * face_count + face,
                    width: decoded.width,
                    height: decoded.height,
                    depth: decoded.depth.max(1),
                    pixels: decoded.pixels,
                });
            }
        }
    }
    Ok(ImportedImage {
        kind: ContentFileKind::Dds,
        width,
        height,
        depth,
        mip_levels,
        array_layers,
        surfaces,
    })
}

pub fn decode_content_image(kind: ContentFileKind, bytes: &[u8]) -> Result<ImportedImage> {
    match kind {
        ContentFileKind::Png => {
            let image = decode_png(bytes)?;
            let pixels = image
                .pixels
                .into_iter()
                .map(|value| f32::from(value) / 255.0)
                .collect();
            Ok(ImportedImage::single_surface(
                pixels,
                image.width,
                image.height,
                ContentFileKind::Png,
            ))
        }
        ContentFileKind::Exr => {
            let image = decode_exr(bytes)?;
            Ok(ImportedImage::single_surface(
                image.pixels,
                image.width,
                image.height,
                ContentFileKind::Exr,
            ))
        }
        ContentFileKind::Dds => decode_dds(bytes),
    }
}

fn validate_pixels(width: u32, height: u32, depth: u32, pixels: &[u8]) -> Result<()> {
    let needed = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|value| value.checked_mul(u64::from(depth)))
        .and_then(|value| value.checked_mul(4))
        .ok_or_else(|| Error::Import("image pixel count overflow".to_owned()))?;
    if pixels.len() as u64 != needed {
        return Err(Error::Import(format!(
            "image decodes to {} bytes, expected {needed}",
            pixels.len()
        )));
    }
    Ok(())
}

fn validate_floats(width: u32, height: u32, depth: u32, pixels: &[f32]) -> Result<()> {
    let needed = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|value| value.checked_mul(u64::from(depth)))
        .and_then(|value| value.checked_mul(4))
        .ok_or_else(|| Error::Import("image pixel count overflow".to_owned()))?;
    if pixels.len() as u64 != needed {
        return Err(Error::Import(format!(
            "image decodes to {} samples, expected {needed}",
            pixels.len()
        )));
    }
    Ok(())
}

pub fn encode_surface(
    format: PixelFormat,
    width: u32,
    height: u32,
    depth: u32,
    pixels: &[f32],
) -> Result<Vec<u8>> {
    let FormatKind::Color(color) = *format.kind() else {
        return Err(Error::Import(format!(
            "format {} cannot receive decoded image data",
            format.name()
        )));
    };
    if format.is_compressed() || format.is_multiplanar() {
        return Err(Error::Import(format!(
            "format {} cannot receive decoded image data",
            format.name()
        )));
    }
    validate_floats(width, height, depth, pixels)?;
    let element_bytes = color.element_bytes as usize;
    let texels = (width as usize)
        .checked_mul(height as usize)
        .and_then(|value| value.checked_mul(depth as usize))
        .ok_or_else(|| Error::Import("image texel count overflow".to_owned()))?;
    let mut out = vec![0u8; texels.saturating_mul(element_bytes)];
    for (texel, source) in pixels.as_chunks::<4>().0.iter().enumerate() {
        let target = &mut out[texel * element_bytes..(texel + 1) * element_bytes];
        for channel in color.channels {
            let value = match channel.role {
                Role::Red => source[0],
                Role::Green => source[1],
                Role::Blue => source[2],
                Role::Alpha => source[3],
                Role::X => continue,
                Role::Depth | Role::Stencil => {
                    return Err(Error::Import(format!(
                        "format {} has channels that cannot receive decoded colour data",
                        format.name()
                    )));
                }
            };
            let raw = encode_channel(channel.kind, channel.bits, value)?;
            write_bits(target, channel.offset as usize, channel.bits as u32, raw);
        }
    }
    Ok(out)
}

fn write_bits(pixel: &mut [u8], offset: usize, bits: u32, raw: u64) {
    let start = offset / 8;
    let shift = (offset % 8) as u32;
    let span = ((shift + bits).div_ceil(8)) as usize;
    let mut word = 0u128;
    for (index, byte) in pixel[start..start + span].iter().enumerate() {
        word |= u128::from(*byte) << (index * 8);
    }
    let mask = if bits >= 64 {
        u128::from(u64::MAX)
    } else {
        (1u128 << bits) - 1
    };
    let mask_word = mask << shift;
    word = (word & !mask_word) | ((u128::from(raw) & mask) << shift);
    for (index, byte) in pixel[start..start + span].iter_mut().enumerate() {
        *byte = ((word >> (index * 8)) & 0xff) as u8;
    }
}

fn encode_channel(kind: NumericKind, bits: u8, value: f32) -> Result<u64> {
    let mask = if bits >= 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    };
    let raw = match kind {
        NumericKind::Unorm => {
            let scale = mask as f32;
            (value.clamp(0.0, 1.0) * scale).round() as u64
        }
        NumericKind::Snorm => {
            let scale = ((1u64 << (bits - 1)) - 1) as f32;
            let signed = (value.clamp(-1.0, 1.0) * scale).round() as i64;
            (signed as u64) & mask
        }
        NumericKind::Float => match bits {
            16 => u64::from(f32_to_half(value)),
            32 => u64::from(value.to_bits()),
            _ => {
                return Err(Error::Import(format!(
                    "float channels with {bits} bits cannot receive image data"
                )));
            }
        },
        NumericKind::Uint | NumericKind::Uscaled => {
            (value.clamp(0.0, 1.0) * mask as f32).round() as u64
        }
        NumericKind::Sint | NumericKind::Sscaled => {
            let scale = ((1u64 << (bits - 1)) - 1) as f32;
            let signed = ((value.clamp(0.0, 1.0) * 2.0 - 1.0) * scale).round() as i64;
            (signed as u64) & mask
        }
        NumericKind::Sfixed5 | NumericKind::Ufloat => {
            return Err(Error::Import(
                "packed numeric channels cannot receive decoded colour data".to_owned(),
            ));
        }
    };
    Ok(raw & mask)
}

fn f32_to_half(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    let mantissa = bits & 0x007f_ffff;
    if exponent <= 0 {
        if exponent < -10 {
            return sign;
        }
        let mantissa = mantissa | 0x0080_0000;
        let shift = 14 - exponent;
        let rounded = (mantissa + (1 << (shift - 1))) >> shift;
        return sign | rounded as u16;
    }
    if exponent >= 0x1f {
        return sign | 0x7c00 | if mantissa == 0 { 0 } else { 1 };
    }
    let rounded = mantissa + 0x0000_1000;
    let mut half = sign | ((exponent as u16) << 10) | ((rounded >> 13) as u16 & 0x03ff);
    if rounded & 0x0080_0000 != 0 {
        half = sign | (((exponent + 1) as u16) << 10);
        if exponent + 1 >= 0x1f {
            half = sign | 0x7c00;
        }
    }
    half
}

pub fn apply_image_import(
    format: PixelFormat,
    extent: [u32; 3],
    mip_levels: u32,
    array_layers: u32,
    samples: u32,
    targets: &[TargetSurface],
    imported: &ImportedImage,
    base: &mut [u8],
) -> Result<usize> {
    if samples != 1 {
        return Err(Error::Import(format!(
            "image import supports single sampled textures, but the resource has {samples} samples"
        )));
    }
    let Some(layout) = format.aspect_layout(ImageAspect::Color) else {
        return Err(Error::Import(format!(
            "format {} has no colour aspect to import into",
            format.name()
        )));
    };
    if !matches!(format.kind(), FormatKind::Color(_)) {
        return Err(Error::Import(format!(
            "format {} cannot receive decoded image data",
            format.name()
        )));
    }
    let color_targets: Vec<&TargetSurface> = targets
        .iter()
        .filter(|target| target.aspect == ImageAspect::Color && target.sample == 0)
        .collect();
    let mut written = 0usize;
    match imported.kind {
        ContentFileKind::Png | ContentFileKind::Exr => {
            if mip_levels != 1 || array_layers != 1 || extent[2] != 1 {
                return Err(Error::Import(format!(
                    "{} import requires a single mip, single layer 2D texture, but the resource has {mip_levels} mip(s), {array_layers} layer(s) and depth {}",
                    if imported.kind == ContentFileKind::Png {
                        "PNG"
                    } else {
                        "EXR"
                    },
                    extent[2]
                )));
            }
            let surface = &imported.surfaces[0];
            if surface.mip_level != 0
                || surface.array_layer != 0
                || surface.width != extent[0]
                || surface.height != extent[1]
                || surface.depth != 1
            {
                return Err(Error::Import(format!(
                    "image is {}x{} but resource extent is {}x{}",
                    surface.width, surface.height, extent[0], extent[1]
                )));
            }
            let Some(target) = color_targets
                .iter()
                .find(|target| target.mip_level == 0 && target.array_layer == 0)
            else {
                return Err(Error::Import(
                    "resource content has no colour mip 0 layer 0 surface".to_owned(),
                ));
            };
            let encoded = encode_surface(
                format,
                surface.width,
                surface.height,
                surface.depth,
                &surface.pixels,
            )?;
            write_surface(base, target, &layout, extent, surface.mip_level, &encoded)?;
            written += encoded.len();
        }
        ContentFileKind::Dds => {
            if imported.mip_levels != mip_levels
                || imported.array_layers != array_layers
                || imported.width != extent[0]
                || imported.height != extent[1]
                || imported.depth != extent[2]
            {
                return Err(Error::Import(format!(
                    "DDS holds {}x{}x{} with {} mip(s) and {} layer(s), but the resource holds {}x{}x{} with {mip_levels} mip(s), {array_layers} layer(s)",
                    imported.width,
                    imported.height,
                    imported.depth,
                    imported.mip_levels,
                    imported.array_layers,
                    extent[0],
                    extent[1],
                    extent[2]
                )));
            }
            if color_targets.len() != imported.surfaces.len() {
                return Err(Error::Import(format!(
                    "DDS holds {} surfaces but the resource has {} colour surfaces",
                    imported.surfaces.len(),
                    color_targets.len()
                )));
            }
            for surface in &imported.surfaces {
                let Some(target) = color_targets.iter().find(|target| {
                    target.mip_level == surface.mip_level
                        && target.array_layer == surface.array_layer
                }) else {
                    return Err(Error::Import(format!(
                        "resource has no colour surface at mip {} layer {}",
                        surface.mip_level, surface.array_layer
                    )));
                };
                let expected = layout.pixel_level_extent(extent, surface.mip_level);
                if surface.width != expected[0]
                    || surface.height != expected[1]
                    || surface.depth != expected[2]
                {
                    return Err(Error::Import(format!(
                        "DDS mip {} layer {} is {}x{}x{}, but the resource expects {}x{}x{}",
                        surface.mip_level,
                        surface.array_layer,
                        surface.width,
                        surface.height,
                        surface.depth,
                        expected[0],
                        expected[1],
                        expected[2]
                    )));
                }
                let encoded = encode_surface(
                    format,
                    surface.width,
                    surface.height,
                    surface.depth,
                    &surface.pixels,
                )?;
                write_surface(base, target, &layout, extent, surface.mip_level, &encoded)?;
                written += encoded.len();
            }
        }
    }
    Ok(written)
}

fn write_surface(
    base: &mut [u8],
    target: &TargetSurface,
    layout: &crate::pixel::AspectLayout,
    extent: [u32; 3],
    mip_level: u32,
    encoded: &[u8],
) -> Result<()> {
    let geometry = layout.geometry(extent, mip_level);
    let row_bytes = geometry.row_bytes as usize;
    let rows = geometry.rows as usize;
    let slices = geometry.slices as usize;
    if target.row_pitch < geometry.row_bytes {
        return Err(Error::Import(format!(
            "surface row pitch {} is smaller than the {row_bytes} byte row",
            target.row_pitch
        )));
    }
    let expected = row_bytes
        .checked_mul(rows)
        .and_then(|value| value.checked_mul(slices))
        .ok_or_else(|| Error::Import("surface byte count overflow".to_owned()))?;
    if encoded.len() != expected {
        return Err(Error::Import(format!(
            "encoded surface holds {} bytes, expected {expected}",
            encoded.len()
        )));
    }
    let row_pitch = target.row_pitch as usize;
    for slice in 0..slices {
        for row in 0..rows {
            let source = (slice * rows + row) * row_bytes;
            let destination = u64::try_from(slice * rows + row)
                .ok()
                .and_then(|value| value.checked_mul(row_pitch as u64))
                .and_then(|value| value.checked_add(target.offset))
                .and_then(|value| usize::try_from(value).ok())
                .ok_or_else(|| Error::Import("surface offset overflow".to_owned()))?;
            let end = destination
                .checked_add(row_bytes)
                .ok_or_else(|| Error::Import("surface offset overflow".to_owned()))?;
            let length = base.len();
            let destination_row = base.get_mut(destination..end).ok_or_else(|| {
                Error::Import(format!(
                    "surface write at offset {destination} with {row_bytes} bytes exceeds the {length} byte content"
                ))
            })?;
            destination_row.copy_from_slice(&encoded[source..source + row_bytes]);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_exr_and_dds_import_into_colour_surfaces() {
        let rgba = [
            255u8, 0, 128, 255, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120,
        ];
        let targets = [TargetSurface::new(ImageAspect::Color, 0, 0, 0, 0, 8)];

        let png = crate::encode_png(2, 2, &rgba).unwrap();
        let imported = decode_content_image(ContentFileKind::Png, &png).unwrap();
        let mut data = vec![0u8; 16];
        apply_image_import(
            PixelFormat::R8G8B8A8Unorm,
            [2, 2, 1],
            1,
            1,
            1,
            &targets,
            &imported,
            &mut data,
        )
        .unwrap();
        assert_eq!(data, rgba);

        let dds = crate::encode_dds(
            &crate::ImageView::new(
                PixelFormat::R8G8B8A8Unorm,
                ImageAspect::Color,
                [2, 2, 1],
                8,
                &rgba,
            )
            .unwrap(),
        )
        .unwrap();
        let imported = decode_content_image(ContentFileKind::Dds, &dds).unwrap();
        let mut data = vec![0u8; 16];
        apply_image_import(
            PixelFormat::R8G8B8A8Unorm,
            [2, 2, 1],
            1,
            1,
            1,
            &targets,
            &imported,
            &mut data,
        )
        .unwrap();
        assert_eq!(data, rgba);

        let floats = [
            1.0f32, 0.25, 0.5, 1.0, -0.5, 2.0, 0.0, 0.75, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0,
        ];
        let exr = crate::encode_exr(2, 2, &floats).unwrap();
        let imported = decode_content_image(ContentFileKind::Exr, &exr).unwrap();
        let mut data = vec![0u8; 64];
        let targets = [TargetSurface::new(ImageAspect::Color, 0, 0, 0, 0, 32)];
        apply_image_import(
            PixelFormat::R32G32B32A32Sfloat,
            [2, 2, 1],
            1,
            1,
            1,
            &targets,
            &imported,
            &mut data,
        )
        .unwrap();
        let decoded: Vec<f32> = data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| f32::from_le_bytes(*chunk))
            .collect();
        assert_eq!(decoded, floats);
    }
}
