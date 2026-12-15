use lampas_image::{
    AspectLayout, BlockSize, Error, ImageAspect, PixelFormat, PlaneLayout, SubresourceGeometry,
    mip_extent, mip_extent_dimension,
};

#[test]
fn ycbcr_image_mipmaps_align_largest_plane_levels_to_subsampling() {
    let format = PixelFormat::G8B8R82Plane420Unorm;
    let expected = [
        [1920, 1080, 1],
        [960, 540, 1],
        [480, 270, 1],
        [240, 134, 1],
        [120, 66, 1],
        [60, 32, 1],
        [30, 16, 1],
        [14, 8, 1],
        [6, 4, 1],
        [2, 2, 1],
        [2, 2, 1],
    ];
    for (mip, extent) in expected.into_iter().enumerate() {
        assert_eq!(format.level_extent([1920, 1080, 1], mip as u32), extent);
    }
    let luma = format.aspect_layout(ImageAspect::Plane0).unwrap();
    assert_eq!(luma.geometry([1920, 1080, 1], 3).copy_extent, [240, 134, 1]);
    let chroma = format.aspect_layout(ImageAspect::Plane1).unwrap();
    let geometry = chroma.geometry([1920, 1080, 1], 3);
    assert_eq!(geometry.copy_extent, [120, 67, 1]);
    assert_eq!(geometry.row_bytes, 240);
    assert_eq!(geometry.bytes(), 240 * 67);

    let planar_422 = PixelFormat::G8B8R82Plane422Unorm;
    assert_eq!(planar_422.level_extent([13, 7, 1], 1), [6, 3, 1]);
    assert_eq!(planar_422.level_extent([13, 7, 1], 2), [2, 1, 1]);
    let single = PixelFormat::G8B8G8R8422Unorm;
    assert_eq!(single.ycbcr_level_divisor(), Some([2, 1]));
    assert_eq!(single.level_extent([13, 7, 1], 1), [6, 3, 1]);
    assert_eq!(single.level_extent([13, 7, 1], 2), [2, 1, 1]);
    let single_color = single.aspect_layout(ImageAspect::Color).unwrap();
    let geometry = single_color.geometry([13, 7, 1], 1);
    assert_eq!(geometry.copy_extent, [6, 3, 1]);
    assert_eq!(geometry.row_bytes, 12);
    assert_eq!(geometry.bytes(), 36);
    assert_eq!(PixelFormat::R8G8B8A8Unorm.ycbcr_level_divisor(), None);
    assert_eq!(
        PixelFormat::G8B8R83Plane444Unorm.level_extent([13, 7, 1], 1),
        [6, 3, 1]
    );
}

#[test]
fn mip_extent_dimension_and_extent_floor_to_one_across_levels() {
    let cases = [
        (8_u32, 0_u32, 8_u32),
        (8, 1, 4),
        (8, 2, 2),
        (8, 3, 1),
        (8, 4, 1),
        (5, 1, 2),
        (5, 2, 1),
        (1, 9, 1),
        (0, 0, 1),
        (1024, 32, 1),
        (1024, 100, 1),
    ];
    for (value, mip, expected) in cases {
        assert_eq!(mip_extent_dimension(value, mip), expected);
    }

    let mut extent = [13_u32, 7, 3];
    for mip in 0..8_u32 {
        assert_eq!(mip_extent([13, 7, 3], mip), extent);
        extent = [
            (extent[0] / 2).max(1),
            (extent[1] / 2).max(1),
            (extent[2] / 2).max(1),
        ];
    }
    assert_eq!(mip_extent([640, 480, 6], 0), [640, 480, 6]);
    assert_eq!(mip_extent([640, 480, 6], 1), [320, 240, 3]);
    assert_eq!(mip_extent([640, 480, 6], 2), [160, 120, 1]);
}

