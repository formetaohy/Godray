use lampas_shader::lower::{Supports, lower};
use lampas_shader::rewrite::load_module;
use rspirv::spirv::{Capability, ExecutionMode, ExecutionModel, Op, StorageClass};

const HEADER: [u32; 5] = [0x0723_0203, 0x0001_0600, 0, 200, 0];

fn inst(opcode: u32, operands: &[u32]) -> Vec<u32> {
    let mut words = vec![((operands.len() as u32 + 1) << 16) | opcode];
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

fn extension(words: &mut Vec<u32>, name: &str) {
    let mut operands = vec![];
    operands.extend(pack_name(name));
    words.extend(inst(Op::Extension as u32, &operands));
}

fn entry_point(words: &mut Vec<u32>, model: ExecutionModel, interface: &[u32]) {
    let mut operands = vec![model as u32, 1];
    operands.extend(pack_name("main"));
    operands.extend_from_slice(interface);
    words.extend(inst(Op::EntryPoint as u32, &operands));
}

fn split_barrier_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability as u32, &[Capability::Shader as u32]));
    words.extend(inst(Op::Capability as u32, &[6141]));
    extension(&mut words, "SPV_EXT_split_barrier");
    words.extend(inst(Op::MemoryModel as u32, &[0, 1]));
    entry_point(&mut words, ExecutionModel::GLCompute, &[]);
    words.extend(inst(
        Op::ExecutionMode as u32,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    words.extend(inst(Op::TypeVoid as u32, &[2]));
    words.extend(inst(Op::TypeInt as u32, &[3, 32, 0]));
    words.extend(inst(Op::TypeFunction as u32, &[4, 2]));
    words.extend(inst(Op::Constant as u32, &[3, 5, 0]));
    words.extend(inst(Op::Constant as u32, &[3, 6, 0x108]));
    words.extend(inst(
        Op::TypePointer as u32,
        &[7, StorageClass::Workgroup as u32, 3],
    ));
    words.extend(inst(
        Op::Variable as u32,
        &[7, 8, StorageClass::Workgroup as u32],
    ));
    words.extend(inst(Op::Function as u32, &[2, 1, 0, 4]));
    words.extend(inst(Op::Label as u32, &[20]));
    words.extend(inst(Op::Store as u32, &[8, 5]));
    words.extend(inst(6142, &[5, 5, 6]));
    words.extend(inst(Op::Store as u32, &[8, 5]));
    words.extend(inst(6143, &[5, 5, 6]));
    words.extend(inst(Op::Return as u32, &[]));
    words.extend(inst(Op::FunctionEnd as u32, &[]));
    words
}

fn constant_data_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability as u32, &[Capability::Shader as u32]));
    words.extend(inst(Op::Capability as u32, &[5146]));
    extension(&mut words, "SPV_KHR_constant_data");
    words.extend(inst(Op::MemoryModel as u32, &[0, 1]));
    entry_point(&mut words, ExecutionModel::GLCompute, &[]);
    words.extend(inst(
        Op::ExecutionMode as u32,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    words.extend(inst(Op::TypeVoid as u32, &[2]));
    words.extend(inst(Op::TypeInt as u32, &[3, 32, 0]));
    words.extend(inst(Op::TypeInt as u32, &[4, 8, 0]));
    words.extend(inst(Op::Constant as u32, &[3, 5, 2]));
    words.extend(inst(Op::TypeArray as u32, &[6, 4, 5]));
    words.extend(inst(Op::Decorate as u32, &[6, 5145]));
    words.extend(inst(5147, &[6, 7, 0x0000_6968]));
    words.extend(inst(Op::TypeFunction as u32, &[8, 2]));
    words.extend(inst(Op::Function as u32, &[2, 1, 0, 8]));
    words.extend(inst(Op::Label as u32, &[20]));
    words.extend(inst(Op::Return as u32, &[]));
    words.extend(inst(Op::FunctionEnd as u32, &[]));
    words
}

fn abort_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability as u32, &[Capability::Shader as u32]));
    words.extend(inst(Op::Capability as u32, &[5120]));
    extension(&mut words, "SPV_KHR_abort");
    extension(&mut words, "SPV_KHR_constant_data");
    words.extend(inst(Op::MemoryModel as u32, &[0, 1]));
    entry_point(&mut words, ExecutionModel::GLCompute, &[]);
    words.extend(inst(
        Op::ExecutionMode as u32,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    words.extend(inst(Op::TypeVoid as u32, &[2]));
    words.extend(inst(Op::TypeInt as u32, &[3, 32, 0]));
    words.extend(inst(Op::Constant as u32, &[3, 4, 7]));
    words.extend(inst(Op::TypeFunction as u32, &[5, 2]));
    words.extend(inst(Op::Function as u32, &[2, 1, 0, 5]));
    words.extend(inst(Op::Label as u32, &[20]));
    words.extend(inst(5121, &[3, 4]));
    words.extend(inst(Op::FunctionEnd as u32, &[]));
    words
}

fn opcodes(words: &[u32]) -> Vec<u16> {
    let mut result = Vec::new();
    let mut cursor = 5usize;
    while cursor < words.len() {
        let code = words[cursor];
        result.push((code & 0xffff) as u16);
        let length = (code >> 16) as usize;
        assert!(length > 0);
        cursor += length;
    }
    result
}

fn has_capability(words: &[u32], value: u32) -> bool {
    let mut cursor = 5usize;
    while cursor < words.len() {
        let code = words[cursor];
        let opcode = (code & 0xffff) as u16;
        let length = (code >> 16) as usize;
        if opcode == Op::Capability as u16 && words.get(cursor + 1) == Some(&value) {
            return true;
        }
        cursor += length;
    }
    false
}

fn has_extension(words: &[u32], name: &str) -> bool {
    let mut cursor = 5usize;
    while cursor < words.len() {
        let code = words[cursor];
        let opcode = (code & 0xffff) as u16;
        let length = (code >> 16) as usize;
        if opcode == Op::Extension as u16 {
            let mut bytes = Vec::new();
            'words: for word in &words[cursor + 1..cursor + length] {
                for byte in word.to_le_bytes() {
                    if byte == 0 {
                        break 'words;
                    }
                    bytes.push(byte);
                }
            }
            if bytes == name.as_bytes() {
                return true;
            }
        }
        cursor += length;
    }
    false
}

