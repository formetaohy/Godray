use lampas_image::PixelFormat;
use lampas_model::direct3d as md12;
use lampas_model::direct3d11 as md11;

pub const TILE_BYTES: u64 = 65536;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SwizzleShape {
    Plane,
    Volume,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StandardSwizzle {
    shape: SwizzleShape,
    element_bytes: u32,
    block_width: u32,
    block_height: u32,
    width_blocks: u32,
    height_blocks: u32,
    depth_blocks: u32,
    x_mask: u32,
    y_mask: u32,
    z_mask: u32,
    tile_width_blocks: u32,
    tile_height_blocks: u32,
    tile_depth_blocks: u32,
    tiles_x: u32,
    tiles_y: u32,
    tiles_z: u32,
}

fn popcount(value: u32) -> u32 {
    value.count_ones()
}

fn deposit_bits(value: u32, mut mask: u32) -> u32 {
    let mut result = 0u32;
    let mut bit = 1u32;
    while mask != 0 {
        if value & bit != 0 {
            result |= 1u32 << mask.trailing_zeros();
        }
        mask &= mask - 1;
        bit = bit.wrapping_shl(1);
    }
    result
}

fn tile_bits(mask: u32, byte_bits: u32) -> Result<u32, String> {
    let bits = popcount(mask);
    if bits < byte_bits {
        return Err("standard swizzle mask is smaller than an element".to_owned());
    }
    Ok(bits - byte_bits)
}

fn plane_masks(element_bytes: u32) -> Result<(u32, u32), String> {
    let x_mask = match element_bytes {
        1 => 0xAA0F,
        2 | 4 => 0xAA8F,
        8 | 16 => 0xAACF,
        other => {
            return Err(format!(
                "standard swizzle uses unsupported {other}-byte elements"
            ));
        }
    };
    Ok((x_mask, (!x_mask) & 0xFFFF))
}

fn volume_masks(element_bytes: u32) -> Result<(u32, u32, u32), String> {
    let masks = match element_bytes {
        1 => (0x900F, 0x4A30, 0x25C0),
        2 => (0x900F, 0x4A31, 0x25C1),
        4 => (0x920F, 0x4933, 0x24C3),
        8 => (0x930F, 0x4837, 0x24C7),
        16 => (0x930F, 0x483F, 0x24CF),
        other => {
            return Err(format!(
                "standard swizzle uses unsupported {other}-byte elements"
            ));
        }
    };
    Ok(masks)
}

fn element_layout(
    format: PixelFormat,
    width_blocks: u32,
    height_blocks: u32,
    depth_blocks: u32,
    masks: (u32, u32, u32),
    byte_bits: u32,
    shape: SwizzleShape,
) -> Result<StandardSwizzle, String> {
    let block = format.block();
    let (x_mask, y_mask, z_mask) = masks;
    let y_bits = match shape {
        SwizzleShape::Plane => popcount(y_mask),
        SwizzleShape::Volume => tile_bits(y_mask, byte_bits)?,
    };
    let tile_width_blocks = 1u32
        .checked_shl(tile_bits(x_mask, byte_bits)?)
        .ok_or_else(|| "standard swizzle tile width overflow".to_owned())?;
    let tile_height_blocks = 1u32
        .checked_shl(y_bits)
        .ok_or_else(|| "standard swizzle tile height overflow".to_owned())?;
    let tile_depth_blocks = match shape {
        SwizzleShape::Plane => 1,
        SwizzleShape::Volume => 1u32
            .checked_shl(tile_bits(z_mask, byte_bits)?)
            .ok_or_else(|| "standard swizzle tile depth overflow".to_owned())?,
    };
    let tiles_x = width_blocks.div_ceil(tile_width_blocks);
    let tiles_y = height_blocks.div_ceil(tile_height_blocks);
    let tiles_z = depth_blocks.div_ceil(tile_depth_blocks);
    if u64::from(tiles_x)
        .checked_mul(u64::from(tiles_y))
        .and_then(|tiles| tiles.checked_mul(u64::from(tiles_z)))
        .and_then(|tiles| tiles.checked_mul(TILE_BYTES))
        .is_none_or(|bytes| usize::try_from(bytes).is_err())
    {
        return Err("standard swizzle texture size exceeds this host".to_owned());
    }
    Ok(StandardSwizzle {
        shape,
        element_bytes: block.bytes,
        block_width: block.width,
        block_height: block.height,
        width_blocks,
        height_blocks,
        depth_blocks,
        x_mask,
        y_mask,
        z_mask,
        tile_width_blocks,
        tile_height_blocks,
        tile_depth_blocks,
        tiles_x,
        tiles_y,
        tiles_z,
    })
}

impl StandardSwizzle {
    pub fn new_2d(format: PixelFormat, width: u32, height: u32) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err("standard swizzle texture has an empty extent".to_owned());
        }
        if format.is_multiplanar() || format.is_depth() || format.combines_depth_stencil() {
            return Err(format!(
                "standard swizzle format {} is not a color format",
                format.name()
            ));
        }
        let block = format.block();
        if block.depth != 1 {
            return Err(format!(
                "standard swizzle format {} has a volumetric block",
                format.name()
            ));
        }
        let (x_mask, y_mask) = plane_masks(block.bytes)?;
        let byte_bits = block.bytes.trailing_zeros();
        element_layout(
            format,
            width.div_ceil(block.width),
            height.div_ceil(block.height),
            1,
            (x_mask, y_mask, 0),
            byte_bits,
            SwizzleShape::Plane,
        )
    }

    pub fn new_3d(
        format: PixelFormat,
        width: u32,
        height: u32,
        depth: u32,
    ) -> Result<Self, String> {
        if width == 0 || height == 0 || depth == 0 {
            return Err("standard swizzle texture has an empty extent".to_owned());
        }
        if format.is_multiplanar() || format.is_depth() || format.combines_depth_stencil() {
            return Err(format!(
                "standard swizzle format {} is not a color format",
                format.name()
            ));
        }
        let block = format.block();
        if block.depth != 1 {
            return Err(format!(
                "standard swizzle format {} has a volumetric block",
                format.name()
            ));
        }
        let (x_mask, y_mask, z_mask) = volume_masks(block.bytes)?;
        let byte_bits = block.bytes.trailing_zeros();
        element_layout(
            format,
            width.div_ceil(block.width),
            height.div_ceil(block.height),
            depth,
            (x_mask, y_mask, z_mask),
            byte_bits,
            SwizzleShape::Volume,
        )
    }

    pub fn element_bytes(self) -> u32 {
        self.element_bytes
    }

    pub fn block_width(self) -> u32 {
        self.block_width
    }

    pub fn block_height(self) -> u32 {
        self.block_height
    }

    pub fn width_blocks(self) -> u32 {
        self.width_blocks
    }

    pub fn height_blocks(self) -> u32 {
        self.height_blocks
    }

    pub fn depth(self) -> u32 {
        self.depth_blocks
    }

    pub fn canonical_bytes(self) -> u64 {
        u64::from(self.width_blocks)
            * u64::from(self.height_blocks)
            * u64::from(self.depth_blocks)
            * u64::from(self.element_bytes)
    }

    pub fn row_bytes(self) -> u32 {
        self.width_blocks * self.element_bytes
    }

    pub fn rows(self) -> u32 {
        self.height_blocks
    }

    pub fn depth_pitch(self) -> u32 {
        self.row_bytes() * self.rows()
    }

    pub fn swizzled_bytes(self) -> u64 {
        u64::from(self.tiles_x) * u64::from(self.tiles_y) * u64::from(self.tiles_z) * TILE_BYTES
    }

    fn offset_of_block(self, x: u32, y: u32, z: u32) -> u64 {
        let tile_x = x / self.tile_width_blocks;
        let tile_y = y / self.tile_height_blocks;
        let tile_z = match self.shape {
            SwizzleShape::Plane => 0,
            SwizzleShape::Volume => z / self.tile_depth_blocks,
        };
        let local_x = x % self.tile_width_blocks;
        let local_y = y % self.tile_height_blocks;
        let local_z = match self.shape {
            SwizzleShape::Plane => 0,
            SwizzleShape::Volume => z % self.tile_depth_blocks,
        };
        let x_bytes = local_x * self.element_bytes;
        let within = match self.shape {
            SwizzleShape::Plane => {
                deposit_bits(x_bytes, self.x_mask) | deposit_bits(local_y, self.y_mask)
            }
            SwizzleShape::Volume => {
                deposit_bits(x_bytes, self.x_mask)
                    | deposit_bits(local_y * self.element_bytes, self.y_mask)
                    | deposit_bits(local_z * self.element_bytes, self.z_mask)
            }
        };
        let tile_index = match self.shape {
            SwizzleShape::Plane => tile_y * self.tiles_x + tile_x,
            SwizzleShape::Volume => (tile_z * self.tiles_y + tile_y) * self.tiles_x + tile_x,
        };
        u64::from(tile_index) * TILE_BYTES + u64::from(within)
    }

    pub fn swizzle(self, linear: &[u8]) -> Result<Vec<u8>, String> {
        let canonical = self.canonical_bytes();
        if linear.len() as u64 != canonical {
            return Err(format!(
                "standard swizzle linear input has {} bytes, expected {canonical}",
                linear.len()
            ));
        }
        let mut output = vec![0u8; self.swizzled_bytes() as usize];
        let element = self.element_bytes as usize;
        for z in 0..self.depth_blocks {
            for y in 0..self.height_blocks {
                for x in 0..self.width_blocks {
                    let source = ((u64::from(z)
                        * u64::from(self.height_blocks)
                        * u64::from(self.width_blocks)
                        + u64::from(y) * u64::from(self.width_blocks)
                        + u64::from(x))
                        * u64::from(self.element_bytes)) as usize;
                    let destination = self.offset_of_block(x, y, z) as usize;
                    output[destination..destination + element]
                        .copy_from_slice(&linear[source..source + element]);
                }
            }
        }
        Ok(output)
    }

    pub fn unswizzle(self, swizzled: &[u8]) -> Result<Vec<u8>, String> {
        let total = self.swizzled_bytes();
        if swizzled.len() as u64 != total {
            return Err(format!(
                "standard swizzle input has {} bytes, expected {total}",
                swizzled.len()
            ));
        }
        let mut output = vec![0u8; self.canonical_bytes() as usize];
        let element = self.element_bytes as usize;
        for z in 0..self.depth_blocks {
            for y in 0..self.height_blocks {
                for x in 0..self.width_blocks {
                    let destination = ((u64::from(z)
                        * u64::from(self.height_blocks)
                        * u64::from(self.width_blocks)
                        + u64::from(y) * u64::from(self.width_blocks)
                        + u64::from(x))
                        * u64::from(self.element_bytes))
                        as usize;
                    let source = self.offset_of_block(x, y, z) as usize;
                    output[destination..destination + element]
                        .copy_from_slice(&swizzled[source..source + element]);
                }
            }
        }
        Ok(output)
    }
}

