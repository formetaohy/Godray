use lampas_image::PixelFormat;

pub const TILE_BYTES: u64 = 65536;

const X_MASK_BYTE: u32 = 0xAA0F;
const X_MASK_TWO_FOUR_BYTES: u32 = 0xAA8F;
const X_MASK_EIGHT_SIXTEEN_BYTES: u32 = 0xAACF;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StandardSwizzle2d {
    element_bytes: u32,
    block_width: u32,
    block_height: u32,
    width_blocks: u32,
    height_blocks: u32,
    tile_width_blocks: u32,
    tile_height_blocks: u32,
    tiles_x: u32,
    tiles_y: u32,
    x_mask: u32,
    y_mask: u32,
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

impl StandardSwizzle2d {
    pub fn new(format: PixelFormat, width: u32, height: u32) -> Result<Self, String> {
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
        let element_bytes = block.bytes;
        let x_mask = match element_bytes {
            1 => X_MASK_BYTE,
            2 | 4 => X_MASK_TWO_FOUR_BYTES,
            8 | 16 => X_MASK_EIGHT_SIXTEEN_BYTES,
            other => {
                return Err(format!(
                    "standard swizzle format {} uses unsupported {other}-byte elements",
                    format.name()
                ));
            }
        };
        let y_mask = (!x_mask) & 0xFFFF;
        let byte_bits = element_bytes.trailing_zeros();
        let x_bits = popcount(x_mask) - byte_bits;
        let y_bits = popcount(y_mask);
        let tile_width_blocks = 1u32
            .checked_shl(x_bits)
            .ok_or_else(|| "standard swizzle tile width overflow".to_owned())?;
        let tile_height_blocks = 1u32
            .checked_shl(y_bits)
            .ok_or_else(|| "standard swizzle tile height overflow".to_owned())?;
        let width_blocks = width.div_ceil(block.width);
        let height_blocks = height.div_ceil(block.height);
        let tiles_x = width_blocks.div_ceil(tile_width_blocks);
        let tiles_y = height_blocks.div_ceil(tile_height_blocks);
        if u64::from(tiles_x)
            .checked_mul(u64::from(tiles_y))
            .and_then(|tiles| tiles.checked_mul(TILE_BYTES))
            .is_none_or(|bytes| usize::try_from(bytes).is_err())
        {
            return Err("standard swizzle texture size exceeds this host".to_owned());
        }
        Ok(Self {
            element_bytes,
            block_width: block.width,
            block_height: block.height,
            width_blocks,
            height_blocks,
            tile_width_blocks,
            tile_height_blocks,
            tiles_x,
            tiles_y,
            x_mask,
            y_mask,
        })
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

    pub fn canonical_bytes(self) -> u64 {
        u64::from(self.width_blocks) * u64::from(self.height_blocks) * u64::from(self.element_bytes)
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
        u64::from(self.tiles_x) * u64::from(self.tiles_y) * TILE_BYTES
    }

    fn offset_of_block(self, x: u32, y: u32) -> u64 {
        let tile_x = x / self.tile_width_blocks;
        let tile_y = y / self.tile_height_blocks;
        let local_x = x % self.tile_width_blocks;
        let local_y = y % self.tile_height_blocks;
        let x_bytes = local_x * self.element_bytes;
        let within = deposit_bits(x_bytes, self.x_mask) | deposit_bits(local_y, self.y_mask);
        (u64::from(tile_y) * u64::from(self.tiles_x) + u64::from(tile_x)) * TILE_BYTES
            + u64::from(within)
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
        for y in 0..self.height_blocks {
            for x in 0..self.width_blocks {
                let source = ((u64::from(y) * u64::from(self.width_blocks) + u64::from(x))
                    * u64::from(self.element_bytes)) as usize;
                let destination = self.offset_of_block(x, y) as usize;
                output[destination..destination + element]
                    .copy_from_slice(&linear[source..source + element]);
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
        for y in 0..self.height_blocks {
            for x in 0..self.width_blocks {
                let destination = ((u64::from(y) * u64::from(self.width_blocks) + u64::from(x))
                    * u64::from(self.element_bytes)) as usize;
                let source = self.offset_of_block(x, y) as usize;
                output[destination..destination + element]
                    .copy_from_slice(&swizzled[source..source + element]);
            }
        }
        Ok(output)
    }
}

pub fn swizzle_2d(
    format: PixelFormat,
    width: u32,
    height: u32,
    linear: &[u8],
) -> Result<Vec<u8>, String> {
    StandardSwizzle2d::new(format, width, height)?.swizzle(linear)
}

pub fn unswizzle_2d(
    format: PixelFormat,
    width: u32,
    height: u32,
    swizzled: &[u8],
) -> Result<Vec<u8>, String> {
    StandardSwizzle2d::new(format, width, height)?.unswizzle(swizzled)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_bytes(count: usize) -> Vec<u8> {
        (0..count)
            .map(|index| (index.wrapping_mul(37).wrapping_add(11) & 0xFF) as u8)
            .collect()
    }

    fn round_trip(format: PixelFormat, width: u32, height: u32) {
        let layout = StandardSwizzle2d::new(format, width, height).unwrap();
        let linear = sample_bytes(layout.canonical_bytes() as usize);
        let swizzled = layout.swizzle(&linear).unwrap();
        assert_eq!(swizzled.len() as u64, layout.swizzled_bytes());
        assert_eq!(layout.unswizzle(&swizzled).unwrap(), linear);
    }

    #[test]
    fn standard_swizzle_round_trips_pixels_blocks_and_multiple_tiles() {
        round_trip(PixelFormat::R8Unorm, 3, 5);
        round_trip(PixelFormat::R8Unorm, 257, 129);
        round_trip(PixelFormat::R8G8B8A8Unorm, 17, 9);
        round_trip(PixelFormat::R8G8B8A8Unorm, 260, 130);
        round_trip(PixelFormat::R16G16B16A16Sfloat, 65, 33);
        round_trip(PixelFormat::R32G32B32A32Sfloat, 129, 65);
        round_trip(PixelFormat::BC1RgbaUnormBlock, 68, 20);
        round_trip(PixelFormat::BC3UnormBlock, 260, 132);
    }

    #[test]
    fn standard_swizzle_matches_the_documented_32bpp_interleave() {
        let layout = StandardSwizzle2d::new(PixelFormat::R8G8B8A8Unorm, 128, 128).unwrap();
        assert_eq!(layout.canonical_bytes(), 65536);
        assert_eq!(layout.swizzled_bytes(), 65536);
        assert_eq!(layout.offset_of_block(0, 0), 0);
        assert_eq!(layout.offset_of_block(1, 0), 4);
        assert_eq!(layout.offset_of_block(2, 0), 8);
        assert_eq!(layout.offset_of_block(3, 0), 12);
        assert_eq!(layout.offset_of_block(0, 1), 16);
        assert_eq!(layout.offset_of_block(1, 1), 20);
        assert_eq!(layout.offset_of_block(4, 0), 128);
        assert_eq!(layout.offset_of_block(0, 4), 64);

        let layout = StandardSwizzle2d::new(PixelFormat::R8G8B8A8Unorm, 300, 200).unwrap();
        assert_eq!(layout.swizzled_bytes(), 6 * TILE_BYTES);
        assert_eq!(
            layout.offset_of_block(129, 0),
            TILE_BYTES + layout.offset_of_block(1, 0)
        );
        assert_eq!(
            layout.offset_of_block(0, 129),
            3 * TILE_BYTES + layout.offset_of_block(0, 1)
        );
        assert_eq!(
            layout.offset_of_block(129, 129),
            4 * TILE_BYTES + layout.offset_of_block(1, 1)
        );
    }

    #[test]
    fn standard_swizzle_rejects_unsupported_layouts_and_sizes() {
        assert!(StandardSwizzle2d::new(PixelFormat::R8Unorm, 0, 1).is_err());
        assert!(StandardSwizzle2d::new(PixelFormat::D32Sfloat, 4, 4).is_err());
        assert!(StandardSwizzle2d::new(PixelFormat::R8Unorm, 4, 4).is_ok());
        let layout = StandardSwizzle2d::new(PixelFormat::R8Unorm, 4, 4).unwrap();
        assert!(layout.swizzle(&[0; 3]).is_err());
        assert!(layout.unswizzle(&[0; 3]).is_err());
    }
}
