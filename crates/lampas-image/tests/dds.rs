use lampas_image::{Error, ImageAspect, ImageView, PixelFormat, encode_dds};

fn view<'a>(
    format: PixelFormat,
    aspect: ImageAspect,
    extent: [u32; 3],
    row_pitch: u32,
    data: &'a [u8],
) -> ImageView<'a> {
    ImageView::new(format, aspect, extent, row_pitch, data).unwrap()
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn dds_encodes_padded_rgba_with_dx10_header() {
    let data = [
        1_u8, 2, 3, 4, 5, 6, 7, 8, 99, 99, 99, 99, 9, 10, 11, 12, 13, 14, 15, 16, 99, 99, 99, 99,
    ];
    let encoded = encode_dds(&view(
        PixelFormat::R8G8B8A8Unorm,
        ImageAspect::Color,
        [2, 2, 1],
        12,
        &data,
    ))
    .unwrap();
    assert_eq!(encoded.len(), 148 + 16);
    assert_eq!(&encoded[..4], b"DDS ");
    assert_eq!(u32_at(&encoded, 4), 124);
    let flags = u32_at(&encoded, 8);
    assert!(flags & 0x1000 != 0);
    assert!(flags & 0x8 != 0);
    assert!(flags & 0x80_000 == 0);
    assert!(flags & 0x800_000 == 0);
    assert_eq!(u32_at(&encoded, 12), 2);
    assert_eq!(u32_at(&encoded, 16), 2);
    assert_eq!(u32_at(&encoded, 20), 8);
    assert_eq!(u32_at(&encoded, 24), 1);
    assert_eq!(u32_at(&encoded, 28), 1);
    assert_eq!(u32_at(&encoded, 76), 32);
    assert_eq!(u32_at(&encoded, 80), 4);
    assert_eq!(&encoded[84..88], b"DX10");
    assert_eq!(u32_at(&encoded, 108), 0x1000);
    assert_eq!(u32_at(&encoded, 128), 28);
    assert_eq!(u32_at(&encoded, 132), 3);
    assert_eq!(u32_at(&encoded, 140), 1);
    assert_eq!(
        &encoded[148..],
        &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]
    );
}

#[test]
fn dds_encodes_compressed_blocks_and_volume_depth() {
    let block = [1_u8, 2, 3, 4, 5, 6, 7, 8];
    let encoded = encode_dds(&view(
        PixelFormat::BC1RgbaUnormBlock,
        ImageAspect::Color,
        [4, 4, 1],
        8,
        &block,
    ))
    .unwrap();
    let flags = u32_at(&encoded, 8);
    assert!(flags & 0x80_000 != 0);
    assert!(flags & 0x8 == 0);
    assert_eq!(u32_at(&encoded, 20), 8);
    assert_eq!(u32_at(&encoded, 128), 71);
    assert_eq!(u32_at(&encoded, 132), 3);
    assert_eq!(&encoded[148..], &block);

    let mut volume = Vec::new();
    for value in 0..32_u8 {
        volume.push(value);
        if value % 8 == 7 {
            volume.extend_from_slice(&[0xee, 0xee, 0xee, 0xee]);
        }
    }
    let encoded = encode_dds(&view(
        PixelFormat::R8G8B8A8Unorm,
        ImageAspect::Color,
        [2, 2, 2],
        12,
        &volume,
    ))
    .unwrap();
    let flags = u32_at(&encoded, 8);
    assert!(flags & 0x800_000 != 0);
    assert_eq!(u32_at(&encoded, 20), 8);
    assert_eq!(u32_at(&encoded, 24), 2);
    assert_eq!(u32_at(&encoded, 108), 0x1008);
    assert_eq!(u32_at(&encoded, 112), 0x20_0000);
    assert_eq!(u32_at(&encoded, 132), 4);
    assert_eq!(&encoded[148..], &(0..32_u8).collect::<Vec<_>>()[..]);
}

#[test]
fn dds_rejects_multiplanar_and_combined_depth_aspects() {
    let data = [0_u8; 32];
    let error = encode_dds(&view(
        PixelFormat::G8B8R82Plane420Unorm,
        ImageAspect::Plane0,
        [2, 2, 1],
        2,
        &data,
    ))
    .unwrap_err();
    assert!(matches!(error, Error::Dds { .. }));
    assert!(error.to_string().contains("multi-planar"));

    let error = encode_dds(&view(
        PixelFormat::D24UnormS8Uint,
        ImageAspect::Depth,
        [1, 1, 1],
        4,
        &data,
    ))
    .unwrap_err();
    assert!(matches!(error, Error::Dds { .. }));
    assert!(error.to_string().contains("depth"));
}
