use godray_image::{ImageAspect, PixelFormat};
use godray_model::ContentRange;
use godray_model::metal as md;

pub const TEXTURE_TYPE_1D: u32 = 0;
pub const TEXTURE_TYPE_1D_ARRAY: u32 = 1;
pub const TEXTURE_TYPE_2D: u32 = 2;
pub const TEXTURE_TYPE_2D_ARRAY: u32 = 3;
pub const TEXTURE_TYPE_2D_MULTISAMPLE: u32 = 4;
pub const TEXTURE_TYPE_CUBE: u32 = 5;
pub const TEXTURE_TYPE_CUBE_ARRAY: u32 = 6;
pub const TEXTURE_TYPE_3D: u32 = 7;
pub const TEXTURE_TYPE_2D_MULTISAMPLE_ARRAY: u32 = 8;

pub fn texture_type_name(texture_type: u32) -> &'static str {
    match texture_type {
        TEXTURE_TYPE_1D => "texture1d",
        TEXTURE_TYPE_1D_ARRAY => "texture1d-array",
        TEXTURE_TYPE_2D => "texture2d",
        TEXTURE_TYPE_2D_ARRAY => "texture2d-array",
        TEXTURE_TYPE_2D_MULTISAMPLE => "texture2d-multisample",
        TEXTURE_TYPE_CUBE => "texturecube",
        TEXTURE_TYPE_CUBE_ARRAY => "texturecube-array",
        TEXTURE_TYPE_3D => "texture3d",
        TEXTURE_TYPE_2D_MULTISAMPLE_ARRAY => "texture2d-multisample-array",
        _ => "texture",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubresourceLayout {
    pub mip: u32,
    pub layer: u32,
    pub sample: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub row_bytes: u32,
    pub rows: u32,
    pub slices: u32,
    pub offset: u64,
    pub len: u64,
}

pub fn pixel_format(code: u32) -> Option<PixelFormat> {
    Some(match code {
        1 => PixelFormat::A8UnormKhr,
        10 => PixelFormat::R8Unorm,
        11 => PixelFormat::R8Srgb,
        12 => PixelFormat::R8Snorm,
        13 => PixelFormat::R8Uint,
        14 => PixelFormat::R8Sint,
        20 => PixelFormat::R16Unorm,
        22 => PixelFormat::R16Snorm,
        23 => PixelFormat::R16Uint,
        24 => PixelFormat::R16Sint,
        25 => PixelFormat::R16Sfloat,
        30 => PixelFormat::R8G8Unorm,
        31 => PixelFormat::R8G8Srgb,
        32 => PixelFormat::R8G8Snorm,
        33 => PixelFormat::R8G8Uint,
        34 => PixelFormat::R8G8Sint,
        40 => PixelFormat::B5G6R5UnormPack16,
        41 => PixelFormat::A1B5G5R5UnormPack16Khr,
        42 => PixelFormat::A4B4G4R4UnormPack16,
        43 => PixelFormat::B5G5R5A1UnormPack16,
        53 => PixelFormat::R32Uint,
        54 => PixelFormat::R32Sint,
        55 => PixelFormat::R32Sfloat,
        60 => PixelFormat::R16G16Unorm,
        62 => PixelFormat::R16G16Snorm,
        63 => PixelFormat::R16G16Uint,
        64 => PixelFormat::R16G16Sint,
        65 => PixelFormat::R16G16Sfloat,
        70 => PixelFormat::R8G8B8A8Unorm,
        71 => PixelFormat::R8G8B8A8Srgb,
        72 => PixelFormat::R8G8B8A8Snorm,
        73 => PixelFormat::R8G8B8A8Uint,
        74 => PixelFormat::R8G8B8A8Sint,
        80 => PixelFormat::B8G8R8A8Unorm,
        81 => PixelFormat::B8G8R8A8Srgb,
        90 => PixelFormat::A2B10G10R10UnormPack32,
        91 => PixelFormat::A2B10G10R10UintPack32,
        92 => PixelFormat::B10G11R11UfloatPack32,
        93 => PixelFormat::E5B9G9R9UfloatPack32,
        94 => PixelFormat::A2R10G10B10UnormPack32,
        103 => PixelFormat::R32G32Uint,
        104 => PixelFormat::R32G32Sint,
        105 => PixelFormat::R32G32Sfloat,
        110 => PixelFormat::R16G16B16A16Unorm,
        112 => PixelFormat::R16G16B16A16Snorm,
        113 => PixelFormat::R16G16B16A16Uint,
        114 => PixelFormat::R16G16B16A16Sint,
        115 => PixelFormat::R16G16B16A16Sfloat,
        123 => PixelFormat::R32G32B32A32Uint,
        124 => PixelFormat::R32G32B32A32Sint,
        125 => PixelFormat::R32G32B32A32Sfloat,
        130 => PixelFormat::BC1RgbaUnormBlock,
        131 => PixelFormat::BC1RgbaSrgbBlock,
        132 => PixelFormat::BC2UnormBlock,
        133 => PixelFormat::BC2SrgbBlock,
        134 => PixelFormat::BC3UnormBlock,
        135 => PixelFormat::BC3SrgbBlock,
        140 => PixelFormat::BC4UnormBlock,
        141 => PixelFormat::BC4SnormBlock,
        142 => PixelFormat::BC5UnormBlock,
        143 => PixelFormat::BC5SnormBlock,
        150 => PixelFormat::BC6HSfloatBlock,
        151 => PixelFormat::BC6HUfloatBlock,
        152 => PixelFormat::BC7UnormBlock,
        153 => PixelFormat::BC7SrgbBlock,
        160 => PixelFormat::PVRTC12BppUnormBlockImg,
        161 => PixelFormat::PVRTC12BppSrgbBlockImg,
        162 => PixelFormat::PVRTC14BppUnormBlockImg,
        163 => PixelFormat::PVRTC14BppSrgbBlockImg,
        164 => PixelFormat::PVRTC12BppUnormBlockImg,
        165 => PixelFormat::PVRTC12BppSrgbBlockImg,
        166 => PixelFormat::PVRTC14BppUnormBlockImg,
        167 => PixelFormat::PVRTC14BppSrgbBlockImg,
        170 => PixelFormat::EACR11UnormBlock,
        172 => PixelFormat::EACR11SnormBlock,
        174 => PixelFormat::EACR11G11UnormBlock,
        176 => PixelFormat::EACR11G11SnormBlock,
        178 => PixelFormat::ETC2R8G8B8A8UnormBlock,
        179 => PixelFormat::ETC2R8G8B8A8SrgbBlock,
        180 => PixelFormat::ETC2R8G8B8UnormBlock,
        181 => PixelFormat::ETC2R8G8B8SrgbBlock,
        182 => PixelFormat::ETC2R8G8B8A1UnormBlock,
        183 => PixelFormat::ETC2R8G8B8A1SrgbBlock,
        186 => PixelFormat::ASTC4X4SrgbBlock,
        187 => PixelFormat::ASTC5X4SrgbBlock,
        188 => PixelFormat::ASTC5X5SrgbBlock,
        189 => PixelFormat::ASTC6X5SrgbBlock,
        190 => PixelFormat::ASTC6X6SrgbBlock,
        192 => PixelFormat::ASTC8X5SrgbBlock,
        193 => PixelFormat::ASTC8X6SrgbBlock,
        194 => PixelFormat::ASTC8X8SrgbBlock,
        195 => PixelFormat::ASTC10X5SrgbBlock,
        196 => PixelFormat::ASTC10X6SrgbBlock,
        197 => PixelFormat::ASTC10X8SrgbBlock,
        198 => PixelFormat::ASTC10X10SrgbBlock,
        199 => PixelFormat::ASTC12X10SrgbBlock,
        200 => PixelFormat::ASTC12X12SrgbBlock,
        204 => PixelFormat::ASTC4X4UnormBlock,
        205 => PixelFormat::ASTC5X4UnormBlock,
        206 => PixelFormat::ASTC5X5UnormBlock,
        207 => PixelFormat::ASTC6X5UnormBlock,
        208 => PixelFormat::ASTC6X6UnormBlock,
        210 => PixelFormat::ASTC8X5UnormBlock,
        211 => PixelFormat::ASTC8X6UnormBlock,
        212 => PixelFormat::ASTC8X8UnormBlock,
        213 => PixelFormat::ASTC10X5UnormBlock,
        214 => PixelFormat::ASTC10X6UnormBlock,
        215 => PixelFormat::ASTC10X8UnormBlock,
        216 => PixelFormat::ASTC10X10UnormBlock,
        217 => PixelFormat::ASTC12X10UnormBlock,
        218 => PixelFormat::ASTC12X12UnormBlock,
        222 => PixelFormat::ASTC4X4SfloatBlock,
        223 => PixelFormat::ASTC5X4SfloatBlock,
        224 => PixelFormat::ASTC5X5SfloatBlock,
        225 => PixelFormat::ASTC6X5SfloatBlock,
        226 => PixelFormat::ASTC6X6SfloatBlock,
        228 => PixelFormat::ASTC8X5SfloatBlock,
        229 => PixelFormat::ASTC8X6SfloatBlock,
        230 => PixelFormat::ASTC8X8SfloatBlock,
        231 => PixelFormat::ASTC10X5SfloatBlock,
        232 => PixelFormat::ASTC10X6SfloatBlock,
        233 => PixelFormat::ASTC10X8SfloatBlock,
        234 => PixelFormat::ASTC10X10SfloatBlock,
        235 => PixelFormat::ASTC12X10SfloatBlock,
        236 => PixelFormat::ASTC12X12SfloatBlock,
        240 => PixelFormat::G8B8G8R8422Unorm,
        241 => PixelFormat::B8G8R8G8422Unorm,
        250 => PixelFormat::D16Unorm,
        252 => PixelFormat::D32Sfloat,
        253 => PixelFormat::S8Uint,
        255 => PixelFormat::D24UnormS8Uint,
        260 => PixelFormat::D32SfloatS8Uint,
        _ => return None,
    })
}

pub fn pixel_format_name(code: u32) -> &'static str {
    pixel_format(code).map_or("unknown", PixelFormat::bare_name)
}

