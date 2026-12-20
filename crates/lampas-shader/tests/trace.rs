use std::collections::BTreeSet;

use lampas_shader::Error;
use lampas_shader::rewrite::load_module;
use lampas_shader::trace::{
    Invocation, MAX_CAPACITY, PAYLOAD_WORD, RECORD_BYTES, ScalarKind, ScalarValue, TraceConfig,
    TraceMemory, TracePoint, TraceScope, TraceStage, decode_records, instrument,
};
use rspirv::dr::Operand;
use rspirv::spirv::{
    AddressingModel, BuiltIn, Capability, Decoration, ExecutionModel, Op, StorageClass,
};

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

fn compute_module(used_spec_id: Option<u32>) -> Vec<u32> {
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
    words.extend(inst(Op::TypeFunction, &[4, 2]));
    words.extend(inst(Op::TypePointer, &[5, 7, 3]));
    words.extend(inst(Op::Constant, &[3, 6, 7]));
    if let Some(spec_id) = used_spec_id {
        words.extend(inst(Op::TypeInt, &[8, 64, 0]));
        words.extend(inst(Op::SpecConstant, &[8, 9, 0, 0]));
        words.extend(inst(Op::Decorate, &[9, Decoration::SpecId as u32, spec_id]));
        words.extend(inst(Op::Decorate, &[9, Decoration::SpecId as u32, spec_id]));
    }
    words.extend(inst(Op::Function, &[2, 1, 0, 4]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::Variable, &[5, 21, 7]));
    words.extend(inst(Op::IAdd, &[3, 22, 6, 6]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

fn fragment_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::Fragment as u32, 1];
    entry.extend(pack_name("main"));
    entry.push(10);
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, rspirv::spirv::ExecutionMode::OriginUpperLeft as u32],
    ));
    words.extend(inst(
        Op::Decorate,
        &[10, Decoration::BuiltIn as u32, BuiltIn::FragCoord as u32],
    ));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeFloat, &[3, 32]));
    words.extend(inst(Op::TypeVector, &[4, 3, 4]));
    words.extend(inst(Op::TypeFunction, &[5, 2]));
    words.extend(inst(Op::TypePointer, &[6, 1, 4]));
    words.extend(inst(Op::Variable, &[6, 10, 1]));
    words.extend(inst(Op::Function, &[2, 1, 0, 5]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::Load, &[4, 21, 10]));
    words.extend(inst(Op::CompositeExtract, &[3, 22, 21, 0]));
    words.extend(inst(Op::FAdd, &[3, 23, 22, 22]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

#[test]
fn instrument_guards_compute_entry_and_traces_scalar_results() {
    let source = compute_module(Some(63));
    let instrumented = instrument(
        &source,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Compute { x: 1, y: 2, z: 3 }),
            capacity: 8,
            spec_id: None,
        },
    )
    .unwrap();
    assert_eq!(instrumented.spec_id, 64);
    assert_eq!(instrumented.points.len(), 1);
    let point = &instrumented.points[0];
    assert_eq!(point.result_id, 22);
    assert_eq!(point.kind, ScalarKind::Uint32);
    assert_eq!(point.components, 1);
    assert!(point.instruction.contains("OpIAdd"));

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
                Operand::LiteralBit32(64)
            ]
        )
    }));
    let entry_interface = module
        .entry_points
        .iter()
        .find(|instruction| {
            matches!(
                instruction.operands.first(),
                Some(Operand::ExecutionModel(ExecutionModel::GLCompute))
            )
        })
        .unwrap();
    let built_in_variable = module
        .types_global_values
        .iter()
        .filter_map(|instruction| instruction.result_id)
        .find(|variable| {
            module.annotations.iter().any(|annotation| {
                matches!(
                    annotation.operands.as_slice(),
                    [
                        Operand::IdRef(target),
                        Operand::Decoration(Decoration::BuiltIn),
                        Operand::BuiltIn(BuiltIn::GlobalInvocationId)
                    ] if target == variable
                )
            })
        })
        .unwrap();
    assert!(
        entry_interface
            .operands
            .iter()
            .any(|operand| { matches!(operand, Operand::IdRef(id) if *id == built_in_variable) })
    );

    let function = module
        .functions
        .iter()
        .find(|function| function.def_id() == Some(1))
        .unwrap();
    assert_eq!(function.blocks.len(), 3);
    let guard = &function.blocks[0];
    assert_eq!(
        guard.label.as_ref().and_then(|label| label.result_id),
        Some(20)
    );
    assert!(
        guard
            .instructions
            .iter()
            .any(|instruction| instruction.class.opcode == Op::Variable
                && instruction.result_id == Some(21))
    );
    assert!(
        guard
            .instructions
            .iter()
            .any(|instruction| instruction.class.opcode == Op::Store)
    );
    assert!(guard.instructions.iter().any(
        |instruction| instruction.class.opcode == Op::IAdd && instruction.result_id == Some(22)
    ));
    assert!(
        guard
            .instructions
            .iter()
            .any(|instruction| instruction.class.opcode == Op::SelectionMerge)
    );
    assert!(
        guard
            .instructions
            .iter()
            .any(|instruction| instruction.class.opcode == Op::BranchConditional)
    );
    assert!(
        !guard
            .instructions
            .iter()
            .any(|instruction| instruction.class.opcode == Op::Return)
    );
    let emitted = &function.blocks[1];
    let stores = emitted
        .instructions
        .iter()
        .filter(|instruction| instruction.class.opcode == Op::Store)
        .count();
    assert!(stores >= 3);
    assert!(
        emitted
            .instructions
            .iter()
            .any(|instruction| instruction.class.opcode == Op::Branch)
    );
    let merge = &function.blocks[2];
    assert!(
        merge
            .instructions
            .iter()
            .any(|instruction| instruction.class.opcode == Op::Return)
    );
}

