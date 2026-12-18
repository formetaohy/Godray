use lampas_shader::rewrite::load_module;
use lampas_shader::tesout::{
    EvaluationConfig, VERTEX_DATA_OFFSET, execution_modes, instrument_evaluation,
};
use rspirv::dr::Operand;
use rspirv::spirv::{
    AddressingModel, BuiltIn, Capability, Decoration, ExecutionMode, ExecutionModel, MemoryAccess,
    Op,
};

const HEADER: [u32; 5] = [0x0723_0203, 0x0001_0000, 0, 200, 0];
const STORAGE_OUTPUT: u32 = 3;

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

fn name(target: u32, text: &str) -> Vec<u32> {
    let mut operands = vec![target];
    operands.extend(pack_name(text));
    inst(Op::Name, &operands)
}

fn config() -> EvaluationConfig {
    EvaluationConfig {
        patch_span: 4,
        patch_base: 0,
        instance_span: 4,
        instance_input: None,
    }
}

fn evaluation_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::Capability, &[Capability::Tessellation as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::TessellationEvaluation as u32, 1];
    entry.extend(pack_name("main"));
    entry.extend_from_slice(&[50, 60]);
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::Triangles as u32],
    ));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::SpacingEqual as u32],
    ));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::VertexOrderCcw as u32],
    ));
    words.extend(name(50, "texcoord"));
    words.extend(name(60, "position"));
    words.extend(inst(Op::Decorate, &[50, Decoration::Location as u32, 0]));
    words.extend(inst(
        Op::Decorate,
        &[60, Decoration::BuiltIn as u32, BuiltIn::Position as u32],
    ));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeInt, &[3, 32, 0]));
    words.extend(inst(Op::TypeFloat, &[4, 32]));
    words.extend(inst(Op::TypeVector, &[5, 4, 4]));
    words.extend(inst(Op::TypeVector, &[6, 4, 2]));
    words.extend(inst(Op::TypePointer, &[51, STORAGE_OUTPUT, 6]));
    words.extend(inst(Op::Variable, &[51, 50, STORAGE_OUTPUT]));
    words.extend(inst(Op::TypePointer, &[61, STORAGE_OUTPUT, 5]));
    words.extend(inst(Op::Variable, &[61, 60, STORAGE_OUTPUT]));
    words.extend(inst(Op::TypeFunction, &[15, 2]));
    words.extend(inst(Op::Constant, &[4, 16, 0]));
    words.extend(inst(Op::ConstantComposite, &[5, 17, 16, 16, 16, 16]));
    words.extend(inst(Op::ConstantComposite, &[6, 18, 16, 16]));
    words.extend(inst(Op::Function, &[2, 1, 0, 15]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::Store, &[50, 18]));
    words.extend(inst(Op::Store, &[60, 17]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

#[test]
fn instrument_rejects_vertex_modules() {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::Vertex as u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(Op::EntryPoint, &entry));
    let error = instrument_evaluation(&words, &config(), None).expect_err("vertex rejected");
    assert!(matches!(
        error,
        lampas_shader::Error::NoStageEntry {
            stage: "tessellation evaluation"
        }
    ));
}

#[test]
fn instrumented_evaluation_loads_tess_coord_with_vector_type() {
    let words = evaluation_module();
    let instrumented = instrument_evaluation(&words, &config(), None).expect("instrumented");
    let loaded = load_module(&instrumented.spirv).expect("parses");
    let coord_variable = loaded
        .types_global_values
        .iter()
        .filter(|instruction| instruction.class.opcode == Op::Variable)
        .filter_map(|instruction| instruction.result_id)
        .find(|variable| {
            loaded.annotations.iter().any(|annotation| {
                matches!(
                    annotation.operands.as_slice(),
                    [
                        Operand::IdRef(target),
                        Operand::Decoration(Decoration::BuiltIn),
                        Operand::BuiltIn(BuiltIn::TessCoord)
                    ] if target == variable
                )
            })
        })
        .expect("tess coord input variable");
    let vectors: std::collections::HashSet<u32> = loaded
        .types_global_values
        .iter()
        .filter(|instruction| instruction.class.opcode == Op::TypeVector)
        .filter_map(|instruction| instruction.result_id)
        .collect();
    let mut loads = 0usize;
    for function in &loaded.functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                if instruction.class.opcode == Op::Load
                    && matches!(
                        instruction.operands.as_slice(),
                        [Operand::IdRef(target)] if *target == coord_variable
                    )
                {
                    loads += 1;
                    assert!(
                        instruction
                            .result_type
                            .is_some_and(|ty| vectors.contains(&ty)),
                        "tess coord load must use the vector pointee type"
                    );
                }
            }
        }
    }
    assert_eq!(loads, 1, "tess coord input is loaded exactly once");
}

