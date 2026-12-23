use crate::error::{Error, Result};
use crate::pixel::ImageAspect;
use crate::view::{FloatImage, ImageView};

pub const MODEL_RGB_IDENTITY: u32 = 0;
pub const MODEL_YCBCR_IDENTITY: u32 = 1;
pub const MODEL_709: u32 = 2;
pub const MODEL_601: u32 = 3;
pub const MODEL_2020: u32 = 4;
pub const RANGE_FULL: u32 = 0;
pub const RANGE_NARROW: u32 = 1;

#[derive(Clone, Copy, Debug)]
pub struct Ycbcr {
    pub model: u32,
    pub range: u32,
}

impl Default for Ycbcr {
    fn default() -> Self {
        Self {
            model: MODEL_709,
            range: RANGE_NARROW,
        }
    }
}

pub fn recombine(
    luma: &ImageView<'_>,
    chroma_blue: &ImageView<'_>,
    chroma_red: &ImageView<'_>,
    conversion: Ycbcr,
) -> Result<FloatImage> {
    let [width, height, _] = luma.extent();
    if width == 0 || height == 0 {
        return Err(Error::EmptyExtent(width, height));
    }
    let luma_layout = luma.layout();
    let luma_plane = luma_layout.plane.ok_or(Error::MissingAspect {
        format: luma.format().name(),
        aspect: "plane 0",
    })?;
    if luma.aspect() != ImageAspect::Plane0 || luma_plane.channels != 1 {
        return Err(Error::MissingAspect {
            format: luma.format().name(),
            aspect: "plane 0",
        });
    }
    let chroma_layout = chroma_blue.layout();
    let chroma_plane = chroma_layout.plane.ok_or(Error::MissingAspect {
        format: chroma_blue.format().name(),
        aspect: "plane 1",
    })?;
    if chroma_blue.aspect() != ImageAspect::Plane1 {
        return Err(Error::MissingAspect {
            format: chroma_blue.format().name(),
            aspect: "plane 1",
        });
    }
    if luma.format() != chroma_blue.format() {
        return Err(Error::InvalidRecombine(format!(
            "luma format {} differs from chroma format {}",
            luma.format().name(),
            chroma_blue.format().name()
        )));
    }
    if luma_plane.subsample_width != 1 || luma_plane.subsample_height != 1 {
        return Err(Error::InvalidRecombine(
            "luma plane must not be subsampled".to_owned(),
        ));
    }
    if !(8..=16).contains(&luma_plane.channel_bits) {
        return Err(Error::InvalidRecombine(format!(
            "plane channel depth {} is outside 8..16 bits",
            luma_plane.channel_bits
        )));
    }
    if chroma_plane.channel_bits != luma_plane.channel_bits
        || chroma_plane.channel_bytes != luma_plane.channel_bytes
        || chroma_plane.channel_shift != luma_plane.channel_shift
    {
        return Err(Error::InvalidRecombine(
            "luma and chroma planes use different channel layouts".to_owned(),
        ));
    }
    let interleaved = match chroma_plane.channels {
        1 => false,
        2 => true,
        channels => {
            return Err(Error::InvalidRecombine(format!(
                "chroma plane carries {channels} channels, expected one or two"
            )));
        }
    };
    let [chroma_width, chroma_height, _] = chroma_blue.extent();
    let subsample_width = chroma_plane.subsample_width.max(1);
    let subsample_height = chroma_plane.subsample_height.max(1);
    if chroma_width < width.div_ceil(subsample_width)
        || chroma_height < height.div_ceil(subsample_height)
    {
        return Err(Error::InvalidRecombine(format!(
            "chroma plane extent {chroma_width}x{chroma_height} is too small for {width}x{height} with subsampling {subsample_width}x{subsample_height}"
        )));
    }
    let red_layout = chroma_red.layout();
    if !interleaved {
        let red_plane = red_layout.plane.ok_or(Error::MissingAspect {
            format: chroma_red.format().name(),
            aspect: "plane 2",
        })?;
        if chroma_red.aspect() != ImageAspect::Plane2 || red_plane.channels != 1 {
            return Err(Error::MissingAspect {
                format: chroma_red.format().name(),
                aspect: "plane 2",
            });
        }
        if chroma_red.format() != luma.format() {
            return Err(Error::InvalidRecombine(format!(
                "red plane format {} differs from luma format {}",
                chroma_red.format().name(),
                luma.format().name()
            )));
        }
        if red_plane.channel_bits != luma_plane.channel_bits
            || red_plane.channel_bytes != luma_plane.channel_bytes
            || red_plane.channel_shift != luma_plane.channel_shift
        {
            return Err(Error::InvalidRecombine(
                "luma and red planes use different channel layouts".to_owned(),
            ));
        }
        if red_plane.subsample_width != subsample_width
            || red_plane.subsample_height != subsample_height
        {
            return Err(Error::InvalidRecombine(
                "red and blue planes use different subsampling".to_owned(),
            ));
        }
        let [red_width, red_height, _] = chroma_red.extent();
        if red_width < width.div_ceil(subsample_width)
            || red_height < height.div_ceil(subsample_height)
        {
            return Err(Error::InvalidRecombine(format!(
                "red plane extent {red_width}x{red_height} is too small for {width}x{height} with subsampling {subsample_width}x{subsample_height}"
            )));
        }
    }
    let component = chroma_plane.channel_bytes as usize;
    let luma_step = luma_layout.element_bytes as usize;
    let chroma_step = chroma_layout.element_bytes as usize;
    let luma_stride = luma.row_pitch() as usize;
    let chroma_stride = chroma_blue.row_pitch() as usize;
    let luma_data = luma.data();
    let blue_data = chroma_blue.data();
    let red_step = if interleaved { component } else { 0 };
    let red_data = if interleaved {
        chroma_blue.data()
    } else {
        chroma_red.data()
    };
    let red_stride = if interleaved {
        chroma_stride
    } else {
        chroma_red.row_pitch() as usize
    };
    let bits = luma_plane.channel_bits;
    let mut pixels = vec![0f32; width as usize * height as usize * 4];
    for y in 0..height {
        let chroma_y =
            ((y / subsample_height) as usize).min(chroma_height.saturating_sub(1) as usize);
        let luma_base = y as usize * luma_stride;
        let chroma_base = chroma_y * chroma_stride;
        let red_base = chroma_y * red_stride;
        for x in 0..width {
            let chroma_x =
                ((x / subsample_width) as usize).min(chroma_width.saturating_sub(1) as usize);
            let luma_offset = luma_base + x as usize * luma_step;
            let chroma_offset = chroma_base + chroma_x * chroma_step;
            let luma_value = luma_plane.channel(luma_data, luma_offset);
            let blue_value = chroma_plane.channel(blue_data, chroma_offset);
            let red_value =
                chroma_plane.channel(red_data, red_base + chroma_x * chroma_step + red_step);
            let colour = to_rgb(luma_value, blue_value, red_value, conversion, bits)?;
            let target = (y as usize * width as usize + x as usize) * 4;
            pixels[target] = colour[0];
            pixels[target + 1] = colour[1];
            pixels[target + 2] = colour[2];
            pixels[target + 3] = 1.0;
        }
    }
    Ok(FloatImage {
        width,
        height,
        pixels,
    })
}

