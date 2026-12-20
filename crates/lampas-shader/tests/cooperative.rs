use lampas_shader::access::{self, Binding, BindingClass};
use lampas_shader::access_trace;
use lampas_shader::reflect::ShaderStage;
use lampas_shader::rewrite::{TypeIndex, TypeNode, load_module};
use lampas_shader::trace::{self, Invocation, TraceConfig, TraceScope};
use lampas_shader::{Disassembly, Reflection};
use rspirv::spirv::{Capability, Decoration, ExecutionMode, ExecutionModel, Op, StorageClass};

const HEADER: [u32; 5] = [0x0723_0203, 0x0001_0600, 0, 300, 0];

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

fn module(capability: Capability, extension: &str, nv: bool) -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::Capability, &[capability as u32]));
    let mut extension_words = vec![];
    extension_words.extend(pack_name(extension));
    words.extend(inst(Op::Extension, &extension_words));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::GLCompute as u32, 1];
    entry.extend(pack_name("main"));
    entry.extend_from_slice(&[20, 21]);
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    for (variable, binding) in [(20, 0), (21, 1)] {
        words.extend(inst(
            Op::Decorate,
            &[variable, Decoration::DescriptorSet as u32, 0],
        ));
        words.extend(inst(
            Op::Decorate,
            &[variable, Decoration::Binding as u32, binding],
        ));
    }
    words.extend(inst(Op::TypeVoid, &[1]));
    words.extend(inst(Op::TypeInt, &[4, 32, 0]));
    words.extend(inst(Op::TypeFloat, &[5, 32]));
    words.extend(inst(Op::TypeInt, &[6, 64, 0]));
    words.extend(inst(
        Op::TypePointer,
        &[7, StorageClass::StorageBuffer as u32, 4],
    ));
    words.extend(inst(
        Op::Variable,
        &[7, 20, StorageClass::StorageBuffer as u32],
    ));
    words.extend(inst(
        Op::Variable,
        &[7, 21, StorageClass::StorageBuffer as u32],
    ));
    for (id, value) in [(30, 0), (31, 1), (32, 16), (33, 2), (34, 3)] {
        words.extend(inst(Op::Constant, &[4, id, value]));
    }
    let matrix = if nv {
        words.extend(inst(Op::TypeCooperativeMatrixNV, &[10, 5, 34, 32, 32]));
        10
    } else {
        words.extend(inst(Op::TypeCooperativeMatrixKHR, &[10, 5, 34, 32, 32, 33]));
        10
    };
    words.extend(inst(Op::TypeVectorIdEXT, &[11, 5, 32]));
    words.extend(inst(Op::TypeFunction, &[8, 1]));
    words.extend(inst(Op::Function, &[1, 1, 0, 8]));
    words.extend(inst(Op::Label, &[40]));
    if nv {
        words.extend(inst(Op::CooperativeMatrixLoadNV, &[matrix, 50, 20, 30, 30]));
        words.extend(inst(Op::CooperativeMatrixLoadNV, &[matrix, 51, 20, 30, 30]));
        words.extend(inst(
            Op::CooperativeMatrixMulAddNV,
            &[matrix, 52, 50, 51, 50],
        ));
        words.extend(inst(Op::CooperativeMatrixStoreNV, &[21, 52, 30, 30]));
        words.extend(inst(Op::CooperativeMatrixLengthNV, &[4, 53, 10]));
    } else {
        words.extend(inst(Op::CooperativeMatrixLoadKHR, &[matrix, 50, 20, 30]));
        words.extend(inst(Op::CooperativeMatrixLoadKHR, &[matrix, 51, 20, 30]));
        words.extend(inst(
            Op::CooperativeMatrixMulAddKHR,
            &[matrix, 52, 50, 51, 50],
        ));
        words.extend(inst(Op::CooperativeMatrixStoreKHR, &[21, 52, 30]));
        words.extend(inst(Op::CooperativeMatrixLengthKHR, &[4, 53, 10]));
    }
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