fn fragment_output_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::Fragment as u32, 1];
    entry.extend(pack_name("main"));
    entry.push(10);
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, rspirv::spirv::ExecutionMode::OriginUpperLeft as u32],
    ));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeFloat, &[3, 32]));
    words.extend(inst(Op::TypeVector, &[4, 3, 4]));
    words.extend(inst(Op::TypeFunction, &[5, 2]));
    words.extend(inst(Op::TypePointer, &[6, 3, 4]));
    words.extend(inst(Op::Constant, &[3, 7, 0x3f80_0000]));
    words.extend(inst(Op::Constant, &[3, 8, 0]));
    words.extend(inst(Op::Variable, &[6, 10, 3]));
    words.extend(inst(Op::Decorate, &[10, Decoration::Location as u32, 0]));
    words.extend(inst(Op::Function, &[2, 1, 0, 5]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::CompositeConstruct, &[4, 21, 7, 8, 8, 7]));
    words.extend(inst(Op::Store, &[10, 21]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

#[test]
fn instrument_attaches_spirv_source_locations_and_extracts_sources() {
    let mut source = HEADER.to_vec();
    source.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    source.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::GLCompute as u32, 1];
    entry.extend(pack_name("main"));
    source.extend(inst(Op::EntryPoint, &entry));
    source.extend(inst(
        Op::ExecutionMode,
        &[1, rspirv::spirv::ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    let mut file = vec![30];
    file.extend(pack_name("shader.comp"));
    source.extend(inst(Op::String, &file));
    let mut text = vec![3, 450, 30];
    text.extend(pack_name("void main() {}"));
    source.extend(inst(Op::Source, &text));
    source.extend(inst(Op::TypeVoid, &[2]));
    source.extend(inst(Op::TypeInt, &[3, 32, 0]));
    source.extend(inst(Op::TypeFunction, &[4, 2]));
    source.extend(inst(Op::TypePointer, &[5, 7, 3]));
    source.extend(inst(Op::Constant, &[3, 6, 7]));
    source.extend(inst(Op::Function, &[2, 1, 0, 4]));
    source.extend(inst(Op::Label, &[20]));
    source.extend(inst(Op::Line, &[30, 12, 3]));
    source.extend(inst(Op::IAdd, &[3, 22, 6, 6]));
    source.extend(inst(Op::NoLine, &[]));
    source.extend(inst(Op::Return, &[]));
    source.extend(inst(Op::FunctionEnd, &[]));

    let original = load_module(&source).unwrap();
    let sources = lampas_shader::debug::spirv_sources(&original);
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].language, 3);
    assert_eq!(sources[0].version, 450);
    assert_eq!(sources[0].file.as_deref(), Some("shader.comp"));
    assert_eq!(sources[0].text.as_deref(), Some("void main() {}"));
    let debug = lampas_shader::debug::spirv_debug_info(&source);
    assert_eq!(debug.language.as_deref(), Some("opencl"));
    assert_eq!(debug.source.as_deref(), Some("void main() {}"));
    assert_eq!(debug.line_table.len(), 1);
    assert_eq!(debug.line_table[0].file.as_deref(), Some("shader.comp"));
    assert_eq!(
        (debug.line_table[0].line, debug.line_table[0].column),
        (12, 3)
    );

    let instrumented = instrument(
        &source,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Compute { x: 0, y: 0, z: 0 }),
            capacity: 8,
            spec_id: None,
        },
    )
    .unwrap();
    assert_eq!(instrumented.points.len(), 1);
    assert_eq!(
        instrumented.points[0].source,
        Some(lampas_shader::debug::SourceLocation::new(
            Some("shader.comp".to_owned()),
            12,
            3
        ))
    );
    assert!(!instrumented.points[0].instruction.contains("OpLine"));
}

#[test]
fn instrument_fragment_reuses_frag_coord_and_rejects_bad_requests() {
    let source = fragment_module();
    let instrumented = instrument(
        &source,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Fragment { x: 3, y: 4 }),
            capacity: 16,
            spec_id: None,
        },
    )
    .unwrap();
    assert!(
        instrumented
            .points
            .iter()
            .any(|point| point.result_id == 23)
    );
    let module = load_module(&instrumented.spirv).unwrap();
    let fragment_blocks = module
        .functions
        .iter()
        .find(|function| function.def_id() == Some(1))
        .unwrap()
        .blocks
        .clone();
    let guard = &fragment_blocks[0];
    assert!(guard.instructions.iter().any(|instruction| {
        matches!(
            instruction.class.opcode,
            Op::FOrdGreaterThanEqual | Op::FOrdLessThan | Op::LogicalAnd
        )
    }));
    let frag_coord_variables = module
        .annotations
        .iter()
        .filter(|instruction| {
            matches!(
                instruction.operands.as_slice(),
                [
                    Operand::IdRef(_),
                    Operand::Decoration(Decoration::BuiltIn),
                    Operand::BuiltIn(BuiltIn::FragCoord)
                ]
            )
        })
        .count();
    assert_eq!(frag_coord_variables, 1);

    let error = instrument(
        &source,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Fragment { x: 0, y: 0 }),
            capacity: 0,
            spec_id: None,
        },
    )
    .unwrap_err();
    assert!(matches!(
        error,
        Error::TraceCapacity { capacity: 0, max } if max == MAX_CAPACITY
    ));
    let error = instrument(
        &source,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Vertex {
                vertex: 0,
                instance: 0,
            }),
            capacity: 4,
            spec_id: None,
        },
    )
    .unwrap_err();
    assert!(matches!(error, Error::NoStageEntry { stage: "vertex" }));
    let error = instrument(
        &source,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Fragment { x: 0, y: 0 }),
            capacity: 4,
            spec_id: None,
        },
    );
    assert!(error.is_ok());
}

#[test]
fn instrument_traces_output_variable_stores() {
    let source = fragment_output_module();
    let instrumented = instrument(
        &source,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Fragment { x: 3, y: 4 }),
            capacity: 16,
            spec_id: None,
        },
    )
    .unwrap();
    assert_eq!(instrumented.points.len(), 2);
    assert!(
        instrumented.points[0]
            .instruction
            .contains("OpCompositeConstruct")
    );
    assert!(instrumented.points[1].instruction.contains("OpStore"));
    assert_eq!(instrumented.points[1].result_id, 21);
    assert_eq!(instrumented.points[1].kind, ScalarKind::Float32);
    assert_eq!(instrumented.points[1].components, 4);
    let module = load_module(&instrumented.spirv).unwrap();
    assert!(module.functions.iter().any(|function| {
        function.blocks.iter().any(|block| {
            block
                .instructions
                .iter()
                .any(|instruction| instruction.class.opcode == Op::Store)
        })
    }));
}