#[test]
fn instrument_assigns_packed_layout_with_key_header() {
    let words = evaluation_module();
    let instrumented = instrument_evaluation(&words, &config(), None).expect("instrumented");
    assert_eq!(instrumented.slot.len(), 2);
    let texcoord = instrumented
        .slot
        .iter()
        .find(|slot| slot.name == "texcoord")
        .expect("texcoord slot");
    let position = instrumented
        .slot
        .iter()
        .find(|slot| slot.name == "position")
        .expect("position slot");
    assert_eq!(texcoord.offset, 0);
    assert_eq!(position.offset, 8);
    assert_eq!(instrumented.stride, 32);
    assert_eq!(position.leaf.len(), 1);
    assert!(instrumented.record_bytes >= VERTEX_DATA_OFFSET + instrumented.stride);
    assert_eq!(instrumented.record_bytes % 16, 0);
}

#[test]
fn instrumented_module_is_valid_physical_storage_buffer_spirv() {
    let words = evaluation_module();
    let instrumented = instrument_evaluation(&words, &config(), None).expect("instrumented");
    let loaded = load_module(&instrumented.spirv).expect("instrumented module parses");
    let capabilities: Vec<Capability> = loaded
        .capabilities
        .iter()
        .filter_map(|instruction| match instruction.operands.first() {
            Some(Operand::Capability(capability)) => Some(*capability),
            _ => None,
        })
        .collect();
    assert!(capabilities.contains(&Capability::PhysicalStorageBufferAddresses));
    let addressing =
        loaded
            .memory_model
            .as_ref()
            .and_then(|instruction| match instruction.operands.first() {
                Some(Operand::AddressingModel(model)) => Some(*model),
                _ => None,
            });
    assert_eq!(addressing, Some(AddressingModel::PhysicalStorageBuffer64));
    let mut atomic_count = 0usize;
    let mut tess_coord_input = 0usize;
    for function in &loaded.functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                if instruction.class.opcode == Op::AtomicIAdd {
                    atomic_count += 1;
                }
            }
        }
    }
    assert_eq!(atomic_count, 1, "one ordinal cursor atomic per invocation");
    for variable in loaded
        .types_global_values
        .iter()
        .filter(|instruction| instruction.class.opcode == Op::Variable)
        .filter_map(|instruction| instruction.result_id)
    {
        if loaded.annotations.iter().any(|annotation| {
            matches!(
                annotation.operands.as_slice(),
                [Operand::IdRef(target), Operand::Decoration(Decoration::BuiltIn), Operand::BuiltIn(BuiltIn::TessCoord)]
                    if *target == variable
            )
        }) {
            tess_coord_input += 1;
        }
    }
    assert_eq!(tess_coord_input, 1, "gl_TessCoord input was injected");
    let mut aligned_store = 0usize;
    for function in &loaded.functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                if instruction.class.opcode == Op::Store
                    && instruction.operands.iter().any(|operand| {
                        matches!(operand, Operand::MemoryAccess(MemoryAccess::ALIGNED))
                    })
                {
                    aligned_store += 1;
                }
            }
        }
    }
    assert!(
        aligned_store >= 2,
        "key header and output leaf stores are aligned"
    );
}

