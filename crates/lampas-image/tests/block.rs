use lampas_image::{Error, ImageAspect, ImageView, PixelFormat, decode_pvrtc1};

const RED565: u16 = 0xF800;
const GREEN565: u16 = 0x07E0;
const BLUE565: u16 = 0x001F;

fn bc1_block(color0: u16, color1: u16, indices: u32) -> Vec<u8> {
    let mut block = Vec::with_capacity(8);
    block.extend_from_slice(&color0.to_le_bytes());
    block.extend_from_slice(&color1.to_le_bytes());
    block.extend_from_slice(&indices.to_le_bytes());
    block
}

fn color_view<'a>(
    format: PixelFormat,
    data: &'a [u8],
    extent: [u32; 3],
    row_pitch: u32,
) -> ImageView<'a> {
    ImageView::new(format, ImageAspect::Color, extent, row_pitch, data).unwrap()
}

#[test]
fn bc1_decodes_endpoints_indices_and_three_color_alpha_modes() {
    let cases = [
        (
            PixelFormat::BC1RgbaUnormBlock,
            RED565,
            GREEN565,
            0_u32,
            [255_u8, 0, 0, 255],
        ),
        (
            PixelFormat::BC1RgbaUnormBlock,
            RED565,
            GREEN565,
            0x5555_5555,
            [0, 255, 0, 255],
        ),
        (
            PixelFormat::BC1RgbaUnormBlock,
            0,
            0xFFFF,
            0xFFFF_FFFF,
            [0, 0, 0, 0],
        ),
        (
            PixelFormat::BC1RgbUnormBlock,
            0,
            0xFFFF,
            0xFFFF_FFFF,
            [0, 0, 0, 255],
        ),
        (
            PixelFormat::BC1RgbaUnormBlock,
            RED565,
            RED565,
            0xAAAA_AAAA,
            [255, 0, 0, 255],
        ),
    ];
    for (format, color0, color1, indices, expected) in cases {
        let data = bc1_block(color0, color1, indices);
        let image = color_view(format, &data, [4, 4, 1], 8).to_rgba8().unwrap();
        assert_eq!((image.width, image.height), (4, 4));
        assert_eq!(image.pixels, expected.repeat(16));
    }
    let data = bc1_block(RED565, GREEN565, 0);
    let image = color_view(PixelFormat::BC1RgbaUnormBlock, &data, [4, 4, 1], 8)
        .to_rgba32f()
        .unwrap();
    assert_eq!(image.pixels, [1.0_f32, 0.0, 0.0, 1.0].repeat(16));
}

#[test]
fn bc1_grid_respects_row_pitch_and_clips_edge_blocks() {
    let mut data = vec![0_u8; 40];
    data[0..8].copy_from_slice(&bc1_block(RED565, GREEN565, 0));
    data[8..16].copy_from_slice(&bc1_block(0, GREEN565, 0x5555_5555));
    data[24..32].copy_from_slice(&bc1_block(BLUE565, 0, 0));
    data[32..40].copy_from_slice(&bc1_block(0, GREEN565, 0x5555_5555));
    let view = color_view(PixelFormat::BC1RgbaUnormBlock, &data, [8, 8, 1], 24);
    assert_eq!(view.texel_rgba8([0, 0]).unwrap(), [255, 0, 0, 255]);
    assert_eq!(view.texel_rgba8([4, 0]).unwrap(), [0, 255, 0, 255]);
    assert_eq!(view.texel_rgba8([0, 4]).unwrap(), [0, 0, 255, 255]);
    assert_eq!(view.texel_rgba8([4, 4]).unwrap(), [0, 255, 0, 255]);

    let odd_data = [
        bc1_block(RED565, GREEN565, 0),
        bc1_block(RED565, GREEN565, 0x5555_5555),
    ]
    .concat();
    let view = color_view(PixelFormat::BC1RgbaUnormBlock, &odd_data, [5, 3, 1], 16);
    let image = view.to_rgba8().unwrap();
    assert_eq!((image.width, image.height, image.pixels.len()), (5, 3, 60));
    assert_eq!(view.texel_rgba8([0, 2]).unwrap(), [255, 0, 0, 255]);
    assert_eq!(view.texel_rgba8([4, 2]).unwrap(), [0, 255, 0, 255]);
}

