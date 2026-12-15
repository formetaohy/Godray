use lampas_image::{ImageAspect, PixelFormat};
use lampas_multisample::SamplePacking;

#[test]
fn packing_of_maps_color_depth_stencil_and_rejects_unpackable_aspects() {
    let color_cases = [
        (PixelFormat::R8Unorm, 1_u32),
        (PixelFormat::R8G8Unorm, 2),
        (PixelFormat::R16Unorm, 2),
        (PixelFormat::R8G8B8Unorm, 3),
        (PixelFormat::R8G8B8A8Unorm, 4),
        (PixelFormat::R32Uint, 4),
        (PixelFormat::E5B9G9R9UfloatPack32, 4),
        (PixelFormat::R16G16B16Unorm, 6),
        (PixelFormat::R16G16B16A16Unorm, 8),
        (PixelFormat::R32G32Uint, 8),
        (PixelFormat::R32G32B32Uint, 12),
        (PixelFormat::R32G32B32A32Uint, 16),
        (PixelFormat::R64G64B64Uint, 24),
        (PixelFormat::R64G64B64A64Uint, 32),
    ];
    for (format, texel_bytes) in color_cases {
        assert_eq!(
            SamplePacking::of(format, ImageAspect::Color),
            Some(SamplePacking::Color { texel_bytes }),
            "{format}"
        );
    }

    let depth_cases = [
        (PixelFormat::D16Unorm, SamplePacking::Depth16),
        (PixelFormat::D16UnormS8Uint, SamplePacking::Depth16),
        (PixelFormat::X8D24UnormPack32, SamplePacking::Depth24),
        (PixelFormat::D24UnormS8Uint, SamplePacking::Depth24),
        (PixelFormat::D32Sfloat, SamplePacking::Depth32Float),
        (PixelFormat::D32SfloatS8Uint, SamplePacking::Depth32Float),
    ];
    for (format, expected) in depth_cases {
        assert_eq!(
            SamplePacking::of(format, ImageAspect::Depth),
            Some(expected)
        );
    }

    for format in [
        PixelFormat::S8Uint,
        PixelFormat::D16UnormS8Uint,
        PixelFormat::D24UnormS8Uint,
        PixelFormat::D32SfloatS8Uint,
    ] {
        assert_eq!(
            SamplePacking::of(format, ImageAspect::Stencil),
            Some(SamplePacking::Stencil8),
            "{format}"
        );
    }

    for format in [
        PixelFormat::BC1RgbUnormBlock,
        PixelFormat::BC7UnormBlock,
        PixelFormat::ASTC4X4UnormBlock,
        PixelFormat::G8B8R82Plane420Unorm,
    ] {
        assert_eq!(SamplePacking::of(format, ImageAspect::Color), None);
    }
    assert_eq!(
        SamplePacking::of(PixelFormat::G8B8R83Plane420Unorm, ImageAspect::Plane1),
        None
    );
    for (format, aspect) in [
        (PixelFormat::R8Unorm, ImageAspect::Depth),
        (PixelFormat::R8Unorm, ImageAspect::Stencil),
        (PixelFormat::D16Unorm, ImageAspect::Stencil),
        (PixelFormat::D16Unorm, ImageAspect::Color),
        (PixelFormat::S8Uint, ImageAspect::Depth),
        (PixelFormat::S8Uint, ImageAspect::Color),
        (PixelFormat::R8Unorm, ImageAspect::Plane0),
        (PixelFormat::R32G32B32A32Uint, ImageAspect::Plane1),
        (PixelFormat::D32Sfloat, ImageAspect::Plane2),
    ] {
        assert_eq!(
            SamplePacking::of(format, aspect),
            None,
            "{format} {aspect:?}"
        );
    }
}

#[test]
fn packing_texel_bytes_and_invocations_pack_sub_byte_texels() {
    let sizes = [
        (SamplePacking::Color { texel_bytes: 7 }, 7_u32),
        (SamplePacking::Depth16, 2),
        (SamplePacking::Depth24, 4),
        (SamplePacking::Depth32Float, 4),
        (SamplePacking::Stencil8, 1),
    ];
    for (packing, bytes) in sizes {
        assert_eq!(packing.texel_bytes(), bytes);
    }

    let per_invocation = [
        (SamplePacking::Color { texel_bytes: 0 }, 4_u32),
        (SamplePacking::Color { texel_bytes: 1 }, 4),
        (SamplePacking::Color { texel_bytes: 2 }, 2),
        (SamplePacking::Color { texel_bytes: 3 }, 1),
        (SamplePacking::Color { texel_bytes: 4 }, 1),
        (SamplePacking::Color { texel_bytes: 6 }, 1),
        (SamplePacking::Color { texel_bytes: 16 }, 1),
        (SamplePacking::Depth16, 2),
        (SamplePacking::Depth24, 1),
        (SamplePacking::Depth32Float, 1),
        (SamplePacking::Stencil8, 4),
    ];
    for (packing, texels) in per_invocation {
        assert_eq!(packing.texels_per_invocation(), texels);
    }
}

#[test]
fn packing_plane_sizes_round_up_and_saturate_on_overflow() {
    assert_eq!(
        SamplePacking::Color { texel_bytes: 4 }.plane_bytes(3, 5),
        60
    );
    assert_eq!(SamplePacking::Depth16.plane_bytes(7, 3), 42);
    assert_eq!(SamplePacking::Depth24.plane_bytes(0, 9), 0);
    assert_eq!(SamplePacking::Stencil8.plane_bytes(9, 9), 81);
    assert_eq!(
        SamplePacking::Color { texel_bytes: 16 }.plane_bytes(u32::MAX, u32::MAX),
        u64::MAX
    );
    assert_eq!(
        SamplePacking::Depth24.plane_bytes(u32::MAX, 2),
        8 * u64::from(u32::MAX)
    );

    let byte = SamplePacking::Color { texel_bytes: 1 };
    assert_eq!(byte.invocations(4, 4), 4);
    assert_eq!(byte.invocations(5, 1), 2);
    assert_eq!(byte.invocations(0, 7), 0);
    assert_eq!(SamplePacking::Depth16.invocations(5, 3), 8);
    assert_eq!(SamplePacking::Depth24.invocations(5, 3), 15);
    assert_eq!(SamplePacking::Stencil8.invocations(10, 1), 3);
    assert_eq!(SamplePacking::Stencil8.invocations(8, 1), 2);

    assert_eq!(
        SamplePacking::Color { texel_bytes: 4 }.padded_plane_bytes(3, 3),
        36
    );
    assert_eq!(
        SamplePacking::Color { texel_bytes: 1 }.padded_plane_bytes(3, 3),
        12
    );
    assert_eq!(SamplePacking::Depth16.padded_plane_bytes(2, 2), 8);
    assert_eq!(SamplePacking::Stencil8.padded_plane_bytes(3, 1), 4);
    assert_eq!(SamplePacking::Depth32Float.padded_plane_bytes(0, 0), 0);
}
