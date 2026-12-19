use lampas_shader::Error;
use lampas_shader::message::{
    HEADER_BYTES, MAX_CAPACITY, Message, MessageArgument, MessageInvocation, RECORD_BYTES,
    decode_records, instrument,
};
use lampas_shader::reflect::ShaderStage;
use lampas_shader::rewrite::load_module;
use lampas_shader::trace::ScalarKind;
use rspirv::dr::Operand;
use rspirv::spirv::{
    AddressingModel, BuiltIn, Capability, Decoration, ExecutionMode, ExecutionModel, MemoryModel,
    Op,
};

const HEADER: [u32; 5] = [0x0723_0203, 0x0001_0000, 0, 100, 0];

fn inst(op: Op, operands: &[u32]) -> Vec<u32> {
    let mut words = vec![((operands.len() as u32 + 1) << 16) | op as u32];
    words.extend_from_slice(operands);
    words
}

fn with_result(op: Op, result_id: u32, tail: &[u32]) -> Vec<u32> {
    let mut operands = vec![result_id];
    operands.extend_from_slice(tail);
    inst(op, &operands)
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

fn compute_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::Extension, &pack_name("SPV_KHR_non_semantic_info")));
    words.extend(with_result(
        Op::ExtInstImport,
        7,
        &pack_name("NonSemantic.DebugPrintf"),
    ));
    words.extend(inst(
        Op::MemoryModel,
        &[AddressingModel::Logical as u32, MemoryModel::GLSL450 as u32],
    ));
    let mut entry = vec![ExecutionModel::GLCompute as u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    let mut format = vec![30];
    format.extend(pack_name("value=%d f=%1.2f"));
    words.extend(inst(Op::String, &format));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeInt, &[3, 32, 0]));
    words.extend(inst(Op::TypeFloat, &[4, 32]));
    words.extend(inst(Op::TypeFunction, &[5, 2]));
    words.extend(inst(Op::Constant, &[3, 6, 42]));
    words.extend(inst(Op::Constant, &[4, 8, 1.5f32.to_bits()]));
    words.extend(inst(Op::Function, &[2, 1, 0, 5]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::ExtInst, &[2, 21, 7, 1, 30, 6, 8]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

fn fragment_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::Extension, &pack_name("SPV_KHR_non_semantic_info")));
    words.extend(with_result(
        Op::ExtInstImport,
        7,
        &pack_name("NonSemantic.DebugPrintf"),
    ));
    words.extend(inst(
        Op::MemoryModel,
        &[AddressingModel::Logical as u32, MemoryModel::GLSL450 as u32],
    ));
    let mut entry = vec![ExecutionModel::Fragment as u32, 1];
    entry.extend(pack_name("main"));
    entry.push(10);
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::OriginUpperLeft as u32],
    ));
    words.extend(inst(
        Op::Decorate,
        &[10, Decoration::BuiltIn as u32, BuiltIn::FragCoord as u32],
    ));
    let mut format = vec![30];
    format.extend(pack_name("%v2f"));
    words.extend(inst(Op::String, &format));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeFloat, &[3, 32]));
    words.extend(inst(Op::TypeVector, &[4, 3, 4]));
    words.extend(inst(Op::TypeVector, &[12, 3, 2]));
    words.extend(inst(Op::TypeFunction, &[5, 2]));
    words.extend(inst(Op::TypePointer, &[6, 1, 4]));
    words.extend(inst(Op::Variable, &[6, 10, 1]));
    words.extend(inst(Op::Function, &[2, 1, 0, 5]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::Load, &[4, 21, 10]));
    words.extend(inst(Op::VectorShuffle, &[12, 22, 21, 21, 0, 1]));
    words.extend(inst(Op::ExtInst, &[2, 23, 7, 1, 30, 22]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

fn plain_compute_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(
        Op::MemoryModel,
        &[AddressingModel::Logical as u32, MemoryModel::GLSL450 as u32],
    ));
    let mut entry = vec![ExecutionModel::GLCompute as u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeFunction, &[5, 2]));
    words.extend(inst(Op::Function, &[2, 1, 0, 5]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

fn records_bytes(capacity: u32, count: u32, records: &[[u32; 64]]) -> Vec<u8> {
    let mut bytes = vec![0u8; HEADER_BYTES as usize + capacity as usize * RECORD_BYTES as usize];
    bytes[..4].copy_from_slice(&count.to_le_bytes());
    for (slot, record) in records.iter().enumerate() {
        let base = HEADER_BYTES as usize + slot * RECORD_BYTES as usize;
        for (index, word) in record.iter().enumerate() {
            let offset = base + index * 4;
            bytes[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
        }
    }
    bytes
}

#[test]
fn instruments_debug_printf_and_decodes_formatted_records() {
    let instrumented = instrument(&compute_module(), ShaderStage::Compute, 0, None, 4)
        .unwrap()
        .unwrap();
    assert_eq!(instrumented.spec_id, 63);
    assert_eq!(instrumented.sites.len(), 1);
    let site = &instrumented.sites[0];
    assert_eq!(site.site, 0);
    assert_eq!(site.stage, ShaderStage::Compute);
    assert_eq!(site.format, "value=%d f=%1.2f");
    assert_eq!(
        site.arguments,
        vec![
            MessageArgument {
                kind: ScalarKind::Uint32,
                components: 1,
            },
            MessageArgument {
                kind: ScalarKind::Float32,
                components: 1,
            },
        ]
    );

    let module = load_module(&instrumented.spirv).unwrap();
    let capabilities: Vec<Capability> = module
        .capabilities
        .iter()
        .filter_map(|instruction| match instruction.operands.as_slice() {
            [Operand::Capability(capability)] => Some(*capability),
            _ => None,
        })
        .collect();
    assert!(capabilities.contains(&Capability::PhysicalStorageBufferAddresses));
    assert!(capabilities.contains(&Capability::Int64));
    assert!(module.extensions.iter().any(|instruction| {
        matches!(
            instruction.operands.as_slice(),
            [Operand::LiteralString(extension)] if extension == "SPV_KHR_physical_storage_buffer"
        )
    }));
    let memory = module.memory_model.as_ref().unwrap();
    assert!(matches!(
        memory.operands.first(),
        Some(Operand::AddressingModel(
            AddressingModel::PhysicalStorageBuffer64
        ))
    ));
    assert!(module.annotations.iter().any(|instruction| {
        matches!(
            instruction.operands.as_slice(),
            [
                Operand::IdRef(_),
                Operand::Decoration(Decoration::SpecId),
                Operand::LiteralBit32(63)
            ]
        )
    }));
    let entry = module
        .entry_points
        .iter()
        .find(|instruction| {
            matches!(
                instruction.operands.first(),
                Some(Operand::ExecutionModel(ExecutionModel::GLCompute))
            )
        })
        .unwrap();
    assert!(entry.operands.iter().any(|operand| matches!(
        operand,
        Operand::IdRef(id) if module.annotations.iter().any(|annotation| matches!(
            annotation.operands.as_slice(),
            [Operand::IdRef(target), Operand::Decoration(Decoration::BuiltIn), Operand::BuiltIn(BuiltIn::GlobalInvocationId)] if target == id
        ))
    )));
    let function = module
        .functions
        .iter()
        .find(|function| function.def_id() == Some(1))
        .unwrap();
    assert_eq!(function.blocks.len(), 3);
    assert!(function.blocks.iter().any(|block| {
        block
            .instructions
            .iter()
            .any(|instruction| instruction.class.opcode == Op::AtomicIAdd)
    }));
    assert!(function.blocks.iter().all(|block| {
        block
            .instructions
            .iter()
            .all(|instruction| instruction.class.opcode != Op::ExtInst)
    }));

    let mut record = [0u32; 64];
    record[0] = 0;
    record[1] = 4;
    record[2] = 5;
    record[3] = 6;
    record[5] = 42;
    record[6] = 1.5f32.to_bits();
    let bytes = records_bytes(4, 1, &[record]);
    let (messages, truncated) = decode_records(&instrumented.sites, &bytes, 4).unwrap();
    assert!(!truncated);
    assert_eq!(
        messages,
        vec![Message {
            site: 0,
            stage: ShaderStage::Compute,
            invocation: MessageInvocation::Global { x: 4, y: 5, z: 6 },
            text: "value=42 f=1.50".to_owned(),
        }]
    );
}

#[test]
fn splits_multiple_debug_printf_calls_in_one_block() {
    let mut module = compute_module();
    let ext_index = module
        .windows(8)
        .position(|window| {
            let length = (window[0] >> 16) as usize;
            length == 8 && (window[0] & 0xffff) == Op::ExtInst as u32
        })
        .unwrap();
    let first = module[ext_index..ext_index + 8].to_vec();
    let second: Vec<u32> = first
        .iter()
        .enumerate()
        .map(|(position, word)| if position == 2 { 22 } else { *word })
        .collect();
    module.splice(ext_index..ext_index + 8, first.into_iter().chain(second));
    let instrumented = instrument(&module, ShaderStage::Compute, 0, None, 2)
        .unwrap()
        .unwrap();
    assert_eq!(instrumented.sites.len(), 2);
    assert_eq!(instrumented.sites[0].site, 0);
    assert_eq!(instrumented.sites[1].site, 1);
    let parsed = load_module(&instrumented.spirv).unwrap();
    let function = parsed
        .functions
        .iter()
        .find(|function| function.def_id() == Some(1))
        .unwrap();
    assert_eq!(function.blocks.len(), 5);
    let mut first_record = [0u32; 64];
    first_record[0] = 0;
    first_record[5] = 1;
    let mut second_record = [0u32; 64];
    second_record[0] = 1;
    second_record[5] = 2;
    let bytes = records_bytes(2, 2, &[first_record, second_record]);
    let (messages, truncated) = decode_records(&instrumented.sites, &bytes, 2).unwrap();
    assert!(!truncated);
    assert_eq!(messages[0].text, "value=1 f=0.00");
    assert_eq!(messages[1].text, "value=2 f=0.00");
}

#[test]
fn debug_printf_sites_carry_spirv_source_locations() {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::Extension, &pack_name("SPV_KHR_non_semantic_info")));
    words.extend(with_result(
        Op::ExtInstImport,
        7,
        &pack_name("NonSemantic.DebugPrintf"),
    ));
    words.extend(inst(
        Op::MemoryModel,
        &[AddressingModel::Logical as u32, MemoryModel::GLSL450 as u32],
    ));
    let mut entry = vec![ExecutionModel::GLCompute as u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    let mut file = vec![40];
    file.extend(pack_name("shader.comp"));
    words.extend(inst(Op::String, &file));
    let mut format = vec![30];
    format.extend(pack_name("value=%d"));
    words.extend(inst(Op::String, &format));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeInt, &[3, 32, 0]));
    words.extend(inst(Op::TypeFunction, &[5, 2]));
    words.extend(inst(Op::Constant, &[3, 6, 42]));
    words.extend(inst(Op::Function, &[2, 1, 0, 5]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::Line, &[40, 17, 4]));
    words.extend(inst(Op::ExtInst, &[2, 21, 7, 1, 30, 6]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    let instrumented = instrument(&words, ShaderStage::Compute, 0, None, 4)
        .unwrap()
        .unwrap();
    assert_eq!(
        instrumented.sites[0].source,
        Some(lampas_shader::debug::SourceLocation::new(
            Some("shader.comp".to_owned()),
            17,
            4
        ))
    );
}

#[test]
fn fragment_messages_reuse_frag_coord_and_decode_vector_arguments() {
    let instrumented = instrument(&fragment_module(), ShaderStage::Fragment, 0, Some(1), 2)
        .unwrap()
        .unwrap();
    assert_eq!(instrumented.spec_id, 1);
    let site = &instrumented.sites[0];
    assert_eq!(site.site, 0);
    assert_eq!(site.stage, ShaderStage::Fragment);
    assert_eq!(
        site.arguments,
        vec![MessageArgument {
            kind: ScalarKind::Float32,
            components: 2,
        }]
    );
    let module = load_module(&instrumented.spirv).unwrap();
    assert_eq!(
        module
            .types_global_values
            .iter()
            .filter(|instruction| instruction.class.opcode == Op::Variable)
            .count(),
        1
    );
    let mut record = [0u32; 64];
    record[0] = 0;
    record[1] = 3.5f32.to_bits();
    record[2] = 4.25f32.to_bits();
    record[5] = 1.0f32.to_bits();
    record[6] = 2.0f32.to_bits();
    let bytes = records_bytes(2, 1, &[record]);
    let (messages, truncated) = decode_records(&instrumented.sites, &bytes, 2).unwrap();
    assert!(!truncated);
    assert_eq!(messages.len(), 1);
    assert_eq!(
        messages[0].invocation,
        MessageInvocation::Fragment { x: 3.5, y: 4.25 }
    );
    assert_eq!(messages[0].text, "1.000000, 2.000000");
    assert_eq!(messages[0].invocation.describe(), "pixel 3,4");
}

#[test]
fn skips_modules_without_debug_printf_and_reports_truncation() {
    let plain = plain_compute_module();
    assert!(
        instrument(&plain, ShaderStage::Compute, 0, None, 4)
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        instrument(&plain, ShaderStage::Compute, 0, None, 0),
        Err(Error::MessageCapacity {
            capacity: 0,
            max
        }) if max == MAX_CAPACITY
    ));
    let instrumented = instrument(&compute_module(), ShaderStage::Compute, 0, None, 1)
        .unwrap()
        .unwrap();
    let mut record = [0u32; 64];
    record[0] = 0;
    record[5] = 7;
    record[6] = 2.25f32.to_bits();
    let bytes = records_bytes(1, 2, &[record]);
    let (messages, truncated) = decode_records(&instrumented.sites, &bytes, 1).unwrap();
    assert!(truncated);
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].text, "value=7 f=2.25");
    assert_eq!(
        MessageInvocation::Ray { x: 1, y: 2, z: 3 }.describe(),
        "launch 1,2,3"
    );
    let short = vec![0u8; HEADER_BYTES as usize];
    assert!(matches!(
        decode_records(&instrumented.sites, &short, 1),
        Err(Error::MessageBuffer { .. })
    ));
    let mut invalid = [0u32; 64];
    invalid[0] = 9;
    let bytes = records_bytes(1, 1, &[invalid]);
    assert!(matches!(
        decode_records(&instrumented.sites, &bytes, 1),
        Err(Error::MessageSite { site: 9, .. })
    ));
}
