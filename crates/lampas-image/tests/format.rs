use lampas_image::{
    BlockCodec, Channel, GridCodec, ImageAspect, NumericClass, NumericKind, PixelFormat, Role,
    SurfaceCodec, VolumeCodec,
};

#[test]
fn pixel_format_vulkan_codes_round_trip_names_and_reject_unassigned() {
    let cases = [
        (1_u32, PixelFormat::R4G4UnormPack8, "R4G4_UNORM_PACK8"),
        (9, PixelFormat::R8Unorm, "R8_UNORM"),
        (37, PixelFormat::R8G8B8A8Unorm, "R8G8B8A8_UNORM"),
        (43, PixelFormat::R8G8B8A8Srgb, "R8G8B8A8_SRGB"),
        (44, PixelFormat::B8G8R8A8Unorm, "B8G8R8A8_UNORM"),
        (70, PixelFormat::R16Unorm, "R16_UNORM"),
        (76, PixelFormat::R16Sfloat, "R16_SFLOAT"),
        (98, PixelFormat::R32Uint, "R32_UINT"),
        (100, PixelFormat::R32Sfloat, "R32_SFLOAT"),
        (109, PixelFormat::R32G32B32A32Sfloat, "R32G32B32A32_SFLOAT"),
        (
            122,
            PixelFormat::B10G11R11UfloatPack32,
            "B10G11R11_UFLOAT_PACK32",
        ),
        (124, PixelFormat::D16Unorm, "D16_UNORM"),
        (126, PixelFormat::D32Sfloat, "D32_SFLOAT"),
        (127, PixelFormat::S8Uint, "S8_UINT"),
        (128, PixelFormat::D16UnormS8Uint, "D16_UNORM_S8_UINT"),
        (129, PixelFormat::D24UnormS8Uint, "D24_UNORM_S8_UINT"),
        (130, PixelFormat::D32SfloatS8Uint, "D32_SFLOAT_S8_UINT"),
        (131, PixelFormat::BC1RgbUnormBlock, "BC1_RGB_UNORM_BLOCK"),
        (133, PixelFormat::BC1RgbaUnormBlock, "BC1_RGBA_UNORM_BLOCK"),
        (145, PixelFormat::BC7UnormBlock, "BC7_UNORM_BLOCK"),
        (157, PixelFormat::ASTC4X4UnormBlock, "ASTC_4x4_UNORM_BLOCK"),
        (171, PixelFormat::ASTC8X8UnormBlock, "ASTC_8x8_UNORM_BLOCK"),
        (
            1000054000,
            PixelFormat::PVRTC12BppUnormBlockImg,
            "PVRTC1_2BPP_UNORM_BLOCK_IMG",
        ),
        (
            1000156002,
            PixelFormat::G8B8R83Plane420Unorm,
            "G8_B8_R8_3PLANE_420_UNORM",
        ),
        (
            1000156009,
            PixelFormat::R10X6G10X6B10X6A10X6Unorm4Pack16,
            "R10X6G10X6B10X6A10X6_UNORM_4PACK16",
        ),
        (
            1000288000,
            PixelFormat::ASTC4X4X4UnormBlockExt,
            "ASTC_4x4x4_UNORM_BLOCK_EXT",
        ),
        (
            1000464000,
            PixelFormat::R16G16Sfixed5Nv,
            "R16G16_SFIXED5_NV",
        ),
        (
            1000470000,
            PixelFormat::A1B5G5R5UnormPack16Khr,
            "A1B5G5R5_UNORM_PACK16_KHR",
        ),
        (1000470001, PixelFormat::A8UnormKhr, "A8_UNORM_KHR"),
    ];
    for (code, format, bare) in cases {
        assert_eq!(PixelFormat::from_vulkan_code(code), Some(format));
        assert_eq!(PixelFormat::from_vulkan_raw(code), Some(format));
        assert_eq!(format.vulkan_code(), code);
        assert_eq!(format.bare_name(), bare);
        assert_eq!(format.name(), format!("VK_FORMAT_{bare}"));
        assert_eq!(format.to_string(), format!("VK_FORMAT_{bare}"));
        assert_eq!(format!("{format:?}"), bare);
        assert_eq!(
            PixelFormat::from_vulkan_code(format.vulkan_code()),
            Some(format)
        );
    }
    for code in [0_u32, 185, 999, 1000288030, u32::MAX] {
        assert_eq!(PixelFormat::from_vulkan_code(code), None);
        assert_eq!(PixelFormat::from_vulkan_raw(code), None);
    }
}