#[test]
fn bc4_bc5_eac_etc2_and_astc_decode_known_and_zero_blocks() {
    let mut bc4 = vec![0_u8; 8];
    let image = color_view(PixelFormat::BC4UnormBlock, &bc4, [4, 4, 1], 8)
        .to_rgba32f()
        .unwrap();
    assert_eq!(image.pixels, [0.0_f32, 0.0, 0.0, 1.0].repeat(16));
    bc4[0] = 255;
    let image = color_view(PixelFormat::BC4UnormBlock, &bc4, [4, 4, 1], 8)
        .to_rgba32f()
        .unwrap();
    assert_eq!(image.pixels, [1.0_f32, 1.0, 1.0, 1.0].repeat(16));

    let mut bc5 = vec![0_u8; 16];
    bc5[0] = 255;
    let image = color_view(PixelFormat::BC5UnormBlock, &bc5, [4, 4, 1], 16)
        .to_rgba32f()
        .unwrap();
    assert_eq!(image.pixels, [1.0_f32, 0.0, 0.0, 1.0].repeat(16));
    bc5[8] = 255;
    let image = color_view(PixelFormat::BC5UnormBlock, &bc5, [4, 4, 1], 16)
        .to_rgba32f()
        .unwrap();
    assert_eq!(image.pixels, [1.0_f32, 1.0, 0.0, 1.0].repeat(16));

    let eac = vec![0_u8; 8];
    let image = color_view(PixelFormat::EACR11UnormBlock, &eac, [4, 4, 1], 8)
        .to_rgba32f()
        .unwrap();
    assert_eq!(
        &image.pixels[0..4],
        &[1.0_f32 / 2047.0, 1.0 / 2047.0, 1.0 / 2047.0, 1.0]
    );
    assert_eq!(
        &image.pixels[4..8],
        &[1.0_f32 / 2047.0, 1.0 / 2047.0, 1.0 / 2047.0, 1.0]
    );

    let etc = vec![0_u8; 8];
    let image = color_view(PixelFormat::ETC2R8G8B8UnormBlock, &etc, [4, 4, 1], 8)
        .to_rgba32f()
        .unwrap();
    assert_eq!(image.pixels.len(), 64);
    assert!(image.pixels.iter().all(|value| value.is_finite()));

    let astc = vec![0_u8; 16];
    for format in [
        PixelFormat::ASTC4X4UnormBlock,
        PixelFormat::ASTC4X4SrgbBlock,
    ] {
        let image = color_view(format, &astc, [4, 4, 1], 16)
            .to_rgba32f()
            .unwrap();
        assert_eq!(image.pixels.len(), 64);
        assert!(image.pixels.iter().all(|value| value.is_finite()));
    }
    let sfloat = color_view(PixelFormat::ASTC4X4SfloatBlock, &astc, [4, 4, 1], 16)
        .to_rgba32f()
        .unwrap();
    assert_eq!(sfloat.pixels.len(), 64);
    let volume = color_view(PixelFormat::ASTC4X4X4UnormBlockExt, &astc, [4, 4, 4], 16)
        .to_rgba8()
        .unwrap();
    assert_eq!((volume.width, volume.height), (4, 16));
    assert_eq!(volume.pixels.len(), 4 * 16 * 4);
}

