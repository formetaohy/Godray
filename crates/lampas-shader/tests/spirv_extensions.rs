use lampas_shader::access::{self, Binding, BindingClass};
use lampas_shader::reflect::{ReflectedType, ShaderStage};
use lampas_shader::trace::{
    Invocation, ScalarKind as TraceKind, ScalarValue, TraceConfig, TraceScope, decode_records,
};
use lampas_shader::{
    Disassembly, FloatEncoding, LayoutType, Reflection, ScalarKind, ScalarType, access_trace,
    spirv_counts,
};
use rspirv::spirv::{Capability, Decoration, ExecutionMode, ExecutionModel, Op, StorageClass};

const HEADER: [u32; 5] = [0x0723_0203, 0x0001_0600, 0, 500, 0];

fn inst(opcode: u32, operands: &[u32]) -> Vec<u32> {
    let mut words = vec![((operands.len() as u32 + 1) << 16) | opcode];
    words.extend_from_slice(operands);
    words
}

fn op(op: Op, operands: &[u32]) -> Vec<u32> {
    inst(op as u32, operands)
}

fn pack_name(name: &str) -> Vec<u32> {
    let mut bytes = name.as_bytes().to_vec();
    bytes.push(0);
    bytes.resize(bytes.len().div_ceil(4) * 4, 0);
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

fn extension(words: &mut Vec<u32>, name: &str) {
    let mut operands = Vec::new();
    operands.extend(pack_name(name));
    words.extend(op(Op::Extension, &operands));
}

fn entry_point(words: &mut Vec<u32>, model: ExecutionModel, interface: &[u32]) {
    let mut operands = vec![model as u32, 1];
    operands.extend(pack_name("main"));
    operands.extend_from_slice(interface);
    words.extend(op(Op::EntryPoint, &operands));
}

fn name(words: &mut Vec<u32>, target: u32, text: &str) {
    let mut operands = vec![target];
    operands.extend(pack_name(text));
    words.extend(op(Op::Name, &operands));
}

fn member_name(words: &mut Vec<u32>, target: u32, member: u32, text: &str) {
    let mut operands = vec![target, member];
    operands.extend(pack_name(text));
    words.extend(op(Op::MemberName, &operands));
}

fn member_decoration(
    words: &mut Vec<u32>,
    structure: u32,
    member: u32,
    decoration: Decoration,
    value: u32,
) {
    words.extend(op(
        Op::MemberDecorate,
        &[structure, member, decoration as u32, value],
    ));
}

fn encoded_float_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    for capability in [
        Capability::Shader as u32,
        5116,
        4212,
        4228,
        4229,
        4230,
        4231,
        4232,
    ] {
        words.extend(op(Op::Capability, &[capability]));
    }
    extension(&mut words, "SPV_KHR_bfloat16");
    extension(&mut words, "SPV_EXT_float8");
    extension(&mut words, "SPV_EXT_ocp_microscaling_types");
    words.extend(op(Op::MemoryModel, &[0, 1]));
    entry_point(&mut words, ExecutionModel::GLCompute, &[37]);
    words.extend(op(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    words.extend(op(Op::Decorate, &[37, Decoration::DescriptorSet as u32, 0]));
    words.extend(op(Op::Decorate, &[37, Decoration::Binding as u32, 0]));
    words.extend(op(Op::Decorate, &[35, Decoration::Block as u32]));
    member_decoration(&mut words, 35, 0, Decoration::Offset, 0);
    member_decoration(&mut words, 35, 1, Decoration::Offset, 2);
    member_decoration(&mut words, 35, 2, Decoration::Offset, 3);
    member_decoration(&mut words, 35, 3, Decoration::Offset, 4);
    member_name(&mut words, 35, 0, "bf");
    member_name(&mut words, 35, 1, "f8");
    member_name(&mut words, 35, 2, "scale");
    member_name(&mut words, 35, 3, "mx");
    name(&mut words, 35, "EncodedBlock");

    words.extend(op(Op::TypeVoid, &[2]));
    words.extend(op(Op::TypeInt, &[4, 32, 0]));
    words.extend(op(Op::TypeFloat, &[5, 32]));
    words.extend(op(Op::TypeFloat, &[6, 16, 0]));
    words.extend(op(Op::TypeFloat, &[7, 8, 4214]));
    words.extend(op(Op::TypeFloat, &[8, 8, 4215]));
    words.extend(op(Op::TypeFloat, &[9, 6, 4223]));
    words.extend(op(Op::TypeFloat, &[10, 6, 4224]));
    words.extend(op(Op::TypeFloat, &[11, 4, 4225]));
    words.extend(op(Op::TypeFloat, &[12, 8, 4226]));
    words.extend(op(Op::TypeFloat, &[13, 8, 4227]));
    words.extend(op(Op::TypeVector, &[14, 6, 2]));
    words.extend(op(Op::TypeFunction, &[3, 2]));
    words.extend(op(Op::Constant, &[4, 20, 0]));
    words.extend(op(Op::Constant, &[5, 25, 0x3f80_0000]));
    words.extend(op(Op::Constant, &[6, 26, 0x3f80]));
    words.extend(op(Op::Constant, &[7, 27, 0x38]));
    words.extend(op(Op::Constant, &[8, 28, 0x3c]));
    words.extend(op(Op::Constant, &[9, 29, 0x08]));
    words.extend(op(Op::Constant, &[10, 30, 0x0c]));
    words.extend(op(Op::Constant, &[11, 31, 0x02]));
    words.extend(op(Op::Constant, &[12, 32, 127]));
    words.extend(op(Op::Constant, &[13, 33, 0x40]));
    words.extend(op(Op::TypeStruct, &[35, 6, 7, 12, 13]));
    words.extend(op(
        Op::TypePointer,
        &[36, StorageClass::StorageBuffer as u32, 35],
    ));
    words.extend(op(
        Op::TypePointer,
        &[38, StorageClass::StorageBuffer as u32, 6],
    ));
    words.extend(op(
        Op::Variable,
        &[36, 37, StorageClass::StorageBuffer as u32],
    ));
    words.extend(op(Op::Function, &[2, 1, 0, 3]));
    words.extend(op(Op::Label, &[100]));
    words.extend(op(Op::FConvert, &[6, 101, 25]));
    words.extend(op(Op::FConvert, &[7, 102, 25]));
    words.extend(inst(4195, &[9, 103, 25, 20]));
    words.extend(inst(4195, &[11, 104, 25, 20]));
    words.extend(inst(4195, &[10, 105, 25, 20]));
    words.extend(op(Op::AccessChain, &[38, 107, 37, 20]));
    words.extend(op(Op::Load, &[6, 108, 107]));
    words.extend(op(Op::Store, &[107, 108]));
    words.extend(op(Op::Return, &[]));
    words.extend(op(Op::FunctionEnd, &[]));
    words
}

#[test]
fn encoded_float_types_reflect_layout_access_trace_and_disassemble() {
    let words = encoded_float_module();
    let reflection = Reflection::parse(&words).expect("encoded float module reflects");
    let features: Vec<&str> = reflection.features.iter().map(String::as_str).collect();
    assert_eq!(
        features,
        vec![
            "BFloat16TypeKHR",
            "BitcastExtractEXT",
            "Float4EXT",
            "Float6EXT",
            "Float8EXT",
            "Float8UnsignedE8M0EXT",
            "MXInt8EXT",
        ]
    );
    assert!(reflection.types.iter().any(
        |ty| matches!(ty, ReflectedType::Scalar { scalar } if scalar.kind == ScalarKind::BFloat16)
    ));
    assert!(reflection.types.iter().any(|ty| matches!(
        ty,
        ReflectedType::Vector { component, components: Some(2), .. }
            if component.kind == ScalarKind::BFloat16
    )));
    let binding = reflection
        .bindings
        .iter()
        .find(|binding| binding.binding == 0)
        .expect("encoded block binding");
    let layout = binding.layout.as_ref().expect("encoded block layout");
    assert_eq!(layout.size(), 6);
    let LayoutType::Struct { members, .. } = layout else {
        panic!("expected struct layout");
    };
    assert_eq!(members.len(), 4);
    assert_eq!(
        members[0].ty,
        LayoutType::Scalar(ScalarType::from_float(FloatEncoding::BFloat16, 16))
    );
    assert_eq!(members[0].offset, 0);
    assert_eq!(members[0].ty.type_name(), "bfloat16");
    assert_eq!(members[1].ty.type_name(), "float8_e4m3");
    assert_eq!(members[1].offset, 2);
    assert_eq!(members[2].ty.type_name(), "float8_e8m0");
    assert_eq!(members[3].ty.type_name(), "mxint8");
    assert_eq!(members[3].offset, 4);

    let disassembly = Disassembly::parse(&words).expect("encoded float module disassembles");
    let text = disassembly.text();
    for needle in [
        "BFloat16KHR",
        "Float8E4M3EXT",
        "Float8E5M2EXT",
        "Float6E2M3EXT",
        "Float6E3M2EXT",
        "Float4E2M1EXT",
        "Float8UnsignedE8M0EXT",
        "MXInt8EXT",
        "OpCapability BitcastExtractEXT",
        "OpConstant %6",
        "OpConstant %9",
        "OpConstant %11",
        "OpBitcastExtractEXT",
    ] {
        assert!(text.contains(needle), "missing {needle} in:\n{text}");
    }
    assert_eq!(text.matches(" = OpTypeFloat 32").count(), 1, "{text}");

    let access = access::spirv(&words).expect("encoded float access parses");
    assert!(access.complete, "{access:?}");
    let key = Binding::new(BindingClass::UnorderedAccess, 0, 0);
    assert!(access.reads.contains(&key), "{access:?}");
    assert!(access.writes.contains(&key), "{access:?}");

    let counted = spirv_counts::instrument(&words, None).expect("encoded float counts instrument");
    let counted_text = Disassembly::parse(&counted.spirv)
        .expect("counted encoded float module disassembles")
        .text();
    for needle in [
        "BFloat16KHR",
        "Float4E2M1EXT",
        "MXInt8EXT",
        "OpConstant %9",
        "OpBitcastExtractEXT",
    ] {
        assert!(
            counted_text.contains(needle),
            "missing {needle} after counts:\n{counted_text}"
        );
    }

    let traced = lampas_shader::trace::instrument(
        &words,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Compute { x: 0, y: 0, z: 0 }),
            capacity: 16,
            spec_id: None,
        },
    )
    .expect("encoded float trace instruments");
    let point_kinds: Vec<(u32, TraceKind)> = traced
        .points
        .iter()
        .map(|point| (point.result_id, point.kind))
        .collect();
    assert!(
        point_kinds.contains(&(101, TraceKind::BFloat16)),
        "{point_kinds:?}"
    );
    assert!(
        point_kinds.contains(&(102, TraceKind::Float8E4M3)),
        "{point_kinds:?}"
    );
    assert!(
        point_kinds.contains(&(103, TraceKind::Float6E2M3)),
        "{point_kinds:?}"
    );
    assert!(
        point_kinds.contains(&(104, TraceKind::Float4E2M1)),
        "{point_kinds:?}"
    );
    assert!(
        traced.points.iter().any(|point| point.result_id == 105
            && point.kind == TraceKind::Float6E3M2
            && point.instruction.contains("OpBitcastExtractEXT")),
        "{:?}",
        traced.points
    );
    let traced_text = Disassembly::parse(&traced.spirv)
        .expect("trace instrumented encoded float module disassembles")
        .text();
    assert!(traced_text.contains("BFloat16KHR"));
    assert!(traced_text.contains("OpBitcastExtractEXT"));
    let bf16_point = traced
        .points
        .iter()
        .position(|point| point.result_id == 101)
        .expect("bfloat16 trace point");
    let mut records = vec![0u8; 17 * 64];
    for slot in 0..=16 {
        let start = slot * 64;
        records[start..start + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    }
    records[0..4].copy_from_slice(&(bf16_point as u32).to_le_bytes());
    records[4..8].copy_from_slice(&1u32.to_le_bytes());
    records[8..12].copy_from_slice(&0x3f80_0000u32.to_le_bytes());
    let (decoded, truncated) = decode_records(&traced.points, &records, 16).expect("decode trace");
    assert!(!truncated);
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].event.values(), &[ScalarValue::Float32(1.0)]);
}

