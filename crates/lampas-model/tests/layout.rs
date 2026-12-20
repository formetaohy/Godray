use lampas_core::binary::{Reader, Writer};
use lampas_image::{ImageAspect, PixelFormat};
use lampas_model::vulkan::layout::{
    ASPECT_COLOR, ASPECT_DEPTH, ASPECT_DEPTH_STENCIL, ASPECT_PLANE_0, REMAINING_ARRAY_LAYERS,
    REMAINING_MIP_LEVELS, aspect_flag, aspect_mask, merge_depth_stencil, single_aspect_layout,
};
use lampas_model::vulkan::{LayoutRange, LayoutTransition, SubresourceLayouts, SubresourceRange};

fn color_range() -> SubresourceRange {
    SubresourceRange {
        aspect: ASPECT_COLOR,
        base_mip_level: 0,
        level_count: REMAINING_MIP_LEVELS,
        base_array_layer: 0,
        layer_count: REMAINING_ARRAY_LAYERS,
    }
}

#[test]
fn aspect_flags_masks_and_single_aspect_layout_mapping() {
    let flags = [
        (ImageAspect::Color, 1),
        (ImageAspect::Depth, 2),
        (ImageAspect::Stencil, 4),
        (ImageAspect::Plane0, 16),
        (ImageAspect::Plane1, 32),
        (ImageAspect::Plane2, 64),
    ];
    for (aspect, expected) in flags {
        assert_eq!(aspect_flag(aspect), expected);
    }
    let masks = [
        (PixelFormat::R8G8B8A8Unorm, ASPECT_COLOR),
        (PixelFormat::D16Unorm, ASPECT_DEPTH),
        (PixelFormat::S8Uint, 4),
        (PixelFormat::D16UnormS8Uint, ASPECT_DEPTH_STENCIL),
        (
            PixelFormat::G8B8R82Plane420Unorm,
            ASPECT_PLANE_0 | ASPECT_PLANE_0 << 1,
        ),
        (PixelFormat::G8B8R83Plane420Unorm, ASPECT_PLANE_0 | 32 | 64),
    ];
    for (format, expected) in masks {
        assert_eq!(aspect_mask(format), expected);
    }
    let layouts = [
        (1_000_241_000, Some(ASPECT_DEPTH)),
        (1_000_241_001, Some(ASPECT_DEPTH)),
        (1_000_241_002, Some(4)),
        (1_000_241_003, Some(4)),
        (0, None),
        (5, None),
    ];
    for (layout, expected) in layouts {
        assert_eq!(single_aspect_layout(layout), expected);
    }
}

#[test]
fn subresource_layouts_track_runs_transitions_and_reject_oversized_tables() {
    let layouts = SubresourceLayouts::new(2, 3, ASPECT_COLOR, 5, false).unwrap();
    assert_eq!(layouts.aspects(), ASPECT_COLOR);
    let ranges = layouts.ranges();
    assert_eq!(ranges.len(), 1);
    assert_eq!(ranges[0].layout, 5);
    assert_eq!(ranges[0].range.level_count, 2);
    assert_eq!(ranges[0].range.layer_count, 3);

    let transitions = layouts.transitions(&color_range(), 5).unwrap();
    assert!(transitions.is_empty());
    let transitions = SubresourceLayouts::new(1, 1, ASPECT_COLOR, 0, false)
        .unwrap()
        .transitions(&color_range(), 5)
        .unwrap();
    assert_eq!(transitions.len(), 1);
    assert_eq!(transitions[0].from, 0);
    assert_eq!(transitions[0].range.aspect, ASPECT_COLOR);
    assert_eq!(transitions[0].range.level_count, 1);

    let mut layouts = SubresourceLayouts::new(2, 1, ASPECT_COLOR, 0, false).unwrap();
    let first_mip = SubresourceRange {
        level_count: 1,
        ..color_range()
    };
    layouts.set(&first_mip, 5);
    let transitions = layouts.transitions(&color_range(), 5).unwrap();
    assert_eq!(transitions.len(), 1);
    assert_eq!(transitions[0].range.base_mip_level, 1);
    assert_eq!(transitions[0].from, 0);

    let mut layouts = SubresourceLayouts::new(2, 2, ASPECT_COLOR, 1, false).unwrap();
    layouts.set(
        &SubresourceRange {
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
            ..color_range()
        },
        9,
    );
    let runs = layouts.runs(
        ASPECT_COLOR,
        0,
        REMAINING_MIP_LEVELS,
        0,
        REMAINING_ARRAY_LAYERS,
    );
    assert!(runs.iter().any(|run| run.layout == 9));
    assert!(runs.iter().any(|run| run.layout == 1));
    let covered: u32 = runs
        .iter()
        .map(|run| run.range.level_count * run.range.layer_count)
        .sum();
    assert_eq!(covered, 4);
    assert!(
        layouts
            .runs(0, 0, REMAINING_MIP_LEVELS, 0, REMAINING_ARRAY_LAYERS)
            .is_empty()
    );

    let clamped = SubresourceLayouts::new(0, 0, ASPECT_COLOR, 2, false).unwrap();
    let ranges = clamped.ranges();
    assert_eq!(ranges.len(), 1);
    assert_eq!(ranges[0].layout, 2);
    assert_eq!(ranges[0].range.level_count, 1);
    assert_eq!(ranges[0].range.layer_count, 1);
    assert!(SubresourceLayouts::new(u32::MAX, u32::MAX, ASPECT_COLOR, 0, false).is_err());
    assert!(SubresourceLayouts::new(1 << 16, 1 << 16, ASPECT_COLOR, 0, false).is_err());
    assert!(SubresourceLayouts::new(1 << 20, 1, ASPECT_COLOR, 0, false).is_ok());

    let value = LayoutRange {
        range: SubresourceRange {
            aspect: 3,
            base_mip_level: 1,
            level_count: 2,
            base_array_layer: 4,
            layer_count: 5,
        },
        layout: 5,
    };
    let mut writer = Writer::new();
    value.encode(&mut writer);
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    assert_eq!(LayoutRange::decode(&mut reader).unwrap(), value);
    reader.finish().unwrap();
}