#[test]
fn pixel_format_flags_and_block_codecs_classify_formats() {
    let flags = [
        (
            PixelFormat::R8G8B8A8Unorm,
            false,
            false,
            false,
            false,
            None,
            Some(NumericClass::Float),
        ),
        (
            PixelFormat::R8G8B8A8Srgb,
            false,
            true,
            false,
            false,
            None,
            Some(NumericClass::Float),
        ),
        (
            PixelFormat::R8Uint,
            false,
            false,
            false,
            false,
            None,
            Some(NumericClass::Uint),
        ),
        (
            PixelFormat::R8Sint,
            false,
            false,
            false,
            false,
            None,
            Some(NumericClass::Sint),
        ),
        (PixelFormat::D16Unorm, false, false, true, false, None, None),
        (PixelFormat::S8Uint, false, false, false, false, None, None),
        (
            PixelFormat::D24UnormS8Uint,
            false,
            false,
            true,
            true,
            None,
            None,
        ),
        (
            PixelFormat::BC1RgbUnormBlock,
            true,
            false,
            false,
            false,
            None,
            Some(NumericClass::Float),
        ),
        (
            PixelFormat::BC7SrgbBlock,
            true,
            true,
            false,
            false,
            None,
            Some(NumericClass::Float),
        ),
        (
            PixelFormat::PVRTC12BppUnormBlockImg,
            true,
            false,
            false,
            false,
            None,
            Some(NumericClass::Float),
        ),
        (
            PixelFormat::G8B8R82Plane420Unorm,
            false,
            false,
            false,
            false,
            Some(2),
            None,
        ),
        (
            PixelFormat::G8B8R83Plane420Unorm,
            false,
            false,
            false,
            false,
            Some(3),
            None,
        ),
        (
            PixelFormat::E5B9G9R9UfloatPack32,
            false,
            false,
            false,
            false,
            None,
            Some(NumericClass::Float),
        ),
        (
            PixelFormat::R16G16Sfixed5Nv,
            false,
            false,
            false,
            false,
            None,
            Some(NumericClass::Float),
        ),
    ];
    for (format, compressed, srgb, depth, combines, planes, class) in flags {
        assert_eq!(format.is_compressed(), compressed, "{format}");
        assert_eq!(format.is_srgb(), srgb, "{format}");
        assert_eq!(format.is_depth(), depth, "{format}");
        assert_eq!(format.combines_depth_stencil(), combines, "{format}");
        assert_eq!(format.plane_count(), planes, "{format}");
        assert_eq!(format.is_multiplanar(), planes.is_some(), "{format}");
        assert_eq!(format.numeric_class(), class, "{format}");
    }

    let codecs = [
        (
            PixelFormat::BC1RgbUnormBlock,
            Some(BlockCodec::Grid(GridCodec::Bc1Rgb)),
        ),
        (
            PixelFormat::BC1RgbaUnormBlock,
            Some(BlockCodec::Grid(GridCodec::Bc1)),
        ),
        (
            PixelFormat::BC4SnormBlock,
            Some(BlockCodec::Grid(GridCodec::Bc4Snorm)),
        ),
        (
            PixelFormat::BC5UnormBlock,
            Some(BlockCodec::Grid(GridCodec::Bc5)),
        ),
        (
            PixelFormat::BC6HSfloatBlock,
            Some(BlockCodec::Grid(GridCodec::Bc6hSfloat)),
        ),
        (
            PixelFormat::ASTC4X4UnormBlock,
            Some(BlockCodec::Grid(GridCodec::Astc)),
        ),
        (
            PixelFormat::ASTC4X4SfloatBlock,
            Some(BlockCodec::Grid(GridCodec::AstcSfloat)),
        ),
        (
            PixelFormat::ETC2R8G8B8UnormBlock,
            Some(BlockCodec::Grid(GridCodec::Etc2Rgb)),
        ),
        (
            PixelFormat::EACR11UnormBlock,
            Some(BlockCodec::Grid(GridCodec::EacR11)),
        ),
        (
            PixelFormat::ASTC4X4X4UnormBlockExt,
            Some(BlockCodec::Volume(VolumeCodec::Astc)),
        ),
        (
            PixelFormat::ASTC4X4X4SfloatBlockExt,
            Some(BlockCodec::Volume(VolumeCodec::AstcSfloat)),
        ),
        (
            PixelFormat::PVRTC12BppUnormBlockImg,
            Some(BlockCodec::Surface(SurfaceCodec::Pvrtc12Bpp)),
        ),
        (
            PixelFormat::PVRTC14BppSrgbBlockImg,
            Some(BlockCodec::Surface(SurfaceCodec::Pvrtc14Bpp)),
        ),
        (PixelFormat::PVRTC22BppUnormBlockImg, None),
        (PixelFormat::R8Unorm, None),
    ];
    for (format, codec) in codecs {
        assert_eq!(format.codec(), codec, "{format}");
    }

    let kinds = [
        (NumericKind::Unorm, NumericClass::Float),
        (NumericKind::Snorm, NumericClass::Float),
        (NumericKind::Uscaled, NumericClass::Float),
        (NumericKind::Sscaled, NumericClass::Float),
        (NumericKind::Uint, NumericClass::Uint),
        (NumericKind::Sint, NumericClass::Sint),
        (NumericKind::Float, NumericClass::Float),
        (NumericKind::Ufloat, NumericClass::Float),
        (NumericKind::Sfixed5, NumericClass::Float),
    ];
    for (kind, class) in kinds {
        assert_eq!(kind.class(), class);
    }
}