fn write_record(bytes: &mut [u8], slot: u32, tag: u32, words: &[u32]) {
    let base = slot as usize * RECORD_BYTES as usize;
    bytes[base..base + 4].copy_from_slice(&tag.to_le_bytes());
    for (index, word) in words.iter().enumerate() {
        let offset = base + (PAYLOAD_WORD as usize + index) * 4;
        bytes[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
    }
}

#[test]
fn decode_records_reads_typed_values_and_detects_truncation() {
    let points = vec![
        TracePoint {
            result_id: 1,
            instruction: "%1 = OpConstant %uint 42".to_owned(),
            kind: ScalarKind::Uint32,
            components: 1,
            memory: TraceMemory::Register,
            access: lampas_shader::trace::TraceAccess::Value,
            role: lampas_shader::trace::TraceRole::Value,
            subgroup: None,
            source: None,
        },
        TracePoint {
            result_id: 2,
            instruction: "%2 = OpCompositeConstruct %v3float".to_owned(),
            kind: ScalarKind::Float32,
            components: 3,
            memory: TraceMemory::Register,
            access: lampas_shader::trace::TraceAccess::Value,
            role: lampas_shader::trace::TraceRole::Value,
            subgroup: None,
            source: None,
        },
        TracePoint {
            result_id: 3,
            instruction: "%3 = OpFOrdLessThan %bool".to_owned(),
            kind: ScalarKind::Bool,
            components: 1,
            memory: TraceMemory::Register,
            access: lampas_shader::trace::TraceAccess::Value,
            role: lampas_shader::trace::TraceRole::Value,
            subgroup: None,
            source: None,
        },
        TracePoint {
            result_id: 4,
            instruction: "%4 = OpISub %int".to_owned(),
            kind: ScalarKind::Int32,
            components: 1,
            memory: TraceMemory::Register,
            access: lampas_shader::trace::TraceAccess::Value,
            role: lampas_shader::trace::TraceRole::Value,
            subgroup: None,
            source: None,
        },
        TracePoint {
            result_id: 5,
            instruction: "%5 = OpConvertSToF %double".to_owned(),
            kind: ScalarKind::Float64,
            components: 1,
            memory: TraceMemory::Register,
            access: lampas_shader::trace::TraceAccess::Value,
            role: lampas_shader::trace::TraceRole::Value,
            subgroup: None,
            source: None,
        },
        TracePoint {
            result_id: 6,
            instruction: "%6 = OpSNegate %long".to_owned(),
            kind: ScalarKind::Int64,
            components: 1,
            memory: TraceMemory::Register,
            access: lampas_shader::trace::TraceAccess::Value,
            role: lampas_shader::trace::TraceRole::Value,
            subgroup: None,
            source: None,
        },
    ];
    let capacity = 8u32;
    let needed = (capacity as usize + 1) * RECORD_BYTES as usize;
    let mut bytes = vec![0xFF; needed];
    write_record(&mut bytes, 0, 0, &[42]);
    write_record(
        &mut bytes,
        1,
        1,
        &[1.5_f32.to_bits(), (-2.25_f32).to_bits(), 0.0_f32.to_bits()],
    );
    write_record(&mut bytes, 2, 2, &[1]);
    write_record(&mut bytes, 3, 3, &[(-7_i32) as u32]);
    let double = (-3.5_f64).to_bits();
    write_record(&mut bytes, 4, 4, &[double as u32, (double >> 32) as u32]);
    let negative = (-9_i64) as u64;
    write_record(
        &mut bytes,
        5,
        5,
        &[negative as u32, (negative >> 32) as u32],
    );
    let (records, truncated) = decode_records(&points, &bytes, capacity).unwrap();
    assert!(!truncated);
    assert_eq!(records.len(), 6);
    assert_eq!(
        records[0],
        lampas_shader::trace::TraceRecord::point(None, 0, vec![ScalarValue::Uint32(42)])
    );
    assert_eq!(
        records[1].event.values(),
        vec![
            ScalarValue::Float32(1.5),
            ScalarValue::Float32(-2.25),
            ScalarValue::Float32(0.0),
        ]
    );
    assert_eq!(records[2].event.values(), vec![ScalarValue::Bool(true)]);
    assert_eq!(records[3].event.values(), vec![ScalarValue::Int32(-7)]);
    assert_eq!(records[4].event.values(), vec![ScalarValue::Float64(-3.5)]);
    assert_eq!(records[5].event.values(), vec![ScalarValue::Int64(-9)]);

    let scratch = capacity as usize * RECORD_BYTES as usize;
    bytes[scratch..scratch + 4].copy_from_slice(&7u32.to_le_bytes());
    let (records, truncated) = decode_records(&points, &bytes, capacity).unwrap();
    assert!(truncated);
    assert_eq!(records.len(), 6);

    let mut corrupt = bytes.clone();
    write_record(&mut corrupt, 0, 99, &[0]);
    let error = decode_records(&points, &corrupt, capacity).unwrap_err();
    assert!(matches!(
        error,
        Error::TraceRecord {
            slot: 0,
            tag: 99,
            points: 6
        }
    ));

    let error = decode_records(&points, &bytes, capacity + 1).unwrap_err();
    assert!(matches!(error, Error::TraceBuffer { .. }));
}

fn stage_module(
    model: ExecutionModel,
    capability: Capability,
    extension: Option<&str>,
    execution_modes: &[&[u32]],
) -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::Capability, &[capability as u32]));
    if let Some(extension) = extension {
        let name = pack_name(extension);
        let mut instruction = vec![((name.len() as u32 + 1) << 16) | Op::Extension as u32];
        instruction.extend_from_slice(&name);
        words.extend(instruction);
    }
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![model as u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(Op::EntryPoint, &entry));
    for mode in execution_modes {
        words.extend(inst(Op::ExecutionMode, mode));
    }
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeFloat, &[3, 32]));
    words.extend(inst(Op::TypeFunction, &[4, 2]));
    words.extend(inst(Op::Function, &[2, 1, 0, 4]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

fn builtins_of(module: &rspirv::dr::Module) -> Vec<BuiltIn> {
    module
        .annotations
        .iter()
        .filter_map(|instruction| match instruction.operands.as_slice() {
            [
                Operand::IdRef(_),
                Operand::Decoration(Decoration::BuiltIn),
                Operand::BuiltIn(built_in),
            ] => Some(*built_in),
            _ => None,
        })
        .collect()
}

fn assert_guard(module: &rspirv::dr::Module, expected: &[BuiltIn], extra_op: Option<Op>) {
    let builtins = builtins_of(module);
    for built_in in expected {
        assert_eq!(
            builtins.iter().filter(|value| *value == built_in).count(),
            1,
            "{built_in:?} in {builtins:?}"
        );
    }
    let entry = module
        .entry_points
        .iter()
        .find(|instruction| {
            matches!(
                instruction.operands.first(),
                Some(Operand::ExecutionModel(model)) if *model != ExecutionModel::GLCompute
            )
        })
        .expect("stage entry point");
    let interface: Vec<u32> = entry
        .operands
        .iter()
        .filter_map(|operand| match operand {
            Operand::IdRef(id) => Some(*id),
            _ => None,
        })
        .collect();
    let variables: Vec<u32> = module
        .annotations
        .iter()
        .filter_map(|instruction| match instruction.operands.as_slice() {
            [
                Operand::IdRef(variable),
                Operand::Decoration(Decoration::BuiltIn),
                Operand::BuiltIn(built_in),
            ] if expected.contains(built_in) => Some(*variable),
            _ => None,
        })
        .collect();
    for variable in variables {
        assert!(interface.contains(&variable), "interface misses {variable}");
    }
    let function = module
        .functions
        .iter()
        .find(|function| function.def_id() == Some(1))
        .unwrap();
    let guard = &function.blocks[0];
    assert!(
        guard
            .instructions
            .iter()
            .any(|instruction| instruction.class.opcode == Op::Store)
    );
    if let Some(op) = extra_op {
        assert!(
            guard
                .instructions
                .iter()
                .any(|instruction| instruction.class.opcode == op),
            "guard misses {op:?}"
        );
    }
}

#[test]
fn instrument_guards_geometry_and_tessellation_stages() {
    let geometry = stage_module(
        ExecutionModel::Geometry,
        Capability::Geometry,
        None,
        &[
            &[1, rspirv::spirv::ExecutionMode::InputPoints as u32],
            &[1, rspirv::spirv::ExecutionMode::OutputPoints as u32],
            &[1, rspirv::spirv::ExecutionMode::OutputVertices as u32, 1],
            &[1, rspirv::spirv::ExecutionMode::Invocations as u32, 1],
        ],
    );
    let instrumented = instrument(
        &geometry,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Geometry {
                primitive: 2,
                invocation: 1,
            }),
            capacity: 4,
            spec_id: None,
        },
    )
    .unwrap();
    assert_guard(
        &load_module(&instrumented.spirv).unwrap(),
        &[BuiltIn::PrimitiveId, BuiltIn::InvocationId],
        Some(Op::IEqual),
    );

    let control = stage_module(
        ExecutionModel::TessellationControl,
        Capability::Tessellation,
        None,
        &[
            &[1, rspirv::spirv::ExecutionMode::OutputVertices as u32, 1],
            &[1, rspirv::spirv::ExecutionMode::LocalSize as u32, 1, 1, 1],
        ],
    );
    let instrumented = instrument(
        &control,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::TessellationControl {
                patch: 3,
                vertex: 0,
            }),
            capacity: 4,
            spec_id: None,
        },
    )
    .unwrap();
    assert_guard(
        &load_module(&instrumented.spirv).unwrap(),
        &[BuiltIn::PrimitiveId, BuiltIn::InvocationId],
        Some(Op::IEqual),
    );

    let evaluation = stage_module(
        ExecutionModel::TessellationEvaluation,
        Capability::Tessellation,
        None,
        &[
            &[1, rspirv::spirv::ExecutionMode::Triangles as u32],
            &[1, rspirv::spirv::ExecutionMode::SpacingEqual as u32],
            &[1, rspirv::spirv::ExecutionMode::VertexOrderCcw as u32],
        ],
    );
    let instrumented = instrument(
        &evaluation,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::TessellationEvaluation {
                patch: 4,
                coord: [0.25, 0.5, 0.25],
            }),
            capacity: 4,
            spec_id: None,
        },
    )
    .unwrap();
    assert_guard(
        &load_module(&instrumented.spirv).unwrap(),
        &[BuiltIn::PrimitiveId, BuiltIn::TessCoord],
        Some(Op::FOrdLessThanEqual),
    );

    let error = instrument(
        &geometry,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Compute { x: 0, y: 0, z: 0 }),
            capacity: 4,
            spec_id: None,
        },
    )
    .unwrap_err();
    assert!(matches!(error, Error::NoStageEntry { stage: "compute" }));
}

