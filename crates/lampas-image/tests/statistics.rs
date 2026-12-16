use lampas_image::{ChannelStatistics, ImageAspect, ImageView, PixelFormat};

fn view<'a>(
    format: PixelFormat,
    aspect: ImageAspect,
    extent: [u32; 3],
    row_pitch: u32,
    data: &'a [u8],
) -> ImageView<'a> {
    ImageView::new(format, aspect, extent, row_pitch, data).unwrap()
}

fn channel<'a>(channels: &'a [ChannelStatistics], name: &str) -> &'a ChannelStatistics {
    channels
        .iter()
        .find(|channel| channel.name == name)
        .unwrap_or_else(|| panic!("missing channel {name}"))
}

fn close(left: f64, right: f64) {
    assert!((left - right).abs() < 1e-6, "expected {right}, got {left}");
}

#[test]
fn color_statistics_track_padding_bounds_and_channels() {
    let mut data = vec![0_u8; 24];
    data[0..8].copy_from_slice(&[0, 0, 0, 0, 255, 0, 0, 0]);
    data[12..20].copy_from_slice(&[0, 128, 0, 128, 0, 0, 255, 255]);
    let stats = view(
        PixelFormat::R8G8B8A8Unorm,
        ImageAspect::Color,
        [2, 2, 1],
        12,
        &data,
    )
    .statistics()
    .unwrap();
    assert_eq!(stats.format, PixelFormat::R8G8B8A8Unorm);
    assert_eq!(stats.aspect, ImageAspect::Color);
    assert_eq!(stats.extent, [2, 2, 1]);
    assert_eq!(stats.pixels, 4);
    assert_eq!(stats.nonzero_pixels, 3);
    assert_eq!(stats.bounds, Some(([0, 0, 0], [1, 1, 0])));
    assert_eq!(stats.channels.len(), 4);
    let red = channel(&stats.channels, "r");
    assert_eq!(red.finite, 4);
    assert_eq!(red.nonzero, 1);
    assert_eq!(red.min, Some(0.0));
    assert_eq!(red.max, Some(1.0));
    close(red.mean.unwrap(), 0.25);
    let green = channel(&stats.channels, "g");
    close(green.max.unwrap(), 128.0 / 255.0);
    close(green.mean.unwrap(), 32.0 / 255.0);
    let alpha = channel(&stats.channels, "a");
    assert_eq!(alpha.nonzero, 2);
    close(alpha.mean.unwrap(), (1.0 + 128.0 / 255.0) / 4.0);
}

#[test]
fn color_statistics_map_bgra_srgb_and_two_component_formats() {
    let bgra = view(
        PixelFormat::B8G8R8A8Unorm,
        ImageAspect::Color,
        [1, 1, 1],
        4,
        &[10, 20, 30, 40],
    )
    .statistics()
    .unwrap();
    assert_eq!(
        bgra.channels
            .iter()
            .map(|channel| channel.name)
            .collect::<Vec<_>>(),
        vec!["r", "g", "b", "a"]
    );
    close(channel(&bgra.channels, "r").max.unwrap(), 30.0 / 255.0);
    close(channel(&bgra.channels, "g").max.unwrap(), 20.0 / 255.0);
    close(channel(&bgra.channels, "b").max.unwrap(), 10.0 / 255.0);
    close(channel(&bgra.channels, "a").max.unwrap(), 40.0 / 255.0);

    let srgb = view(
        PixelFormat::R8G8B8A8Srgb,
        ImageAspect::Color,
        [1, 1, 1],
        4,
        &[0, 255, 128, 255],
    )
    .statistics()
    .unwrap();
    assert_eq!(channel(&srgb.channels, "r").max, Some(0.0));
    assert_eq!(channel(&srgb.channels, "g").max, Some(1.0));
    let blue = channel(&srgb.channels, "b").max.unwrap();
    assert!(blue > 0.2 && blue < 0.3, "{blue}");
    assert_eq!(channel(&srgb.channels, "a").max, Some(1.0));

    let rg = view(
        PixelFormat::R8G8Unorm,
        ImageAspect::Color,
        [1, 1, 1],
        2,
        &[0, 128],
    )
    .statistics()
    .unwrap();
    assert_eq!(rg.channels.len(), 2);
    close(channel(&rg.channels, "g").max.unwrap(), 128.0 / 255.0);
}

