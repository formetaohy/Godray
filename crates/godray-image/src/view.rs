use crate::error::{Error, Result};
use crate::format::PixelFormat;
use crate::pixel::{self, AspectLayout, ImageAspect};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct FloatImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<f32>,
}

impl RgbaImage {
    pub fn to_rgba32f(&self) -> FloatImage {
        FloatImage {
            width: self.width,
            height: self.height,
            pixels: self
                .pixels
                .iter()
                .map(|value| f32::from(*value) / 255.0)
                .collect(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ImageView<'a> {
    format: PixelFormat,
    aspect: ImageAspect,
    extent: [u32; 3],
    layout: AspectLayout,
    row_pitch: u32,
    data: &'a [u8],
}

impl<'a> ImageView<'a> {
    pub fn new(
        format: PixelFormat,
        aspect: ImageAspect,
        extent: [u32; 3],
        row_pitch: u32,
        data: &'a [u8],
    ) -> Result<Self> {
        let layout = format.aspect_layout(aspect).ok_or(Error::MissingAspect {
            format: format.name(),
            aspect: aspect.name(),
        })?;
        layout.validate_surface(format, extent, row_pitch, data)?;
        Ok(Self {
            format,
            aspect,
            extent,
            layout,
            row_pitch,
            data,
        })
    }

    pub const fn format(&self) -> PixelFormat {
        self.format
    }

    pub const fn aspect(&self) -> ImageAspect {
        self.aspect
    }

    pub const fn extent(&self) -> [u32; 3] {
        self.extent
    }

    pub const fn row_pitch(&self) -> u32 {
        self.row_pitch
    }

    pub const fn layout(&self) -> AspectLayout {
        self.layout
    }

    pub fn row_bytes(&self) -> u32 {
        self.layout.row_bytes(self.extent)
    }

    pub fn planes(&self) -> u32 {
        self.extent[2]
    }

    pub fn plane_bytes(&self) -> u64 {
        u64::from(self.layout.element_rows(self.extent)).saturating_mul(u64::from(self.row_pitch))
    }

    pub fn data(&self) -> &'a [u8] {
        self.data
    }

    pub fn plane(&self, index: u32) -> Result<Self> {
        let depth = self.extent[2];
        if index >= depth {
            return Err(Error::OutOfDepth { index, depth });
        }
        let stride = usize::try_from(self.plane_bytes()).unwrap_or(usize::MAX);
        let start = stride.saturating_mul(index as usize);
        let end = start.saturating_add(stride);
        let data = self.data.get(start..end).ok_or(Error::Truncated {
            format: self.format.name(),
            width: self.extent[0],
            height: self.extent[1],
            pitch: self.row_pitch,
            needed: end as u64,
            available: self.data.len() as u64,
        })?;
        Ok(Self {
            extent: [self.extent[0], self.extent[1], 1],
            data,
            ..*self
        })
    }

    pub fn tight_bytes(&self) -> Vec<u8> {
        let row_bytes = self.row_bytes() as usize;
        let rows = self.layout.element_rows(self.extent) as usize;
        let stride = self.row_pitch as usize;
        let plane_stride = usize::try_from(self.plane_bytes()).unwrap_or(usize::MAX);
        let slices = self.extent[2] as usize;
        let mut bytes = Vec::with_capacity(row_bytes.saturating_mul(rows).saturating_mul(slices));
        for index in 0..slices {
            let start = index.saturating_mul(plane_stride);
            let end = start.saturating_add(plane_stride);
            let plane = self.data.get(start..end).unwrap_or(&[]);
            for row in plane.chunks(stride).take(rows) {
                bytes.extend_from_slice(row.get(..row_bytes).unwrap_or(row));
            }
        }
        bytes
    }

    pub fn to_rgba8(&self) -> Result<RgbaImage> {
        Ok(pixel::quantize_rgba8(&self.to_rgba32f()?))
    }

    pub fn to_storage_rgba8(&self) -> Result<RgbaImage> {
        if !self.format.is_compressed() || self.aspect != ImageAspect::Color {
            return Err(Error::MissingDecoder {
                format: self.format.name(),
            });
        }
        let width = self.extent[0];
        let height = self.extent[1]
            .checked_mul(self.extent[2])
            .ok_or(Error::ExtentTooLarge {
                width: self.extent[0],
                height: self.extent[1],
                depth: self.extent[2],
            })?;
        let pixels = crate::block::decode_storage_rgba8(
            self.format,
            self.data,
            self.extent,
            self.row_pitch,
        )?;
        Ok(RgbaImage {
            width,
            height,
            pixels,
        })
    }

    pub fn to_sampled_rgba32f(&self) -> Result<FloatImage> {
        if !self.format.is_compressed() || self.aspect != ImageAspect::Color {
            return Err(Error::MissingDecoder {
                format: self.format.name(),
            });
        }
        let width = self.extent[0];
        let height = self.extent[1]
            .checked_mul(self.extent[2])
            .ok_or(Error::ExtentTooLarge {
                width: self.extent[0],
                height: self.extent[1],
                depth: self.extent[2],
            })?;
        let pixels = crate::block::decode_sampled_rgba32f(
            self.format,
            self.data,
            self.extent,
            self.row_pitch,
        )?;
        Ok(FloatImage {
            width,
            height,
            pixels,
        })
    }

    pub fn to_rgba32f(&self) -> Result<FloatImage> {
        pixel::decode_rgba32f(
            self.format,
            self.aspect,
            self.data,
            self.extent,
            self.row_pitch,
        )
    }

    pub fn texel_rgba8(&self, local: [u32; 2]) -> Result<[u8; 4]> {
        let image = self.to_rgba8()?;
        let offset = texel_offset(image.width, image.height, local)?;
        let mut pixel = [0u8; 4];
        pixel.copy_from_slice(&image.pixels[offset..offset + 4]);
        Ok(pixel)
    }

    pub fn texel_rgba32f(&self, local: [u32; 2]) -> Result<[f32; 4]> {
        let image = self.to_rgba32f()?;
        let offset = texel_offset(image.width, image.height, local)?;
        let mut pixel = [0.0f32; 4];
        pixel.copy_from_slice(&image.pixels[offset..offset + 4]);
        Ok(pixel)
    }

    pub fn statistics(&self) -> Result<crate::ImageStatistics> {
        crate::statistics::image(self)
    }

    pub fn statistics_with_overlay(&self) -> Result<(crate::ImageStatistics, crate::RgbaImage)> {
        crate::statistics::image_with_overlay(self)
    }
}

fn texel_offset(width: u32, height: u32, local: [u32; 2]) -> Result<usize> {
    if local[0] >= width || local[1] >= height {
        return Err(Error::OutsideWindow {
            x: local[0],
            y: local[1],
            width,
            height,
        });
    }
    Ok(((local[1] * width + local[0]) * 4) as usize)
}
