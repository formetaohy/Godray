use lampas_shader::{ArrayShape, BindingKind, Disassembly, Error, Reflection, ShaderStage};
use rspirv::spirv::{Capability, Decoration, ExecutionMode, Op, StorageClass};

const HEADER: [u32; 5] = [0x0723_0203, 0x0001_0000, 0, 100, 0];

fn inst(op: Op, operands: &[u32]) -> Vec<u32> {
    let mut words = vec![((operands.len() as u32 + 1) << 16) | op as u32];
    words.extend_from_slice(operands);
    words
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

fn entry_module(model: u32, name: &str, interface: &[u32]) -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut operands = vec![model, 1];
    operands.extend(pack_name(name));
    operands.extend_from_slice(interface);
    words.extend(inst(Op::EntryPoint, &operands));
    words
}

fn name_instruction(target: u32, name: &str) -> Vec<u32> {
    let mut operands = vec![target];
    operands.extend(pack_name(name));
    inst(Op::Name, &operands)
}

fn entry_module_without_memory_model() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words
}

fn entry_module_without_entry_point() -> Vec<u32> {
    let mut words = entry_module_without_memory_model();
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    words
}

#[test]
fn reflection_and_disassembly_reject_malformed_or_incomplete_modules() {
    assert!(matches!(Reflection::parse(&[]), Err(Error::Empty)));
    assert!(matches!(Disassembly::parse(&[]), Err(Error::Empty)));
    let bad_magic = [0x0302_2307, 0x0001_0000, 0, 2, 0];
    assert!(matches!(
        Reflection::parse(&bad_magic),
        Err(Error::Parse(_))
    ));
    assert!(matches!(
        Disassembly::parse(&bad_magic),
        Err(Error::Parse(_))
    ));
    let truncated = [0x0723_0203, 0x0001_0000, 0];
    assert!(matches!(
        Reflection::parse(&truncated),
        Err(Error::Parse(_))
    ));
    assert!(matches!(
        Reflection::parse(&entry_module_without_memory_model()),
        Err(Error::NoMemoryModel)
    ));
    assert!(matches!(
        Reflection::parse(&entry_module_without_entry_point()),
        Err(Error::NoEntryPoint)
    ));
}

#[test]
fn reflection_maps_entry_points_stages_interfaces_and_workgroup_sizes() {
    let stages = [
        (0_u32, ShaderStage::Vertex),
        (1, ShaderStage::TessellationControl),
        (2, ShaderStage::TessellationEvaluation),
        (3, ShaderStage::Geometry),
        (4, ShaderStage::Fragment),
        (5, ShaderStage::Compute),
        (6, ShaderStage::Compute),
        (5267, ShaderStage::Task),
        (5268, ShaderStage::Mesh),
        (5313, ShaderStage::RayGeneration),
        (5314, ShaderStage::Intersection),
        (5315, ShaderStage::AnyHit),
        (5316, ShaderStage::ClosestHit),
        (5317, ShaderStage::Miss),
        (5318, ShaderStage::Callable),
        (5364, ShaderStage::Task),
        (5365, ShaderStage::Mesh),
    ];
    for (model, stage) in stages {
        let reflection = Reflection::parse(&entry_module(model, "main", &[])).unwrap();
        assert_eq!(reflection.entry_points.len(), 1);
        let entry = &reflection.entry_points[0];
        assert_eq!(entry.name, "main");
        assert_eq!(entry.stage, stage, "model {model}");
        assert_eq!(entry.workgroup_size, [0, 0, 0]);
        assert!(entry.interface.is_empty());
        assert!(reflection.bindings.is_empty());
        assert_eq!(reflection.push_constant_bytes, 0);
        assert_eq!(reflection.bindings_of(0).unwrap().len(), 0);
        assert!(reflection.bindings_of(1).is_none());
    }

    let mut words = entry_module(5, "main", &[5, 7]);
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 8, 4, 2],
    ));
    let reflection = Reflection::parse(&words).unwrap();
    let entry = &reflection.entry_points[0];
    assert_eq!(entry.workgroup_size, [8, 4, 2]);
    assert_eq!(entry.interface, vec![5, 7]);

    let mut words = entry_module(4, "shade-pixel", &[]);
    words.extend(inst(Op::TypeInt, &[2, 32, 0]));
    words.extend(inst(Op::Constant, &[2, 3, 16]));
    words.extend(inst(Op::Constant, &[2, 4, 1]));
    words.extend(inst(Op::Constant, &[2, 5, 1]));
    words.extend(inst(
        Op::ExecutionModeId,
        &[1, ExecutionMode::LocalSizeId as u32, 3, 4, 5],
    ));
    let reflection = Reflection::parse(&words).unwrap();
    assert_eq!(reflection.entry_points[0].name, "shade-pixel");
    assert_eq!(reflection.entry_points[0].stage, ShaderStage::Fragment);
    assert_eq!(reflection.entry_points[0].workgroup_size, [16, 1, 1]);

    let mut compute = entry_module(5, "main", &[]);
    compute.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    let text = Disassembly::parse(&compute).unwrap().text();
    assert!(text.contains("OpEntryPoint"));
    assert!(text.contains("GLCompute"));
    assert!(text.contains("main"));
}