#[test]
fn split_barrier_shader_lowers_to_core_barrier_instructions() {
    let module = split_barrier_module();
    let lowered = lower(&module, Supports::default())
        .unwrap()
        .expect("unsupported split barriers lower");
    assert!(!has_capability(&lowered, 6141));
    assert!(!has_extension(&lowered, "SPV_EXT_split_barrier"));
    assert_eq!(
        opcodes(&lowered).iter().filter(|op| **op == 6142).count(),
        0
    );
    assert_eq!(
        opcodes(&lowered).iter().filter(|op| **op == 6143).count(),
        0
    );
    assert_eq!(
        opcodes(&lowered)
            .iter()
            .filter(|op| **op == Op::ControlBarrier as u16)
            .count(),
        1
    );
    assert!(load_module(&lowered).is_ok());
    let still_supported = lower(
        &module,
        Supports {
            split_barrier: true,
            ..Supports::default()
        },
    )
    .unwrap();
    assert!(still_supported.is_none());
}

#[test]
fn constant_data_shader_lowers_arrays_to_regular_constants() {
    let module = constant_data_module();
    let lowered = lower(&module, Supports::default())
        .unwrap()
        .expect("unsupported constant data lowers");
    assert!(!has_capability(&lowered, 5146));
    assert!(!has_extension(&lowered, "SPV_KHR_constant_data"));
    assert_eq!(
        opcodes(&lowered).iter().filter(|op| **op == 5147).count(),
        0
    );
    assert_eq!(
        opcodes(&lowered)
            .iter()
            .filter(|op| **op == Op::ConstantComposite as u16)
            .count(),
        1
    );
    let parsed = load_module(&lowered).expect("lowered constant data module parses");
    let constants: Vec<Vec<u32>> = parsed
        .types_global_values
        .iter()
        .filter(|instruction| instruction.class.opcode == Op::Constant)
        .map(|instruction| {
            instruction
                .operands
                .iter()
                .filter_map(|operand| match operand {
                    rspirv::dr::Operand::LiteralBit32(value) => Some(*value),
                    _ => None,
                })
                .collect()
        })
        .collect();
    assert!(
        constants.iter().any(|words| words == &[104]),
        "{constants:?}"
    );
    assert!(
        constants.iter().any(|words| words == &[105]),
        "{constants:?}"
    );
    let composite = parsed
        .types_global_values
        .iter()
        .find(|instruction| instruction.class.opcode == Op::ConstantComposite)
        .unwrap();
    assert_eq!(composite.operands.len(), 2);
}

#[test]
fn shader_abort_lowers_to_unreachable_and_preserves_supported_constant_data() {
    let module = abort_module();
    let lowered = lower(
        &module,
        Supports {
            constant_data: true,
            ..Supports::default()
        },
    )
    .unwrap()
    .expect("unsupported abort lowers");
    assert!(!has_capability(&lowered, 5120));
    assert!(!has_extension(&lowered, "SPV_KHR_abort"));
    assert!(has_extension(&lowered, "SPV_KHR_constant_data"));
    assert_eq!(
        opcodes(&lowered).iter().filter(|op| **op == 5121).count(),
        0
    );
    assert_eq!(
        opcodes(&lowered)
            .iter()
            .filter(|op| **op == Op::Unreachable as u16)
            .count(),
        1
    );
    assert!(load_module(&lowered).is_ok());
}