#[test]
fn pixel_format_aspect_sizes_channels_and_planar_layouts() {
    let aspect_sizes = [
        (PixelFormat::R8G8B8A8Unorm, ImageAspect::Color, Some(4)),
        (PixelFormat::R8G8B8A8Unorm, ImageAspect::Depth, None),
        (PixelFormat::D32Sfloat, ImageAspect::Depth, Some(4)),
        (PixelFormat::D32Sfloat, ImageAspect::Stencil, None),
        (PixelFormat::D32SfloatS8Uint, ImageAspect::Depth, Some(4)),
        (PixelFormat::D32SfloatS8Uint, ImageAspect::Stencil, Some(1)),
        (PixelFormat::BC1RgbUnormBlock, ImageAspect::Color, Some(8)),
        (
            PixelFormat::ASTC4X4X4UnormBlockExt,
            ImageAspect::Color,
            Some(16),
        ),
        (
            PixelFormat::G8B8R83Plane420Unorm,
            ImageAspect::Plane0,
            Some(1),
        ),
        (
            PixelFormat::G8B8R83Plane420Unorm,
            ImageAspect::Plane2,
            Some(1),
        ),
        (
            PixelFormat::G8B8R82Plane420Unorm,
            ImageAspect::Plane1,
            Some(2),
        ),
        (PixelFormat::G8B8R82Plane420Unorm, ImageAspect::Plane2, None),
    ];
    for (format, aspect, expected) in aspect_sizes {
        assert_eq!(format.aspect_bytes(aspect), expected, "{format} {aspect:?}");
    }

    let rgba = PixelFormat::R8G8B8A8Unorm
        .aspect_channels(ImageAspect::Color)
        .unwrap();
    assert_eq!(rgba.len(), 4);
    assert_eq!(
        rgba.iter().map(|channel| channel.role).collect::<Vec<_>>(),
        vec![Role::Red, Role::Green, Role::Blue, Role::Alpha]
    );
    assert!(
        PixelFormat::R8G8B8A8Unorm
            .aspect_channels(ImageAspect::Depth)
            .is_none()
    );
    let depth = PixelFormat::D32SfloatS8Uint
        .aspect_channels(ImageAspect::Depth)
        .unwrap();
    assert_eq!(depth.len(), 1);
    assert_eq!(depth[0].role, Role::Depth);
    let stencil = PixelFormat::D32SfloatS8Uint
        .aspect_channels(ImageAspect::Stencil)
        .unwrap();
    assert_eq!(stencil.len(), 1);
    assert_eq!(stencil[0].role, Role::Stencil);
    assert!(
        PixelFormat::BC1RgbUnormBlock
            .aspect_channels(ImageAspect::Color)
            .is_none()
    );
    assert!(
        PixelFormat::G8B8R82Plane420Unorm
            .aspect_channels(ImageAspect::Plane1)
            .is_none()
    );

    let luma = PixelFormat::G8B8R83Plane420Unorm
        .plane_layout(ImageAspect::Plane0)
        .unwrap();
    assert_eq!(luma.element_bytes, 1);
    assert_eq!(luma.channels, 1);
    assert_eq!((luma.subsample_width, luma.subsample_height), (1, 1));
    let blue = PixelFormat::G8B8R83Plane420Unorm
        .plane_layout(ImageAspect::Plane1)
        .unwrap();
    assert_eq!(blue.element_bytes, 1);
    assert_eq!(blue.channels, 1);
    assert_eq!((blue.subsample_width, blue.subsample_height), (2, 2));
    let interleaved = PixelFormat::G8B8R82Plane420Unorm
        .plane_layout(ImageAspect::Plane1)
        .unwrap();
    assert_eq!(interleaved.element_bytes, 2);
    assert_eq!(interleaved.channels, 2);
    assert_eq!(
        PixelFormat::G8B8R82Plane420Unorm.plane_layout(ImageAspect::Plane2),
        None
    );
    let packed10 = PixelFormat::G10X6B10X6R10X62Plane420Unorm3Pack16
        .plane_layout(ImageAspect::Plane1)
        .unwrap();
    assert_eq!(packed10.element_bytes, 4);
    assert_eq!(packed10.channel_bytes, 2);
    assert_eq!(packed10.channels, 2);
    assert_eq!(packed10.channel_bits, 10);
    assert_eq!(packed10.channel_shift, 6);
}

