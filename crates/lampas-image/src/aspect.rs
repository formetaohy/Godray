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