fn replicated_fma_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability as u32, &[Capability::Shader as u32]));
    words.extend(inst(Op::Capability as u32, &[6024]));
    words.extend(inst(Op::Capability as u32, &[6030]));
    extension(&mut words, "SPV_EXT_replicated_composites");
    extension(&mut words, "SPV_KHR_fma");
    words.extend(inst(Op::MemoryModel as u32, &[0, 1]));
    entry_point(&mut words, ExecutionModel::GLCompute, &[]);
    words.extend(inst(
        Op::ExecutionMode as u32,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    words.extend(inst(Op::TypeVoid as u32, &[2]));
    words.extend(inst(Op::TypeFunction as u32, &[3, 2]));
    words.extend(inst(Op::TypeInt as u32, &[4, 32, 0]));
    words.extend(inst(Op::TypeFloat as u32, &[5, 32]));
    words.extend(inst(Op::TypeVector as u32, &[6, 5, 4]));
    words.extend(inst(Op::Constant as u32, &[4, 10, 3]));
    words.extend(inst(Op::Constant as u32, &[5, 11, 0x3f80_0000]));
    words.extend(inst(Op::TypeArray as u32, &[8, 5, 10]));
    words.extend(inst(4461, &[6, 20, 11]));
    words.extend(inst(4462, &[8, 21, 11]));
    words.extend(inst(Op::Function as u32, &[2, 1, 0, 3]));
    words.extend(inst(Op::Label as u32, &[30]));
    words.extend(inst(4463, &[6, 22, 11]));
    words.extend(inst(4427, &[5, 23, 11, 11, 11]));
    words.extend(inst(Op::Return as u32, &[]));
    words.extend(inst(Op::FunctionEnd as u32, &[]));
    words
}

#[test]
fn replicated_composites_and_fma_lower_to_core_instructions() {
    let module = replicated_fma_module();
    let lowered = lower(&module, Supports::default())
        .unwrap()
        .expect("unsupported replicated composites and fma lower");
    assert!(!has_capability(&lowered, 6024));
    assert!(!has_capability(&lowered, 6030));
    assert!(!has_extension(&lowered, "SPV_EXT_replicated_composites"));
    assert!(!has_extension(&lowered, "SPV_KHR_fma"));
    let lowered_opcodes = opcodes(&lowered);
    for removed in [4461u16, 4462, 4463, 4427] {
        assert!(
            lowered_opcodes.iter().all(|opcode| *opcode != removed),
            "opcode {removed} was not lowered"
        );
    }
    assert_eq!(
        lowered_opcodes
            .iter()
            .filter(|opcode| **opcode == Op::FMul as u16)
            .count(),
        1
    );
    assert_eq!(
        lowered_opcodes
            .iter()
            .filter(|opcode| **opcode == Op::FAdd as u16)
            .count(),
        1
    );
    assert_eq!(
        lowered_opcodes
            .iter()
            .filter(|opcode| **opcode == Op::CompositeConstruct as u16)
            .count(),
        1
    );
    let parsed = load_module(&lowered).expect("lowered replicated and fma module parses");
    let constants: Vec<usize> = parsed
        .types_global_values
        .iter()
        .filter(|instruction| instruction.class.opcode == Op::ConstantComposite)
        .map(|instruction| instruction.operands.len())
        .collect();
    assert_eq!(constants, vec![4]);
    let spec_constants: Vec<usize> = parsed
        .types_global_values
        .iter()
        .filter(|instruction| instruction.class.opcode == Op::SpecConstantComposite)
        .map(|instruction| instruction.operands.len())
        .collect();
    assert_eq!(spec_constants, vec![3]);
    let still_supported = lower(
        &module,
        Supports {
            replicated_composites: true,
            shader_fma: true,
            ..Supports::default()
        },
    )
    .unwrap();
    assert!(still_supported.is_none());
}

#[test]
fn lower_rejects_malformed_modules_without_changes_needed() {
    assert!(lower(&[], Supports::default()).is_err());
    let plain = {
        let mut words = HEADER.to_vec();
        words.extend(inst(Op::TypeVoid as u32, &[2]));
        words.extend(inst(Op::FunctionEnd as u32, &[]));
        words
    };
    assert!(lower(&plain, Supports::default()).unwrap().is_none());
}
