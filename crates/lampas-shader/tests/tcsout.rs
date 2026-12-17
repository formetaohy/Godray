use lampas_shader::rewrite::load_module;
use lampas_shader::tcsout::{PatchMapping, control_slot_index, instrument_control};
use rspirv::dr::Operand;
use rspirv::spirv::{
    AddressingModel, BuiltIn, Capability, Decoration, ExecutionMode, ExecutionModel, MemoryAccess,
    Op, StorageClass,
};

const HEADER: [u32; 5] = [0x0723_0203, 0x0001_0000, 0, 200, 0];
const STORAGE_INPUT: u32 = 1;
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

fn mapping() -> PatchMapping {
    PatchMapping {
        span: 4,
        patch_base: 2,
        instance_span: 4,
        instance_input: None,
    }
}

fn control_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::Capability, &[Capability::Tessellation as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::TessellationControl as u32, 1];
    entry.extend(pack_name("main"));
    entry.extend_from_slice(&[30, 40, 60]);
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::OutputVertices as u32, 3],
    ));
    words.extend(name(30, "cage"));
    words.extend(name(40, "weights"));
    words.extend(name(60, "position"));
    words.extend(inst(Op::Decorate, &[40, Decoration::Patch as u32]));
    words.extend(inst(
        Op::Decorate,
        &[60, Decoration::BuiltIn as u32, BuiltIn::Position as u32],
    ));
    words.extend(inst(Op::Decorate, &[30, Decoration::Location as u32, 0]));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeInt, &[3, 32, 0]));
    words.extend(inst(Op::TypeFloat, &[4, 32]));
    words.extend(inst(Op::TypeVector, &[5, 4, 4]));
    words.extend(inst(Op::Constant, &[3, 14, 3]));
    words.extend(inst(Op::TypeArray, &[10, 5, 14]));
    words.extend(inst(Op::TypePointer, &[9, STORAGE_OUTPUT, 10]));
    words.extend(inst(Op::Variable, &[9, 30, STORAGE_OUTPUT]));
    words.extend(inst(Op::TypePointer, &[41, STORAGE_OUTPUT, 5]));
    words.extend(inst(Op::Variable, &[41, 40, STORAGE_OUTPUT]));
    words.extend(inst(Op::TypePointer, &[61, STORAGE_OUTPUT, 10]));
    words.extend(inst(Op::Variable, &[61, 60, STORAGE_OUTPUT]));
    words.extend(inst(Op::TypePointer, &[13, STORAGE_INPUT, 3]));
    words.extend(inst(Op::Variable, &[13, 70, STORAGE_INPUT]));
    words.extend(inst(
        Op::Decorate,
        &[70, Decoration::BuiltIn as u32, BuiltIn::InvocationId as u32],
    ));
    words.extend(inst(Op::TypeFunction, &[15, 2]));
    words.extend(inst(Op::Constant, &[4, 16, 0]));
    words.extend(inst(Op::ConstantComposite, &[5, 17, 16, 16, 16, 16]));
    words.extend(inst(Op::Constant, &[3, 18, 0]));
    words.extend(inst(Op::Function, &[2, 1, 0, 15]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::Load, &[3, 71, 70]));
    words.extend(inst(Op::AccessChain, &[61, 21, 30, 71]));
    words.extend(inst(Op::Store, &[21, 17]));
    words.extend(inst(Op::Store, &[40, 17]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

fn instruction_targets_built_in(
    instruction: &rspirv::dr::Instruction,
    target: u32,
    built_in: BuiltIn,
) -> bool {
    instruction.class.opcode == Op::Decorate
        && matches!(
            instruction.operands.as_slice(),
            [
                Operand::IdRef(id),
                Operand::Decoration(Decoration::BuiltIn),
                Operand::BuiltIn(value)
            ] if *id == target && *value == built_in
        )
}

#[test]
fn instrument_rejects_vertex_modules() {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::Vertex as u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(Op::EntryPoint, &entry));
    let error = instrument_control(&words, &mapping(), None).expect_err("vertex rejected");
    assert!(matches!(
        error,
        lampas_shader::Error::NoStageEntry {
            stage: "tessellation control"
        }
    ));
}

#[test]
fn forward_instance_declares_paired_interface_locations() {
    let words = control_module();
    let forwarded = lampas_shader::tcsout::forward_instance(&words, 2).expect("forwarded instance");
    assert_eq!(forwarded.location, 1, "first free control output location");
    let loaded = load_module(&forwarded.spirv).expect("forwarded module parses");
    let mut input_location = 0usize;
    let mut output_location = 0usize;
    for annotation in &loaded.annotations {
        let [
            Operand::IdRef(target),
            Operand::Decoration(Decoration::Location),
            Operand::LiteralBit32(value),
        ] = annotation.operands.as_slice()
        else {
            continue;
        };
        let storage = loaded
            .types_global_values
            .iter()
            .find(|instruction| instruction.result_id == Some(*target))
            .and_then(|instruction| match instruction.operands.first() {
                Some(Operand::StorageClass(storage)) => Some(*storage),
                _ => None,
            });
        if *value == 2 && storage == Some(StorageClass::Input) {
            input_location += 1;
        }
        if *value == 1 && storage == Some(StorageClass::Output) {
            output_location += 1;
        }
    }
    assert_eq!(input_location, 1, "forwarded input at location 2");
    assert_eq!(output_location, 1, "forwarded output at location 1");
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
        "tessellation control no longer relies on InstanceIndex"
    );
}