#[test]
fn aspect_layout_classifies_elements_grids_depths_and_planar_planes() {
    let rgba = AspectLayout::of(PixelFormat::R8G8B8A8Unorm, ImageAspect::Color).unwrap();
    assert_eq!(rgba.element_bytes, 4);
    assert_eq!((rgba.subsample_width, rgba.subsample_height), (1, 1));
    assert_eq!(rgba.element_depth, 1);
    assert_eq!(rgba.grid_minimum, 0);
    assert_eq!(rgba.plane(), None);
    assert_eq!(
        PixelFormat::R8G8B8A8Unorm.aspect_layout(ImageAspect::Color),
        Some(rgba)
    );

    let bc1 = AspectLayout::of(PixelFormat::BC1RgbUnormBlock, ImageAspect::Color).unwrap();
    assert_eq!(bc1.element_bytes, 8);
    assert_eq!((bc1.subsample_width, bc1.subsample_height), (4, 4));
    assert_eq!(bc1.element_depth, 1);
    assert_eq!(bc1.grid_minimum, 0);
    assert_eq!(bc1.extent([5, 5, 1]), [2, 2, 1]);
    assert_eq!(bc1.extent([4, 4, 1]), [1, 1, 1]);
    assert_eq!(bc1.extent([1, 1, 1]), [1, 1, 1]);

    let surface =
        AspectLayout::of(PixelFormat::PVRTC12BppUnormBlockImg, ImageAspect::Color).unwrap();
    assert_eq!(surface.element_bytes, 8);
    assert_eq!((surface.subsample_width, surface.subsample_height), (8, 4));
    assert_eq!(surface.grid_minimum, 2);
    assert_eq!(surface.extent([4, 4, 1]), [2, 2, 1]);
    assert_eq!(surface.extent([64, 64, 1]), [8, 16, 1]);

    let volume = AspectLayout::of(PixelFormat::ASTC4X4X4UnormBlockExt, ImageAspect::Color).unwrap();
    assert_eq!(volume.element_bytes, 16);
    assert_eq!(volume.element_depth, 4);
    assert_eq!(volume.extent([8, 8, 8]), [2, 2, 2]);

    let depth = AspectLayout::of(PixelFormat::D32SfloatS8Uint, ImageAspect::Depth).unwrap();
    assert_eq!(depth.element_bytes, 4);
    let stencil = AspectLayout::of(PixelFormat::D32SfloatS8Uint, ImageAspect::Stencil).unwrap();
    assert_eq!(stencil.element_bytes, 1);
    assert_eq!(
        AspectLayout::of(PixelFormat::D32SfloatS8Uint, ImageAspect::Color),
        None
    );
    assert_eq!(
        AspectLayout::of(PixelFormat::R8Unorm, ImageAspect::Depth),
        None
    );
    assert_eq!(
        AspectLayout::of(PixelFormat::S8Uint, ImageAspect::Depth),
        None
    );
    assert_eq!(
        AspectLayout::of(PixelFormat::D16Unorm, ImageAspect::Stencil),
        None
    );

    let luma = AspectLayout::of(PixelFormat::G8B8R82Plane420Unorm, ImageAspect::Plane0).unwrap();
    assert_eq!((luma.subsample_width, luma.subsample_height), (1, 1));
    assert_eq!(luma.element_bytes, 1);
    assert_eq!(luma.element_depth, 1);
    let luma_plane = luma.plane().unwrap();
    assert_eq!(luma_plane.channels, 1);
    assert_eq!(luma_plane.subsample_width, 1);
    assert_eq!(luma.extent([5, 7, 3]), [5, 7, 3]);

    let chroma = AspectLayout::of(PixelFormat::G8B8R82Plane420Unorm, ImageAspect::Plane1).unwrap();
    assert_eq!(chroma.element_bytes, 2);
    assert_eq!((chroma.subsample_width, chroma.subsample_height), (2, 2));
    let chroma_plane = chroma.plane().unwrap();
    assert_eq!(chroma_plane.channels, 2);
    assert_eq!(chroma_plane.subsample_width, 2);
    assert_eq!(chroma_plane.element_bytes, 2);
    assert_eq!(chroma.extent([5, 7, 3]), [3, 4, 3]);
    assert_eq!(
        AspectLayout::of(PixelFormat::G8B8R82Plane420Unorm, ImageAspect::Plane2),
        None
    );
    assert_eq!(
        AspectLayout::of(PixelFormat::G8B8R82Plane420Unorm, ImageAspect::Color),
        None
    );
}