fn mip_count(width: u32, height: u32, depth: u32) -> u32 {
    let extent = width.max(height).max(depth).max(1);
    u32::BITS - extent.leading_zeros()
}

fn pixel_format_11(kind: &md11::ResourceKind) -> Result<PixelFormat, String> {
    let (format, depth_stencil) = match kind {
        md11::ResourceKind::Buffer(_) => {
            return Err("standard swizzle resource is a buffer".to_owned());
        }
        md11::ResourceKind::Texture1D(texture) => {
            return Err(format!(
                "standard swizzle does not support Direct3D 11 texture1d with format 0x{:x}",
                texture.format
            ));
        }
        md11::ResourceKind::Texture2D(texture) => (texture.format, texture.bind_flags & 0x40 != 0),
        md11::ResourceKind::Texture3D(texture) => (texture.format, texture.bind_flags & 0x40 != 0),
    };
    PixelFormat::from_dxgi_resource_code(format, depth_stencil)
        .ok_or_else(|| format!("unknown Direct3D 11 texture format 0x{format:x}"))
}

pub fn resource_layout_11(
    kind: &md11::ResourceKind,
    subresource: u32,
) -> Result<Option<StandardSwizzle>, String> {
    match kind {
        md11::ResourceKind::Buffer(_) | md11::ResourceKind::Texture1D(_) => Ok(None),
        md11::ResourceKind::Texture2D(texture) => {
            if texture.layout != md11::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE {
                return Ok(None);
            }
            if texture.sample_count > 1 {
                return Err(
                    "standard swizzle does not support multisampled Direct3D 11 textures"
                        .to_owned(),
                );
            }
            let format = pixel_format_11(kind)?;
            let mips = if texture.mip_levels == 0 {
                mip_count(texture.width, texture.height, 1)
            } else {
                texture.mip_levels
            };
            let layers = texture.array_size.max(1);
            let layer = subresource / mips;
            let mip = subresource % mips;
            if layer >= layers {
                return Err(format!(
                    "Direct3D 11 standard swizzle subresource {subresource} is outside {layers} array slices"
                ));
            }
            let width = (texture.width >> mip).max(1);
            let height = (texture.height >> mip).max(1);
            StandardSwizzle::new_2d(format, width, height).map(Some)
        }
        md11::ResourceKind::Texture3D(texture) => {
            if texture.layout != md11::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE {
                return Ok(None);
            }
            let format = pixel_format_11(kind)?;
            let mips = if texture.mip_levels == 0 {
                mip_count(texture.width, texture.height, texture.depth)
            } else {
                texture.mip_levels
            };
            if subresource >= mips {
                return Err(format!(
                    "Direct3D 11 standard swizzle subresource {subresource} is outside {mips} mips"
                ));
            }
            let width = (texture.width >> subresource).max(1);
            let height = (texture.height >> subresource).max(1);
            let depth = (texture.depth >> subresource).max(1);
            StandardSwizzle::new_3d(format, width, height, depth).map(Some)
        }
    }
}