#[test]
fn reflection_collects_buffer_push_constant_and_array_bindings() {
    let mut words = entry_module(5, "main", &[5, 8, 11, 18, 21]);
    words.extend(name_instruction(5, "ubo"));
    words.extend(name_instruction(8, "buffer"));
    words.extend(inst(Op::TypeInt, &[2, 32, 0]));
    words.extend(inst(Op::TypeStruct, &[3, 2]));
    words.extend(inst(Op::TypePointer, &[4, StorageClass::Uniform as u32, 3]));
    words.extend(inst(Op::Variable, &[4, 5, StorageClass::Uniform as u32]));
    words.extend(inst(Op::TypeStruct, &[6, 2]));
    words.extend(inst(
        Op::TypePointer,
        &[7, StorageClass::StorageBuffer as u32, 6],
    ));
    words.extend(inst(
        Op::Variable,
        &[7, 8, StorageClass::StorageBuffer as u32],
    ));
    words.extend(inst(Op::TypeStruct, &[9, 2]));
    words.extend(inst(
        Op::TypePointer,
        &[10, StorageClass::StorageBuffer as u32, 9],
    ));
    words.extend(inst(
        Op::Variable,
        &[10, 11, StorageClass::StorageBuffer as u32],
    ));
    words.extend(inst(Op::TypeStruct, &[12, 2, 2]));
    words.extend(inst(
        Op::TypePointer,
        &[13, StorageClass::PushConstant as u32, 12],
    ));
    words.extend(inst(
        Op::Variable,
        &[13, 14, StorageClass::PushConstant as u32],
    ));
    words.extend(inst(Op::Constant, &[2, 15, 4]));
    words.extend(inst(Op::TypeArray, &[16, 3, 15]));
    words.extend(inst(
        Op::TypePointer,
        &[17, StorageClass::StorageBuffer as u32, 16],
    ));
    words.extend(inst(
        Op::Variable,
        &[17, 18, StorageClass::StorageBuffer as u32],
    ));
    words.extend(inst(Op::TypeRuntimeArray, &[19, 3]));
    words.extend(inst(
        Op::TypePointer,
        &[20, StorageClass::StorageBuffer as u32, 19],
    ));
    words.extend(inst(
        Op::Variable,
        &[20, 21, StorageClass::StorageBuffer as u32],
    ));

    words.extend(inst(
        Op::Decorate,
        &[5, Decoration::DescriptorSet as u32, 0],
    ));
    words.extend(inst(Op::Decorate, &[5, Decoration::Binding as u32, 2]));
    words.extend(inst(
        Op::MemberDecorate,
        &[3, 0, Decoration::Offset as u32, 0],
    ));
    words.extend(inst(
        Op::Decorate,
        &[8, Decoration::DescriptorSet as u32, 1],
    ));
    words.extend(inst(Op::Decorate, &[8, Decoration::Binding as u32, 0]));
    words.extend(inst(
        Op::MemberDecorate,
        &[6, 0, Decoration::Offset as u32, 0],
    ));
    words.extend(inst(
        Op::Decorate,
        &[11, Decoration::DescriptorSet as u32, 2],
    ));
    words.extend(inst(Op::Decorate, &[11, Decoration::Binding as u32, 1]));
    words.extend(inst(
        Op::MemberDecorate,
        &[9, 0, Decoration::Offset as u32, 0],
    ));
    words.extend(inst(
        Op::MemberDecorate,
        &[9, 0, Decoration::NonWritable as u32],
    ));
    words.extend(inst(
        Op::MemberDecorate,
        &[12, 0, Decoration::Offset as u32, 0],
    ));
    words.extend(inst(
        Op::MemberDecorate,
        &[12, 1, Decoration::Offset as u32, 16],
    ));
    words.extend(inst(
        Op::Decorate,
        &[18, Decoration::DescriptorSet as u32, 2],
    ));
    words.extend(inst(Op::Decorate, &[18, Decoration::Binding as u32, 0]));
    words.extend(inst(
        Op::Decorate,
        &[21, Decoration::DescriptorSet as u32, 3],
    ));
    words.extend(inst(Op::Decorate, &[21, Decoration::Binding as u32, 0]));

    let reflection = Reflection::parse(&words).unwrap();
    assert_eq!(reflection.push_constant_bytes, 20);
    assert_eq!(reflection.bindings.len(), 5);
    let variables: Vec<u32> = reflection
        .bindings
        .iter()
        .map(|binding| binding.variable)
        .collect();
    assert_eq!(variables, vec![5, 8, 18, 11, 21]);
    let visible: Vec<u32> = reflection
        .bindings_of(0)
        .unwrap()
        .iter()
        .map(|binding| binding.variable)
        .collect();
    assert_eq!(visible, variables);
    assert!(reflection.bindings_of(1).is_none());

    let ubo = &reflection.bindings[0];
    assert_eq!((ubo.group, ubo.binding), (0, 2));
    assert_eq!(ubo.name, "ubo");
    assert_eq!(ubo.kind, BindingKind::UniformBuffer);
    assert!(ubo.kind.buffered());
    assert_eq!(ubo.array, ArrayShape::Scalar);
    assert_eq!(ubo.buffer_size, Some(4));

    let mutable = &reflection.bindings[1];
    assert_eq!((mutable.group, mutable.binding), (1, 0));
    assert_eq!(mutable.name, "buffer");
    assert_eq!(
        mutable.kind,
        BindingKind::StorageBuffer { read_only: false }
    );
    assert!(mutable.kind.buffered());
    assert_eq!(mutable.buffer_size, Some(4));

    let fixed = &reflection.bindings[2];
    assert_eq!(fixed.array, ArrayShape::Fixed(4));
    assert_eq!(fixed.kind, BindingKind::StorageBuffer { read_only: false });
    assert_eq!(fixed.buffer_size, Some(4));

    let readonly = &reflection.bindings[3];
    assert_eq!(
        readonly.kind,
        BindingKind::StorageBuffer { read_only: true }
    );
    assert_eq!(readonly.buffer_size, Some(4));

    let runtime = &reflection.bindings[4];
    assert_eq!(runtime.array, ArrayShape::Runtime);
    assert_eq!(
        runtime.kind,
        BindingKind::StorageBuffer { read_only: false }
    );

    let mut unsupported = entry_module(5, "main", &[]);
    unsupported.extend(inst(Op::TypeInt, &[2, 32, 0]));
    unsupported.extend(inst(Op::TypeSampler, &[3]));
    unsupported.extend(inst(
        Op::TypePointer,
        &[4, StorageClass::PushConstant as u32, 3],
    ));
    unsupported.extend(inst(
        Op::Variable,
        &[4, 5, StorageClass::PushConstant as u32],
    ));
    assert!(matches!(
        Reflection::parse(&unsupported),
        Err(Error::UnsupportedLayout { type_id: 3 })
    ));
}

