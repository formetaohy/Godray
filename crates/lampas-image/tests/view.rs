use lampas_image::{Error, ImageAspect, ImageView, PixelFormat, RgbaImage};

fn new_view<'a>(
    format: PixelFormat,
    aspect: ImageAspect,
    extent: [u32; 3],
    row_pitch: u32,
    data: &'a [u8],
) -> ImageView<'a> {
    ImageView::new(format, aspect, extent, row_pitch, data).unwrap()
}

#[test]
fn view_decodes_pixel_formats_into_rgba_channels_with_srgb_and_packing() {
    let data = [255_u8, 0, 0, 255];
    let rgba = new_view(
        PixelFormat::R8G8B8A8Unorm,
        ImageAspect::Color,
        [1, 1, 1],
        4,
        &data,
    );
    assert_eq!(rgba.texel_rgba8([0, 0]).unwrap(), [255, 0, 0, 255]);
    assert_eq!(rgba.texel_rgba32f([0, 0]).unwrap(), [1.0, 0.0, 0.0, 1.0]);

    let data = [30_u8, 20, 10, 40];
    let bgra = new_view(
        PixelFormat::B8G8R8A8Unorm,
        ImageAspect::Color,
        [1, 1, 1],
        4,
        &data,
    );
    assert_eq!(bgra.texel_rgba8([0, 0]).unwrap(), [10, 20, 30, 40]);
    assert_eq!(
        bgra.texel_rgba32f([0, 0]).unwrap(),
        [10.0 / 255.0, 20.0 / 255.0, 30.0 / 255.0, 40.0 / 255.0]
    );

    let red = new_view(
        PixelFormat::R8Unorm,
        ImageAspect::Color,
        [1, 1, 1],
        1,
        &[200],
    );
    assert_eq!(red.texel_rgba8([0, 0]).unwrap(), [200, 0, 0, 255]);

    let rg = new_view(
        PixelFormat::R8G8Unorm,
        ImageAspect::Color,
        [1, 1, 1],
        2,
        &[0, 128],
    );
    assert_eq!(rg.texel_rgba8([0, 0]).unwrap(), [0, 128, 0, 255]);

    let depth = new_view(
        PixelFormat::D16Unorm,
        ImageAspect::Depth,
        [1, 1, 1],
        2,
        &[0x00, 0x80],
    );
    let pixel = depth.texel_rgba32f([0, 0]).unwrap();
    assert_eq!(pixel[0], pixel[1]);
    assert_eq!(pixel[1], pixel[2]);
    assert_eq!(pixel[3], 1.0);
    assert!((pixel[0] - f32::from(0x8000_u16) / 65535.0).abs() < 0.001);

    let srgb = new_view(
        PixelFormat::R8G8B8A8Srgb,
        ImageAspect::Color,
        [1, 1, 1],
        4,
        &[0, 255, 128, 255],
    );
    let pixel = srgb.texel_rgba32f([0, 0]).unwrap();
    assert_eq!(pixel[0], 0.0);
    assert_eq!(pixel[1], 1.0);
    assert_eq!(pixel[3], 1.0);
    assert!(pixel[2] > 0.2 && pixel[2] < 0.3);

    let raw = (16_u32 << 27) | (64_u32 << 18) | (256_u32 << 9) | 128_u32;
    let raw_bytes = raw.to_le_bytes();
    let packed = new_view(
        PixelFormat::E5B9G9R9UfloatPack32,
        ImageAspect::Color,
        [1, 1, 1],
        4,
        &raw_bytes,
    );
    assert_eq!(packed.texel_rgba32f([0, 0]).unwrap(), [0.5, 1.0, 0.25, 1.0]);

    let luma = new_view(
        PixelFormat::G8B8R82Plane420Unorm,
        ImageAspect::Plane0,
        [2, 2, 1],
        2,
        &[100, 200, 50, 150],
    );
    assert_eq!(luma.texel_rgba8([0, 0]).unwrap(), [100, 100, 100, 255]);
    assert_eq!(luma.texel_rgba8([1, 0]).unwrap(), [200, 200, 200, 255]);
    assert_eq!(luma.texel_rgba8([0, 1]).unwrap(), [50, 50, 50, 255]);
    assert_eq!(luma.texel_rgba8([1, 1]).unwrap(), [150, 150, 150, 255]);
}