#[test]
fn instrument_control_reads_forwarded_instance_location() {
    let mut mapping = mapping();
    mapping.instance_input = Some(4);
    let instrumented = instrument_control(&control_module(), &mapping, None).expect("instrumented");
    let loaded = load_module(&instrumented.spirv).expect("instrumented module parses");
    let located = loaded
        .annotations
        .iter()
        .filter(|annotation| {
            matches!(
                annotation.operands.as_slice(),
                [
                    Operand::IdRef(_),
                    Operand::Decoration(Decoration::Location),
                    Operand::LiteralBit32(4)
                ]
            )
        })
        .count();
    assert_eq!(located, 1, "forwarded instance input is read at location 4");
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
        "tessellation control no longer relies on InstanceIndex"
    );
}

#[test]
fn instrument_assigns_packed_control_layout() {
    let words = control_module();
    let instrumented = instrument_control(&words, &mapping(), None).expect("instrumented");
    assert_eq!(instrumented.slot.len(), 3);
    let cage = instrumented
        .slot
        .iter()
        .find(|slot| slot.name == "cage")
        .expect("cage slot");
    let weights = instrumented
        .slot
        .iter()
        .find(|slot| slot.name == "weights")
        .expect("weights slot");
    let position = instrumented
        .slot
        .iter()
        .find(|slot| slot.name == "position")
        .expect("position slot");
    assert_eq!(cage.offset, 0);
    assert_eq!(cage.leaf.len(), 1);
    assert_eq!(weights.offset, 16);
    assert_eq!(position.offset, 32);
    assert_eq!(instrumented.stride, 48);
    assert!(
        position
            .leaf
            .iter()
            .any(|leaf| leaf.member_built_in == Some(lampas_shader::MeshBuiltIn::Position))
            || position.built_in == Some(lampas_shader::MeshBuiltIn::Position)
    );
}

#[test]
fn instrumented_module_is_valid_physical_storage_buffer_spirv() {
    let words = control_module();
    let instrumented = instrument_control(&words, &mapping(), None).expect("instrumented");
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
    let mut convert_count = 0usize;
    let mut aligned_store_count = 0usize;
    for function in &loaded.functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                if instruction.class.opcode == Op::ConvertUToPtr {
                    convert_count += 1;
                }
                if instruction.class.opcode == Op::Store
                    && instruction.operands.iter().any(|operand| {
                        matches!(operand, Operand::MemoryAccess(MemoryAccess::ALIGNED))
                    })
                {
                    aligned_store_count += 1;
                }
            }
        }
    }
    assert_eq!(convert_count, 3, "one buffer store per output leaf");
    assert_eq!(aligned_store_count, 3);
    let primitives: Vec<u32> = loaded
        .types_global_values
        .iter()
        .filter(|instruction| instruction.class.opcode == Op::Variable)
        .filter_map(|instruction| instruction.result_id)
        .filter(|variable| {
            loaded.annotations.iter().any(|annotation| {
                instruction_targets_built_in(annotation, *variable, BuiltIn::PrimitiveId)
            })
        })
        .collect();
    assert_eq!(primitives.len(), 1, "gl_PrimitiveID input was injected");
}

#[test]
fn control_slot_indexing_follows_patch_then_control_point() {
    let mapping = mapping();
    assert_eq!(control_slot_index(3, &mapping, 2, 0), 0);
    assert_eq!(control_slot_index(3, &mapping, 2, 2), 2);
    assert_eq!(control_slot_index(3, &mapping, 3, 0), 3);
    assert_eq!(control_slot_index(3, &mapping, 5, 2), 11);
}

#[test]
fn instrument_rejects_mismatched_array_length() {
    let mut words = control_module();
    let cursor = 5usize;
    let mut end = cursor;
    while end < words.len() {
        let length = (words[end] >> 16) as usize;
        let opcode = words[end] & 0xffff;
        if opcode == Op::Constant as u32 && words[end + 3] == 3 {
            words[end + 3] = 4;
        }
        end += length;
    }
    let error = instrument_control(&words, &mapping(), None).expect_err("length mismatch rejected");
    assert!(matches!(
        error,
        lampas_shader::Error::ControlVertexCount {
            array_length: 4,
            output_vertices: 3,
            ..
        }
    ));
}