#[test]
fn instrument_guards_mesh_and_task_stages_and_describes_invocations() {
    let mesh = stage_module(
        ExecutionModel::MeshEXT,
        Capability::MeshShadingEXT,
        Some("SPV_EXT_mesh_shader"),
        &[
            &[1, rspirv::spirv::ExecutionMode::OutputTrianglesEXT as u32],
            &[1, rspirv::spirv::ExecutionMode::OutputVertices as u32, 1],
            &[
                1,
                rspirv::spirv::ExecutionMode::OutputPrimitivesEXT as u32,
                1,
            ],
            &[1, rspirv::spirv::ExecutionMode::LocalSize as u32, 1, 1, 1],
        ],
    );
    let instrumented = instrument(
        &mesh,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Mesh { x: 1, y: 2, z: 3 }),
            capacity: 4,
            spec_id: None,
        },
    )
    .unwrap();
    assert_guard(
        &load_module(&instrumented.spirv).unwrap(),
        &[BuiltIn::GlobalInvocationId],
        Some(Op::CompositeExtract),
    );

    let task = stage_module(
        ExecutionModel::TaskEXT,
        Capability::MeshShadingEXT,
        Some("SPV_EXT_mesh_shader"),
        &[&[1, rspirv::spirv::ExecutionMode::LocalSize as u32, 1, 1, 1]],
    );
    let instrumented = instrument(
        &task,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Task { x: 4, y: 5, z: 6 }),
            capacity: 4,
            spec_id: None,
        },
    )
    .unwrap();
    assert_guard(
        &load_module(&instrumented.spirv).unwrap(),
        &[BuiltIn::GlobalInvocationId],
        Some(Op::LogicalAnd),
    );

    assert_eq!(
        Invocation::Geometry {
            primitive: 2,
            invocation: 1
        }
        .describe(),
        "primitive 2 invocation 1"
    );
    assert_eq!(
        Invocation::TessellationControl {
            patch: 3,
            vertex: 2
        }
        .describe(),
        "patch 3 vertex 2"
    );
    assert_eq!(
        Invocation::TessellationEvaluation {
            patch: 4,
            coord: [0.25, 0.5, 0.25]
        }
        .describe(),
        "patch 4 tess 0.25, 0.5, 0.25"
    );
    assert_eq!(
        Invocation::Task { x: 1, y: 2, z: 3 }.describe(),
        "global 1,2,3"
    );
    assert_eq!(Invocation::Mesh { x: 1, y: 2, z: 3 }.stage().name(), "mesh");
    assert_eq!(
        Invocation::TessellationEvaluation {
            patch: 0,
            coord: [0.0; 3]
        }
        .stage()
        .shader_stage()
        .vulkan_flag(),
        0x4
    );
}

