use lampas_direct3d::layout::{msaa_layout, msaa_slice_base};
use lampas_image::ImageAspect;
use lampas_model::direct3d as md;

fn texture(
    format: u32,
    width: u64,
    height: u32,
    sample_count: u32,
    depth_or_array_size: u16,
    mip_levels: u16,
    flags: u32,
) -> md::ResourceDesc {
    md::ResourceDesc {
        name: String::new(),
        heap: md::HeapType::Default,
        heap_flags: 0,
        alignment: 0,
        flags,
        initial_state: 0,
        initial_layout: None,
        castable_formats: Vec::new(),
        clear: None,
        kind: md::ResourceKind::Texture(md::TextureDesc {
            dimension: md::TextureDimension::Texture2D,
            width,
            height,
            depth_or_array_size,
            mip_levels,
            format,
            sample_count,
            sample_quality: 0,
            layout: 0,
            layout_guid: None,
            sampler_feedback_mip_region: [0, 0, 0],
        }),
        placement: md::ResourcePlacement::Committed,
    }
}

#[test]
fn msaa_layout_pads_small_texel_slices_per_sample() {
    let desc = texture(61, 3, 3, 4, 1, 1, 1);
    let layout = msaa_layout(&desc).unwrap();
    assert_eq!(layout.total_bytes, 48);
    assert_eq!(layout.planes.len(), 1);
    assert_eq!(layout.planes[0].element_bytes, 1);
    assert_eq!(layout.planes[0].slice_bytes, 9);
    assert_eq!(layout.planes[0].padded_slice_bytes, 12);
    assert_eq!(layout.slices.len(), 4);
    for (sample, slice) in layout.slices.iter().enumerate() {
        assert_eq!(slice.sample, sample as u32);
        assert_eq!(slice.offset, sample as u64 * 12);
        assert_eq!(slice.len, 9);
        assert_eq!(slice.padded_len, 12);
        assert_eq!(slice.row_bytes, 3);
        assert_eq!(slice.aspect, ImageAspect::Color);
    }
}

#[test]
fn msaa_layout_orders_depth_stencil_planes_layers_and_samples() {
    let desc = texture(45, 8, 8, 4, 2, 1, md::RESOURCE_FLAG_ALLOW_DEPTH_STENCIL);
    let layout = msaa_layout(&desc).unwrap();
    assert_eq!(layout.planes.len(), 2);
    assert_eq!(layout.planes[0].aspect, ImageAspect::Depth);
    assert_eq!(layout.planes[0].element_bytes, 4);
    assert_eq!(layout.planes[0].padded_slice_bytes, 256);
    assert_eq!(layout.planes[1].aspect, ImageAspect::Stencil);
    assert_eq!(layout.planes[1].element_bytes, 1);
    assert_eq!(layout.planes[1].padded_slice_bytes, 64);
    assert_eq!(layout.total_bytes, 2 * 4 * 256 + 2 * 4 * 64);
    assert_eq!(layout.slices.len(), 16);
    assert_eq!(msaa_slice_base(&layout, 0, 0), Some(0));
    assert_eq!(msaa_slice_base(&layout, 0, 1), Some(4 * 256));
    assert_eq!(msaa_slice_base(&layout, 1, 0), Some(2 * 4 * 256));
    assert_eq!(msaa_slice_base(&layout, 1, 1), Some(2 * 4 * 256 + 4 * 64));
    let sample3 = layout
        .slices
        .iter()
        .find(|slice| slice.plane == 1 && slice.layer == 1 && slice.sample == 3)
        .unwrap();
    assert_eq!(sample3.offset, 2 * 4 * 256 + (4 + 3) * 64);
}

#[test]
fn msaa_layout_rejects_non_multisampled_and_invalid_dimensions() {
    let single = texture(28, 4, 4, 1, 1, 1, 1);
    assert!(msaa_layout(&single).is_err());
    let mipmapped = texture(28, 4, 4, 4, 1, 2, 1);
    assert!(msaa_layout(&mipmapped).is_err());
    let mut array3d = texture(28, 4, 4, 4, 1, 1, 1);
    if let md::ResourceKind::Texture(texture) = &mut array3d.kind {
        texture.dimension = md::TextureDimension::Texture3D;
    }
    assert!(msaa_layout(&array3d).is_err());
}