#[test]
fn view_decodes_2d_grid_row_major_and_rejects_texel_outside_window() {
    let data = [
        255_u8, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 64, 10, 20, 30, 40,
    ];
    let view = new_view(
        PixelFormat::R8G8B8A8Unorm,
        ImageAspect::Color,
        [2, 2, 1],
        8,
        &data,
    );
    assert_eq!(view.format(), PixelFormat::R8G8B8A8Unorm);
    assert_eq!(view.aspect(), ImageAspect::Color);
    assert_eq!(view.extent(), [2, 2, 1]);
    assert_eq!(view.row_pitch(), 8);
    assert_eq!(view.row_bytes(), 8);
    assert_eq!(view.planes(), 1);
    assert_eq!(view.plane_bytes(), 16);
    assert_eq!(view.data(), data);

    let image = view.to_rgba8().unwrap();
    assert_eq!((image.width, image.height), (2, 2));
    assert_eq!(image.pixels, data);
    let floats = view.to_rgba32f().unwrap();
    assert_eq!(&floats.pixels[0..4], &[1.0, 0.0, 0.0, 1.0]);
    assert_eq!(&floats.pixels[4..8], &[0.0, 1.0, 0.0, 128.0 / 255.0]);
    assert_eq!(
        &floats.pixels[12..16],
        &[10.0 / 255.0, 20.0 / 255.0, 30.0 / 255.0, 40.0 / 255.0]
    );

    assert_eq!(view.texel_rgba8([0, 0]).unwrap(), [255, 0, 0, 255]);
    assert_eq!(view.texel_rgba8([1, 0]).unwrap(), [0, 255, 0, 128]);
    assert_eq!(view.texel_rgba8([0, 1]).unwrap(), [0, 0, 255, 64]);
    assert_eq!(view.texel_rgba8([1, 1]).unwrap(), [10, 20, 30, 40]);
    assert_eq!(
        view.texel_rgba32f([1, 1]).unwrap(),
        [10.0 / 255.0, 20.0 / 255.0, 30.0 / 255.0, 40.0 / 255.0]
    );
    assert!(matches!(
        view.texel_rgba8([2, 0]),
        Err(Error::OutsideWindow {
            x: 2,
            y: 0,
            width: 2,
            height: 2
        })
    ));
    assert!(matches!(
        view.texel_rgba32f([0, 2]),
        Err(Error::OutsideWindow { x: 0, y: 2, .. })
    ));

    let converted = RgbaImage {
        width: 1,
        height: 1,
        pixels: vec![0, 51, 255, 128],
    }
    .to_rgba32f();
    assert_eq!(converted.pixels, vec![0.0, 0.2, 1.0, 128.0 / 255.0]);
}

#[test]
fn view_tight_bytes_strips_padding_and_planes_slice_depth() {
    let data = [1_u8, 2, 3, 4, 99, 99, 5, 6, 7, 8, 99, 99];
    let view = new_view(
        PixelFormat::R8G8B8A8Unorm,
        ImageAspect::Color,
        [1, 2, 1],
        6,
        &data,
    );
    assert_eq!(view.tight_bytes(), vec![1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(view.texel_rgba8([0, 1]).unwrap(), [5, 6, 7, 8]);

    let stacked: Vec<u8> = (0_u32..32).map(|value| value as u8).collect();
    let view = new_view(
        PixelFormat::R8G8B8A8Unorm,
        ImageAspect::Color,
        [2, 2, 2],
        8,
        &stacked,
    );
    assert_eq!(view.planes(), 2);
    let second = view.plane(1).unwrap();
    assert_eq!(second.extent(), [2, 2, 1]);
    assert_eq!(second.data()[0], 16);
    assert_eq!(second.texel_rgba8([0, 0]).unwrap(), [16, 17, 18, 19]);
    let first = view.plane(0).unwrap();
    assert_eq!(first.data()[0], 0);
    assert!(matches!(
        view.plane(2),
        Err(Error::OutOfDepth { index: 2, depth: 2 })
    ));
}

#[test]
fn view_rejects_missing_aspect_empty_extent_short_pitch_and_truncated_data() {
    let data = [0_u8; 64];
    let missing = ImageView::new(
        PixelFormat::R8Unorm,
        ImageAspect::Depth,
        [1, 1, 1],
        1,
        &data,
    );
    assert!(matches!(
        missing,
        Err(Error::MissingAspect {
            format: "VK_FORMAT_R8_UNORM",
            aspect: "depth"
        })
    ));
    assert!(matches!(
        ImageView::new(
            PixelFormat::R8G8B8A8Unorm,
            ImageAspect::Color,
            [2, 0, 1],
            8,
            &data
        ),
        Err(Error::EmptyExtent(2, 0))
    ));
    assert!(matches!(
        ImageView::new(
            PixelFormat::R8G8B8A8Unorm,
            ImageAspect::Color,
            [2, 2, 1],
            7,
            &data
        ),
        Err(Error::RowPitch {
            pitch: 7,
            minimum: 8,
            ..
        })
    ));
    assert!(matches!(
        ImageView::new(
            PixelFormat::R8G8B8A8Unorm,
            ImageAspect::Color,
            [2, 2, 1],
            8,
            &data[..15]
        ),
        Err(Error::Truncated {
            needed: 16,
            available: 15,
            ..
        })
    ));
}