#[test]
fn reflection_classifies_resource_bindings_and_comparison_samplers() {
    let mut words = entry_module(5, "main", &[7, 10, 13, 15, 18, 21]);
    words.extend(name_instruction(7, "combined"));
    words.extend(name_instruction(10, "image"));
    words.extend(name_instruction(13, "sampler"));
    words.extend(name_instruction(18, "as"));
    words.extend(name_instruction(15, "plain_sampler"));
    words.extend(name_instruction(21, "storage"));

    words.extend(inst(Op::TypeFloat, &[3, 32]));
    words.extend(inst(Op::TypeImage, &[4, 3, 1, 1, 1, 1, 1, 0]));
    words.extend(inst(Op::TypeSampledImage, &[5, 4]));
    words.extend(inst(
        Op::TypePointer,
        &[6, StorageClass::UniformConstant as u32, 5],
    ));
    words.extend(inst(
        Op::Variable,
        &[6, 7, StorageClass::UniformConstant as u32],
    ));
    words.extend(inst(Op::TypeImage, &[8, 3, 1, 0, 0, 0, 1, 0]));
    words.extend(inst(
        Op::TypePointer,
        &[9, StorageClass::UniformConstant as u32, 8],
    ));
    words.extend(inst(
        Op::Variable,
        &[9, 10, StorageClass::UniformConstant as u32],
    ));
    words.extend(inst(Op::TypeSampler, &[11]));
    words.extend(inst(
        Op::TypePointer,
        &[12, StorageClass::UniformConstant as u32, 11],
    ));
    words.extend(inst(
        Op::Variable,
        &[12, 13, StorageClass::UniformConstant as u32],
    ));
    words.extend(inst(
        Op::Variable,
        &[12, 15, StorageClass::UniformConstant as u32],
    ));
    words.extend(inst(Op::TypeAccelerationStructureKHR, &[16]));
    words.extend(inst(
        Op::TypePointer,
        &[17, StorageClass::UniformConstant as u32, 16],
    ));
    words.extend(inst(
        Op::Variable,
        &[17, 18, StorageClass::UniformConstant as u32],
    ));
    words.extend(inst(Op::TypeImage, &[19, 3, 1, 0, 0, 0, 2, 0]));
    words.extend(inst(
        Op::TypePointer,
        &[20, StorageClass::UniformConstant as u32, 19],
    ));
    words.extend(inst(
        Op::Variable,
        &[20, 21, StorageClass::UniformConstant as u32],
    ));
    words.extend(inst(Op::TypeImage, &[22, 3, 1, 1, 0, 0, 1, 0]));
    words.extend(inst(Op::TypeSampledImage, &[23, 22]));
    words.extend(inst(Op::TypeVoid, &[24]));
    words.extend(inst(Op::TypeFunction, &[25, 24]));

    for (variable, binding) in [(7, 0), (10, 1), (13, 2), (18, 3), (15, 4), (21, 5)] {
        words.extend(inst(
            Op::Decorate,
            &[variable, Decoration::DescriptorSet as u32, 0],
        ));
        words.extend(inst(
            Op::Decorate,
            &[variable, Decoration::Binding as u32, binding],
        ));
    }
    words.extend(inst(Op::Decorate, &[21, Decoration::NonWritable as u32]));

    words.extend(inst(Op::Function, &[24, 1, 0, 25]));
    words.extend(inst(Op::Label, &[26]));
    words.extend(inst(Op::Load, &[11, 27, 13]));
    words.extend(inst(Op::Load, &[8, 28, 10]));
    words.extend(inst(Op::SampledImage, &[23, 29, 28, 27]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));

    let reflection = Reflection::parse(&words).unwrap();
    assert_eq!(reflection.bindings.len(), 6);
    let expected_kinds = [
        (
            BindingKind::SampledImage {
                depth: true,
                arrayed: true,
                multisampled: true,
                combined: true,
            },
            "combined",
        ),
        (
            BindingKind::SampledImage {
                depth: false,
                arrayed: false,
                multisampled: false,
                combined: false,
            },
            "image",
        ),
        (BindingKind::Sampler { comparison: true }, "sampler"),
        (BindingKind::AccelerationStructure, "as"),
        (BindingKind::Sampler { comparison: false }, "plain_sampler"),
        (BindingKind::StorageImage { read_only: true }, "storage"),
    ];
    for (binding, (kind, name)) in reflection.bindings.iter().zip(expected_kinds) {
        assert_eq!(binding.kind, kind);
        assert_eq!(binding.name, name);
        assert_eq!(binding.array, ArrayShape::Scalar);
        assert_eq!(binding.buffer_size, None);
        assert!(!binding.kind.buffered());
    }
    let order: Vec<(u32, u32)> = reflection
        .bindings
        .iter()
        .map(|binding| (binding.group, binding.binding))
        .collect();
    assert_eq!(order, vec![(0, 0), (0, 1), (0, 2), (0, 3), (0, 4), (0, 5)]);
}

