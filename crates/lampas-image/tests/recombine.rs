use lampas_image::recombine::{
    MODEL_601, MODEL_709, MODEL_2020, MODEL_RGB_IDENTITY, MODEL_YCBCR_IDENTITY, RANGE_FULL,
    RANGE_NARROW,
};
use lampas_image::{Error, ImageAspect, ImageView, PixelFormat, Ycbcr, recombine};

fn planar_view<'a>(
    format: PixelFormat,
    aspect: ImageAspect,
    extent: [u32; 3],
    row_pitch: u32,
    data: &'a [u8],
) -> ImageView<'a> {
    ImageView::new(format, aspect, extent, row_pitch, data).unwrap()
}

fn luma_view(data: &[u8]) -> ImageView<'_> {
    planar_view(
        PixelFormat::G8B8R82Plane420Unorm,
        ImageAspect::Plane0,
        [2, 2, 1],
        2,
        data,
    )
}

fn chroma_view(data: &[u8]) -> ImageView<'_> {
    planar_view(
        PixelFormat::G8B8R82Plane420Unorm,
        ImageAspect::Plane1,
        [2, 2, 1],
        2,
        data,
    )
}

fn close(actual: f32, expected: f32) -> bool {
    (actual - expected).abs() < 1e-4
}

#[test]
fn recombine_identity_and_ycbcr_models_preserve_known_colors() {
    let luma = [64_u8, 128, 192, 255];
    let chroma = [32_u8, 224];
    let image = recombine(
        &luma_view(&luma),
        &chroma_view(&chroma),
        &chroma_view(&chroma),
        Ycbcr {
            model: MODEL_YCBCR_IDENTITY,
            range: RANGE_FULL,
        },
    )
    .unwrap();
    assert_eq!((image.width, image.height), (2, 2));
    for (pixel, expected_luma) in image.pixels.as_chunks::<4>().0.iter().zip(luma) {
        assert_eq!(pixel[0], 224.0 / 255.0);
        assert_eq!(pixel[1], f32::from(expected_luma) / 255.0);
        assert_eq!(pixel[2], 32.0 / 255.0);
        assert_eq!(pixel[3], 1.0);
    }

    let luma = [200_u8, 100, 50, 0];
    let chroma = [10_u8, 240];
    let image = recombine(
        &luma_view(&luma),
        &chroma_view(&chroma),
        &chroma_view(&chroma),
        Ycbcr {
            model: MODEL_RGB_IDENTITY,
            range: RANGE_FULL,
        },
    )
    .unwrap();
    assert_eq!(
        image.pixels[0..4],
        [240.0 / 255.0, 200.0 / 255.0, 10.0 / 255.0, 1.0]
    );

    let narrow_low = [16_u8; 4];
    let narrow_high = [235_u8; 4];
    let neutral = [128_u8, 128];
    let black = recombine(
        &luma_view(&narrow_low),
        &chroma_view(&neutral),
        &chroma_view(&neutral),
        Ycbcr::default(),
    )
    .unwrap();
    for pixel in black.pixels.as_chunks::<4>().0 {
        assert_eq!(pixel, &[0.0, 0.0, 0.0, 1.0]);
    }
    let white = recombine(
        &luma_view(&narrow_high),
        &chroma_view(&neutral),
        &chroma_view(&neutral),
        Ycbcr::default(),
    )
    .unwrap();
    for pixel in white.pixels.as_chunks::<4>().0 {
        for channel in &pixel[0..3] {
            assert!(close(*channel, 1.0));
        }
    }
    assert_eq!(Ycbcr::default().model, MODEL_709);
    assert_eq!(Ycbcr::default().range, RANGE_NARROW);

    let full_white = [255_u8; 4];
    let white_601 = recombine(
        &luma_view(&full_white),
        &chroma_view(&neutral),
        &chroma_view(&neutral),
        Ycbcr {
            model: MODEL_601,
            range: RANGE_FULL,
        },
    )
    .unwrap();
    for pixel in white_601.pixels.as_chunks::<4>().0 {
        for channel in &pixel[0..3] {
            assert!(close(*channel, 1.0));
        }
    }

    let luma = [128_u8, 128, 128, 128];
    let chroma = [32_u8, 224];
    let matrix_cases = [
        (MODEL_709, [1.0948267_f32, 0.39624786, -0.19661804]),
        (MODEL_601, [1.0297725, 0.36266667, -0.1651451]),
        (MODEL_2020, [1.0571043, 0.34881255, -0.20633098]),
    ];
    for (model, expected) in matrix_cases {
        let image = recombine(
            &luma_view(&luma),
            &chroma_view(&chroma),
            &chroma_view(&chroma),
            Ycbcr {
                model,
                range: RANGE_FULL,
            },
        )
        .unwrap();
        for pixel in image.pixels.as_chunks::<4>().0 {
            for channel in 0..3 {
                assert!(
                    close(pixel[channel], expected[channel]),
                    "model {model} channel {channel} was {}",
                    pixel[channel]
                );
            }
        }
    }
}

