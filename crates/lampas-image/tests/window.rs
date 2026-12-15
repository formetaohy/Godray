use lampas_image::{AspectLayout, ImageAspect, PixelFormat};

fn layout_of(format: PixelFormat, aspect: ImageAspect) -> AspectLayout {
    AspectLayout::of(format, aspect).unwrap()
}

#[test]
fn texel_window_resolves_pixel_block_and_plane_geometry() {
    let rgba = layout_of(PixelFormat::R8G8B8A8Unorm, ImageAspect::Color);
    let window = rgba
        .texel_window(ImageAspect::Color, [8, 8, 1], 3, 5)
        .unwrap();
    assert_eq!(window.aspect, ImageAspect::Color);
    assert_eq!(window.pixel, [3, 5]);
    assert_eq!(window.element, [3, 5]);
    assert_eq!(window.element_bytes, 4);
    assert_eq!(window.offset, [3, 5, 0]);
    assert_eq!(window.extent, [1, 1, 1]);
    assert_eq!(window.local, [0, 0]);
    assert_eq!(window.bytes(), 4);
    assert!(!window.is_plane());
    assert!(!window.is_block());
    assert_eq!(window.request_point(), [3, 5]);
    assert_eq!(window.layer_offset(32), Some(5 * 32 + 3 * 4));
    assert_eq!(window.layer_offset(0), Some(12));

    let bc1 = layout_of(PixelFormat::BC1RgbUnormBlock, ImageAspect::Color);
    let window = bc1
        .texel_window(ImageAspect::Color, [16, 16, 1], 5, 6)
        .unwrap();
    assert_eq!(window.pixel, [5, 6]);
    assert_eq!(window.element, [1, 1]);
    assert_eq!(window.element_bytes, 8);
    assert_eq!(window.offset, [4, 4, 0]);
    assert_eq!(window.extent, [4, 4, 1]);
    assert_eq!(window.local, [1, 2]);
    assert_eq!(window.bytes(), 8);
    assert!(window.is_block());
    assert!(!window.is_plane());
    assert_eq!(window.request_point(), [5, 6]);
    assert_eq!(window.layer_offset(32), Some(40));
    let origin = bc1
        .texel_window(ImageAspect::Color, [16, 16, 1], 4, 4)
        .unwrap();
    assert_eq!(origin.element, [1, 1]);
    assert_eq!(origin.local, [0, 0]);
    assert_eq!(origin.extent, [4, 4, 1]);
    assert!(origin.is_block());
    let clipped = bc1
        .texel_window(ImageAspect::Color, [8, 6, 1], 7, 5)
        .unwrap();
    assert_eq!(clipped.element, [1, 1]);
    assert_eq!(clipped.offset, [4, 4, 0]);
    assert_eq!(clipped.extent, [4, 2, 1]);
    assert_eq!(clipped.local, [3, 1]);

    let chroma = layout_of(PixelFormat::G8B8R82Plane420Unorm, ImageAspect::Plane1);
    let window = chroma
        .texel_window(ImageAspect::Plane1, [8, 8, 1], 5, 6)
        .unwrap();
    assert_eq!(window.pixel, [5, 6]);
    assert_eq!(window.element, [2, 3]);
    assert_eq!(window.offset, [2, 3, 0]);
    assert_eq!(window.extent, [1, 1, 1]);
    assert_eq!(window.local, [0, 0]);
    assert!(window.is_plane());
    assert!(!window.is_block());
    assert_eq!(window.request_point(), [2, 3]);
    assert_eq!(window.element_bytes, 2);
    assert_eq!(window.bytes(), 2);

    let luma = layout_of(PixelFormat::G8B8R82Plane420Unorm, ImageAspect::Plane0);
    let window = luma
        .texel_window(ImageAspect::Plane0, [8, 8, 1], 5, 6)
        .unwrap();
    assert_eq!(window.element, [5, 6]);
    assert_eq!(window.request_point(), [5, 6]);
    assert!(window.is_plane());

    let depth = layout_of(PixelFormat::D32Sfloat, ImageAspect::Depth);
    let window = depth
        .texel_window(ImageAspect::Depth, [4, 4, 1], 2, 1)
        .unwrap();
    assert_eq!(window.element_bytes, 4);
    assert_eq!(window.layer_offset(16), Some(24));
    assert!(!window.is_plane());
    assert!(!window.is_block());
}