fn replicated_fma_64bit_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    for capability in [Capability::Shader as u32, 6030, 6024, 5426] {
        words.extend(op(Op::Capability, &[capability]));
    }
    extension(&mut words, "SPV_KHR_fma");
    extension(&mut words, "SPV_EXT_replicated_composites");
    extension(&mut words, "SPV_EXT_shader_64bit_indexing");
    words.extend(op(Op::MemoryModel, &[0, 1]));
    entry_point(&mut words, ExecutionModel::GLCompute, &[24, 34]);
    words.extend(op(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    words.extend(op(Op::ExecutionMode, &[1, 5427]));
    words.extend(op(Op::Decorate, &[22, Decoration::Block as u32]));
    member_decoration(&mut words, 22, 0, Decoration::Offset, 0);
    words.extend(op(Op::Decorate, &[30, Decoration::Block as u32]));
    member_decoration(&mut words, 30, 0, Decoration::Offset, 0);
    words.extend(op(Op::Decorate, &[24, Decoration::DescriptorSet as u32, 0]));
    words.extend(op(Op::Decorate, &[24, Decoration::Binding as u32, 0]));
    words.extend(op(Op::Decorate, &[34, Decoration::DescriptorSet as u32, 0]));
    words.extend(op(Op::Decorate, &[34, Decoration::Binding as u32, 1]));

    words.extend(op(Op::TypeVoid, &[2]));
    words.extend(op(Op::TypeFunction, &[3, 2]));
    words.extend(op(Op::TypeInt, &[4, 32, 0]));
    words.extend(op(Op::TypeFloat, &[5, 32]));
    words.extend(op(Op::TypeInt, &[7, 64, 0]));
    words.extend(op(Op::TypeVector, &[8, 5, 4]));
    words.extend(op(Op::Constant, &[4, 10, 0]));
    words.extend(op(Op::Constant, &[5, 11, 0x3f80_0000]));
    words.extend(op(Op::Constant, &[4, 12, 2]));
    words.extend(op(Op::Constant, &[7, 15, 0, 0]));
    words.extend(inst(4461, &[8, 14, 11]));
    words.extend(op(Op::TypeRuntimeArray, &[21, 4]));
    words.extend(op(Op::TypeStruct, &[22, 21]));
    words.extend(op(
        Op::TypePointer,
        &[23, StorageClass::StorageBuffer as u32, 22],
    ));
    words.extend(op(
        Op::Variable,
        &[23, 24, StorageClass::StorageBuffer as u32],
    ));
    words.extend(op(
        Op::TypePointer,
        &[26, StorageClass::StorageBuffer as u32, 4],
    ));
    words.extend(op(Op::TypeStruct, &[30, 5]));
    words.extend(op(Op::TypeArray, &[31, 30, 12]));
    words.extend(op(
        Op::TypePointer,
        &[33, StorageClass::StorageBuffer as u32, 31],
    ));
    words.extend(op(
        Op::Variable,
        &[33, 34, StorageClass::StorageBuffer as u32],
    ));
    words.extend(op(
        Op::TypePointer,
        &[35, StorageClass::StorageBuffer as u32, 30],
    ));
    words.extend(op(Op::Function, &[2, 1, 0, 3]));
    words.extend(op(Op::Label, &[40]));
    words.extend(op(Op::ArrayLength, &[7, 16, 24, 0]));
    words.extend(op(Op::AccessChain, &[26, 17, 24, 15]));
    words.extend(op(Op::Load, &[4, 18, 17]));
    words.extend(op(Op::Store, &[17, 18]));
    words.extend(inst(4427, &[5, 20, 11, 11, 11]));
    words.extend(inst(4463, &[8, 21, 11]));
    words.extend(op(Op::AccessChain, &[35, 36, 34, 15]));
    words.extend(op(Op::Load, &[5, 38, 36]));
    words.extend(op(Op::Return, &[]));
    words.extend(op(Op::FunctionEnd, &[]));
    words
}

#[test]
fn replicated_composites_fma_and_64bit_indexing_work_end_to_end() {
    let words = replicated_fma_64bit_module();
    let reflection = Reflection::parse(&words).expect("extension module reflects");
    assert_eq!(
        reflection.features,
        vec![
            "FMAKHR".to_owned(),
            "ReplicatedCompositesEXT".to_owned(),
            "Shader64BitIndexingEXT".to_owned(),
        ]
    );
    let disassembly = Disassembly::parse(&words).expect("extension module disassembles");
    let text = disassembly.text();
    for needle in [
        "Shader64BitIndexingEXT",
        "OpConstantCompositeReplicateEXT",
        "OpCompositeConstructReplicateEXT",
        "OpFmaKHR",
        "OpArrayLength",
    ] {
        assert!(text.contains(needle), "missing {needle} in:\n{text}");
    }

    let access = access::spirv(&words).expect("extension access parses");
    assert!(access.complete, "{access:?}");
    let first = Binding::new(BindingClass::UnorderedAccess, 0, 0);
    let second = Binding::new(BindingClass::UnorderedAccess, 0, 1);
    assert!(access.reads.contains(&first), "{access:?}");
    assert!(access.writes.contains(&first), "{access:?}");
    assert!(access.reads.contains(&second), "{access:?}");

    let traced = lampas_shader::trace::instrument(
        &words,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Compute { x: 0, y: 0, z: 0 }),
            capacity: 16,
            spec_id: None,
        },
    )
    .expect("extension trace instruments");
    let fma = traced
        .points
        .iter()
        .find(|point| point.result_id == 20)
        .expect("fma trace point");
    assert_eq!(fma.kind, TraceKind::Float32);
    assert!(fma.instruction.contains("OpFmaKHR"));
    let replicated = traced
        .points
        .iter()
        .find(|point| point.result_id == 21)
        .expect("replicated trace point");
    assert_eq!(replicated.kind, TraceKind::Float32);
    assert_eq!(replicated.components, 4);
    assert!(
        replicated
            .instruction
            .contains("OpCompositeConstructReplicateEXT")
    );
    assert!(
        traced
            .points
            .iter()
            .any(|point| point.result_id == 16 && point.kind == TraceKind::Uint64)
    );
    let traced_text = Disassembly::parse(&traced.spirv)
        .expect("traced extension module disassembles")
        .text();
    for needle in [
        "OpFmaKHR",
        "OpCompositeConstructReplicateEXT",
        "OpArrayLength",
    ] {
        assert!(
            traced_text.contains(needle),
            "missing {needle} after trace:\n{traced_text}"
        );
    }

    let counted = spirv_counts::instrument(&words, None).expect("extension counts instrument");
    let counted_text = Disassembly::parse(&counted.spirv)
        .expect("counted extension module disassembles")
        .text();
    for needle in [
        "OpConstantCompositeReplicateEXT",
        "OpCompositeConstructReplicateEXT",
        "OpFmaKHR",
        "OpArrayLength",
    ] {
        assert!(
            counted_text.contains(needle),
            "missing {needle} after counts:\n{counted_text}"
        );
    }

    let dynamic = access_trace::instrument(&words, ShaderStage::Compute, None, 16)
        .expect("extension dynamic access instruments");
    assert!(dynamic.sites >= 3, "{}", dynamic.sites);
    let dynamic_text = Disassembly::parse(&dynamic.spirv)
        .expect("dynamic extension module disassembles")
        .text();
    for needle in ["OpShiftRightLogical", "OpIEqual", "OpSelect"] {
        assert!(
            dynamic_text.contains(needle),
            "missing {needle} in checked 64-bit index code:\n{dynamic_text}"
        );
    }
}