pub fn resource_layout_12(
    desc: &md12::ResourceDesc,
    subresource: u32,
) -> Result<Option<StandardSwizzle>, String> {
    let md12::ResourceKind::Texture(texture) = &desc.kind else {
        return Ok(None);
    };
    if texture.layout != md12::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE {
        return Ok(None);
    }
    if texture.sample_count > 1 {
        return Err(
            "standard swizzle does not support multisampled Direct3D 12 textures".to_owned(),
        );
    }
    let format = desc
        .pixel_format()
        .ok_or_else(|| format!("unknown Direct3D 12 texture format 0x{:x}", texture.format))?;
    let mips = u32::from(texture.mip_levels.max(1));
    match texture.dimension {
        md12::TextureDimension::Texture1D => {
            Err("standard swizzle does not support Direct3D 12 texture1d resources".to_owned())
        }
        md12::TextureDimension::Texture2D => {
            let layers = u32::from(texture.depth_or_array_size.max(1));
            let layer = subresource / mips;
            let mip = subresource % mips;
            if layer >= layers {
                return Err(format!(
                    "Direct3D 12 standard swizzle subresource {subresource} is outside {layers} array slices"
                ));
            }
            let width = u32::try_from(texture.width)
                .map_err(|_| "Direct3D 12 texture width exceeds u32".to_owned())?
                .checked_shr(mip)
                .unwrap_or(0)
                .max(1);
            let height = texture.height.checked_shr(mip).unwrap_or(0).max(1);
            StandardSwizzle::new_2d(format, width, height).map(Some)
        }
        md12::TextureDimension::Texture3D => {
            if subresource >= mips {
                return Err(format!(
                    "Direct3D 12 standard swizzle subresource {subresource} is outside {mips} mips"
                ));
            }
            let width = u32::try_from(texture.width)
                .map_err(|_| "Direct3D 12 texture width exceeds u32".to_owned())?
                .checked_shr(subresource)
                .unwrap_or(0)
                .max(1);
            let height = texture.height.checked_shr(subresource).unwrap_or(0).max(1);
            let depth = u32::from(texture.depth_or_array_size.max(1))
                .checked_shr(subresource)
                .unwrap_or(0)
                .max(1);
            StandardSwizzle::new_3d(format, width, height, depth).map(Some)
        }
    }
}