#[test]
fn recombine_subsamples_chroma_and_supports_interleaved_and_separate_planes() {
    let luma = [10_u8, 20, 30, 40];
    let chroma = [5_u8, 50];
    let image = recombine(
        &luma_view(&luma),
        &chroma_view(&chroma),
        &chroma_view(&chroma),
        Ycbcr {
            model: MODEL_YCBCR_IDENTITY,
            range: RANGE_FULL,
        },
    )
    .unwrap();
    for (pixel, expected_luma) in image.pixels.as_chunks::<4>().0.iter().zip(luma) {
        assert_eq!(pixel[0], 50.0 / 255.0);
        assert_eq!(pixel[1], f32::from(expected_luma) / 255.0);
        assert_eq!(pixel[2], 5.0 / 255.0);
    }

    let luma = planar_view(
        PixelFormat::G8B8R83Plane420Unorm,
        ImageAspect::Plane0,
        [2, 2, 1],
        2,
        &[10, 20, 30, 40],
    );
    let blue = planar_view(
        PixelFormat::G8B8R83Plane420Unorm,
        ImageAspect::Plane1,
        [2, 2, 1],
        1,
        &[7],
    );
    let red = planar_view(
        PixelFormat::G8B8R83Plane420Unorm,
        ImageAspect::Plane2,
        [2, 2, 1],
        1,
        &[220],
    );
    let image = recombine(
        &luma,
        &blue,
        &red,
        Ycbcr {
            model: MODEL_YCBCR_IDENTITY,
            range: RANGE_FULL,
        },
    )
    .unwrap();
    for (pixel, expected_luma) in image
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip([10_u8, 20, 30, 40])
    {
        assert_eq!(pixel[0], 220.0 / 255.0);
        assert_eq!(pixel[1], f32::from(expected_luma) / 255.0);
        assert_eq!(pixel[2], 7.0 / 255.0);
        assert_eq!(pixel[3], 1.0);
    }
}

#[test]
fn recombine_handles_high_bit_depth_narrow_range_luma() {
    for (format, black, white, neutral) in [
        (
            PixelFormat::G10X6B10X6R10X62Plane420Unorm3Pack16,
            64_u16 << 6,
            940_u16 << 6,
            512_u16 << 6,
        ),
        (PixelFormat::G16B16R162Plane420Unorm, 4096, 60160, 32768),
    ] {
        let luma_rows = black
            .to_le_bytes()
            .into_iter()
            .chain(black.to_le_bytes())
            .chain(black.to_le_bytes())
            .chain(black.to_le_bytes())
            .collect::<Vec<u8>>();
        let luma = ImageView::new(format, ImageAspect::Plane0, [2, 2, 1], 4, &luma_rows).unwrap();
        let mut chroma_bytes = Vec::new();
        chroma_bytes.extend_from_slice(&neutral.to_le_bytes());
        chroma_bytes.extend_from_slice(&neutral.to_le_bytes());
        let chroma =
            ImageView::new(format, ImageAspect::Plane1, [2, 2, 1], 4, &chroma_bytes).unwrap();
        let image = recombine(&luma, &chroma, &chroma, Ycbcr::default()).unwrap();
        for pixel in image.pixels.as_chunks::<4>().0 {
            assert!(pixel[0].abs() < 1e-4, "{format}: {pixel:?}");
            assert!(pixel[1].abs() < 1e-4, "{format}: {pixel:?}");
            assert!(pixel[2].abs() < 1e-4, "{format}: {pixel:?}");
            assert_eq!(pixel[3], 1.0);
        }
        let mut luma_rows = Vec::new();
        for _ in 0..4 {
            luma_rows.extend_from_slice(&white.to_le_bytes());
        }
        let luma = ImageView::new(format, ImageAspect::Plane0, [2, 2, 1], 4, &luma_rows).unwrap();
        let image = recombine(&luma, &chroma, &chroma, Ycbcr::default()).unwrap();
        for pixel in image.pixels.as_chunks::<4>().0 {
            for channel in &pixel[..3] {
                assert!((channel - 1.0).abs() < 1e-4, "{format}: {pixel:?}");
            }
        }
    }
}

