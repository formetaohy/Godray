use crate::error::{Error, Result};
use crate::format::PixelFormat;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DepthStencilAspects {
    pub depth: Vec<u8>,
    pub stencil: Vec<u8>,
    pub depth_row_pitch: u32,
    pub stencil_row_pitch: u32,
}

fn layout_of(format: PixelFormat) -> Option<(u32, u32, u32)> {
    match format {
        PixelFormat::D16UnormS8Uint => Some((3, 2, 2)),
        PixelFormat::D24UnormS8Uint => Some((4, 4, 3)),
        PixelFormat::D32SfloatS8Uint => Some((8, 4, 4)),
        _ => None,
    }
}

pub fn split_depth_stencil(
    format: PixelFormat,
    extent: [u32; 3],
    row_pitch: u32,
    data: &[u8],
) -> Result<DepthStencilAspects> {
    let (pixel_bytes, depth_bytes, stencil_offset) =
        layout_of(format).ok_or(Error::MissingAspect {
            format: format.name(),
            aspect: "depth-stencil",
        })?;
    if extent[0] == 0 || extent[1] == 0 {
        return Err(Error::EmptyExtent(extent[0], extent[1]));
    }
    let minimum = extent[0]
        .checked_mul(pixel_bytes)
        .ok_or(Error::ExtentTooLarge {
            width: extent[0],
            height: extent[1],
            depth: extent[2],
        })?;
    if row_pitch < minimum {
        return Err(Error::RowPitch {
            format: format.name(),
            width: extent[0],
            pitch: row_pitch,
            minimum,
        });
    }
    let depth_row_pitch = extent[0]
        .checked_mul(depth_bytes)
        .ok_or(Error::ExtentTooLarge {
            width: extent[0],
            height: extent[1],
            depth: extent[2],
        })?;
    let stencil_row_pitch = extent[0];
    let slices = extent[2].max(1);
    let rows = extent[1];
    let needed = u64::from(row_pitch)
        .checked_mul(u64::from(rows))
        .and_then(|value| value.checked_mul(u64::from(slices)))
        .ok_or(Error::ExtentTooLarge {
            width: extent[0],
            height: extent[1],
            depth: slices,
        })?;
    if (data.len() as u64) < needed {
        return Err(Error::Truncated {
            format: format.name(),
            width: extent[0],
            height: rows,
            pitch: row_pitch,
            needed,
            available: data.len() as u64,
        });
    }
    let depth_total = usize::try_from(
        u64::from(depth_row_pitch)
            .saturating_mul(u64::from(rows))
            .saturating_mul(u64::from(slices)),
    )
    .map_err(|_| Error::ExtentTooLarge {
        width: extent[0],
        height: rows,
        depth: slices,
    })?;
    let stencil_total = usize::try_from(
        u64::from(stencil_row_pitch)
            .saturating_mul(u64::from(rows))
            .saturating_mul(u64::from(slices)),
    )
    .map_err(|_| Error::ExtentTooLarge {
        width: extent[0],
        height: rows,
        depth: slices,
    })?;
    let mut depth = Vec::with_capacity(depth_total);
    let mut stencil = Vec::with_capacity(stencil_total);
    let width = extent[0] as usize;
    let pitch = row_pitch as usize;
    let pixel = pixel_bytes as usize;
    let depth_size = depth_bytes as usize;
    let stencil_at = stencil_offset as usize;
    for slice in 0..slices as usize {
        for row in 0..rows as usize {
            let base = (slice * rows as usize + row) * pitch;
            for column in 0..width {
                let source = base + column * pixel;
                let depth_start = depth.len();
                depth.extend_from_slice(&data[source..source + depth_size]);
                if format == PixelFormat::D24UnormS8Uint && depth_size == 4 {
                    depth[depth_start + 3] = 0;
                }
                stencil.push(data[source + stencil_at]);
            }
        }
    }
    Ok(DepthStencilAspects {
        depth,
        stencil,
        depth_row_pitch,
        stencil_row_pitch,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_interleaved_depth_stencil_into_tight_aspect_planes() {
        let data = [
            0x01, 0x02, 0x03, 0xaa, 0x04, 0x05, 0x06, 0xbb, 0xcc, 0xdd, 0x00, 0x00, 0x07, 0x08,
            0x09, 0xee, 0x0a, 0x0b, 0x0c, 0xff, 0x11, 0x12, 0x00, 0x00, 0x13, 0x14, 0x15, 0x33,
            0x16, 0x17, 0x18, 0x44,
        ];
        let split = split_depth_stencil(PixelFormat::D24UnormS8Uint, [2, 2, 1], 12, &data).unwrap();
        assert_eq!(split.depth_row_pitch, 8);
        assert_eq!(split.stencil_row_pitch, 2);
        assert_eq!(
            split.depth,
            vec![
                0x01, 0x02, 0x03, 0x00, 0x04, 0x05, 0x06, 0x00, 0x07, 0x08, 0x09, 0x00, 0x0a, 0x0b,
                0x0c, 0x00
            ]
        );
        assert_eq!(split.stencil, vec![0xaa, 0xbb, 0xee, 0xff]);
    }

    #[test]
    fn splits_d32_float_stencil_and_rejects_truncated_data() {
        let mut data = vec![0u8; 2 * 8];
        data[..4].copy_from_slice(&1.5f32.to_le_bytes());
        data[4] = 7;
        data[8..12].copy_from_slice(&2.5f32.to_le_bytes());
        data[12] = 9;
        let split =
            split_depth_stencil(PixelFormat::D32SfloatS8Uint, [2, 1, 1], 16, &data).unwrap();
        assert_eq!(split.depth_row_pitch, 8);
        assert_eq!(
            split.depth,
            [1.5f32.to_le_bytes(), 2.5f32.to_le_bytes()].concat()
        );
        assert_eq!(split.stencil, vec![7, 9]);
        let error =
            split_depth_stencil(PixelFormat::D32SfloatS8Uint, [2, 2, 1], 16, &data).unwrap_err();
        assert!(error.to_string().contains("too small"));
        let error =
            split_depth_stencil(PixelFormat::D32SfloatS8Uint, [2, 1, 1], 8, &data).unwrap_err();
        assert!(error.to_string().contains("smaller"));
    }
}