#[test]
fn layout_extent_geometry_and_size_sum_mips_layers_planes_and_blocks() {
    let rgba = AspectLayout::of(PixelFormat::R8G8B8A8Unorm, ImageAspect::Color).unwrap();
    assert_eq!(rgba.extent([5, 3, 2]), [5, 3, 2]);
    assert_eq!(rgba.row_bytes([3, 2, 1]), 12);
    assert_eq!(rgba.element_rows([3, 2, 1]), 2);
    let geometry = rgba.geometry([4, 2, 3], 0);
    assert_eq!(geometry.copy_extent, [4, 2, 3]);
    assert_eq!(geometry.row_bytes, 16);
    assert_eq!(geometry.rows, 2);
    assert_eq!(geometry.slices, 3);
    assert_eq!(geometry.bytes(), 96);
    let mip_geometry = rgba.geometry([8, 8, 1], 2);
    assert_eq!(mip_geometry.copy_extent, [2, 2, 1]);
    assert_eq!(mip_geometry.row_bytes, 8);
    assert_eq!(mip_geometry.rows, 2);
    assert_eq!(mip_geometry.bytes(), 16);
    assert_eq!(rgba.size_of_extent([4, 4, 1], 3, 2), 168);
    assert_eq!(rgba.size_of_extent([4, 4, 1], 1, 1), 64);
    assert_eq!(rgba.size_of_extent([4, 4, 1], 0, 5), 0);

    let bc1 = AspectLayout::of(PixelFormat::BC1RgbUnormBlock, ImageAspect::Color).unwrap();
    assert_eq!(bc1.row_bytes([8, 4, 1]), 16);
    assert_eq!(bc1.element_rows([8, 4, 1]), 1);
    assert_eq!(bc1.row_bytes([5, 4, 1]), 16);
    let compressed = bc1.geometry([8, 8, 1], 0);
    assert_eq!(compressed.copy_extent, [8, 8, 1]);
    assert_eq!(compressed.row_bytes, 16);
    assert_eq!(compressed.rows, 2);
    assert_eq!(compressed.slices, 1);
    assert_eq!(compressed.bytes(), 32);
    assert_eq!(bc1.size_of_extent([8, 8, 1], 2, 1), 40);

    let chroma = AspectLayout::of(PixelFormat::G8B8R82Plane420Unorm, ImageAspect::Plane1).unwrap();
    let plane_geometry = chroma.geometry([4, 4, 1], 0);
    assert_eq!(plane_geometry.copy_extent, [2, 2, 1]);
    assert_eq!(plane_geometry.row_bytes, 4);
    assert_eq!(plane_geometry.rows, 2);
    assert_eq!(plane_geometry.bytes(), 8);

    assert_eq!(
        PixelFormat::R8Unorm.block(),
        BlockSize {
            width: 1,
            height: 1,
            depth: 1,
            bytes: 1
        }
    );
    assert_eq!(PixelFormat::R8G8B8A8Unorm.block().bytes, 4);
    assert_eq!(PixelFormat::D16Unorm.block().bytes, 2);
    assert_eq!(
        PixelFormat::BC1RgbUnormBlock.block(),
        BlockSize {
            width: 4,
            height: 4,
            depth: 1,
            bytes: 8
        }
    );
    assert_eq!(PixelFormat::BC3UnormBlock.block().bytes, 16);
    assert_eq!(PixelFormat::ASTC5X4UnormBlock.block().width, 5);
    assert_eq!(PixelFormat::ASTC5X4UnormBlock.block().height, 4);
    assert_eq!(
        PixelFormat::ASTC4X4X4UnormBlockExt.block(),
        BlockSize {
            width: 4,
            height: 4,
            depth: 4,
            bytes: 16
        }
    );
    assert_eq!(PixelFormat::PVRTC12BppUnormBlockImg.block().width, 8);
    assert_eq!(PixelFormat::PVRTC12BppUnormBlockImg.block().height, 4);
    assert_eq!(PixelFormat::G16B16R162Plane420Unorm.block().bytes, 2);

    let geometry = SubresourceGeometry {
        copy_extent: [4, 2, 3],
        row_bytes: 16,
        rows: 2,
        slices: 3,
    };
    assert_eq!(geometry.bytes(), 96);
    let empty = SubresourceGeometry {
        row_bytes: 0,
        ..geometry
    };
    assert_eq!(empty.bytes(), 0);
}

