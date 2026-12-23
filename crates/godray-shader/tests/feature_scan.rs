use godray_shader::lower::{Supports, lower};
use godray_shader::scan_features;

fn string_words(text: &str) -> Vec<u32> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    while !bytes.len().is_multiple_of(4) {
        bytes.push(0);
    }
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect()
}

fn instruction(opcode: u16, operands: &[u32]) -> Vec<u32> {
    let mut words = vec![(((operands.len() + 1) as u32) << 16) | u32::from(opcode)];
    words.extend_from_slice(operands);
    words
}

fn module(extra: &[u32]) -> Vec<u32> {
    let mut words = vec![0x0723_0203, 0x0001_0500, 0, 16, 0];
    words.extend(instruction(17, &[1]));
    words.extend_from_slice(extra);
    words.extend(instruction(14, &[0, 1]));
    let mut entry = vec![5, 4];
    entry.extend(string_words("main"));
    words.extend(instruction(15, &entry));
    words.extend(instruction(19, &[1]));
    words.extend(instruction(33, &[2, 1]));
    words.extend(instruction(54, &[1, 4, 0, 2]));
    words.extend(instruction(248, &[3]));
    words.extend(instruction(253, &[]));
    words.extend(instruction(56, &[]));
    words
}

fn shader_clock_extension() -> Vec<u32> {
    let mut extra = instruction(17, &[5055]);
    extra.extend(instruction(10, &string_words("SPV_KHR_shader_clock")));
    extra
}

fn early_late_extension() -> Vec<u32> {
    let mut extra = instruction(17, &[5453]);
    extra.extend(instruction(
        10,
        &string_words("SPV_EXT_shader_early_and_late_fragment_tests"),
    ));
    extra.extend(instruction(16, &[4, 5452]));
    extra
}