fn check(words: &[u32]) {
    let types = TypeIndex::collect(&load_module(words).expect("module loads"));
    assert!(
        matches!(
            types.node(10),
            Some(TypeNode::CooperativeMatrix {
                component,
                scope,
                rows,
                columns,
                ..
            }) if *component == 5 && *scope == 3 && *rows == 16 && *columns == 16
        ),
        "{:?}",
        types.node(10)
    );
    assert!(matches!(
        types.node(11),
        Some(TypeNode::CooperativeVector {
            component: 5,
            count: 16
        })
    ));
    let reflection = Reflection::parse(words).expect("cooperative module reflects");
    assert_eq!(reflection.entry_points.len(), 1);
    assert_eq!(reflection.entry_points[0].stage, ShaderStage::Compute);
    assert_eq!(reflection.bindings.len(), 2);
    let disassembly = Disassembly::parse(words).expect("cooperative module disassembles");
    assert!(disassembly.text().contains("CooperativeMatrix"));

    let access = access::spirv(words).expect("cooperative access parses");
    assert!(access.complete);
    let input = Binding::new(BindingClass::UnorderedAccess, 0, 0);
    let output = Binding::new(BindingClass::UnorderedAccess, 0, 1);
    assert!(access.reads.contains(&input), "{access:?}");
    assert!(!access.writes.contains(&input), "{access:?}");
    assert!(access.writes.contains(&output), "{access:?}");
    assert!(!access.reads.contains(&output), "{access:?}");

    let traced = access_trace::instrument(words, ShaderStage::Compute, None, 8)
        .expect("cooperative access trace instruments");
    assert_eq!(traced.sites, 3, "{}", traced.sites);
    let traced_module = load_module(&traced.spirv).expect("traced module loads");
    let ops: Vec<Op> = traced_module
        .functions
        .iter()
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.instructions)
        .map(|instruction| instruction.class.opcode)
        .collect();
    assert!(ops.iter().any(|op| matches!(
        op,
        Op::CooperativeMatrixLoadKHR | Op::CooperativeMatrixLoadNV
    )));
    assert!(ops.iter().any(|op| matches!(
        op,
        Op::CooperativeMatrixMulAddKHR | Op::CooperativeMatrixMulAddNV
    )));
    assert!(ops.iter().any(|op| matches!(
        op,
        Op::CooperativeMatrixStoreKHR | Op::CooperativeMatrixStoreNV
    )));

    let counted = lampas_shader::spirv_counts::instrument(words, None)
        .expect("cooperative counts instrument");
    let counted_module = load_module(&counted.spirv).expect("counted module loads");
    assert!(
        counted_module.functions[0]
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(
                |instruction| instruction.class.opcode == Op::CooperativeMatrixLengthKHR
                    || instruction.class.opcode == Op::CooperativeMatrixLengthNV
            )
    );

    let traced = trace::instrument(
        words,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Compute { x: 0, y: 0, z: 0 }),
            capacity: 8,
            spec_id: None,
        },
    )
    .expect("cooperative trace instruments");
    let traced_module = load_module(&traced.spirv).expect("traced value module loads");
    assert!(
        traced_module.functions[0]
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(
                |instruction| instruction.class.opcode == Op::CooperativeMatrixStoreKHR
                    || instruction.class.opcode == Op::CooperativeMatrixStoreNV
            )
    );
}