fn raw_inst(opcode: u32, operands: &[u32]) -> Vec<u32> {
    let mut words = vec![((operands.len() as u32 + 1) << 16) | opcode];
    words.extend_from_slice(operands);
    words
}

#[test]
fn reflection_and_disassembly_accept_newer_spirv_instructions_and_enumerants() {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::Capability, &[5454]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![5, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    words.extend(inst(Op::ExecutionMode, &[1, 4507]));
    words.extend(inst(Op::Decorate, &[4, 5440]));
    words.extend(inst(Op::Decorate, &[4, Decoration::BuiltIn as u32, 5190]));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeFunction, &[3, 2]));
    words.extend(inst(Op::TypeInt, &[4, 32, 0]));
    words.extend(inst(Op::Constant, &[4, 5, 1]));
    words.extend(raw_inst(5387, &[6, 4, 5, 5, 5]));
    words.extend(raw_inst(5147, &[4, 7, 0x1234]));
    words.extend(inst(Op::Function, &[2, 1, 0, 3]));
    words.extend(inst(Op::Label, &[8]));
    words.extend(raw_inst(5451, &[4, 9, 5, 5, 7]));
    words.extend(raw_inst(5454, &[5, 5, 5, 5]));
    words.extend(raw_inst(5121, &[5, 5]));
    words.extend(inst(Op::Label, &[10]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));

    let reflection = Reflection::parse(&words).unwrap();
    assert_eq!(reflection.entry_points.len(), 1);
    assert_eq!(reflection.entry_points[0].stage, ShaderStage::Compute);
    assert_eq!(reflection.entry_points[0].workgroup_size, [1, 1, 1]);

    let text = Disassembly::parse(&words).unwrap().text();
    assert!(text.contains("OpEntryPoint"));
    assert!(text.contains("OpFunction"));
    assert!(text.contains("OpUnreachable"));
}