#[test]
fn instrument_guards_ray_tracing_stages_by_launch_id() {
    let stages = [
        (
            TraceStage::RayGeneration,
            ExecutionModel::RayGenerationKHR,
            0x100,
        ),
        (
            TraceStage::Intersection,
            ExecutionModel::IntersectionKHR,
            0x1000,
        ),
        (TraceStage::AnyHit, ExecutionModel::AnyHitKHR, 0x200),
        (TraceStage::ClosestHit, ExecutionModel::ClosestHitKHR, 0x400),
        (TraceStage::Miss, ExecutionModel::MissKHR, 0x800),
        (TraceStage::Callable, ExecutionModel::CallableKHR, 0x2000),
    ];
    for (stage, model, flag) in stages {
        let mut source = stage_module(
            model,
            Capability::RayTracingKHR,
            Some("SPV_KHR_ray_tracing"),
            &[],
        );
        source[1] = 0x0001_0400;
        let invocation = Invocation::Ray {
            stage,
            x: 2,
            y: 3,
            z: 4,
        };
        assert_eq!(invocation.stage(), stage);
        assert_eq!(
            invocation.describe(),
            format!("{} launch 2,3,4", stage.name())
        );
        assert_eq!(stage.shader_stage().vulkan_flag(), flag);
        let instrumented = instrument(
            &source,
            &TraceConfig {
                scope: TraceScope::Invocation(invocation),
                capacity: 4,
                spec_id: None,
            },
        )
        .unwrap();
        let module = load_module(&instrumented.spirv).unwrap();
        assert_guard(&module, &[BuiltIn::LaunchIdKHR], Some(Op::LogicalAnd));
        assert!(module.entry_points.iter().any(|instruction| {
            matches!(
                instruction.operands.first(),
                Some(Operand::ExecutionModel(entry)) if *entry == model
            )
        }));
        let interface: Vec<u32> = module
            .entry_points
            .iter()
            .find(|instruction| {
                matches!(
                    instruction.operands.first(),
                    Some(Operand::ExecutionModel(entry)) if *entry == model
                )
            })
            .unwrap()
            .operands
            .iter()
            .filter_map(|operand| match operand {
                Operand::IdRef(id) => Some(*id),
                _ => None,
            })
            .collect();
        for variable in &module.types_global_values {
            if variable.class.opcode == Op::Variable
                && matches!(
                    variable.operands.first(),
                    Some(Operand::StorageClass(StorageClass::Private))
                )
            {
                let id = variable.result_id.unwrap();
                assert!(
                    interface.contains(&id),
                    "spir-v 1.4 interface misses private counter %{id}"
                );
            }
        }
    }
    let wrong = stage_module(
        ExecutionModel::RayGenerationKHR,
        Capability::RayTracingKHR,
        Some("SPV_KHR_ray_tracing"),
        &[],
    );
    let error = instrument(
        &wrong,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Ray {
                stage: TraceStage::Miss,
                x: 0,
                y: 0,
                z: 0,
            }),
            capacity: 4,
            spec_id: None,
        },
    )
    .unwrap_err();
    assert!(matches!(error, Error::NoStageEntry { stage: "miss" }));
}