fn channel(kind: NumericKind, bits: u8, offset: u16) -> Channel {
    Channel {
        role: Role::Red,
        kind,
        bits,
        offset,
    }
}

#[test]
fn channel_value_decodes_field_kinds_and_bit_offsets() {
    let unorm = channel(NumericKind::Unorm, 8, 0);
    assert_eq!(unorm.value(&[0]), 0.0);
    assert_eq!(unorm.value(&[128]), 128.0 / 255.0);
    assert_eq!(unorm.value(&[255]), 1.0);
    let high_nibble = channel(NumericKind::Unorm, 4, 4);
    assert_eq!(high_nibble.value(&[0xAB]), 10.0 / 15.0);
    let low_nibble = channel(NumericKind::Unorm, 4, 0);
    assert_eq!(low_nibble.value(&[0xAB]), 11.0 / 15.0);
    let green = channel(NumericKind::Unorm, 8, 8);
    assert_eq!(green.value(&[10, 200]), 200.0 / 255.0);

    let snorm = channel(NumericKind::Snorm, 8, 0);
    assert_eq!(snorm.value(&[0]), 0.0);
    assert_eq!(snorm.value(&[0x7F]), 1.0);
    assert_eq!(snorm.value(&[0x80]), -1.0);
    assert_eq!(snorm.value(&[0x81]), -1.0);
    assert_eq!(snorm.value(&[0x01]), 1.0 / 127.0);

    assert_eq!(channel(NumericKind::Uint, 8, 0).value(&[200]), 200.0);
    assert_eq!(channel(NumericKind::Uscaled, 8, 0).value(&[200]), 200.0);
    assert_eq!(channel(NumericKind::Sint, 8, 0).value(&[0xFF]), -1.0);
    assert_eq!(channel(NumericKind::Sscaled, 8, 0).value(&[0x80]), -128.0);

    let half = channel(NumericKind::Float, 16, 0);
    assert_eq!(half.value(&[0x00, 0x3C]), 1.0);
    assert_eq!(half.value(&[0x00, 0x00]), 0.0);
    assert_eq!(half.value(&[0x00, 0xC0]), -2.0);
    assert_eq!(half.value(&[0x01, 0x00]), f64::from(2.0_f32.powi(-24)));
    assert!(half.value(&[0x00, 0x7C]).is_infinite());
    assert!(half.value(&[0x00, 0x7E]).is_nan());
    let word = channel(NumericKind::Float, 32, 0);
    assert_eq!(word.value(&1.5_f32.to_le_bytes()), 1.5);
    assert_eq!(word.value(&(-0.25_f32).to_le_bytes()), -0.25);
    let double = channel(NumericKind::Float, 64, 0);
    assert_eq!(double.value(&(-2.25_f64).to_le_bytes()), -2.25);

    let ufloat11 = channel(NumericKind::Ufloat, 11, 0);
    assert_eq!(ufloat11.value(&(15_u16 << 6).to_le_bytes()), 1.0);
    assert_eq!(ufloat11.value(&0_u16.to_le_bytes()), 0.0);
    assert!(ufloat11.value(&(0x1F_u16 << 6).to_le_bytes()).is_infinite());
    assert!(
        ufloat11
            .value(&((0x1F_u16 << 6) | 1).to_le_bytes())
            .is_nan()
    );
    let ufloat10 = channel(NumericKind::Ufloat, 10, 0);
    assert_eq!(ufloat10.value(&(15_u16 << 5).to_le_bytes()), 1.0);

    let fixed = channel(NumericKind::Sfixed5, 16, 0);
    assert_eq!(fixed.value(&0_u16.to_le_bytes()), 0.0);
    assert_eq!(fixed.value(&0x0020_u16.to_le_bytes()), 1.0);
    assert_eq!(fixed.value(&0xFFE0_u16.to_le_bytes()), -1.0);
    assert_eq!(fixed.value(&(0x7FFF_u16).to_le_bytes()), 1023.96875);
    assert_eq!(fixed.value(&0x8000_u16.to_le_bytes()), -1024.0);
}