#[test]
fn multiplanar_color_scopes_apply_to_every_plane() {
    let planes = aspect_mask(PixelFormat::G8B8R82Plane420Unorm);
    let mut layouts = SubresourceLayouts::new(1, 1, planes, 0, false).unwrap();
    let transitions = layouts.transitions(&color_range(), 5).unwrap();
    assert_eq!(transitions.len(), 2);
    assert_eq!(
        transitions
            .iter()
            .map(|transition| transition.range.aspect)
            .collect::<Vec<_>>(),
        vec![ASPECT_PLANE_0, ASPECT_PLANE_0 << 1]
    );
    layouts.set(&color_range(), 7);
    let runs = layouts.runs(
        ASPECT_COLOR,
        0,
        REMAINING_MIP_LEVELS,
        0,
        REMAINING_ARRAY_LAYERS,
    );
    assert_eq!(runs.len(), 2);
    assert!(runs.iter().all(|run| run.layout == 7));
    assert_eq!(
        layouts
            .runs(
                ASPECT_PLANE_0,
                0,
                REMAINING_MIP_LEVELS,
                0,
                REMAINING_ARRAY_LAYERS
            )
            .len(),
        1
    );
    let plane_one = SubresourceRange {
        aspect: ASPECT_PLANE_0 << 1,
        ..color_range()
    };
    layouts.set(&plane_one, 9);
    let runs = layouts.runs(
        ASPECT_COLOR,
        0,
        REMAINING_MIP_LEVELS,
        0,
        REMAINING_ARRAY_LAYERS,
    );
    assert_eq!(runs.len(), 2);
    assert!(runs.iter().any(|run| run.layout == 7));
    assert!(runs.iter().any(|run| run.layout == 9));
}

#[test]
fn depth_stencil_joint_transitions_merge_or_reject_single_aspect_layouts() {
    let scope = SubresourceRange {
        aspect: ASPECT_DEPTH_STENCIL,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };
    let layouts = SubresourceLayouts::new(1, 1, ASPECT_DEPTH_STENCIL, 0, true).unwrap();
    assert!(layouts.transitions(&scope, 1_000_241_000).is_err());
    let transitions = layouts.transitions(&scope, 3).unwrap();
    assert_eq!(transitions.len(), 1);
    assert_eq!(transitions[0].range.aspect, ASPECT_DEPTH_STENCIL);

    let range = |aspect, base_mip_level| SubresourceRange {
        aspect,
        base_mip_level,
        level_count: 2,
        base_array_layer: 1,
        layer_count: 3,
    };
    let merged = merge_depth_stencil(vec![
        LayoutTransition {
            range: range(ASPECT_DEPTH, 0),
            from: 0,
        },
        LayoutTransition {
            range: range(4, 0),
            from: 0,
        },
        LayoutTransition {
            range: range(ASPECT_COLOR, 0),
            from: 7,
        },
    ]);
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].range.aspect, ASPECT_DEPTH_STENCIL);
    assert_eq!(merged[0].from, 0);
    assert_eq!(merged[1].range.aspect, ASPECT_COLOR);

    let unmatched = merge_depth_stencil(vec![
        LayoutTransition {
            range: range(ASPECT_DEPTH, 0),
            from: 0,
        },
        LayoutTransition {
            range: range(4, 1),
            from: 0,
        },
        LayoutTransition {
            range: range(ASPECT_COLOR, 0),
            from: 7,
        },
    ]);
    assert_eq!(unmatched.len(), 3);
}

#[test]
fn subresource_layouts_scope_3d_slices_to_layer_ranges() {
    let mut layouts = SubresourceLayouts::new(1, 4, ASPECT_COLOR, 7, false).unwrap();
    let slice = SubresourceRange {
        aspect: ASPECT_COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 1,
        layer_count: 2,
    };
    layouts.set(&slice, 9);
    let transitions = layouts.transitions(&slice, 5).unwrap();
    assert_eq!(transitions.len(), 1);
    assert_eq!(transitions[0].from, 9);
    assert_eq!(transitions[0].range.base_array_layer, 1);
    assert_eq!(transitions[0].range.layer_count, 2);
    let runs = layouts.runs(ASPECT_COLOR, 0, 1, 0, 4);
    let covered: u32 = runs.iter().map(|run| run.range.layer_count).sum();
    assert_eq!(covered, 4);
    assert!(
        runs.iter()
            .any(|run| run.layout == 7 && run.range.layer_count == 1)
    );
    assert!(
        runs.iter()
            .any(|run| run.layout == 7 && run.range.base_array_layer == 3)
    );
    assert!(
        runs.iter()
            .any(|run| run.layout == 9 && run.range.base_array_layer == 1)
    );
    let mutated = layouts.transitions(&slice, 5).unwrap();
    assert_eq!(mutated.len(), 1);
    let outside = SubresourceRange {
        base_array_layer: 0,
        layer_count: 1,
        ..slice
    };
    assert!(layouts.transitions(&outside, 7).unwrap().is_empty());
}