#[test]
fn execution_modes_decode_triangles_equal_ccw() {
    let words = evaluation_module();
    let mode = execution_modes(&words).expect("modes");
    assert_eq!(mode.domain, lampas_shader::tesout::DomainMode::Triangle);
    assert_eq!(mode.spacing, lampas_shader::tesout::SpacingMode::Equal);
    assert!(!mode.clockwise);
    assert!(!mode.point);
}

#[test]
fn instrument_reads_forwarded_instance_location_without_empty_composites() {
    let mut forwarded = config();
    forwarded.instance_input = Some(3);
    let instrumented =
        instrument_evaluation(&evaluation_module(), &forwarded, None).expect("instrumented");
    let loaded = load_module(&instrumented.spirv).expect("instrumented module parses");
    let mut location3_inputs = 0usize;
    for variable in loaded
        .types_global_values
        .iter()
        .filter(|instruction| instruction.class.opcode == Op::Variable)
        .filter_map(|instruction| instruction.result_id)
    {
        let location = loaded.annotations.iter().any(|annotation| {
            matches!(
                annotation.operands.as_slice(),
                [Operand::IdRef(target), Operand::Decoration(Decoration::Location), Operand::LiteralBit32(value)]
                    if *target == variable && *value == 3
            )
        });
        if location {
            location3_inputs += 1;
        }
    }
    assert_eq!(
        location3_inputs, 1,
        "forwarded instance input was declared at location 3"
    );
    assert!(
        !loaded.annotations.iter().any(|annotation| {
            matches!(
                annotation.operands.as_slice(),
                [
                    _,
                    Operand::Decoration(Decoration::BuiltIn),
                    Operand::BuiltIn(BuiltIn::InstanceIndex)
                ]
            )
        }),
        "tessellation evaluation no longer relies on InstanceIndex"
    );
    for function in &loaded.functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                assert!(
                    !(instruction.class.opcode == Op::CompositeExtract
                        && instruction.operands.len() < 2),
                    "CompositeExtract always selects at least one component"
                );
            }
        }
    }
}

#[test]
fn execution_modes_decode_quad_fractional_cw_point() {
    let words = evaluation_module();
    let mut rewritten: Vec<u32> = HEADER.to_vec();
    let mut cursor = 5usize;
    while cursor < words.len() {
        let word_count = (words[cursor] >> 16) as usize;
        let opcode = words[cursor] & 0xffff;
        let slice = &words[cursor..cursor + word_count];
        if opcode == Op::ExecutionMode as u32 && slice[2] == ExecutionMode::Triangles as u32 {
            rewritten.extend(inst(Op::ExecutionMode, &[1, ExecutionMode::Quads as u32]));
        } else if opcode == Op::ExecutionMode as u32
            && slice[2] == ExecutionMode::SpacingEqual as u32
        {
            rewritten.extend(inst(
                Op::ExecutionMode,
                &[1, ExecutionMode::SpacingFractionalOdd as u32],
            ));
        } else if opcode == Op::ExecutionMode as u32
            && slice[2] == ExecutionMode::VertexOrderCcw as u32
        {
            rewritten.extend(inst(
                Op::ExecutionMode,
                &[1, ExecutionMode::VertexOrderCw as u32],
            ));
            rewritten.extend(inst(
                Op::ExecutionMode,
                &[1, ExecutionMode::PointMode as u32],
            ));
        } else {
            rewritten.extend_from_slice(slice);
        }
        cursor += word_count;
    }
    let mode = execution_modes(&rewritten).expect("modes");
    assert_eq!(mode.domain, lampas_shader::tesout::DomainMode::Quad);
    assert_eq!(
        mode.spacing,
        lampas_shader::tesout::SpacingMode::FractionalOdd
    );
    assert!(mode.clockwise);
    assert!(mode.point);
}