pub fn swizzle_2d(
    format: PixelFormat,
    width: u32,
    height: u32,
    linear: &[u8],
) -> Result<Vec<u8>, String> {
    StandardSwizzle::new_2d(format, width, height)?.swizzle(linear)
}

pub fn unswizzle_2d(
    format: PixelFormat,
    width: u32,
    height: u32,
    swizzled: &[u8],
) -> Result<Vec<u8>, String> {
    StandardSwizzle::new_2d(format, width, height)?.unswizzle(swizzled)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_bytes(count: usize) -> Vec<u8> {
        (0..count)
            .map(|index| (index.wrapping_mul(37).wrapping_add(11) & 0xFF) as u8)
            .collect()
    }

    fn round_trip_2d(format: PixelFormat, width: u32, height: u32) {
        let layout = StandardSwizzle::new_2d(format, width, height).unwrap();
        let linear = sample_bytes(layout.canonical_bytes() as usize);
        let swizzled = layout.swizzle(&linear).unwrap();
        assert_eq!(swizzled.len() as u64, layout.swizzled_bytes());
        assert_eq!(layout.unswizzle(&swizzled).unwrap(), linear);
    }

    fn round_trip_3d(format: PixelFormat, width: u32, height: u32, depth: u32) {
        let layout = StandardSwizzle::new_3d(format, width, height, depth).unwrap();
        let linear = sample_bytes(layout.canonical_bytes() as usize);
        let swizzled = layout.swizzle(&linear).unwrap();
        assert_eq!(swizzled.len() as u64, layout.swizzled_bytes());
        assert_eq!(layout.unswizzle(&swizzled).unwrap(), linear);
    }

    #[test]
    fn standard_swizzle_round_trips_pixels_blocks_and_multiple_tiles() {
        round_trip_2d(PixelFormat::R8Unorm, 3, 5);
        round_trip_2d(PixelFormat::R8Unorm, 257, 129);
        round_trip_2d(PixelFormat::R16Unorm, 130, 70);
        round_trip_2d(PixelFormat::R8G8B8A8Unorm, 17, 9);
        round_trip_2d(PixelFormat::R8G8B8A8Unorm, 260, 130);
        round_trip_2d(PixelFormat::R16G16B16A16Sfloat, 65, 33);
        round_trip_2d(PixelFormat::R32G32B32A32Sfloat, 129, 65);
        round_trip_2d(PixelFormat::BC1RgbaUnormBlock, 68, 20);
        round_trip_2d(PixelFormat::BC3UnormBlock, 260, 132);
    }

    #[test]
    fn standard_swizzle_matches_the_documented_32bpp_interleave() {
        let layout = StandardSwizzle::new_2d(PixelFormat::R8G8B8A8Unorm, 128, 128).unwrap();
        assert_eq!(layout.canonical_bytes(), 65536);
        assert_eq!(layout.swizzled_bytes(), 65536);
        assert_eq!(layout.offset_of_block(0, 0, 0), 0);
        assert_eq!(layout.offset_of_block(1, 0, 0), 4);
        assert_eq!(layout.offset_of_block(2, 0, 0), 8);
        assert_eq!(layout.offset_of_block(3, 0, 0), 12);
        assert_eq!(layout.offset_of_block(0, 1, 0), 16);
        assert_eq!(layout.offset_of_block(1, 1, 0), 20);
        assert_eq!(layout.offset_of_block(4, 0, 0), 128);
        assert_eq!(layout.offset_of_block(0, 4, 0), 64);

        let layout = StandardSwizzle::new_2d(PixelFormat::R8G8B8A8Unorm, 300, 200).unwrap();
        assert_eq!(layout.swizzled_bytes(), 6 * TILE_BYTES);
        assert_eq!(
            layout.offset_of_block(129, 0, 0),
            TILE_BYTES + layout.offset_of_block(1, 0, 0)
        );
        assert_eq!(
            layout.offset_of_block(0, 129, 0),
            3 * TILE_BYTES + layout.offset_of_block(0, 1, 0)
        );
        assert_eq!(
            layout.offset_of_block(129, 129, 0),
            4 * TILE_BYTES + layout.offset_of_block(1, 1, 0)
        );
    }

    #[test]
    fn standard_swizzle_round_trips_volumes_and_tile_order() {
        round_trip_3d(PixelFormat::R8Unorm, 67, 35, 33);
        round_trip_3d(PixelFormat::R16Unorm, 33, 35, 35);
        round_trip_3d(PixelFormat::R8G8B8A8Unorm, 35, 33, 17);
        round_trip_3d(PixelFormat::R16G16B16A16Sfloat, 33, 17, 17);
        round_trip_3d(PixelFormat::R32G32B32A32Sfloat, 17, 17, 17);
        round_trip_3d(PixelFormat::BC1RgbaUnormBlock, 132, 68, 17);
        round_trip_3d(PixelFormat::BC3UnormBlock, 68, 68, 17);

        let layout = StandardSwizzle::new_3d(PixelFormat::R8G8B8A8Unorm, 32, 32, 16).unwrap();
        assert_eq!(layout.canonical_bytes(), TILE_BYTES);
        assert_eq!(layout.swizzled_bytes(), TILE_BYTES);
        assert_eq!(layout.offset_of_block(1, 0, 0), 4);
        assert_eq!(layout.offset_of_block(4, 0, 0), 512);
        assert_eq!(layout.offset_of_block(16, 0, 0), 32768);
        assert_eq!(layout.offset_of_block(0, 1, 0), 16);
        assert_eq!(layout.offset_of_block(0, 4, 0), 256);
        assert_eq!(layout.offset_of_block(0, 16, 0), 16384);
        assert_eq!(layout.offset_of_block(0, 0, 1), 64);
        assert_eq!(layout.offset_of_block(0, 0, 2), 128);
        assert_eq!(layout.offset_of_block(0, 0, 4), 1024);
        assert_eq!(layout.offset_of_block(31, 31, 15), 65532);

        let tiles = StandardSwizzle::new_3d(PixelFormat::R8G8B8A8Unorm, 64, 64, 32).unwrap();
        assert_eq!(tiles.swizzled_bytes(), 8 * TILE_BYTES);
        assert_eq!(tiles.offset_of_block(32, 0, 0), TILE_BYTES);
        assert_eq!(tiles.offset_of_block(0, 32, 0), 2 * TILE_BYTES);
        assert_eq!(tiles.offset_of_block(0, 0, 16), 4 * TILE_BYTES);
        assert_eq!(tiles.offset_of_block(32, 32, 16), 7 * TILE_BYTES);
    }

    #[test]
    fn standard_swizzle_unswizzles_large_2d_texture() {
        let layout = StandardSwizzle::new_2d(PixelFormat::R8G8B8A8Unorm, 300, 200).unwrap();
        let linear = sample_bytes(layout.canonical_bytes() as usize);
        let swizzled = layout.swizzle(&linear).unwrap();
        assert_eq!(layout.unswizzle(&swizzled).unwrap(), linear);
    }

    fn direct3d12_texture_desc(
        dimension: md12::TextureDimension,
        depth_or_array_size: u16,
        mip_levels: u16,
    ) -> md12::ResourceDesc {
        md12::ResourceDesc {
            name: String::new(),
            heap: md12::HeapType::Default,
            heap_flags: 0,
            alignment: 0,
            flags: 0,
            initial_state: 0,
            initial_layout: None,
            castable_formats: Vec::new(),
            clear: None,
            kind: md12::ResourceKind::Texture(md12::TextureDesc {
                dimension,
                width: 64,
                height: 64,
                depth_or_array_size,
                mip_levels,
                format: 28,
                sample_count: 1,
                sample_quality: 0,
                layout: md12::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE,
                layout_guid: None,
                sampler_feedback_mip_region: [0, 0, 0],
            }),
            placement: md12::ResourcePlacement::Committed,
        }
    }

    #[test]
    fn resource_layouts_cover_direct3d_array_and_volume_mips() {
        let kind = md11::ResourceKind::Texture2D(md11::Texture2DDesc {
            width: 64,
            height: 64,
            mip_levels: 3,
            array_size: 2,
            format: 28,
            sample_count: 1,
            sample_quality: 0,
            usage: 0,
            bind_flags: 8,
            cpu_access_flags: 0,
            misc_flags: 0,
            layout: md11::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE,
        });
        assert_eq!(
            resource_layout_11(&kind, 0)
                .unwrap()
                .unwrap()
                .canonical_bytes(),
            64 * 64 * 4
        );
        assert_eq!(
            resource_layout_11(&kind, 2)
                .unwrap()
                .unwrap()
                .canonical_bytes(),
            16 * 16 * 4
        );
        assert_eq!(
            resource_layout_11(&kind, 3)
                .unwrap()
                .unwrap()
                .canonical_bytes(),
            64 * 64 * 4
        );
        assert!(resource_layout_11(&kind, 6).is_err());

        let volume = md11::ResourceKind::Texture3D(md11::Texture3DDesc {
            width: 64,
            height: 64,
            depth: 32,
            mip_levels: 3,
            format: 28,
            usage: 0,
            bind_flags: 8,
            cpu_access_flags: 0,
            misc_flags: 0,
            layout: md11::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE,
        });
        assert_eq!(
            resource_layout_11(&volume, 0)
                .unwrap()
                .unwrap()
                .canonical_bytes(),
            64 * 64 * 32 * 4
        );
        assert_eq!(
            resource_layout_11(&volume, 2)
                .unwrap()
                .unwrap()
                .canonical_bytes(),
            16 * 16 * 8 * 4
        );
        assert!(resource_layout_11(&volume, 3).is_err());

        let rows = direct3d12_texture_desc(md12::TextureDimension::Texture3D, 32, 3);
        assert_eq!(
            resource_layout_12(&rows, 0)
                .unwrap()
                .unwrap()
                .canonical_bytes(),
            64 * 64 * 32 * 4
        );
        assert_eq!(
            resource_layout_12(&rows, 2)
                .unwrap()
                .unwrap()
                .canonical_bytes(),
            16 * 16 * 8 * 4
        );
        assert!(resource_layout_12(&rows, 3).is_err());

        let array = direct3d12_texture_desc(md12::TextureDimension::Texture2D, 2, 3);
        assert_eq!(
            resource_layout_12(&array, 2)
                .unwrap()
                .unwrap()
                .canonical_bytes(),
            16 * 16 * 4
        );
        assert_eq!(
            resource_layout_12(&array, 4)
                .unwrap()
                .unwrap()
                .canonical_bytes(),
            32 * 32 * 4
        );
        assert!(resource_layout_12(&array, 6).is_err());
    }

    #[test]
    fn standard_swizzle_rejects_unsupported_layouts_and_sizes() {
        assert!(StandardSwizzle::new_2d(PixelFormat::R8Unorm, 0, 1).is_err());
        assert!(StandardSwizzle::new_2d(PixelFormat::D32Sfloat, 4, 4).is_err());
        assert!(StandardSwizzle::new_2d(PixelFormat::R8Unorm, 4, 4).is_ok());
        let layout = StandardSwizzle::new_2d(PixelFormat::R8Unorm, 4, 4).unwrap();
        assert!(layout.swizzle(&[0; 3]).is_err());
        assert!(layout.unswizzle(&[0; 3]).is_err());
        assert!(StandardSwizzle::new_3d(PixelFormat::R8Unorm, 4, 4, 0).is_err());
        assert!(StandardSwizzle::new_3d(PixelFormat::D32Sfloat, 4, 4, 4).is_err());
    }
}