#[test]
fn dxgi_codes_map_typed_and_typeless_formats_and_reject_unknown() {
    let cases = [
        (1_u32, PixelFormat::R32G32B32A32Sfloat, 2_u32),
        (20, PixelFormat::D32SfloatS8Uint, 20),
        (19, PixelFormat::D32SfloatS8Uint, 20),
        (24, PixelFormat::A2B10G10R10UnormPack32, 24),
        (25, PixelFormat::A2B10G10R10UintPack32, 25),
        (26, PixelFormat::B10G11R11UfloatPack32, 26),
        (27, PixelFormat::R8G8B8A8Unorm, 28),
        (28, PixelFormat::R8G8B8A8Unorm, 28),
        (29, PixelFormat::R8G8B8A8Srgb, 29),
        (30, PixelFormat::R8G8B8A8Uint, 30),
        (31, PixelFormat::R8G8B8A8Snorm, 31),
        (32, PixelFormat::R8G8B8A8Sint, 32),
        (40, PixelFormat::D32Sfloat, 40),
        (41, PixelFormat::R32Sfloat, 41),
        (44, PixelFormat::D24UnormS8Uint, 45),
        (45, PixelFormat::D24UnormS8Uint, 45),
        (46, PixelFormat::X8D24UnormPack32, 46),
        (55, PixelFormat::D16Unorm, 55),
        (61, PixelFormat::R8Unorm, 61),
        (65, PixelFormat::A8UnormKhr, 65),
        (67, PixelFormat::E5B9G9R9UfloatPack32, 67),
        (68, PixelFormat::B8G8R8G8422Unorm, 68),
        (69, PixelFormat::G8B8G8R8422Unorm, 69),
        (70, PixelFormat::BC1RgbaUnormBlock, 71),
        (71, PixelFormat::BC1RgbaUnormBlock, 71),
        (72, PixelFormat::BC1RgbaSrgbBlock, 72),
        (80, PixelFormat::BC4UnormBlock, 80),
        (81, PixelFormat::BC4SnormBlock, 81),
        (87, PixelFormat::B8G8R8A8Unorm, 87),
        (90, PixelFormat::B8G8R8A8Unorm, 87),
        (91, PixelFormat::B8G8R8A8Srgb, 91),
        (95, PixelFormat::BC6HUfloatBlock, 95),
        (96, PixelFormat::BC6HSfloatBlock, 96),
        (98, PixelFormat::BC7UnormBlock, 98),
        (99, PixelFormat::BC7SrgbBlock, 99),
        (103, PixelFormat::G8B8R82Plane420Unorm, 103),
        (104, PixelFormat::G10X6B10X6R10X62Plane420Unorm3Pack16, 104),
        (105, PixelFormat::G16B16R162Plane420Unorm, 105),
        (107, PixelFormat::G8B8G8R8422Unorm, 69),
        (108, PixelFormat::G10X6B10X6G10X6R10X6422Unorm4Pack16, 108),
        (109, PixelFormat::G16B16G16R16422Unorm, 109),
        (115, PixelFormat::A4R4G4B4UnormPack16, 115),
        (191, PixelFormat::A4B4G4R4UnormPack16, 191),
    ];
    for (code, format, typed_code) in cases {
        assert_eq!(
            PixelFormat::from_dxgi_code(code),
            Some(format),
            "code {code}"
        );
        assert_eq!(format.dxgi_code(), Some(typed_code), "{format}");
    }
    for format in [
        PixelFormat::R4G4UnormPack8,
        PixelFormat::BC1RgbUnormBlock,
        PixelFormat::D16UnormS8Uint,
        PixelFormat::ASTC4X4UnormBlock,
    ] {
        assert_eq!(format.dxgi_code(), None, "{format}");
    }
    for code in [0_u32, 192, 9999, u32::MAX] {
        assert_eq!(PixelFormat::from_dxgi_code(code), None);
    }
}
