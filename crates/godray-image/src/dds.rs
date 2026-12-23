use crate::error::{Error, Result};
use crate::pixel::ImageAspect;
use crate::view::ImageView;

const HEADER_BYTES: usize = 4 + 124 + 20;
const DDSD_CAPS: u32 = 0x1;
const DDSD_HEIGHT: u32 = 0x2;
const DDSD_WIDTH: u32 = 0x4;
const DDSD_PITCH: u32 = 0x8;
const DDSD_PIXELFORMAT: u32 = 0x1000;
const DDSD_MIPMAPCOUNT: u32 = 0x20_000;
const DDSD_LINEARSIZE: u32 = 0x80_000;
const DDSD_DEPTH: u32 = 0x800_000;
const DDPF_FOURCC: u32 = 0x4;
const DDSCAPS_COMPLEX: u32 = 0x8;
const DDSCAPS_TEXTURE: u32 = 0x1000;
const DDSCAPS2_VOLUME: u32 = 0x20_0000;
const RESOURCE_DIMENSION_TEXTURE2D: u32 = 3;
const RESOURCE_DIMENSION_TEXTURE3D: u32 = 4;

pub fn encode_dds(view: &ImageView<'_>) -> Result<Vec<u8>> {
    let format = view.format();
    let aspect = view.aspect();
    if format.is_multiplanar() {
        return Err(Error::Dds {
            format: format.name(),
            aspect: aspect.name(),
            reason: "multi-planar formats have no single-plane DXGI layout",
        });
    }
    if aspect != ImageAspect::Color
        && !(aspect == ImageAspect::Depth && format.is_depth() && !format.combines_depth_stencil())
    {
        return Err(Error::Dds {
            format: format.name(),
            aspect: aspect.name(),
            reason: "only color and single-plane depth aspects have a DXGI layout",
        });
    }
    let dxgi = format.dxgi_code().ok_or(Error::Dds {
        format: format.name(),
        aspect: aspect.name(),
        reason: "format has no DXGI mapping",
    })?;
    let extent = view.extent();
    let layout = view.layout();
    let element = layout.extent(extent);
    let rows = u64::from(element[1]);
    let slices = u64::from(element[2]);
    let row_bytes = layout.row_bytes(extent);
    let rows_per_slice = element[1] as usize;
    let slice_count = element[2] as usize;
    let stride = view.row_pitch() as usize;
    let mut data = Vec::new();
    let needed = u64::from(row_bytes)
        .saturating_mul(rows)
        .saturating_mul(slices);
    if needed > usize::MAX as u64 {
        return Err(Error::Dds {
            format: format.name(),
            aspect: aspect.name(),
            reason: "texture data exceeds host addressable size",
        });
    }
    data.reserve(needed as usize);
    for slice in 0..slice_count {
        for row in 0..rows_per_slice {
            let start = (slice * rows_per_slice + row) * stride;
            let end = start + row_bytes as usize;
            let bytes = view.data().get(start..end).ok_or(Error::Truncated {
                format: format.name(),
                width: extent[0],
                height: extent[1],
                pitch: view.row_pitch(),
                needed,
                available: view.data().len() as u64,
            })?;
            data.extend_from_slice(bytes);
        }
    }
    let compressed = format.is_compressed();
    let volume = extent[2] > 1;
    let mut header = Vec::with_capacity(HEADER_BYTES);
    header.extend_from_slice(b"DDS ");
    let mut flags = DDSD_CAPS | DDSD_HEIGHT | DDSD_WIDTH | DDSD_PIXELFORMAT | DDSD_MIPMAPCOUNT;
    if volume {
        flags |= DDSD_DEPTH;
    }
    if compressed {
        flags |= DDSD_LINEARSIZE;
    } else {
        flags |= DDSD_PITCH;
    }
    let linear = u64::from(row_bytes)
        .checked_mul(rows)
        .and_then(|value| value.checked_mul(slices))
        .and_then(|value| u32::try_from(value).ok())
        .ok_or(Error::Dds {
            format: format.name(),
            aspect: aspect.name(),
            reason: "linear size exceeds DDS limits",
        })?;
    let pitch_or_linear = if compressed { linear } else { row_bytes };
    put_u32(&mut header, 124);
    put_u32(&mut header, flags);
    put_u32(&mut header, extent[1]);
    put_u32(&mut header, extent[0]);
    put_u32(&mut header, pitch_or_linear);
    put_u32(&mut header, extent[2]);
    put_u32(&mut header, 1);
    for _ in 0..11 {
        put_u32(&mut header, 0);
    }
    put_u32(&mut header, 32);
    put_u32(&mut header, DDPF_FOURCC);
    header.extend_from_slice(b"DX10");
    for _ in 0..5 {
        put_u32(&mut header, 0);
    }
    let caps = DDSCAPS_TEXTURE | if volume { DDSCAPS_COMPLEX } else { 0 };
    put_u32(&mut header, caps);
    put_u32(&mut header, if volume { DDSCAPS2_VOLUME } else { 0 });
    put_u32(&mut header, 0);
    put_u32(&mut header, 0);
    put_u32(&mut header, 0);
    put_u32(&mut header, dxgi);
    put_u32(
        &mut header,
        if volume {
            RESOURCE_DIMENSION_TEXTURE3D
        } else {
            RESOURCE_DIMENSION_TEXTURE2D
        },
    );
    put_u32(&mut header, 0);
    put_u32(&mut header, 1);
    put_u32(&mut header, 0);
    header.extend_from_slice(&data);
    Ok(header)
}

fn put_u32(writer: &mut Vec<u8>, value: u32) {
    writer.extend_from_slice(&value.to_le_bytes());
}