fn cooperative_vector_nv_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(
        Op::Capability,
        &[Capability::CooperativeVectorNV as u32],
    ));
    let mut extension = vec![];
    extension.extend(pack_name("SPV_NV_cooperative_vector"));
    words.extend(inst(Op::Extension, &extension));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::GLCompute as u32, 1];
    entry.extend(pack_name("main"));
    entry.extend_from_slice(&[20, 21]);
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    for (variable, binding) in [(20, 0), (21, 1)] {
        words.extend(inst(
            Op::Decorate,
            &[variable, Decoration::DescriptorSet as u32, 0],
        ));
        words.extend(inst(
            Op::Decorate,
            &[variable, Decoration::Binding as u32, binding],
        ));
    }
    words.extend(inst(Op::TypeVoid, &[1]));
    words.extend(inst(Op::TypeInt, &[4, 32, 0]));
    words.extend(inst(Op::TypeFloat, &[5, 32]));
    words.extend(inst(
        Op::TypePointer,
        &[7, StorageClass::StorageBuffer as u32, 4],
    ));
    words.extend(inst(
        Op::Variable,
        &[7, 20, StorageClass::StorageBuffer as u32],
    ));
    words.extend(inst(
        Op::Variable,
        &[7, 21, StorageClass::StorageBuffer as u32],
    ));
    for (id, value) in [(30, 0), (31, 16), (32, 4), (33, 8), (34, 3)] {
        words.extend(inst(Op::Constant, &[4, id, value]));
    }
    words.extend(inst(Op::TypeVectorIdEXT, &[11, 5, 32]));
    words.extend(inst(Op::TypeFunction, &[8, 1]));
    words.extend(inst(Op::Function, &[1, 1, 0, 8]));
    words.extend(inst(Op::Label, &[40]));
    words.extend(inst(Op::CooperativeVectorLoadNV, &[11, 50, 20, 30]));
    words.extend(inst(
        Op::CooperativeVectorMatrixMulNV,
        &[11, 51, 50, 30, 20, 30, 30, 31, 32, 30, 30],
    ));
    words.extend(inst(
        Op::CooperativeVectorMatrixMulAddNV,
        &[11, 52, 50, 30, 20, 30, 30, 20, 30, 30, 31, 32, 30, 30],
    ));
    words.extend(inst(Op::CooperativeVectorStoreNV, &[21, 30, 51]));
    words.extend(inst(
        Op::CooperativeVectorOuterProductAccumulateNV,
        &[21, 30, 50, 51, 30, 30],
    ));
    words.extend(inst(
        Op::CooperativeVectorReduceSumAccumulateNV,
        &[21, 30, 50],
    ));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

#[test]
fn cooperative_vector_nv_reflects_accesses_instruments_and_traces() {
    let words = cooperative_vector_nv_module();
    let types = TypeIndex::collect(&load_module(&words).expect("vector module loads"));
    assert!(matches!(
        types.node(11),
        Some(TypeNode::CooperativeVector {
            component: 5,
            count: 4
        })
    ));
    let reflection = Reflection::parse(&words).expect("vector module reflects");
    assert_eq!(reflection.bindings.len(), 2);
    let access = access::spirv(&words).expect("vector access parses");
    assert!(access.complete, "{access:?}");
    let input = Binding::new(BindingClass::UnorderedAccess, 0, 0);
    let output = Binding::new(BindingClass::UnorderedAccess, 0, 1);
    assert!(access.reads.contains(&input), "{access:?}");
    assert!(!access.writes.contains(&input), "{access:?}");
    assert!(access.writes.contains(&output), "{access:?}");

    let traced = access_trace::instrument(&words, ShaderStage::Compute, None, 8)
        .expect("vector access trace instruments");
    assert!(traced.sites >= 6, "{}", traced.sites);
    let traced_module = load_module(&traced.spirv).expect("traced vector module loads");
    let ops: Vec<Op> = traced_module
        .functions
        .iter()
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.instructions)
        .map(|instruction| instruction.class.opcode)
        .collect();
    assert!(ops.contains(&Op::CooperativeVectorLoadNV));
    assert!(ops.contains(&Op::CooperativeVectorMatrixMulNV));
    assert!(ops.contains(&Op::CooperativeVectorMatrixMulAddNV));
    assert!(ops.contains(&Op::CooperativeVectorStoreNV));
    assert!(ops.contains(&Op::CooperativeVectorOuterProductAccumulateNV));
    assert!(ops.contains(&Op::CooperativeVectorReduceSumAccumulateNV));

    let counted =
        lampas_shader::spirv_counts::instrument(&words, None).expect("vector counts instrument");
    assert!(load_module(&counted.spirv).is_ok());
    let traced = trace::instrument(
        &words,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Compute { x: 0, y: 0, z: 0 }),
            capacity: 8,
            spec_id: None,
        },
    )
    .expect("vector value trace instruments");
    assert!(load_module(&traced.spirv).is_ok());
    assert!(!traced.points.is_empty());
}