fn branched_module() -> Vec<u32> {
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
    words.extend(inst(Op::Constant, &[3, 6, 0]));
    words.extend(inst(Op::Function, &[2, 1, 0, 5]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::IAdd, &[3, 7, 6, 6]));
    words.extend(inst(Op::IEqual, &[4, 8, 7, 6]));
    words.extend(inst(Op::SelectionMerge, &[30, 0]));
    words.extend(inst(Op::BranchConditional, &[8, 21, 22]));
    words.extend(inst(Op::Label, &[21]));
    words.extend(inst(Op::IAdd, &[3, 9, 7, 6]));
    words.extend(inst(Op::Branch, &[30]));
    words.extend(inst(Op::Label, &[22]));
    words.extend(inst(Op::IAdd, &[3, 10, 6, 7]));
    words.extend(inst(Op::Branch, &[30]));
    words.extend(inst(Op::Label, &[30]));
    words.extend(inst(Op::Phi, &[3, 11, 9, 21, 10, 22]));
    words.extend(inst(Op::IAdd, &[3, 12, 11, 11]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

#[test]
fn instrument_preserves_branches_and_remaps_phi_predecessors() {
    let source = branched_module();
    let instrumented = instrument(
        &source,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Compute { x: 0, y: 0, z: 0 }),
            capacity: 4,
            spec_id: None,
        },
    )
    .unwrap();
    let module = load_module(&instrumented.spirv).unwrap();
    let function = module
        .functions
        .iter()
        .find(|function| function.def_id() == Some(1))
        .unwrap();
    let labels: BTreeSet<u32> = function
        .blocks
        .iter()
        .filter_map(|block| block.label.as_ref().and_then(|label| label.result_id))
        .collect();
    assert!(labels.contains(&21));
    assert!(labels.contains(&22));
    assert!(labels.contains(&30));
    let phi = function
        .blocks
        .iter()
        .flat_map(|block| block.instructions.iter())
        .find(|instruction| instruction.class.opcode == Op::Phi)
        .expect("merge phi");
    let parents: Vec<u32> = phi
        .operands
        .chunks(2)
        .filter_map(|pair| match pair.get(1) {
            Some(Operand::IdRef(parent)) => Some(*parent),
            _ => None,
        })
        .collect();
    assert_eq!(parents.len(), 2);
    for parent in parents {
        let block = function
            .blocks
            .iter()
            .find(|block| block.label.as_ref().and_then(|label| label.result_id) == Some(parent))
            .unwrap_or_else(|| panic!("phi predecessor {parent} is not a block label"));
        let terminates_to_merge = block.instructions.last().is_some_and(|instruction| {
            instruction.class.opcode == Op::Branch
                && matches!(
                    instruction.operands.as_slice(),
                    [Operand::IdRef(target)] if *target == 30
                )
        });
        assert!(
            terminates_to_merge,
            "phi predecessor {parent} does not branch to 30"
        );
    }
    let entry = function
        .blocks
        .iter()
        .find(|block| block.label.as_ref().and_then(|label| label.result_id) == Some(20))
        .unwrap();
    assert!(entry.instructions.iter().any(
        |instruction| instruction.class.opcode == Op::IAdd && instruction.result_id == Some(7)
    ));
    assert!(
        !entry
            .instructions
            .iter()
            .any(|instruction| instruction.class.opcode == Op::Return)
    );
}

fn half16_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::Capability, &[Capability::Int16 as u32]));
    words.extend(inst(Op::Capability, &[Capability::Float16 as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::GLCompute as u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, rspirv::spirv::ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeFloat, &[3, 16]));
    words.extend(inst(Op::TypeInt, &[4, 16, 1]));
    words.extend(inst(Op::TypeInt, &[5, 16, 0]));
    words.extend(inst(Op::Constant, &[3, 6, 0x3c00]));
    words.extend(inst(Op::Constant, &[3, 7, 0x4000]));
    words.extend(inst(Op::Constant, &[4, 8, 0xfffd]));
    words.extend(inst(Op::Constant, &[4, 9, 5]));
    words.extend(inst(Op::Constant, &[5, 10, 7]));
    words.extend(inst(Op::Constant, &[5, 11, 2]));
    words.extend(inst(Op::TypeFunction, &[12, 2]));
    words.extend(inst(Op::Function, &[2, 1, 0, 12]));
    words.extend(inst(Op::Label, &[30]));
    words.extend(inst(Op::FAdd, &[3, 31, 6, 7]));
    words.extend(inst(Op::IAdd, &[4, 32, 8, 9]));
    words.extend(inst(Op::IAdd, &[5, 33, 10, 11]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

#[test]
fn trace_instruments_16_bit_scalar_values_and_decodes_them() {
    let words = half16_module();
    let traced = instrument(
        &words,
        &TraceConfig {
            scope: TraceScope::Invocation(Invocation::Compute { x: 0, y: 0, z: 0 }),
            capacity: 8,
            spec_id: None,
        },
    )
    .expect("16-bit trace instruments");
    assert_eq!(traced.points.len(), 3);
    assert_eq!(traced.points[0].kind, ScalarKind::Float16);
    assert_eq!(traced.points[1].kind, ScalarKind::Int16);
    assert_eq!(traced.points[2].kind, ScalarKind::Uint16);
    assert_eq!(traced.points[0].components, 1);
    let module = load_module(&traced.spirv).expect("16-bit instrumented module loads");
    let ops: Vec<Op> = module.functions[0]
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .map(|instruction| instruction.class.opcode)
        .collect();
    assert!(ops.contains(&Op::FConvert));
    assert!(ops.contains(&Op::SConvert));
    assert!(ops.contains(&Op::UConvert));

    let capacity = 4u32;
    let mut bytes = vec![0xFF; (capacity as usize + 1) * RECORD_BYTES as usize];
    write_record(&mut bytes, 0, 0, &[1.5f32.to_bits()]);
    write_record(&mut bytes, 1, 1, &[(-3_i32) as u32]);
    write_record(&mut bytes, 2, 2, &[7]);
    let (records, truncated) = decode_records(&traced.points, &bytes, capacity).unwrap();
    assert!(!truncated);
    assert_eq!(records[0].event.values(), vec![ScalarValue::Float16(1.5)]);
    assert_eq!(records[1].event.values(), vec![ScalarValue::Int16(-3)]);
    assert_eq!(records[2].event.values(), vec![ScalarValue::Uint16(7)]);
}

fn workgroup_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::GLCompute as u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, rspirv::spirv::ExecutionMode::LocalSize as u32, 4, 1, 1],
    ));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeInt, &[3, 32, 0]));
    words.extend(inst(Op::TypeFunction, &[4, 2]));
    words.extend(inst(
        Op::TypePointer,
        &[5, StorageClass::Workgroup as u32, 3],
    ));
    words.extend(inst(Op::Constant, &[3, 6, 0]));
    words.extend(inst(Op::Constant, &[3, 7, 1]));
    words.extend(inst(Op::Variable, &[5, 10, StorageClass::Workgroup as u32]));
    words.extend(inst(Op::Function, &[2, 1, 0, 4]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::Load, &[3, 21, 10]));
    words.extend(inst(Op::IAdd, &[3, 22, 21, 7]));
    words.extend(inst(Op::Store, &[10, 22]));
    words.extend(inst(
        Op::ControlBarrier,
        &[
            rspirv::spirv::Scope::Workgroup as u32,
            rspirv::spirv::Scope::Workgroup as u32,
            rspirv::spirv::MemorySemantics::ACQUIRE_RELEASE.bits()
                | rspirv::spirv::MemorySemantics::WORKGROUP_MEMORY.bits(),
        ],
    ));
    words.extend(inst(
        Op::MemoryBarrier,
        &[
            rspirv::spirv::Scope::Workgroup as u32,
            rspirv::spirv::MemorySemantics::WORKGROUP_MEMORY.bits(),
        ],
    ));
    words.extend(inst(Op::Load, &[3, 23, 10]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

#[test]
fn workgroup_scope_instruments_workgroup_guard_barrier_and_shared_stores() {
    let source = workgroup_module();
    let instrumented = instrument(
        &source,
        &TraceConfig {
            scope: TraceScope::Workgroup {
                workgroup: [2, 3, 4],
            },
            capacity: 8,
            spec_id: None,
        },
    )
    .unwrap();
    let memories: Vec<TraceMemory> = instrumented
        .points
        .iter()
        .map(|point| point.memory)
        .collect();
    assert_eq!(
        memories,
        vec![
            TraceMemory::Workgroup,
            TraceMemory::Register,
            TraceMemory::Workgroup,
            TraceMemory::Workgroup,
        ]
    );
    let accesses: Vec<lampas_shader::trace::TraceAccess> = instrumented
        .points
        .iter()
        .map(|point| point.access)
        .collect();
    assert_eq!(
        accesses,
        vec![
            lampas_shader::trace::TraceAccess::Read,
            lampas_shader::trace::TraceAccess::Value,
            lampas_shader::trace::TraceAccess::Write,
            lampas_shader::trace::TraceAccess::Read,
        ]
    );
    assert_eq!(instrumented.points[2].kind, ScalarKind::Uint32);
    assert_eq!(instrumented.points[2].result_id, 22);
    assert!(instrumented.points[2].instruction.contains("OpStore"));

    let module = load_module(&instrumented.spirv).unwrap();
    let builtins = builtins_of(&module);
    assert!(builtins.contains(&BuiltIn::WorkgroupId));
    assert!(builtins.contains(&BuiltIn::LocalInvocationIndex));
    assert!(!builtins.contains(&BuiltIn::GlobalInvocationId));
    assert_eq!(
        builtins
            .iter()
            .filter(|builtin| **builtin == BuiltIn::WorkgroupId)
            .count(),
        1
    );
    assert!(
        module.types_global_values.iter().any(|instruction| {
            instruction.class.opcode == Op::Constant
                && matches!(
                    instruction.operands.as_slice(),
                    [Operand::LiteralBit32(value)] if *value == lampas_shader::trace::BARRIER_TAG
                )
        }),
        "barrier marker constant is missing"
    );
}

#[test]
fn decode_records_reads_invocations_and_barrier_markers() {
    let points = vec![TracePoint {
        result_id: 1,
        instruction: "%1 = OpLoad %uint".to_owned(),
        kind: ScalarKind::Uint32,
        components: 1,
        memory: TraceMemory::Register,
        access: lampas_shader::trace::TraceAccess::Value,
        role: lampas_shader::trace::TraceRole::Value,
        subgroup: None,
        source: None,
    }];
    let capacity = 4u32;
    let mut bytes = vec![0xFFu8; (capacity as usize + 1) * RECORD_BYTES as usize];
    let write = |bytes: &mut [u8], slot: u32, tag: u32, invocation: u32, payload: u32| {
        let base = slot as usize * RECORD_BYTES as usize;
        bytes[base..base + 4].copy_from_slice(&tag.to_le_bytes());
        bytes[base + 4..base + 8]
            .copy_from_slice(&lampas_shader::trace::invocation_wire(invocation).to_le_bytes());
        bytes[base + 8..base + 12].copy_from_slice(&payload.to_le_bytes());
    };
    write(&mut bytes, 0, 0, 2, 42);
    write(
        &mut bytes,
        1,
        lampas_shader::trace::BARRIER_TAG,
        2,
        lampas_shader::trace::BarrierKind::Memory.wire(),
    );
    write(&mut bytes, 2, 0, 0, 7);
    let (records, truncated) = decode_records(&points, &bytes, capacity).unwrap();
    assert!(!truncated);
    assert_eq!(records.len(), 3);
    assert_eq!(records[0].event.point(), Some(0));
    assert_eq!(records[0].invocation, Some(2));
    assert_eq!(records[0].event.values(), vec![ScalarValue::Uint32(42)]);
    assert_eq!(
        records[1].event,
        lampas_shader::trace::TraceEvent::Barrier {
            kind: lampas_shader::trace::BarrierKind::Memory,
            signature: Default::default(),
        }
    );
    assert_eq!(records[1].invocation, Some(2));
    assert_eq!(records[2].invocation, Some(0));
    assert_eq!(records[2].event.values(), vec![ScalarValue::Uint32(7)]);
}

#[test]
fn workgroup_simulation_orders_phases_by_invocation_and_barriers() {
    use lampas_core::ObjectId;
    let trace = lampas_shader::trace::Trace {
        pipeline: ObjectId::from_raw(1),
        shader: ObjectId::from_raw(2),
        shader_object: false,
        stage: TraceStage::Compute,
        group: None,
        scope: TraceScope::Workgroup {
            workgroup: [0, 0, 0],
        },
        points: vec![TracePoint {
            result_id: 1,
            instruction: "%1 = OpIAdd %uint".to_owned(),
            kind: ScalarKind::Uint32,
            components: 1,
            memory: TraceMemory::Register,
            access: lampas_shader::trace::TraceAccess::Value,
            role: lampas_shader::trace::TraceRole::Value,
            subgroup: None,
            source: None,
        }],
        records: vec![
            lampas_shader::trace::TraceRecord::point(Some(0), 0, vec![ScalarValue::Uint32(1)]),
            lampas_shader::trace::TraceRecord::point(Some(1), 0, vec![ScalarValue::Uint32(2)]),
            lampas_shader::trace::TraceRecord::barrier(
                Some(0),
                lampas_shader::trace::BarrierKind::Control,
            ),
            lampas_shader::trace::TraceRecord::barrier(
                Some(1),
                lampas_shader::trace::BarrierKind::Control,
            ),
            lampas_shader::trace::TraceRecord::point(Some(0), 0, vec![ScalarValue::Uint32(3)]),
            lampas_shader::trace::TraceRecord::point(Some(1), 0, vec![ScalarValue::Uint32(4)]),
        ],
        capacity: 16,
        truncated: false,
    };
    let simulation = trace.simulate().expect("workgroup simulation");
    assert_eq!(simulation.invocations, vec![0, 1]);
    assert!(simulation.consistent);
    assert_eq!(simulation.phases.len(), 2);
    assert_eq!(simulation.phases[0].records, vec![0, 1]);
    assert_eq!(simulation.phases[0].barriers, vec![0, 1]);
    assert_eq!(simulation.phases[1].records, vec![4, 5]);
    assert!(simulation.phases[1].barriers.is_empty());

    let mut inconsistent = lampas_shader::trace::Trace {
        pipeline: ObjectId::from_raw(1),
        shader: ObjectId::from_raw(2),
        shader_object: false,
        stage: TraceStage::Compute,
        group: None,
        scope: TraceScope::Workgroup {
            workgroup: [0, 0, 0],
        },
        points: trace.points.clone(),
        records: trace.records.clone(),
        capacity: 16,
        truncated: false,
    };
    inconsistent.records.remove(3);
    let simulation = inconsistent.simulate().expect("workgroup simulation");
    assert!(!simulation.consistent);
    let single = lampas_shader::trace::Trace {
        pipeline: ObjectId::from_raw(1),
        shader: ObjectId::from_raw(2),
        shader_object: false,
        stage: TraceStage::Compute,
        group: None,
        scope: TraceScope::Invocation(Invocation::Compute { x: 0, y: 0, z: 0 }),
        points: trace.points.clone(),
        records: trace.records.clone(),
        capacity: 16,
        truncated: false,
    };
    assert!(single.simulate().is_none());
}

#[test]
fn workgroup_simulation_verifies_subgroup_data_flow_and_reports_mismatch() {
    use lampas_core::ObjectId;
    use lampas_shader::trace::{
        SubgroupOp, SubgroupOperation, Trace, TraceAccess, TracePoint, TraceRecord, TraceRole,
    };
    let point = |instruction: &str,
                 memory: TraceMemory,
                 access: TraceAccess,
                 role: TraceRole,
                 subgroup: Option<SubgroupOperation>| TracePoint {
        result_id: 1,
        instruction: instruction.to_owned(),
        kind: ScalarKind::Uint32,
        components: 1,
        memory,
        access,
        role,
        subgroup,
        source: None,
    };
    let trace = Trace {
        pipeline: ObjectId::from_raw(1),
        shader: ObjectId::from_raw(2),
        shader_object: false,
        stage: TraceStage::Compute,
        group: None,
        scope: TraceScope::Workgroup {
            workgroup: [0, 0, 0],
        },
        points: vec![
            point(
                "%1 = OpLoad %shared",
                TraceMemory::Workgroup,
                TraceAccess::Read,
                TraceRole::Value,
                None,
            ),
            point(
                "%2 = OpLoad %lane",
                TraceMemory::Register,
                TraceAccess::Value,
                TraceRole::SubgroupLane,
                None,
            ),
            point(
                "%3 = OpGroupNonUniformIAdd %uint",
                TraceMemory::Register,
                TraceAccess::Value,
                TraceRole::Value,
                Some(SubgroupOperation {
                    op: SubgroupOp::Add,
                    source: Some(0),
                    lane: None,
                }),
            ),
        ],
        records: vec![
            TraceRecord::point(Some(0), 0, vec![ScalarValue::Uint32(1)]),
            TraceRecord::point(Some(0), 1, vec![ScalarValue::Uint32(0)]),
            TraceRecord::point(Some(0), 2, vec![ScalarValue::Uint32(3)]),
            TraceRecord::point(Some(1), 0, vec![ScalarValue::Uint32(2)]),
            TraceRecord::point(Some(1), 1, vec![ScalarValue::Uint32(1)]),
            TraceRecord::point(Some(1), 2, vec![ScalarValue::Uint32(3)]),
        ],
        capacity: 16,
        truncated: false,
    };
    let simulation = trace.simulate().expect("workgroup simulation");
    assert!(simulation.consistent);
    assert_eq!(simulation.subgroups.len(), 1);
    let subgroup = &simulation.subgroups[0];
    assert_eq!(subgroup.lanes, vec![(0, 0), (1, 1)]);
    assert_eq!(subgroup.operations, 1);
    assert_eq!(subgroup.verified, 1);
    assert!(subgroup.consistent);

    let mut mismatched = trace.clone();
    mismatched.records[5] = TraceRecord::point(Some(1), 2, vec![ScalarValue::Uint32(99)]);
    let simulation = mismatched.simulate().expect("workgroup simulation");
    assert!(!simulation.consistent);
    let subgroup = &simulation.subgroups[0];
    assert_eq!(subgroup.verified, 0);
    assert!(!subgroup.consistent);
    assert!(
        subgroup
            .diagnostics
            .iter()
            .any(|message| message.contains("data flow yields 3")),
        "{:?}",
        subgroup.diagnostics
    );

    let mut barriers = trace.clone();
    barriers.records.push(TraceRecord::barrier(
        Some(0),
        lampas_shader::trace::BarrierKind::Control,
    ));
    barriers.records.push(TraceRecord::barrier_with(
        Some(1),
        lampas_shader::trace::BarrierKind::Control,
        lampas_shader::trace::BarrierSignature {
            execution_scope: Some(2),
            memory_scope: Some(2),
            semantics: 0x1,
        },
    ));
    let simulation = barriers.simulate().expect("workgroup simulation");
    assert!(!simulation.consistent);
    assert!(
        simulation
            .diagnostics
            .iter()
            .any(|message| message.contains("barrier 0")),
        "{:?}",
        simulation.diagnostics
    );
}

fn raw_inst(opcode: u32, operands: &[u32]) -> Vec<u32> {
    let mut words = vec![((operands.len() as u32 + 1) << 16) | opcode];
    words.extend_from_slice(operands);
    words
}

fn split_barrier_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::Capability, &[6141]));
    let mut extension = vec![];
    extension.extend(pack_name("SPV_EXT_split_barrier"));
    words.extend(inst(Op::Extension, &extension));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::GLCompute as u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, rspirv::spirv::ExecutionMode::LocalSize as u32, 4, 1, 1],
    ));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeInt, &[3, 32, 0]));
    words.extend(inst(Op::TypeFunction, &[4, 2]));
    words.extend(inst(
        Op::TypePointer,
        &[5, StorageClass::Workgroup as u32, 3],
    ));
    words.extend(inst(Op::Constant, &[3, 6, 0]));
    words.extend(inst(Op::Constant, &[3, 7, 1]));
    words.extend(inst(Op::Constant, &[3, 8, 2]));
    words.extend(inst(
        Op::Constant,
        &[
            3,
            9,
            rspirv::spirv::MemorySemantics::ACQUIRE_RELEASE.bits()
                | rspirv::spirv::MemorySemantics::WORKGROUP_MEMORY.bits(),
        ],
    ));
    words.extend(inst(Op::Variable, &[5, 10, StorageClass::Workgroup as u32]));
    words.extend(inst(Op::Function, &[2, 1, 0, 4]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::Load, &[3, 21, 10]));
    words.extend(inst(Op::IAdd, &[3, 22, 21, 7]));
    words.extend(inst(Op::Store, &[10, 22]));
    words.extend(raw_inst(6142, &[8, 8, 9]));
    words.extend(inst(Op::Load, &[3, 23, 10]));
    words.extend(raw_inst(6143, &[8, 8, 9]));
    words.extend(inst(Op::Load, &[3, 24, 10]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

#[test]
fn split_barrier_trace_instruments_arrive_and_wait_markers() {
    let source = split_barrier_module();
    let instrumented = instrument(
        &source,
        &TraceConfig {
            scope: TraceScope::Workgroup {
                workgroup: [0, 0, 0],
            },
            capacity: 8,
            spec_id: None,
        },
    )
    .expect("split barrier trace instruments");
    assert_eq!(instrumented.points.len(), 5);
    let count_opcode = |words: &[u32], opcode: u16| -> usize {
        let mut cursor = 5usize;
        let mut count = 0usize;
        while cursor < words.len() {
            let header = words[cursor];
            let length = (header >> 16) as usize;
            let code = (header & 0xffff) as u16;
            if code == opcode {
                count += 1;
            }
            cursor += length;
        }
        count
    };
    assert_eq!(count_opcode(&instrumented.spirv, 6142), 1);
    assert_eq!(count_opcode(&instrumented.spirv, 6143), 1);
    let module = load_module(&instrumented.spirv).expect("split barrier traced module loads");
    let ops: Vec<Op> = module.functions[0]
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .map(|instruction| instruction.class.opcode)
        .collect();
    assert!(ops.contains(&Op::ControlBarrierArriveINTEL));
    assert!(ops.contains(&Op::ControlBarrierWaitINTEL));
    assert_eq!(lampas_shader::trace::BarrierKind::Arrive.wire(), 2);
    assert_eq!(
        lampas_shader::trace::BarrierKind::from_wire(3),
        Some(lampas_shader::trace::BarrierKind::Wait)
    );
}