pub fn primary_aspect(format: PixelFormat) -> Option<ImageAspect> {
    if format.is_depth() {
        Some(ImageAspect::Depth)
    } else if format.aspect_layout(ImageAspect::Color).is_some() {
        Some(ImageAspect::Color)
    } else if format.aspect_layout(ImageAspect::Stencil).is_some() {
        Some(ImageAspect::Stencil)
    } else {
        None
    }
}

fn layer_count(desc: &md::TextureDesc) -> u32 {
    match desc.texture_type {
        TEXTURE_TYPE_3D => 1,
        TEXTURE_TYPE_2D_MULTISAMPLE => 1,
        _ => desc.array_length.max(1),
    }
}

pub fn texture_layout(desc: &md::TextureDesc) -> Result<Vec<SubresourceLayout>, String> {
    let format = pixel_format(desc.pixel_format).ok_or_else(|| {
        format!(
            "Metal texture pixel format {} has no pixel layout",
            desc.pixel_format
        )
    })?;
    let block = format.block();
    let sample_count = desc.sample_count.max(1);
    let multisample = matches!(
        desc.texture_type,
        TEXTURE_TYPE_2D_MULTISAMPLE | TEXTURE_TYPE_2D_MULTISAMPLE_ARRAY
    );
    if multisample != (sample_count > 1) {
        return Err(format!(
            "Metal texture type {} with {sample_count} sample(s) is not a valid multisample texture",
            desc.texture_type
        ));
    }
    if sample_count > 1 && desc.mipmap_level_count.max(1) > 1 {
        return Err(format!(
            "Metal multisampled texture has {} mip levels",
            desc.mipmap_level_count
        ));
    }
    if sample_count > 1 && (block.width != 1 || block.height != 1 || block.depth != 1) {
        return Err(format!(
            "Metal multisampled texture format {format} is compressed"
        ));
    }
    if format.ycbcr_level_divisor().is_some()
        && (desc.texture_type != TEXTURE_TYPE_2D
            || desc.width == 0
            || !desc.width.is_multiple_of(2)
            || desc.mipmap_level_count.max(1) != 1
            || desc.array_length.max(1) != 1
            || sample_count != 1)
    {
        return Err(format!(
            "Metal YUV texture format {format} requires a single-sample 2D even-width non-mipmap texture"
        ));
    }
    let mips = desc.mipmap_level_count.max(1);
    let layers = layer_count(desc);
    let three_d = desc.texture_type == TEXTURE_TYPE_3D;
    let mut slices = Vec::new();
    let mut offset = 0u64;
    for layer in 0..layers {
        for mip in 0..mips {
            let width = (desc.width.max(1) >> mip).max(1);
            let height = (desc.height.max(1) >> mip).max(1);
            let depth = if three_d {
                (desc.depth.max(1) >> mip).max(1)
            } else {
                1
            };
            let blocks_x = width.div_ceil(block.width);
            let blocks_y = height.div_ceil(block.height);
            let row_bytes = blocks_x
                .checked_mul(block.bytes)
                .ok_or_else(|| "Metal texture row size overflow".to_owned())?;
            let rows = blocks_y;
            let slices_along_depth = if three_d {
                depth.div_ceil(block.depth)
            } else {
                1
            };
            let len = u64::from(row_bytes)
                .checked_mul(u64::from(rows))
                .and_then(|value| value.checked_mul(u64::from(slices_along_depth)))
                .ok_or_else(|| "Metal texture subresource size overflow".to_owned())?;
            for sample in 0..sample_count {
                let end = offset
                    .checked_add(len)
                    .ok_or_else(|| "Metal texture content size overflow".to_owned())?;
                slices.push(SubresourceLayout {
                    mip,
                    layer,
                    sample,
                    width,
                    height,
                    depth,
                    row_bytes,
                    rows,
                    slices: slices_along_depth,
                    offset,
                    len,
                });
                offset = end;
            }
        }
    }
    Ok(slices)
}