#[test]
fn texel_window_rejects_coordinates_outside_pixel_or_element_extent() {
    let rgba = layout_of(PixelFormat::R8G8B8A8Unorm, ImageAspect::Color);
    assert!(
        rgba.texel_window(ImageAspect::Color, [8, 8, 1], 8, 0)
            .is_none()
    );
    assert!(
        rgba.texel_window(ImageAspect::Color, [8, 8, 1], 0, 8)
            .is_none()
    );
    assert!(
        rgba.texel_window(ImageAspect::Color, [8, 8, 1], 7, 7)
            .is_some()
    );

    let bc1 = layout_of(PixelFormat::BC1RgbUnormBlock, ImageAspect::Color);
    assert!(
        bc1.texel_window(ImageAspect::Color, [8, 8, 1], 8, 0)
            .is_none()
    );
    assert!(
        bc1.texel_window(ImageAspect::Color, [8, 8, 1], 0, 8)
            .is_none()
    );
    assert!(
        bc1.texel_window(ImageAspect::Color, [8, 6, 1], 7, 5)
            .is_some()
    );

    let chroma = layout_of(PixelFormat::G8B8R82Plane420Unorm, ImageAspect::Plane1);
    assert!(
        chroma
            .texel_window(ImageAspect::Plane1, [8, 8, 1], 8, 0)
            .is_none()
    );
    assert!(
        chroma
            .texel_window(ImageAspect::Plane1, [8, 8, 1], 0, 8)
            .is_none()
    );
    assert!(
        chroma
            .texel_window(ImageAspect::Plane1, [8, 8, 1], 7, 7)
            .is_some()
    );
}

#[test]
fn window_layer_offset_and_covers_follow_request_point_with_overflow_checks() {
    let rgba = layout_of(PixelFormat::R8G8B8A8Unorm, ImageAspect::Color);
    let window = rgba
        .texel_window(ImageAspect::Color, [8, 8, 1], 3, 5)
        .unwrap();
    assert!(window.covers([0, 0, 0], [8, 8, 1]));
    assert!(window.covers([3, 5, 0], [1, 1, 1]));
    assert!(!window.covers([4, 0, 0], [8, 8, 1]));
    assert!(!window.covers([0, 6, 0], [8, 8, 1]));
    assert!(!window.covers([-2, 3, 0], [4, 8, 1]));
    assert!(window.covers([-2, 3, 0], [6, 8, 1]));
    assert!(!window.covers([0, 0, 0], [0, 8, 1]));
    assert!(!window.covers([0, 0, 0], [8, 0, 1]));
    assert!(!window.covers([0, 0, 0], [3, 5, 1]));

    let chroma = layout_of(PixelFormat::G8B8R82Plane420Unorm, ImageAspect::Plane1);
    let window = chroma
        .texel_window(ImageAspect::Plane1, [8, 8, 1], 5, 6)
        .unwrap();
    assert!(window.covers([0, 0, 0], [4, 4, 1]));
    assert!(!window.covers([0, 0, 0], [2, 4, 1]));
    assert!(!window.covers([3, 0, 0], [4, 4, 1]));

    let huge = rgba
        .texel_window(
            ImageAspect::Color,
            [u32::MAX, u32::MAX, 1],
            u32::MAX - 1,
            u32::MAX - 1,
        )
        .unwrap();
    assert_eq!(huge.layer_offset(u32::MAX), None);
}