#[test]
fn float_statistics_count_nan_and_infinities() {
    let mut data = Vec::new();
    for value in [
        1.0_f32,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        -2.0,
        0.0,
        4.0,
        7.0,
        0.0,
        0.0,
        0.0,
        0.0,
    ] {
        data.extend_from_slice(&value.to_le_bytes());
    }
    let stats = view(
        PixelFormat::R32G32B32A32Sfloat,
        ImageAspect::Color,
        [3, 1, 1],
        48,
        &data,
    )
    .statistics()
    .unwrap();
    assert_eq!(stats.pixels, 3);
    assert_eq!(stats.nonzero_pixels, 2);
    assert_eq!(stats.bounds, Some(([0, 0, 0], [1, 0, 0])));
    let red = channel(&stats.channels, "r");
    assert_eq!(red.finite, 3);
    assert_eq!(red.nonzero, 2);
    assert_eq!(red.min, Some(-2.0));
    assert_eq!(red.max, Some(1.0));
    close(red.mean.unwrap(), -1.0 / 3.0);
    let green = channel(&stats.channels, "g");
    assert_eq!(green.finite, 2);
    assert_eq!(green.nan, 1);
    assert_eq!(green.nonzero, 0);
    assert_eq!(green.min, Some(0.0));
    assert_eq!(green.max, Some(0.0));
    let blue = channel(&stats.channels, "b");
    assert_eq!(blue.finite, 2);
    assert_eq!(blue.positive_infinity, 1);
    assert_eq!(blue.negative_infinity, 0);
    assert_eq!(blue.mean, Some(2.0));
    let alpha = channel(&stats.channels, "a");
    assert_eq!(alpha.finite, 2);
    assert_eq!(alpha.negative_infinity, 1);
    assert_eq!(alpha.nonzero, 1);
    assert_eq!(alpha.mean, Some(3.5));
}

#[test]
fn depth_stencil_and_integer_statistics_keep_roles_and_precision() {
    let depth = view(
        PixelFormat::D16Unorm,
        ImageAspect::Depth,
        [2, 1, 1],
        4,
        &[0x00, 0x00, 0x00, 0x80],
    )
    .statistics()
    .unwrap();
    assert_eq!(depth.channels.len(), 1);
    let value = channel(&depth.channels, "depth");
    assert_eq!(value.name, "depth");
    assert_eq!(value.min, Some(0.0));
    close(value.max.unwrap(), 32768.0 / 65535.0);
    assert_eq!(depth.nonzero_pixels, 1);
    assert_eq!(depth.bounds, Some(([1, 0, 0], [1, 0, 0])));

    let stencil = view(
        PixelFormat::S8Uint,
        ImageAspect::Stencil,
        [2, 1, 1],
        2,
        &[3, 5],
    )
    .statistics()
    .unwrap();
    let value = channel(&stencil.channels, "stencil");
    assert_eq!(value.min, Some(3.0));
    assert_eq!(value.max, Some(5.0));
    assert_eq!(value.mean, Some(4.0));

    let mut integers = Vec::new();
    for value in [u32::MAX, 0, 0, 2] {
        integers.extend_from_slice(&value.to_le_bytes());
    }
    let stats = view(
        PixelFormat::R32G32Uint,
        ImageAspect::Color,
        [2, 1, 1],
        16,
        &integers,
    )
    .statistics()
    .unwrap();
    let red = channel(&stats.channels, "r");
    assert_eq!(red.min, Some(0.0));
    assert_eq!(red.max, Some(f64::from(u32::MAX)));
    assert_eq!(red.mean, Some(f64::from(u32::MAX) / 2.0));
    let green = channel(&stats.channels, "g");
    assert_eq!(green.max, Some(2.0));
    assert_eq!(green.mean, Some(1.0));
}

#[test]
fn compressed_and_planar_statistics_report_logical_channels() {
    let bc4 = view(
        PixelFormat::BC4UnormBlock,
        ImageAspect::Color,
        [4, 4, 1],
        8,
        &[0_u8; 8],
    )
    .statistics()
    .unwrap();
    assert_eq!(bc4.channels.len(), 1);
    let red = channel(&bc4.channels, "r");
    assert_eq!(red.finite, 16);
    assert_eq!(red.max, Some(0.0));
    assert_eq!(bc4.pixels, 16);
    assert_eq!(bc4.nonzero_pixels, 0);
    assert_eq!(bc4.bounds, None);

    let luma = view(
        PixelFormat::G8B8R82Plane420Unorm,
        ImageAspect::Plane0,
        [2, 2, 1],
        2,
        &[16, 16, 235, 235],
    )
    .statistics()
    .unwrap();
    assert_eq!(luma.extent, [2, 2, 1]);
    assert_eq!(luma.pixels, 4);
    assert_eq!(luma.channels.len(), 1);
    let y = channel(&luma.channels, "y");
    close(y.min.unwrap(), 16.0 / 255.0);
    close(y.max.unwrap(), 235.0 / 255.0);

    let chroma = view(
        PixelFormat::G8B8R82Plane420Unorm,
        ImageAspect::Plane1,
        [2, 2, 1],
        2,
        &[128, 128],
    )
    .statistics()
    .unwrap();
    assert_eq!(chroma.extent, [1, 1, 1]);
    assert_eq!(chroma.pixels, 1);
    assert_eq!(
        chroma
            .channels
            .iter()
            .map(|channel| channel.name)
            .collect::<Vec<_>>(),
        vec!["u", "v"]
    );
    close(channel(&chroma.channels, "u").max.unwrap(), 128.0 / 255.0);
    close(channel(&chroma.channels, "v").max.unwrap(), 128.0 / 255.0);
    assert_eq!(chroma.bounds, Some(([0, 0, 0], [0, 0, 0])));
}