#[test]
fn reflection_and_disassembly_accept_early_and_late_fragment_tests() {
    let mut words = entry_module(4, "main", &[]);
    words.extend(inst(Op::Capability, &[5453]));
    words.extend(inst(Op::ExecutionMode, &[1, 5452]));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeFunction, &[3, 2]));
    words.extend(inst(Op::Function, &[2, 1, 0, 3]));
    words.extend(inst(Op::Label, &[4]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    let reflection = Reflection::parse(&words).unwrap();
    assert_eq!(reflection.entry_points.len(), 1);
    assert_eq!(reflection.entry_points[0].stage, ShaderStage::Fragment);
    let text = Disassembly::parse(&words).unwrap().text();
    assert!(text.contains("OpEntryPoint"));
    assert!(text.contains("Fragment"));
}

fn member_name_instruction(target: u32, member: u32, name: &str) -> Vec<u32> {
    let mut operands = vec![target, member];
    operands.extend(pack_name(name));
    inst(Op::MemberName, &operands)
}

#[test]
fn reflection_decodes_buffer_and_push_constant_layouts_and_values() {
    use lampas_shader::{LayoutType, LayoutValue, ScalarKind, ScalarType};
    let mut words = entry_module(4, "main", &[17, 42]);
    words.extend(name_instruction(15, "Params"));
    words.extend(name_instruction(40, "Push"));
    words.extend(member_name_instruction(15, 0, "world"));
    words.extend(member_name_instruction(15, 1, "tint"));
    words.extend(member_name_instruction(15, 2, "values"));
    words.extend(member_name_instruction(40, 0, "near"));
    words.extend(member_name_instruction(40, 1, "far"));
    words.extend(inst(Op::TypeFloat, &[10, 32]));
    words.extend(inst(Op::TypeInt, &[20, 32, 0]));
    words.extend(inst(Op::Constant, &[20, 21, 3]));
    words.extend(inst(Op::TypeVector, &[12, 10, 4]));
    words.extend(inst(Op::TypeMatrix, &[13, 12, 4]));
    words.extend(inst(Op::TypeArray, &[14, 10, 21]));
    words.extend(inst(Op::TypeStruct, &[15, 13, 12, 14]));
    words.extend(inst(
        Op::TypePointer,
        &[16, StorageClass::Uniform as u32, 15],
    ));
    words.extend(inst(Op::Variable, &[16, 17, StorageClass::Uniform as u32]));
    words.extend(inst(
        Op::Decorate,
        &[17, Decoration::DescriptorSet as u32, 0],
    ));
    words.extend(inst(Op::Decorate, &[17, Decoration::Binding as u32, 0]));
    words.extend(inst(Op::Decorate, &[14, Decoration::ArrayStride as u32, 4]));
    words.extend(inst(
        Op::MemberDecorate,
        &[15, 0, Decoration::Offset as u32, 0],
    ));
    words.extend(inst(
        Op::MemberDecorate,
        &[15, 0, Decoration::MatrixStride as u32, 16],
    ));
    words.extend(inst(
        Op::MemberDecorate,
        &[15, 0, Decoration::ColMajor as u32],
    ));
    words.extend(inst(
        Op::MemberDecorate,
        &[15, 1, Decoration::Offset as u32, 64],
    ));
    words.extend(inst(
        Op::MemberDecorate,
        &[15, 2, Decoration::Offset as u32, 80],
    ));
    words.extend(inst(Op::TypeStruct, &[40, 12, 12]));
    words.extend(inst(
        Op::MemberDecorate,
        &[40, 0, Decoration::Offset as u32, 0],
    ));
    words.extend(inst(
        Op::MemberDecorate,
        &[40, 1, Decoration::Offset as u32, 16],
    ));
    words.extend(inst(
        Op::TypePointer,
        &[41, StorageClass::PushConstant as u32, 40],
    ));
    words.extend(inst(
        Op::Variable,
        &[41, 42, StorageClass::PushConstant as u32],
    ));
    let reflection = Reflection::parse(&words).unwrap();
    let binding = &reflection.bindings[0];
    let layout = binding.layout.as_ref().unwrap();
    assert_eq!(layout.size(), 96);
    let members = layout.members();
    assert_eq!(members.len(), 3);
    assert_eq!(members[0].name, "world");
    assert_eq!(members[0].offset, 0);
    assert_eq!(
        members[0].ty,
        LayoutType::Matrix {
            scalar: ScalarType {
                kind: ScalarKind::Float,
                width: 32
            },
            rows: 4,
            columns: 4,
            stride: 16,
            row_major: false,
        }
    );
    assert_eq!(members[1].name, "tint");
    assert_eq!(members[1].offset, 64);
    assert_eq!(
        members[1].ty,
        LayoutType::Vector {
            scalar: ScalarType {
                kind: ScalarKind::Float,
                width: 32
            },
            count: 4,
        }
    );
    assert_eq!(members[2].name, "values");
    assert_eq!(members[2].offset, 80);
    assert_eq!(
        members[2].ty,
        LayoutType::Array {
            element: Box::new(LayoutType::Scalar(ScalarType {
                kind: ScalarKind::Float,
                width: 32
            })),
            length: Some(3),
            stride: 4,
        }
    );
    let mut bytes = vec![0u8; 96];
    for index in 0..24u32 {
        let offset = index as usize * 4;
        bytes[offset..offset + 4].copy_from_slice(&((index + 1) as f32).to_le_bytes());
    }
    let LayoutValue::Struct(values) = layout.decode(&bytes) else {
        panic!("expected struct");
    };
    let LayoutValue::Matrix(rows) = &values[0].1 else {
        panic!("expected matrix");
    };
    assert_eq!(
        rows[0],
        LayoutValue::Vector(vec![
            LayoutValue::Float(1.0),
            LayoutValue::Float(5.0),
            LayoutValue::Float(9.0),
            LayoutValue::Float(13.0),
        ])
    );
    assert_eq!(
        values[1].1,
        LayoutValue::Vector(vec![
            LayoutValue::Float(17.0),
            LayoutValue::Float(18.0),
            LayoutValue::Float(19.0),
            LayoutValue::Float(20.0),
        ])
    );
    assert_eq!(
        values[2].1,
        LayoutValue::Array {
            values: vec![
                LayoutValue::Float(21.0),
                LayoutValue::Float(22.0),
                LayoutValue::Float(23.0),
            ],
            total: 3,
        }
    );
    assert_eq!(reflection.push_constant_blocks.len(), 1);
    let push = &reflection.push_constant_blocks[0];
    assert_eq!(push.name, "");
    assert_eq!(push.bank, 0);
    assert_eq!(push.member_offset, 0);
    let push_layout = push.layout.as_ref().unwrap();
    assert_eq!(push_layout.members().len(), 2);
    assert_eq!(push_layout.members()[0].name, "near");
    assert_eq!(push_layout.members()[1].name, "far");
    assert_eq!(push_layout.members()[1].offset, 16);
}

#[test]
fn reflection_reads_push_constant_bank_and_member_offset_decorations() {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(
        Op::Capability,
        &[Capability::PushConstantBanksNV as u32],
    ));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![1, 5];
    entry.extend(pack_name("main"));
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[5, ExecutionMode::OriginUpperLeft as u32],
    ));
    words.extend(inst(Op::Decorate, &[3, Decoration::Block as u32]));
    words.extend(inst(Op::Decorate, &[9, Decoration::BankNV as u32, 3]));
    words.extend(inst(
        Op::Decorate,
        &[9, Decoration::MemberOffsetNV as u32, 64],
    ));
    words.extend(inst(
        Op::MemberDecorate,
        &[3, 0, Decoration::Offset as u32, 0],
    ));
    words.extend(inst(
        Op::MemberDecorate,
        &[3, 1, Decoration::Offset as u32, 16],
    ));
    words.extend(inst(Op::TypeVoid, &[1]));
    words.extend(inst(Op::TypeFunction, &[2, 1]));
    words.extend(inst(Op::TypeFloat, &[6, 32]));
    words.extend(inst(Op::TypeVector, &[7, 6, 4]));
    words.extend(inst(Op::TypeStruct, &[3, 7, 7]));
    words.extend(inst(
        Op::TypePointer,
        &[8, StorageClass::PushConstant as u32, 3],
    ));
    words.extend(inst(
        Op::Variable,
        &[8, 9, StorageClass::PushConstant as u32],
    ));
    words.extend(inst(Op::Function, &[5, 1, 0, 2]));
    words.extend(inst(Op::Label, &[4]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    let reflection = Reflection::parse(&words).unwrap();
    assert_eq!(reflection.push_constant_bytes, 96);
    let block = &reflection.push_constant_blocks[0];
    assert_eq!(block.bank, 3);
    assert_eq!(block.member_offset, 64);
    let layout = block.layout.as_ref().unwrap();
    assert_eq!(layout.size(), 32);
}

#[test]
fn reflection_tracks_untyped_descriptor_heap_bindings_and_layouts() {
    use lampas_shader::{HeapKind, WriteMode};
    use rspirv::spirv::BuiltIn;

    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(
        Op::Capability,
        &[Capability::DescriptorHeapEXT as u32],
    ));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![5, 1];
    entry.extend(pack_name("main"));
    entry.extend([10, 13]);
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    words.extend(inst(
        Op::Decorate,
        &[
            10,
            Decoration::BuiltIn as u32,
            BuiltIn::ResourceHeapEXT as u32,
        ],
    ));
    words.extend(inst(
        Op::Decorate,
        &[
            13,
            Decoration::BuiltIn as u32,
            BuiltIn::SamplerHeapEXT as u32,
        ],
    ));
    words.extend(name_instruction(10, "resource_heap"));
    words.extend(name_instruction(13, "sampler_heap"));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeInt, &[3, 32, 0]));
    words.extend(inst(Op::TypeFloat, &[4, 32]));
    words.extend(inst(Op::Constant, &[3, 5, 0]));
    words.extend(inst(
        Op::TypeUntypedPointerKHR,
        &[6, StorageClass::UniformConstant as u32],
    ));
    words.extend(inst(
        Op::TypeUntypedPointerKHR,
        &[7, StorageClass::StorageBuffer as u32],
    ));
    words.extend(inst(
        Op::TypeBufferEXT,
        &[8, StorageClass::StorageBuffer as u32],
    ));
    words.extend(inst(Op::TypeRuntimeArray, &[9, 8]));
    words.extend(inst(
        Op::UntypedVariableKHR,
        &[6, 10, StorageClass::UniformConstant as u32],
    ));
    words.extend(inst(Op::TypeSampler, &[11]));
    words.extend(inst(Op::TypeRuntimeArray, &[12, 11]));
    words.extend(inst(
        Op::UntypedVariableKHR,
        &[6, 13, StorageClass::UniformConstant as u32],
    ));
    words.extend(inst(Op::TypeStruct, &[14, 3]));
    words.extend(inst(Op::TypeFunction, &[15, 2]));
    words.extend(inst(Op::TypeImage, &[22, 4, 1, 0, 0, 0, 2, 0]));
    words.extend(inst(Op::TypeRuntimeArray, &[21, 22]));
    words.extend(inst(Op::Function, &[2, 1, 0, 15]));
    words.extend(inst(Op::Label, &[24]));
    words.extend(inst(Op::UntypedAccessChainKHR, &[6, 25, 9, 10, 5]));
    words.extend(inst(Op::BufferPointerEXT, &[7, 26, 25]));
    words.extend(inst(Op::UntypedAccessChainKHR, &[7, 27, 14, 26, 5]));
    words.extend(inst(Op::Load, &[3, 28, 27]));
    words.extend(inst(Op::Store, &[27, 5]));
    words.extend(inst(Op::UntypedAccessChainKHR, &[6, 29, 12, 13, 5]));
    words.extend(inst(Op::Load, &[11, 30, 29]));
    words.extend(inst(Op::UntypedAccessChainKHR, &[6, 31, 21, 10, 5]));
    words.extend(inst(Op::Load, &[22, 32, 31]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));

    let reflection = Reflection::parse(&words).unwrap();
    assert!(reflection.heap_complete, "{:?}", reflection.heap_bindings);
    assert!(reflection.bindings.is_empty());
    assert_eq!(reflection.heap_bindings.len(), 3);
    let buffers: Vec<_> = reflection
        .heap_bindings
        .iter()
        .filter(|binding| {
            binding.heap == HeapKind::Resource
                && matches!(binding.kind, BindingKind::StorageBuffer { .. })
        })
        .collect();
    assert_eq!(buffers.len(), 1);
    let buffer = buffers[0];
    assert_eq!(buffer.name, "resource_heap");
    assert_eq!(buffer.kind, BindingKind::StorageBuffer { read_only: false });
    assert_eq!(buffer.write_mode, WriteMode::General);
    assert_eq!(buffer.layout.as_ref().unwrap().size(), 4);
    let image = reflection
        .heap_bindings
        .iter()
        .find(|binding| {
            binding.name == "resource_heap"
                && matches!(binding.kind, BindingKind::StorageImage { .. })
        })
        .expect("resource heap storage image binding");
    assert_eq!(image.kind, BindingKind::StorageImage { read_only: true });
    let sampler = reflection
        .heap_bindings
        .iter()
        .find(|binding| binding.heap == HeapKind::Sampler)
        .expect("sampler heap binding");
    assert_eq!(sampler.kind, BindingKind::Sampler { comparison: false });
    assert_eq!(reflection.heap_bindings_of(0).unwrap().len(), 3);
}