#[test]
fn surface_bytes_and_validate_surface_enforce_extent_pitch_and_length() {
    let r8 = AspectLayout::of(PixelFormat::R8Unorm, ImageAspect::Color).unwrap();
    assert_eq!(r8.surface_bytes([4, 2, 3], 6), 34);
    assert_eq!(r8.surface_bytes([4, 2, 1], 6), 10);
    assert_eq!(r8.surface_bytes([4, 2, 1], 4), 8);
    assert_eq!(r8.surface_bytes([4, 1, 1], 9), 4);

    let rgba = AspectLayout::of(PixelFormat::R8G8B8A8Unorm, ImageAspect::Color).unwrap();
    let data = vec![0_u8; 16];
    rgba.validate_surface(PixelFormat::R8G8B8A8Unorm, [2, 2, 1], 8, &data)
        .unwrap();
    assert!(matches!(
        rgba.validate_surface(PixelFormat::R8G8B8A8Unorm, [0, 2, 1], 8, &data),
        Err(Error::EmptyExtent(0, 2))
    ));
    assert!(matches!(
        rgba.validate_surface(PixelFormat::R8G8B8A8Unorm, [2, 2, 1], 7, &data),
        Err(Error::RowPitch {
            pitch: 7,
            minimum: 8,
            ..
        })
    ));
    assert!(matches!(
        rgba.validate_surface(PixelFormat::R8G8B8A8Unorm, [2, 2, 1], 8, &data[..15]),
        Err(Error::Truncated {
            needed: 16,
            available: 15,
            ..
        })
    ));
}

#[test]
fn plane_layout_extent_and_channel_extract_shifted_fields_and_zero_out_of_bounds() {
    let plane = PlaneLayout {
        element_bytes: 2,
        channel_bytes: 2,
        channels: 2,
        subsample_width: 2,
        subsample_height: 2,
        channel_bits: 8,
        channel_shift: 0,
    };
    assert_eq!(plane.extent([5, 7, 3]), [3, 4, 3]);
    let full = PlaneLayout {
        subsample_width: 1,
        subsample_height: 1,
        ..plane
    };
    assert_eq!(full.extent([5, 7, 3]), [5, 7, 3]);

    let shifted = PlaneLayout {
        channel_bytes: 2,
        channels: 1,
        channel_bits: 8,
        channel_shift: 8,
        subsample_width: 1,
        subsample_height: 1,
        ..plane
    };
    assert_eq!(shifted.channel(&[0x00, 0xFF], 0), 1.0);
    let single = PlaneLayout {
        element_bytes: 1,
        channel_bytes: 1,
        channel_bits: 8,
        channel_shift: 0,
        subsample_width: 1,
        subsample_height: 1,
        ..plane
    };
    assert_eq!(single.channel(&[128_u8], 0), 128.0 / 255.0);
    let packed10 = PlaneLayout {
        element_bytes: 2,
        channel_bytes: 2,
        channels: 1,
        subsample_width: 1,
        subsample_height: 1,
        channel_bits: 10,
        channel_shift: 6,
    };
    assert_eq!(packed10.channel(&(0x3FF_u16 << 6).to_le_bytes(), 0), 1.0);
    assert!((packed10.channel(&(0x200_u16 << 6).to_le_bytes(), 0) - 512.0 / 1023.0).abs() < 1e-6);
    assert_eq!(
        packed10.channel(
            &[
                0,
                0,
                (0x3FF_u16 << 6).to_le_bytes()[0],
                (0x3FF_u16 << 6).to_le_bytes()[1]
            ],
            2
        ),
        1.0
    );
    assert_eq!(shifted.channel(&[9_u8], 0), 0.0);
    assert_eq!(shifted.channel(&[], 0), 0.0);
}