#[test]
fn shader_feature_scan_recognizes_shader_clock_and_early_late_extensions() {
    let clock = module(&shader_clock_extension());
    let features = scan_features(&clock).expect("shader clock features");
    assert!(features.iter().any(|feature| feature == "ShaderClockKHR"));

    let late = module(&early_late_extension());
    let features = scan_features(&late).expect("early and late features");
    assert!(
        features
            .iter()
            .any(|feature| feature == "ShaderEarlyAndLateFragmentTestsEXT")
    );
    let lowered = lower(&late, Supports::default())
        .expect("lower early and late mode")
        .expect("mode is dropped");
    let mut cursor = 5usize;
    while cursor < lowered.len() {
        let header = lowered[cursor];
        let length = (header >> 16) as usize;
        let opcode = (header & 0xffff) as u16;
        assert!(
            !(opcode == 16 && lowered.get(cursor + 2) == Some(&5452)),
            "early and late execution mode was not dropped"
        );
        assert_ne!(opcode, 10, "extension was not dropped");
        cursor += length;
    }
    let features = scan_features(&lowered).expect("lowered features");
    assert!(
        !features
            .iter()
            .any(|feature| feature == "ShaderEarlyAndLateFragmentTestsEXT")
    );
    assert!(
        lower(
            &late,
            Supports {
                early_late_fragment_tests_ext: true,
                ..Supports::default()
            }
        )
        .unwrap()
        .is_none()
    );
    let mut long_vector = instruction(17, &[5425]);
    long_vector.extend(instruction(10, &string_words("SPV_EXT_long_vector")));
    let features = scan_features(&module(&long_vector)).expect("long vector features");
    assert!(features.iter().any(|feature| feature == "LongVectorEXT"));
    let mut push_bank = instruction(17, &[5423]);
    push_bank.extend(instruction(10, &string_words("SPV_NV_push_constant_bank")));
    let features = scan_features(&module(&push_bank)).expect("push constant bank features");
    assert!(
        features
            .iter()
            .any(|feature| feature == "PushConstantBanksNV")
    );
    let mut subgroup_partitioned = instruction(17, &[5297]);
    subgroup_partitioned.extend(instruction(
        10,
        &string_words("SPV_EXT_shader_subgroup_partitioned"),
    ));
    let features =
        scan_features(&module(&subgroup_partitioned)).expect("subgroup partitioned features");
    assert!(
        features
            .iter()
            .any(|feature| feature == "GroupNonUniformPartitionedEXT")
    );
    let mut subgroup_partitioned_nv = instruction(17, &[5297]);
    subgroup_partitioned_nv.extend(instruction(
        10,
        &string_words("SPV_NV_shader_subgroup_partitioned"),
    ));
    let features =
        scan_features(&module(&subgroup_partitioned_nv)).expect("NV subgroup partitioned features");
    assert!(
        features
            .iter()
            .any(|feature| feature == "GroupNonUniformPartitionedNV")
    );
    let mut multi_level = instruction(17, &[5191]);
    multi_level.extend(instruction(17, &[5192]));
    let features = scan_features(&module(&multi_level)).expect("multi-level acceleration features");
    assert!(
        features
            .iter()
            .any(|feature| feature == "RayTracingMultiLevelAccelerationStructureAMDX")
    );
    assert!(
        features
            .iter()
            .any(|feature| feature == "RayQueryMultiLevelAccelerationStructureAMDX")
    );
    let unsized_ubo = include_bytes!("../../../tests/fixtures/shaders/compiled/vk_unsized_ubo.bin");
    let words: Vec<u32> = unsized_ubo
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes(*chunk))
        .collect();
    let features = scan_features(&words).expect("unsized uniform buffer features");
    assert!(
        features
            .iter()
            .any(|feature| feature == "ShaderUniformBufferUnsizedArrayEXT")
    );
    let mut tile_image = instruction(17, &[4166]);
    tile_image.extend(instruction(17, &[4167]));
    tile_image.extend(instruction(17, &[4168]));
    tile_image.extend(instruction(10, &string_words("SPV_EXT_shader_tile_image")));
    let features = scan_features(&module(&tile_image)).expect("tile image features");
    for feature in [
        "TileImageColorReadAccessEXT",
        "TileImageDepthReadAccessEXT",
        "TileImageStencilReadAccessEXT",
    ] {
        assert!(
            features.iter().any(|candidate| candidate == feature),
            "missing tile image feature {feature}: {features:?}"
        );
    }
    let mut reorder_ext = instruction(17, &[5388]);
    reorder_ext.extend(instruction(
        10,
        &string_words("SPV_EXT_shader_invocation_reorder"),
    ));
    let features = scan_features(&module(&reorder_ext)).expect("invocation reorder EXT features");
    assert!(
        features
            .iter()
            .any(|feature| feature == "ShaderInvocationReorderEXT")
    );
    let mut reorder_nv = instruction(17, &[5383]);
    reorder_nv.extend(instruction(
        10,
        &string_words("SPV_NV_shader_invocation_reorder"),
    ));
    let features = scan_features(&module(&reorder_nv)).expect("invocation reorder NV features");
    assert!(
        features
            .iter()
            .any(|feature| feature == "ShaderInvocationReorderNV")
    );
    let mut conversion = instruction(17, &[4496]);
    conversion.extend(instruction(
        10,
        &string_words("SPV_QCOM_cooperative_matrix_conversion"),
    ));
    let features =
        scan_features(&module(&conversion)).expect("cooperative matrix conversion features");
    assert!(
        features
            .iter()
            .any(|feature| feature == "CooperativeMatrixConversionQCOM")
    );
    let mut mixed = instruction(17, &[6912]);
    mixed.extend(instruction(17, &[6914]));
    mixed.extend(instruction(17, &[6915]));
    mixed.extend(instruction(
        10,
        &string_words("SPV_VALVE_mixed_float_dot_product"),
    ));
    let words = module(&mixed);
    let features = scan_features(&words).expect("mixed float dot product features");
    for feature in [
        "DotProductFloat16AccFloat32VALVE",
        "DotProductBFloat16AccVALVE",
        "DotProductFloat8AccFloat32VALVE",
        "BFloat16TypeKHR",
        "Float8EXT",
    ] {
        assert!(
            features.iter().any(|candidate| candidate == feature),
            "missing mixed float dot product feature {feature}: {features:?}"
        );
    }
    let disassembled = module(&instruction(6917, &[2, 8, 9, 10, 11]));
    let text = godray_shader::Disassembly::parse(&disassembled)
        .expect("raw opcode disassembly")
        .text();
    assert!(
        text.contains("%8 = OpFDot2MixAcc16VALVE %2 %9 %10 %11"),
        "raw result opcode is missing from disassembly:\n{text}"
    );
    assert!(
        !text.contains("OpUndef"),
        "raw result opcode stayed opaque:\n{text}"
    );
    let mut image_gather = instruction(17, &[4543]);
    image_gather.extend(instruction(17, &[4544]));
    image_gather.extend(instruction(10, &string_words("SPV_QCOM_image_processing3")));
    let features = scan_features(&module(&image_gather)).expect("image gathering features");
    for feature in ["ImageGatherLinearQCOM", "ImageGatherExtendedModesQCOM"] {
        assert!(
            features.iter().any(|candidate| candidate == feature),
            "missing image processing3 feature {feature}: {features:?}"
        );
    }
    let mut wait_queues = instruction(17, &[4539]);
    wait_queues.extend(instruction(
        10,
        &string_words("SPV_QCOM_multiple_wait_queues"),
    ));
    let features = scan_features(&module(&wait_queues)).expect("multiple wait queue features");
    assert!(
        features
            .iter()
            .any(|feature| feature == "MultipleWaitQueuesQCOM")
    );
}