#[test]
fn reflection_handles_descriptor_heap_annotations_sized_layouts_and_comparison_samplers() {
    use lampas_shader::HeapKind;
    use rspirv::spirv::BuiltIn;

    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(
        Op::Capability,
        &[Capability::DescriptorHeapEXT as u32],
    ));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![5, 1];
    entry.extend(pack_name("main"));
    entry.extend([10, 13]);
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    words.extend(inst(
        Op::Decorate,
        &[
            10,
            Decoration::BuiltIn as u32,
            BuiltIn::ResourceHeapEXT as u32,
        ],
    ));
    words.extend(inst(
        Op::Decorate,
        &[
            13,
            Decoration::BuiltIn as u32,
            BuiltIn::SamplerHeapEXT as u32,
        ],
    ));
    words.extend(inst(Op::DecorateId, &[41, 5124, 43]));
    words.extend(inst(Op::MemberDecorateIdEXT, &[40, 0, 5125, 45]));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeInt, &[3, 32, 0]));
    words.extend(inst(Op::TypeFloat, &[4, 32]));
    words.extend(inst(Op::Constant, &[3, 5, 0]));
    words.extend(inst(Op::Constant, &[3, 42, 4]));
    words.extend(inst(Op::Constant, &[3, 43, 16]));
    words.extend(inst(Op::Constant, &[3, 44, 8]));
    words.extend(inst(
        Op::TypeUntypedPointerKHR,
        &[6, StorageClass::UniformConstant as u32],
    ));
    words.extend(inst(
        Op::TypeUntypedPointerKHR,
        &[7, StorageClass::StorageBuffer as u32],
    ));
    words.extend(inst(
        Op::TypeBufferEXT,
        &[8, StorageClass::StorageBuffer as u32],
    ));
    words.extend(inst(Op::ConstantSizeOfEXT, &[3, 45, 8]));
    words.extend(inst(Op::TypeArray, &[41, 8, 42]));
    words.extend(inst(Op::TypeStruct, &[40, 41]));
    words.extend(inst(
        Op::UntypedVariableKHR,
        &[6, 10, StorageClass::UniformConstant as u32],
    ));
    words.extend(inst(Op::TypeSampler, &[11]));
    words.extend(inst(Op::TypeRuntimeArray, &[12, 11]));
    words.extend(inst(
        Op::UntypedVariableKHR,
        &[6, 13, StorageClass::UniformConstant as u32],
    ));
    words.extend(inst(Op::TypeStruct, &[14, 3]));
    words.extend(inst(Op::TypeFunction, &[15, 2]));
    words.extend(inst(Op::TypeImage, &[50, 4, 1, 1, 0, 0, 1, 0]));
    words.extend(inst(Op::TypeSampledImage, &[51, 50]));
    words.extend(inst(Op::TypeArray, &[52, 50, 42]));
    words.extend(inst(Op::Function, &[2, 1, 0, 15]));
    words.extend(inst(Op::Label, &[24]));
    words.extend(inst(Op::UntypedAccessChainKHR, &[6, 25, 40, 10, 5]));
    words.extend(inst(Op::UntypedAccessChainKHR, &[6, 26, 41, 25, 5]));
    words.extend(inst(Op::BufferPointerEXT, &[7, 27, 26]));
    words.extend(inst(Op::UntypedAccessChainKHR, &[7, 28, 14, 27, 5]));
    words.extend(inst(Op::Store, &[28, 5]));
    words.extend(inst(Op::UntypedAccessChainKHR, &[6, 30, 52, 10, 5]));
    words.extend(inst(Op::Load, &[50, 31, 30]));
    words.extend(inst(Op::UntypedAccessChainKHR, &[6, 32, 12, 13, 5]));
    words.extend(inst(Op::Load, &[11, 33, 32]));
    words.extend(inst(Op::SampledImage, &[51, 34, 31, 33]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));

    let reflection = Reflection::parse(&words).unwrap();
    assert!(reflection.heap_complete, "{:?}", reflection.heap_bindings);
    let sampler = reflection
        .heap_bindings
        .iter()
        .find(|binding| binding.heap == HeapKind::Sampler)
        .expect("sampler heap binding");
    assert_eq!(sampler.kind, BindingKind::Sampler { comparison: true });
    let buffer = reflection
        .heap_bindings
        .iter()
        .find(|binding| matches!(binding.kind, BindingKind::StorageBuffer { .. }))
        .expect("buffer binding");
    assert_eq!(buffer.name, "");
    assert_eq!(buffer.layout.as_ref().unwrap().size(), 4);
    let sampled = reflection
        .heap_bindings
        .iter()
        .find(|binding| matches!(binding.kind, BindingKind::SampledImage { .. }))
        .expect("sampled image binding");
    assert!(matches!(
        sampled.kind,
        BindingKind::SampledImage {
            depth: true,
            combined: false,
            ..
        }
    ));
}