fn to_rgb(luma: f32, blue: f32, red: f32, conversion: Ycbcr, bits: u32) -> Result<[f32; 3]> {
    if matches!(conversion.model, MODEL_RGB_IDENTITY | MODEL_YCBCR_IDENTITY) {
        return Ok([red, luma, blue]);
    }
    let (luma_scale, luma_offset, chroma_scale) = match conversion.range {
        RANGE_FULL => (1.0, 0.0, 1.0),
        RANGE_NARROW if bits == 8 => (255.0 / 219.0, 16.0 / 255.0, 255.0 / 224.0),
        RANGE_NARROW => {
            let factor = (1u32 << (bits - 8)) as f32;
            let maximum = ((1u32 << bits) - 1) as f32;
            (
                maximum / (219.0 * factor),
                16.0 * factor / maximum,
                maximum / (224.0 * factor),
            )
        }
        range => {
            return Err(Error::UnsupportedYcbcr { value: range });
        }
    };
    let chroma_center = (1u32 << (bits - 1)) as f32 / ((1u32 << bits) - 1) as f32;
    let luma = (luma - luma_offset) * luma_scale;
    let blue = (blue - chroma_center) * chroma_scale;
    let red = (red - chroma_center) * chroma_scale;
    let (red_luma, blue_luma) = match conversion.model {
        MODEL_709 => (0.2126, 0.0722),
        MODEL_601 => (0.299, 0.114),
        MODEL_2020 => (0.2627, 0.0593),
        model => {
            return Err(Error::UnsupportedYcbcr { value: model });
        }
    };
    let green_luma = 1.0 - red_luma - blue_luma;
    let red = luma + 2.0 * (1.0 - red_luma) * red;
    let blue = luma + 2.0 * (1.0 - blue_luma) * blue;
    let green = (luma - red_luma * red - blue_luma * blue) / green_luma;
    Ok([red, green, blue])
}