#[test]
fn recombine_rejects_mismatched_planar_views() {
    let luma_data = [16_u8; 4];
    let chroma_data = [128_u8, 128];
    let luma = luma_view(&luma_data);
    let two_plane_chroma = chroma_view(&chroma_data);
    let three_plane = PixelFormat::G8B8R83Plane420Unorm;
    let mismatched =
        ImageView::new(three_plane, ImageAspect::Plane1, [2, 2, 1], 1, &[128]).unwrap();
    assert!(matches!(
        recombine(&luma, &mismatched, &two_plane_chroma, Ycbcr::default()),
        Err(Error::InvalidRecombine(_))
    ));
    let red = ImageView::new(three_plane, ImageAspect::Plane2, [2, 2, 1], 1, &[128]).unwrap();
    assert!(matches!(
        recombine(&luma, &mismatched, &red, Ycbcr::default()),
        Err(Error::InvalidRecombine(_))
    ));
    let wrong_luma = ImageView::new(
        PixelFormat::G8B8R82Plane420Unorm,
        ImageAspect::Plane1,
        [2, 2, 1],
        2,
        &[128, 128],
    )
    .unwrap();
    assert!(matches!(
        recombine(
            &wrong_luma,
            &two_plane_chroma,
            &two_plane_chroma,
            Ycbcr::default()
        ),
        Err(Error::MissingAspect {
            aspect: "plane 0",
            ..
        })
    ));
    let short_chroma = ImageView::new(
        PixelFormat::G8B8R82Plane420Unorm,
        ImageAspect::Plane1,
        [1, 1, 1],
        2,
        &[128, 128],
    )
    .unwrap();
    let larger_luma = planar_view(
        PixelFormat::G8B8R82Plane420Unorm,
        ImageAspect::Plane0,
        [4, 4, 1],
        4,
        &[16_u8; 16],
    );
    assert!(matches!(
        recombine(&larger_luma, &short_chroma, &short_chroma, Ycbcr::default()),
        Err(Error::InvalidRecombine(_))
    ));
}

#[test]
fn recombine_rejects_unsupported_conversion_and_nonplanar_views() {
    let luma = [16_u8; 4];
    let chroma = [128_u8, 128];
    assert!(matches!(
        recombine(
            &luma_view(&luma),
            &chroma_view(&chroma),
            &chroma_view(&chroma),
            Ycbcr {
                model: 999,
                range: RANGE_NARROW,
            },
        ),
        Err(Error::UnsupportedYcbcr { value: 999 })
    ));
    assert!(matches!(
        recombine(
            &luma_view(&luma),
            &chroma_view(&chroma),
            &chroma_view(&chroma),
            Ycbcr {
                model: MODEL_709,
                range: 7,
            },
        ),
        Err(Error::UnsupportedYcbcr { value: 7 })
    ));

    let data = [0_u8; 16];
    let non_planar = ImageView::new(
        PixelFormat::R8G8B8A8Unorm,
        ImageAspect::Color,
        [2, 2, 1],
        8,
        &data,
    )
    .unwrap();
    assert!(matches!(
        recombine(
            &non_planar,
            &chroma_view(&chroma),
            &chroma_view(&chroma),
            Ycbcr::default(),
        ),
        Err(Error::MissingAspect {
            format: "VK_FORMAT_R8G8B8A8_UNORM",
            aspect: "plane 0"
        })
    ));
    assert!(matches!(
        recombine(
            &luma_view(&luma),
            &non_planar,
            &chroma_view(&chroma),
            Ycbcr::default(),
        ),
        Err(Error::MissingAspect {
            format: "VK_FORMAT_R8G8B8A8_UNORM",
            aspect: "plane 1"
        })
    ));
}
