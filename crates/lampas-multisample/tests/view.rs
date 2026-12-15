use ash::vk;
use ash::vk::Handle;
use lampas_image::{ImageAspect, PixelFormat};
use lampas_multisample::{
    DEPTH_KIND16, DEPTH_KIND24, DEPTH_KIND32F, Restorer, SamplePacking, WORKGROUP_SIZE,
    color_view_format, depth_kind, dispatch_groups, extract_descriptor_writes, sample_view_format,
};

#[test]
fn sample_view_format_maps_color_to_uint_views_and_keeps_native_depth_stencil() {
    let supported = [
        (1_u32, vk::Format::R8_UINT),
        (2, vk::Format::R16_UINT),
        (4, vk::Format::R32_UINT),
        (8, vk::Format::R32G32_UINT),
        (16, vk::Format::R32G32B32A32_UINT),
    ];
    for (texel_bytes, format) in supported {
        assert_eq!(color_view_format(texel_bytes), Some(format.as_raw() as u32));
    }
    for texel_bytes in [0_u32, 3, 5, 6, 7, 9, 12, 24, 32, u32::MAX] {
        assert_eq!(color_view_format(texel_bytes), None, "{texel_bytes}");
    }

    let color_cases = [
        (PixelFormat::R8Unorm, vk::Format::R8_UINT.as_raw() as u32),
        (
            PixelFormat::R16G16Unorm,
            vk::Format::R32_UINT.as_raw() as u32,
        ),
        (
            PixelFormat::R32G32B32A32Sfloat,
            vk::Format::R32G32B32A32_UINT.as_raw() as u32,
        ),
    ];
    for (format, expected) in color_cases {
        assert_eq!(
            sample_view_format(format, ImageAspect::Color, 999),
            Some(expected)
        );
    }
    for format in [
        PixelFormat::R8G8B8Unorm,
        PixelFormat::R32G32B32Uint,
        PixelFormat::R64G64B64A64Uint,
    ] {
        assert_eq!(
            sample_view_format(format, ImageAspect::Color, 999),
            None,
            "{format}"
        );
    }

    let native_cases = [
        (PixelFormat::D16Unorm, ImageAspect::Depth, 124),
        (PixelFormat::D24UnormS8Uint, ImageAspect::Depth, 129),
        (PixelFormat::D32Sfloat, ImageAspect::Depth, 126),
        (PixelFormat::S8Uint, ImageAspect::Stencil, 127),
        (PixelFormat::D32SfloatS8Uint, ImageAspect::Stencil, 130),
    ];
    for (format, aspect, native) in native_cases {
        assert_eq!(
            sample_view_format(format, aspect, native),
            Some(native),
            "{format} {aspect:?}"
        );
    }
    for (format, aspect, native) in [
        (PixelFormat::BC1RgbUnormBlock, ImageAspect::Color, 131),
        (PixelFormat::R8Unorm, ImageAspect::Depth, 9),
        (PixelFormat::G8B8R82Plane420Unorm, ImageAspect::Plane0, 0),
    ] {
        assert_eq!(sample_view_format(format, aspect, native), None);
    }
}

#[test]
fn depth_kind_and_dispatch_groups_follow_shader_contracts() {
    assert_eq!(depth_kind(SamplePacking::Depth16), DEPTH_KIND16);
    assert_eq!(depth_kind(SamplePacking::Depth24), DEPTH_KIND24);
    assert_eq!(depth_kind(SamplePacking::Depth32Float), DEPTH_KIND32F);
    assert!(std::panic::catch_unwind(|| depth_kind(SamplePacking::Stencil8)).is_err());
    assert!(
        std::panic::catch_unwind(|| depth_kind(SamplePacking::Color { texel_bytes: 4 })).is_err()
    );

    let cases = [
        (0_u32, 1_u32),
        (1, 1),
        (255, 1),
        (256, 1),
        (257, 2),
        (511, 2),
        (512, 2),
        (513, 3),
        (65_536, 256),
        (u32::MAX, 16_777_216),
    ];
    for (invocations, groups) in cases {
        assert_eq!(dispatch_groups(invocations), groups);
    }
    for invocations in [0_u32, 1, 17, 255, 256, 257, 1000, 65_535, 1_000_000] {
        let groups = dispatch_groups(invocations);
        assert!(u64::from(groups) * u64::from(WORKGROUP_SIZE) >= u64::from(invocations));
        if invocations > WORKGROUP_SIZE {
            assert!(u64::from(groups - 1) * u64::from(WORKGROUP_SIZE) < u64::from(invocations));
        }
    }
}

#[test]
fn descriptor_write_builders_bind_input_and_output_resources() {
    let set = vk::DescriptorSet::from_raw(7);
    let view = vk::ImageView::from_raw(9);
    let buffer = vk::Buffer::from_raw(11);
    let layout = vk::ImageLayout::TRANSFER_SRC_OPTIMAL;
    let mut image_info = vk::DescriptorImageInfo::default();
    let mut buffer_info = vk::DescriptorBufferInfo::default();
    let writes =
        extract_descriptor_writes(set, view, layout, buffer, &mut image_info, &mut buffer_info);
    assert_eq!(writes.len(), 2);
    assert_eq!(writes[0].dst_set.as_raw(), set.as_raw());
    assert_eq!(writes[0].dst_binding, 0);
    assert_eq!(writes[0].descriptor_count, 1);
    assert!(writes[0].descriptor_type == vk::DescriptorType::SAMPLED_IMAGE);
    assert!(!writes[0].p_image_info.is_null());
    let bound_image = unsafe { *writes[0].p_image_info };
    assert_eq!(bound_image.image_view.as_raw(), view.as_raw());
    assert!(bound_image.image_layout == layout);
    assert!(bound_image.sampler.is_null());
    assert_eq!(writes[1].dst_set.as_raw(), set.as_raw());
    assert_eq!(writes[1].dst_binding, 1);
    assert_eq!(writes[1].descriptor_count, 1);
    assert!(writes[1].descriptor_type == vk::DescriptorType::STORAGE_BUFFER);
    assert!(!writes[1].p_buffer_info.is_null());
    let bound_buffer = unsafe { *writes[1].p_buffer_info };
    assert_eq!(bound_buffer.buffer.as_raw(), buffer.as_raw());
    assert_eq!(bound_buffer.offset, 0);
    assert_eq!(bound_buffer.range, vk::WHOLE_SIZE);

    let mut restore_buffer_info = vk::DescriptorBufferInfo::default();
    let restore = Restorer::input_descriptor_write(set, buffer, &mut restore_buffer_info);
    assert_eq!(restore.dst_set.as_raw(), set.as_raw());
    assert_eq!(restore.dst_binding, 0);
    assert_eq!(restore.descriptor_count, 1);
    assert!(restore.descriptor_type == vk::DescriptorType::STORAGE_BUFFER);
    let restore_info = unsafe { *restore.p_buffer_info };
    assert_eq!(restore_info.buffer.as_raw(), buffer.as_raw());
    assert_eq!(restore_info.offset, 0);
    assert_eq!(restore_info.range, vk::WHOLE_SIZE);
    assert_eq!(restore_buffer_info.buffer.as_raw(), buffer.as_raw());
    assert_eq!(restore_buffer_info.offset, 0);
    assert_eq!(restore_buffer_info.range, vk::WHOLE_SIZE);
}
