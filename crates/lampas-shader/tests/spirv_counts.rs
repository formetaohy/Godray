use lampas_shader::rewrite::load_module;
use lampas_shader::spirv_counts::instrument;
use rspirv::spirv::{Capability, Decoration, ExecutionModel, Op};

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

fn branched_compute_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::GLCompute as u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, rspirv::spirv::ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeInt, &[3, 32, 0]));
    words.extend(inst(Op::TypeBool, &[4]));
    words.extend(inst(Op::TypeFunction, &[5, 2]));
    words.extend(inst(Op::TypePointer, &[6, 7, 3]));
    words.extend(inst(Op::ConstantTrue, &[4, 8]));
    words.extend(inst(Op::TypeInt, &[9, 64, 0]));
    words.extend(inst(Op::SpecConstant, &[9, 10, 0, 0]));
    words.extend(inst(Op::Decorate, &[10, Decoration::SpecId as u32, 63]));
    words.extend(inst(Op::Function, &[2, 1, 0, 5]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::Variable, &[6, 24, 7]));
    words.extend(inst(Op::SelectionMerge, &[23, 0]));
    words.extend(inst(Op::BranchConditional, &[8, 21, 22]));
    words.extend(inst(Op::Label, &[21]));
    words.extend(inst(Op::Branch, &[23]));
    words.extend(inst(Op::Label, &[22]));
    words.extend(inst(Op::Branch, &[23]));
    words.extend(inst(Op::Label, &[23]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

#[test]
fn counts_plan_carries_spirv_source_lines() {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::GLCompute as u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, rspirv::spirv::ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    let mut string = vec![10];
    string.extend(pack_name("shader.hlsl"));
    words.extend(inst(Op::String, &string));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeFunction, &[5, 2]));
    words.extend(inst(Op::Function, &[2, 1, 0, 5]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::Line, &[10, 15, 6]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    let instrumented = instrument(&words, None).unwrap();
    assert_eq!(instrumented.plan.instructions.len(), 2);
    assert_eq!(
        instrumented.plan.instructions[1].source,
        Some(lampas_shader::debug::SourceLocation::new(
            Some("shader.hlsl".to_owned()),
            15,
            6
        ))
    );
}

#[test]
fn instruments_every_basic_block_with_an_atomic_counter() {
    let instrumented = instrument(&branched_compute_module(), None).unwrap();
    assert_eq!(instrumented.spec_id, 64);
    assert_eq!(instrumented.plan.blocks.len(), 4);
    assert_eq!(instrumented.plan.instructions.len(), 6);
    assert!(
        instrumented.plan.instructions[0]
            .text
            .contains("OpVariable")
    );
    assert!(
        instrumented
            .plan
            .instructions
            .iter()
            .any(|instruction| instruction.text.contains("OpBranchConditional"))
    );
    let module = load_module(&instrumented.spirv).unwrap();
    let atomics = module
        .functions
        .iter()
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.instructions)
        .filter(|instruction| instruction.class.opcode == Op::AtomicIAdd)
        .count();
    assert_eq!(atomics, 4);
    let entry = &module.functions[0].blocks[0];
    assert_eq!(entry.instructions[0].class.opcode, Op::Variable);
    assert!(
        entry
            .instructions
            .iter()
            .any(|instruction| instruction.class.opcode == Op::AtomicIAdd)
    );
}