fn raw_access_chain_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(op(Op::Capability, &[Capability::Shader as u32]));
    words.extend(op(Op::Capability, &[5414]));
    extension(&mut words, "SPV_NV_raw_access_chains");
    words.extend(op(Op::MemoryModel, &[0, 1]));
    entry_point(&mut words, ExecutionModel::GLCompute, &[22]);
    words.extend(op(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    words.extend(op(Op::Decorate, &[20, Decoration::Block as u32]));
    member_decoration(&mut words, 20, 0, Decoration::Offset, 0);
    words.extend(op(Op::Decorate, &[22, Decoration::DescriptorSet as u32, 0]));
    words.extend(op(Op::Decorate, &[22, Decoration::Binding as u32, 0]));
    words.extend(op(Op::TypeVoid, &[2]));
    words.extend(op(Op::TypeFunction, &[3, 2]));
    words.extend(op(Op::TypeInt, &[4, 32, 0]));
    words.extend(op(Op::Constant, &[4, 10, 0]));
    words.extend(op(Op::Constant, &[4, 11, 1]));
    words.extend(op(Op::Constant, &[4, 12, 4]));
    words.extend(op(Op::TypeStruct, &[20, 4]));
    words.extend(op(
        Op::TypePointer,
        &[21, StorageClass::StorageBuffer as u32, 20],
    ));
    words.extend(op(
        Op::Variable,
        &[21, 22, StorageClass::StorageBuffer as u32],
    ));
    words.extend(op(
        Op::TypePointer,
        &[24, StorageClass::StorageBuffer as u32, 4],
    ));
    words.extend(op(Op::Function, &[2, 1, 0, 3]));
    words.extend(op(Op::Label, &[40]));
    words.extend(inst(5398, &[24, 30, 22, 12, 11, 10]));
    words.extend(op(Op::Load, &[4, 31, 30]));
    words.extend(op(Op::Store, &[30, 31]));
    words.extend(op(Op::Return, &[]));
    words.extend(op(Op::FunctionEnd, &[]));
    words
}

#[test]
fn raw_access_chain_propagates_origins_through_analysis() {
    let words = raw_access_chain_module();
    let reflection = Reflection::parse(&words).expect("raw access chain module reflects");
    assert_eq!(reflection.features, vec!["RawAccessChainsNV".to_owned()]);
    let disassembly = Disassembly::parse(&words).expect("raw access chain module disassembles");
    assert!(disassembly.text().contains("OpRawAccessChainNV"));
    let access = access::spirv(&words).expect("raw access chain access parses");
    assert!(access.complete, "{access:?}");
    let key = Binding::new(BindingClass::UnorderedAccess, 0, 0);
    assert!(access.reads.contains(&key), "{access:?}");
    assert!(access.writes.contains(&key), "{access:?}");
    let dynamic = access_trace::instrument(&words, ShaderStage::Compute, None, 16)
        .expect("raw access chain dynamic access instruments");
    assert_eq!(dynamic.sites, 2, "{}", dynamic.sites);
    let dynamic_text = Disassembly::parse(&dynamic.spirv)
        .expect("traced raw access chain disassembles")
        .text();
    assert!(dynamic_text.contains("OpRawAccessChainNV"));
    let counted = spirv_counts::instrument(&words, None).expect("raw access chain counts");
    let counted_text = Disassembly::parse(&counted.spirv)
        .expect("counted raw access chain disassembles")
        .text();
    assert!(counted_text.contains("OpRawAccessChainNV"));
}

fn cooperative_maintenance_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    for capability in [
        Capability::Shader as u32,
        6022,
        5429,
        5430,
        5432,
        5438,
        4201,
    ] {
        words.extend(op(Op::Capability, &[capability]));
    }
    extension(&mut words, "SPV_KHR_cooperative_matrix");
    extension(&mut words, "SPV_EXT_cooperative_matrix_maintenance1");
    extension(&mut words, "SPV_ARM_cooperative_matrix_layouts");
    words.extend(op(Op::MemoryModel, &[0, 1]));
    entry_point(&mut words, ExecutionModel::GLCompute, &[28]);
    words.extend(op(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    words.extend(op(Op::Decorate, &[26, Decoration::Block as u32]));
    member_decoration(&mut words, 26, 0, Decoration::Offset, 0);
    words.extend(op(Op::Decorate, &[28, Decoration::DescriptorSet as u32, 0]));
    words.extend(op(Op::Decorate, &[28, Decoration::Binding as u32, 0]));
    words.extend(op(Op::Decorate, &[102, 5440]));

    words.extend(op(Op::TypeVoid, &[2]));
    words.extend(op(Op::TypeFunction, &[3, 2]));
    words.extend(op(Op::TypeInt, &[4, 32, 0]));
    words.extend(op(Op::TypeFloat, &[5, 32]));
    words.extend(op(Op::Constant, &[4, 10, 3]));
    words.extend(op(Op::Constant, &[4, 11, 8]));
    words.extend(op(Op::Constant, &[4, 12, 8]));
    words.extend(op(Op::Constant, &[4, 13, 0]));
    words.extend(op(Op::Constant, &[4, 14, 1]));
    words.extend(op(Op::Constant, &[4, 15, 2]));
    words.extend(op(Op::Constant, &[4, 16, 0]));
    words.extend(op(Op::Constant, &[4, 18, 4202]));
    words.extend(op(Op::Constant, &[4, 19, 4]));
    words.extend(op(Op::Constant, &[5, 29, 0x3f80_0000]));
    words.extend(op(Op::TypeCooperativeMatrixKHR, &[20, 5, 10, 11, 12, 13]));
    words.extend(op(Op::TypeCooperativeMatrixKHR, &[21, 5, 10, 11, 12, 14]));
    words.extend(op(Op::TypeCooperativeMatrixKHR, &[22, 5, 10, 11, 12, 15]));
    words.extend(op(Op::TypeVector, &[23, 4, 2]));
    words.extend(op(
        Op::TypePointer,
        &[24, StorageClass::StorageBuffer as u32, 4],
    ));
    words.extend(op(Op::TypeRuntimeArray, &[25, 4]));
    words.extend(op(Op::TypeStruct, &[26, 25]));
    words.extend(op(
        Op::TypePointer,
        &[27, StorageClass::StorageBuffer as u32, 26],
    ));
    words.extend(op(
        Op::Variable,
        &[27, 28, StorageClass::StorageBuffer as u32],
    ));
    words.extend(op(Op::TypeFunction, &[61, 5, 5, 5]));
    words.extend(op(Op::Function, &[5, 60, 0, 61]));
    words.extend(op(Op::FunctionParameter, &[5, 62]));
    words.extend(op(Op::FunctionParameter, &[5, 63]));
    words.extend(op(Op::Label, &[64]));
    words.extend(op(Op::ReturnValue, &[29]));
    words.extend(op(Op::FunctionEnd, &[]));

    words.extend(op(Op::Function, &[2, 1, 0, 3]));
    words.extend(op(Op::Label, &[100]));
    words.extend(op(Op::CooperativeMatrixLoadKHR, &[20, 101, 28, 18, 19]));
    words.extend(op(Op::CooperativeMatrixConvertNV, &[21, 102, 101]));
    words.extend(op(Op::CooperativeMatrixReduceNV, &[22, 103, 101, 1, 60]));
    words.extend(op(Op::CooperativeMatrixPerElementOpNV, &[22, 104, 103, 60]));
    words.extend(inst(5363, &[23, 105, 103, 16]));
    words.extend(op(Op::CooperativeMatrixStoreKHR, &[28, 104, 18, 19]));
    words.extend(op(Op::Return, &[]));
    words.extend(op(Op::FunctionEnd, &[]));
    words
}

#[test]
fn cooperative_matrix_maintenance_layout_and_coordinate_work() {
    let words = cooperative_maintenance_module();
    let reflection = Reflection::parse(&words).expect("maintenance module reflects");
    assert_eq!(
        reflection.features,
        vec![
            "CooperativeMatrixConversionsEXT".to_owned(),
            "CooperativeMatrixGetCoordinateEXT".to_owned(),
            "CooperativeMatrixKHR".to_owned(),
            "CooperativeMatrixLayoutsARM".to_owned(),
            "CooperativeMatrixPerElementOperationsEXT".to_owned(),
            "CooperativeMatrixReductionsEXT".to_owned(),
        ]
    );
    let disassembly = Disassembly::parse(&words).expect("maintenance module disassembles");
    let text = disassembly.text();
    for needle in [
        "CooperativeMatrixReductionsEXT",
        "CooperativeMatrixPerElementOperationsEXT",
        "OpCooperativeMatrixReduceEXT",
        "OpCooperativeMatrixPerElementOpEXT",
        "OpCooperativeMatrixConvertUseEXT",
        "OpCooperativeMatrixGetCoordinateEXT",
        "CooperativeMatrixTransposeEXT",
    ] {
        assert!(text.contains(needle), "missing {needle} in:\n{text}");
    }
    let access = access::spirv(&words).expect("maintenance module access parses");
    assert!(access.complete, "{access:?}");
    let key = Binding::new(BindingClass::UnorderedAccess, 0, 0);
    assert!(access.reads.contains(&key), "{access:?}");
    assert!(access.writes.contains(&key), "{access:?}");
    let dynamic = access_trace::instrument(&words, ShaderStage::Compute, None, 16)
        .expect("maintenance dynamic access instruments");
    assert_eq!(dynamic.sites, 2, "{}", dynamic.sites);
    let dynamic_text = Disassembly::parse(&dynamic.spirv)
        .expect("dynamic maintenance module disassembles")
        .text();
    for needle in [
        "OpCooperativeMatrixGetCoordinateEXT",
        "CooperativeMatrixTransposeEXT",
    ] {
        assert!(
            dynamic_text.contains(needle),
            "missing {needle} in:\n{dynamic_text}"
        );
    }
    let traced = lampas_shader::trace::instrument(
        &words,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Compute { x: 0, y: 0, z: 0 }),
            capacity: 16,
            spec_id: None,
        },
    )
    .expect("maintenance trace instruments");
    let coordinate = traced
        .points
        .iter()
        .find(|point| point.result_id == 105)
        .expect("coordinate trace point");
    assert_eq!(coordinate.kind, TraceKind::Uint32);
    assert_eq!(coordinate.components, 2);
    assert!(
        coordinate
            .instruction
            .contains("OpCooperativeMatrixGetCoordinateEXT")
    );
    let traced_text = Disassembly::parse(&traced.spirv)
        .expect("traced maintenance module disassembles")
        .text();
    for needle in [
        "OpCooperativeMatrixGetCoordinateEXT",
        "OpCooperativeMatrixReduceEXT",
    ] {
        assert!(
            traced_text.contains(needle),
            "missing {needle} after trace:\n{traced_text}"
        );
    }
}