#[test]
fn deinterleave422_extracts_green_samples_and_shared_chroma() {
    let data = [10_u8, 30, 20, 40];
    let view = color_view(PixelFormat::G8B8G8R8422Unorm, &data, [2, 1, 1], 4);
    assert_eq!(view.texel_rgba8([0, 0]).unwrap(), [40, 10, 30, 255]);
    assert_eq!(view.texel_rgba8([1, 0]).unwrap(), [40, 20, 30, 255]);

    let data = [10_u8, 20, 30, 40];
    let view = color_view(PixelFormat::B8G8R8G8422Unorm, &data, [2, 1, 1], 4);
    assert_eq!(view.texel_rgba8([0, 0]).unwrap(), [30, 20, 10, 255]);
    assert_eq!(view.texel_rgba8([1, 0]).unwrap(), [30, 40, 10, 255]);

    let lanes = [0x3FF_u16 << 6, 0x200_u16 << 6, 0, 0x3FF_u16 << 6];
    let mut data = Vec::new();
    for lane in lanes {
        data.extend_from_slice(&lane.to_le_bytes());
    }
    let view = color_view(
        PixelFormat::G10X6B10X6G10X6R10X6422Unorm4Pack16,
        &data,
        [2, 1, 1],
        8,
    );
    let first = view.texel_rgba32f([0, 0]).unwrap();
    let second = view.texel_rgba32f([1, 0]).unwrap();
    assert!((first[0] - 1.0).abs() < 1e-6);
    assert_eq!(first[1], 1.0);
    assert!((first[2] - 512.0 / 1023.0).abs() < 1e-6);
    assert_eq!(first[3], 1.0);
    assert_eq!(second[0], 1.0);
    assert_eq!(second[1], 0.0);
    assert!((second[2] - 512.0 / 1023.0).abs() < 1e-6);
}

#[test]
fn pvrtc_surface_decode_validates_dimensions_data_and_codec_support() {
    let valid = vec![0_u8; 32];
    for (width, height, bpp2) in [(4_u32, 4_u32, false), (8, 4, true)] {
        let pixels = decode_pvrtc1(&valid, width, height, bpp2, false).unwrap();
        assert_eq!(pixels.len(), width as usize * height as usize * 4);
        assert!(pixels.iter().all(|value| value.is_finite()));
    }
    let srgb = decode_pvrtc1(&valid, 4, 4, false, true).unwrap();
    assert_eq!(srgb.len(), 64);
    assert!(srgb.iter().all(|value| value.is_finite()));

    for (width, height) in [(6_u32, 4_u32), (4, 3), (0, 4)] {
        assert!(matches!(
            decode_pvrtc1(&valid, width, height, false, false),
            Err(Error::NonPowerOfTwo { .. })
        ));
    }
    let short = vec![0_u8; 31];
    assert!(matches!(
        decode_pvrtc1(&short, 4, 4, false, false),
        Err(Error::Truncated {
            needed: 32,
            available: 31,
            ..
        })
    ));

    let view = ImageView::new(
        PixelFormat::PVRTC14BppUnormBlockImg,
        ImageAspect::Color,
        [4, 4, 1],
        16,
        &valid,
    )
    .unwrap();
    assert_eq!(view.to_rgba8().unwrap().pixels.len(), 64);

    let truncated = ImageView::new(
        PixelFormat::BC1RgbaUnormBlock,
        ImageAspect::Color,
        [4, 4, 1],
        8,
        &[0_u8; 4],
    );
    assert!(matches!(truncated, Err(Error::Truncated { .. })));

    let unsupported = ImageView::new(
        PixelFormat::PVRTC22BppUnormBlockImg,
        ImageAspect::Color,
        [4, 4, 1],
        8,
        &valid,
    )
    .unwrap();
    assert!(matches!(
        unsupported.to_rgba8(),
        Err(Error::MissingDecoder { .. })
    ));

    let non_power = ImageView::new(
        PixelFormat::PVRTC14BppUnormBlockImg,
        ImageAspect::Color,
        [6, 4, 1],
        16,
        &valid,
    )
    .unwrap();
    assert!(matches!(
        non_power.to_rgba8(),
        Err(Error::NonPowerOfTwo { .. })
    ));
}