pub fn content_size(resource: &md::ResourceDesc) -> Result<u64, String> {
    match &resource.kind {
        md::ResourceKind::Buffer(desc) => Ok(desc.length),
        md::ResourceKind::Texture(desc) => {
            let slices = texture_layout(desc)?;
            Ok(slices.last().map_or(0, |slice| slice.offset + slice.len))
        }
        md::ResourceKind::Tensor(desc) => desc
            .byte_len()
            .ok_or_else(|| "Metal tensor has no valid content size".to_owned()),
        md::ResourceKind::IndirectCommandBuffer(_) => Ok(0),
        md::ResourceKind::AccelerationStructure(_) => Ok(0),
        md::ResourceKind::VisibleFunctionTable(_) => Ok(0),
        md::ResourceKind::IntersectionFunctionTable(_) => Ok(0),
        md::ResourceKind::Heap(_) => Ok(0),
        md::ResourceKind::Fence | md::ResourceKind::Event(_) => Ok(0),
    }
}

pub fn content_ranges(kind: &md::ResourceKind) -> Option<Vec<ContentRange>> {
    let md::ResourceKind::Texture(desc) = kind else {
        return None;
    };
    let slices = texture_layout(desc).ok()?;
    let ranges: Vec<ContentRange> = slices
        .iter()
        .map(|slice| ContentRange::new(slice.offset, slice.len))
        .collect();
    (ranges.len() > 1).then_some(ranges)
}

pub fn expected_dimensions(desc: &md::TextureDesc) -> [u32; 3] {
    if desc.texture_type == TEXTURE_TYPE_3D {
        [desc.width.max(1), desc.height.max(1), desc.depth.max(1)]
    } else {
        [desc.width.max(1), desc.height.max(1), 1]
    }
}