fn cooperative_decode_vector_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    for capability in [Capability::Shader as u32, 6022, 5433, 5434, 5439, 5447] {
        words.extend(op(Op::Capability, &[capability]));
    }
    extension(&mut words, "SPV_KHR_cooperative_matrix");
    extension(&mut words, "SPV_NV_tensor_addressing");
    extension(&mut words, "SPV_NV_cooperative_matrix2");
    extension(&mut words, "SPV_NV_cooperative_matrix_decode_vector");
    words.extend(op(Op::MemoryModel, &[0, 1]));
    entry_point(&mut words, ExecutionModel::GLCompute, &[35]);
    words.extend(op(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    words.extend(op(Op::Decorate, &[35, Decoration::DescriptorSet as u32, 0]));
    words.extend(op(Op::Decorate, &[35, Decoration::Binding as u32, 0]));

    words.extend(op(Op::TypeVoid, &[2]));
    words.extend(op(Op::TypeInt, &[4, 32, 0]));
    words.extend(op(Op::TypeFloat, &[5, 32]));
    words.extend(op(Op::TypeVector, &[6, 5, 2]));
    words.extend(op(Op::Constant, &[4, 10, 0]));
    words.extend(op(Op::Constant, &[4, 11, 2]));
    words.extend(op(Op::Constant, &[4, 12, 3]));
    words.extend(op(Op::Constant, &[4, 13, 8]));
    words.extend(op(Op::Constant, &[4, 14, 8]));
    words.extend(op(Op::Constant, &[4, 15, 0]));
    words.extend(op(Op::Constant, &[4, 16, 2]));
    words.extend(op(Op::Constant, &[5, 17, 0x3f80_0000]));
    words.extend(op(Op::TypeCooperativeMatrixKHR, &[30, 5, 12, 13, 14, 15]));
    words.extend(op(Op::TypeCooperativeMatrixKHR, &[31, 5, 12, 13, 14, 16]));
    words.extend(inst(5370, &[32, 11, 10]));
    words.extend(op(
        Op::TypePointer,
        &[34, StorageClass::StorageBuffer as u32, 5],
    ));
    words.extend(op(
        Op::Variable,
        &[34, 35, StorageClass::StorageBuffer as u32],
    ));
    words.extend(op(Op::TypeFunction, &[41, 5]));
    words.extend(op(Op::Function, &[5, 40, 0, 41]));
    words.extend(op(Op::Label, &[47]));
    words.extend(op(Op::ReturnValue, &[17]));
    words.extend(op(Op::FunctionEnd, &[]));
    words.extend(op(Op::TypeFunction, &[45, 6]));
    words.extend(op(Op::Function, &[6, 43, 0, 45]));
    words.extend(op(Op::Label, &[48]));
    words.extend(op(Op::Undef, &[6, 46]));
    words.extend(op(Op::ReturnValue, &[46]));
    words.extend(op(Op::FunctionEnd, &[]));

    words.extend(op(Op::TypeFunction, &[3, 2]));
    words.extend(op(Op::Function, &[2, 1, 0, 3]));
    words.extend(op(Op::Label, &[100]));
    words.extend(inst(5372, &[32, 33]));
    words.extend(op(Op::Undef, &[30, 101]));
    words.extend(inst(5367, &[30, 110, 35, 101, 33, 0, 0x6, 40, 43]));
    words.extend(inst(5368, &[35, 110, 33, 0, 0]));
    words.extend(op(Op::Return, &[]));
    words.extend(op(Op::FunctionEnd, &[]));
    words
}

#[test]
fn cooperative_matrix_decode_vector_tensor_addressing_is_preserved() {
    let words = cooperative_decode_vector_module();
    let reflection = Reflection::parse(&words).expect("decode vector module reflects");
    assert_eq!(
        reflection.features,
        vec![
            "CooperativeMatrixBlockLoadsNV".to_owned(),
            "CooperativeMatrixDecodeVectorNV".to_owned(),
            "CooperativeMatrixKHR".to_owned(),
            "CooperativeMatrixTensorAddressingNV".to_owned(),
            "TensorAddressingNV".to_owned(),
        ]
    );
    let disassembly = Disassembly::parse(&words).expect("decode vector module disassembles");
    let text = disassembly.text();
    for needle in [
        "OpCooperativeMatrixLoadTensorNV",
        "OpCooperativeMatrixStoreTensorNV",
        "DecodeVectorFunc",
        "OpTypeTensorLayoutNV",
        "OpCreateTensorLayoutNV",
    ] {
        assert!(text.contains(needle), "missing {needle} in:\n{text}");
    }
    let access = access::spirv(&words).expect("decode vector access parses");
    assert!(access.complete, "{access:?}");
    let key = Binding::new(BindingClass::UnorderedAccess, 0, 0);
    assert!(access.reads.contains(&key), "{access:?}");
    assert!(access.writes.contains(&key), "{access:?}");
    let dynamic = access_trace::instrument(&words, ShaderStage::Compute, None, 16)
        .expect("decode vector dynamic access instruments");
    assert_eq!(dynamic.sites, 2, "{}", dynamic.sites);
    let dynamic_text = Disassembly::parse(&dynamic.spirv)
        .expect("dynamic decode vector module disassembles")
        .text();
    for needle in [
        "OpCooperativeMatrixLoadTensorNV",
        "OpCooperativeMatrixStoreTensorNV",
        "DecodeVectorFunc",
    ] {
        assert!(
            dynamic_text.contains(needle),
            "missing {needle} after dynamic access:\n{dynamic_text}"
        );
    }
    let counted = spirv_counts::instrument(&words, None).expect("decode vector counts instrument");
    let counted_text = Disassembly::parse(&counted.spirv)
        .expect("counted decode vector module disassembles")
        .text();
    assert!(counted_text.contains("DecodeVectorFunc"));
    assert!(counted_text.contains("OpCooperativeMatrixLoadTensorNV"));
    let traced = lampas_shader::trace::instrument(
        &words,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Compute { x: 0, y: 0, z: 0 }),
            capacity: 16,
            spec_id: None,
        },
    )
    .expect("decode vector trace instruments");
    let traced_text = Disassembly::parse(&traced.spirv)
        .expect("traced decode vector module disassembles")
        .text();
    assert!(traced_text.contains("DecodeVectorFunc"));
    assert!(traced_text.contains("OpCooperativeMatrixLoadTensorNV"));
}
