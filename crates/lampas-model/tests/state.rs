use lampas_core::binary::{Reader, Writer};
use lampas_model::vulkan::{DynamicState, ShadingRatePalette, ViewportSwizzle};

fn round_trip(state: &DynamicState) -> DynamicState {
    let mut writer = Writer::new();
    state.encode(&mut writer).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let decoded = DynamicState::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    decoded
}

#[test]
fn dynamic_states_round_trip_and_reject_invalid_values() {
    let states = [
        DynamicState::DepthClampRange {
            mode: 1,
            range: Some([0.25, 0.75]),
        },
        DynamicState::DepthClampRange {
            mode: 0,
            range: None,
        },
        DynamicState::ViewportSwizzle {
            first: 0,
            swizzles: vec![
                ViewportSwizzle {
                    x: 0,
                    y: 1,
                    z: 2,
                    w: 3,
                },
                ViewportSwizzle {
                    x: 7,
                    y: 6,
                    z: 5,
                    w: 4,
                },
            ],
        },
        DynamicState::CoverageToColorEnable(true),
        DynamicState::CoverageToColorLocation(3),
        DynamicState::ShadingRateImageEnable(true),
        DynamicState::RepresentativeFragmentTestEnable(true),
        DynamicState::AttachmentFeedbackLoopEnable(0xF),
        DynamicState::ComputeOccupancyPriority {
            priority: 0.75,
            throttling: 0.5,
        },
        DynamicState::DispatchParameters {
            work_group_batch_size: 4,
            max_queued_work_group_batches: 2,
            max_warps_per_shader_core: 8,
        },
        DynamicState::FragmentShadingRateEnum {
            rate: 8,
            combiner_ops: [0, 1],
        },
        DynamicState::ViewportShadingRatePalette {
            first: 0,
            palettes: vec![
                ShadingRatePalette {
                    entries: vec![8, 11],
                },
                ShadingRatePalette { entries: vec![] },
            ],
        },
        DynamicState::PrimitiveRestartIndex(0x1234),
        DynamicState::DepthTestEnable(true),
        DynamicState::DepthBias {
            constant: 0.5,
            clamp: 1.5,
            slope: 2.5,
        },
        DynamicState::StencilOp {
            faces: 3,
            fail_op: 1,
            pass_op: 2,
            depth_fail_op: 3,
            compare_op: 4,
        },
        DynamicState::BlendConstants([0.25, 0.5, 0.75, 1.0]),
    ];
    for state in &states {
        assert_eq!(&round_trip(state), state);
    }

    let invalid = [
        DynamicState::ViewportSwizzle {
            first: 0,
            swizzles: vec![ViewportSwizzle {
                x: 8,
                y: 0,
                z: 0,
                w: 0,
            }],
        },
        DynamicState::DepthClampRange {
            mode: 2,
            range: None,
        },
        DynamicState::ViewportShadingRatePalette {
            first: 0,
            palettes: vec![ShadingRatePalette { entries: vec![12] }],
        },
    ];
    for state in invalid {
        let mut writer = Writer::new();
        state.encode(&mut writer).unwrap();
        let bytes = writer.finish();
        assert!(DynamicState::decode(&mut Reader::new(&bytes)).is_err());
    }
    assert!(DynamicState::decode(&mut Reader::new(&[250_u8])).is_err());
    assert!(DynamicState::decode(&mut Reader::new(&[0_u8])).is_err());
}