#[test]
fn cooperative_matrix_khr_reflects_accesses_instruments_and_traces() {
    let words = module(
        Capability::CooperativeMatrixKHR,
        "SPV_KHR_cooperative_matrix",
        false,
    );
    check(&words);
}

#[test]
fn cooperative_matrix_nv_reflects_accesses_instruments_and_traces() {
    let words = module(
        Capability::CooperativeMatrixNV,
        "SPV_NV_cooperative_matrix",
        true,
    );
    check(&words);
}

fn raw_inst(opcode: u16, operands: &[u32]) -> Vec<u32> {
    let mut words = vec![((operands.len() as u32 + 1) << 16) | u32::from(opcode)];
    words.extend_from_slice(operands);
    words
}

fn contains_raw_opcode(words: &[u32], opcode: u16) -> bool {
    let mut cursor = 5usize;
    while cursor < words.len() {
        let header = words[cursor];
        let length = (header >> 16) as usize;
        if length == 0 || cursor + length > words.len() {
            return false;
        }
        if (header & 0xffff) as u16 == opcode {
            return true;
        }
        cursor += length;
    }
    false
}

fn ext_cooperative_vector_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::Capability, &[5455]));
    let mut extension = vec![];
    extension.extend(pack_name("SPV_EXT_cooperative_vector"));
    words.extend(inst(Op::Extension, &extension));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::GLCompute as u32, 1];
    entry.extend(pack_name("main"));
    entry.extend_from_slice(&[20, 21]);
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    for (variable, binding) in [(20, 0), (21, 1)] {
        words.extend(inst(
            Op::Decorate,
            &[variable, Decoration::DescriptorSet as u32, 0],
        ));
        words.extend(inst(
            Op::Decorate,
            &[variable, Decoration::Binding as u32, binding],
        ));
    }
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeBool, &[3]));
    words.extend(inst(Op::TypeInt, &[4, 32, 0]));
    words.extend(inst(Op::TypeFloat, &[5, 32]));
    words.extend(inst(
        Op::TypePointer,
        &[7, StorageClass::StorageBuffer as u32, 4],
    ));
    words.extend(inst(
        Op::Variable,
        &[7, 20, StorageClass::StorageBuffer as u32],
    ));
    words.extend(inst(
        Op::Variable,
        &[7, 21, StorageClass::StorageBuffer as u32],
    ));
    for (id, value) in [(30, 0), (31, 1), (32, 16), (35, 8), (34, 2)] {
        words.extend(inst(Op::Constant, &[4, id, value]));
    }
    words.extend(inst(Op::ConstantFalse, &[3, 33]));
    words.extend(raw_inst(5387, &[10, 31, 35, 35, 30]));
    words.extend(raw_inst(5387, &[12, 31, 35, 35, 34]));
    words.extend(inst(Op::TypeVectorIdEXT, &[11, 5, 35]));
    words.extend(inst(Op::TypeVector, &[14, 5, 8]));
    words.extend(inst(Op::TypeFunction, &[8, 2]));
    words.extend(inst(Op::Function, &[2, 1, 0, 8]));
    words.extend(inst(Op::Label, &[40]));
    words.extend(inst(Op::Undef, &[11, 52]));
    words.extend(raw_inst(5450, &[10, 50, 20, 30, 33, 35]));
    words.extend(raw_inst(5451, &[11, 51, 50, 52, 31]));
    words.extend(raw_inst(5452, &[11, 53, 50, 52, 31, 52]));
    words.extend(raw_inst(5453, &[12, 54, 52, 52]));
    words.extend(raw_inst(5454, &[21, 54, 30, 35]));
    words.extend(inst(Op::Store, &[21, 53]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

#[test]
fn ext_cooperative_vector_reflects_disassembles_accesses_instruments_and_traces() {
    let words = ext_cooperative_vector_module();
    let reflection = Reflection::parse(&words).expect("EXT cooperative vector reflects");
    assert_eq!(reflection.bindings.len(), 2);
    assert_eq!(reflection.bindings[0].buffer_size, Some(4));
    let has_matrix = reflection.types.iter().any(|ty| {
        matches!(
            ty,
            lampas_shader::ReflectedType::CooperativeVectorMatrix {
                component,
                rows: 8,
                columns: 8,
                usage: 0,
            } if component.code == 1 && component.bits == 32
        )
    });
    assert!(has_matrix, "{:?}", reflection.types);
    let has_vector = reflection.types.iter().any(|ty| {
        matches!(
            ty,
            lampas_shader::ReflectedType::Vector {
                components: Some(8),
                id_count: true,
                ..
            }
        )
    });
    assert!(has_vector, "{:?}", reflection.types);
    let has_long_vector = reflection.types.iter().any(|ty| {
        matches!(
            ty,
            lampas_shader::ReflectedType::Vector {
                components: Some(8),
                id_count: false,
                ..
            }
        )
    });
    assert!(has_long_vector, "{:?}", reflection.types);

    let disassembly = Disassembly::parse(&words).expect("EXT cooperative vector disassembles");
    let text = disassembly.text();
    for name in [
        "OpTypeCooperativeVectorMatrixEXT",
        "OpCooperativeVectorMatrixLoadEXT",
        "OpCooperativeVectorMatrixMulEXT",
        "OpCooperativeVectorMatrixMulAddEXT",
        "OpCooperativeVectorOuterProductEXT",
        "OpCooperativeVectorMatrixAccumulateEXT",
    ] {
        assert!(text.contains(name), "missing {name} in {text}");
    }

    let access = access::spirv(&words).expect("EXT cooperative vector access parses");
    assert!(access.complete, "{access:?}");
    let input = Binding::new(BindingClass::UnorderedAccess, 0, 0);
    let output = Binding::new(BindingClass::UnorderedAccess, 0, 1);
    assert!(access.reads.contains(&input), "{access:?}");
    assert!(!access.writes.contains(&input), "{access:?}");
    assert!(access.writes.contains(&output), "{access:?}");
    assert!(access.reads.contains(&output), "{access:?}");

    let traced = access_trace::instrument(&words, ShaderStage::Compute, None, 8)
        .expect("EXT cooperative vector access trace instruments");
    assert!(traced.sites >= 3, "{}", traced.sites);
    for opcode in [5387, 5450, 5451, 5452, 5453, 5454] {
        if !contains_raw_opcode(&traced.spirv, opcode) {
            let mut found = Vec::new();
            let mut cursor = 5usize;
            while cursor < traced.spirv.len() {
                let header = traced.spirv[cursor];
                let length = (header >> 16) as usize;
                if length == 0 || cursor + length > traced.spirv.len() {
                    break;
                }
                found.push((header & 0xffff) as u16);
                cursor += length;
            }
            panic!("opcode {opcode} missing from instrumented module; opcodes: {found:?}");
        }
    }
    assert!(lampas_shader::rewrite::load_analysis_module(&traced.spirv).is_ok());

    let counted = lampas_shader::spirv_counts::instrument(&words, None)
        .expect("EXT cooperative vector counts instrument");
    for opcode in [5387, 5450, 5451, 5452, 5453, 5454] {
        assert!(
            contains_raw_opcode(&counted.spirv, opcode),
            "opcode {opcode} missing from counted module"
        );
    }

    let traced = trace::instrument(
        &words,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Compute { x: 0, y: 0, z: 0 }),
            capacity: 16,
            spec_id: None,
        },
    )
    .expect("EXT cooperative vector trace instruments");
    assert!(
        traced.points.iter().any(|point| point
            .instruction
            .contains("OpCooperativeVectorMatrixMulEXT")),
        "{:?}",
        traced.points
    );
    assert!(traced.points.iter().any(|point| {
        point
            .instruction
            .contains("OpCooperativeVectorMatrixMulAddEXT")
            && point.kind == trace::ScalarKind::Float32
            && point.components == 8
    }));
    for opcode in [5387, 5450, 5451, 5452, 5453, 5454] {
        assert!(
            contains_raw_opcode(&traced.spirv, opcode),
            "opcode {opcode} missing from traced module"
        );
    }
}
