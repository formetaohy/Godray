use lampas_shader::rewrite::load_module;
use lampas_shader::vsout::{VertexMapping, instrument_vertex, slot_index_of};
use rspirv::dr::Operand;
use rspirv::spirv::{
    AddressingModel, BuiltIn, Capability, Decoration, ExecutionModel, MemoryAccess, Op,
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

fn vertex_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::Vertex as u32, 1];
    entry.extend(pack_name("main"));
    entry.extend_from_slice(&[30, 40]);
    words.extend(inst(Op::EntryPoint, &entry));
    words
}

fn name(target: u32, text: &str) -> Vec<u32> {
    let mut operands = vec![target];
    operands.extend(pack_name(text));
    inst(Op::Name, &operands)
}

fn member_name(target: u32, member: u32, text: &str) -> Vec<u32> {
    let mut operands = vec![target, member];
    operands.extend(pack_name(text));
    inst(Op::MemberName, &operands)
}

fn vertex_module_with_outputs() -> Vec<u32> {
    let mut words = vertex_module();
    words.extend(name(30, "per_vertex"));
    words.extend(name(40, "uv"));
    words.extend(member_name(8, 0, "position"));
    words.extend(inst(Op::Decorate, &[8, Decoration::Block as u32]));
    words.extend(inst(
        Op::MemberDecorate,
        &[8, 0, Decoration::BuiltIn as u32, BuiltIn::Position as u32],
    ));
    words.extend(inst(Op::Decorate, &[40, Decoration::Location as u32, 0]));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeInt, &[3, 32, 0]));
    words.extend(inst(Op::TypeFloat, &[4, 32]));
    words.extend(inst(Op::TypeVector, &[5, 4, 4]));
    words.extend(inst(Op::TypeVector, &[6, 4, 2]));
    words.extend(inst(Op::TypeStruct, &[8, 5]));
    words.extend(inst(Op::TypePointer, &[9, STORAGE_OUTPUT, 8]));
    words.extend(inst(Op::Variable, &[9, 30, STORAGE_OUTPUT]));
    words.extend(inst(Op::TypePointer, &[11, STORAGE_OUTPUT, 6]));
    words.extend(inst(Op::Variable, &[11, 40, STORAGE_OUTPUT]));
    words.extend(inst(Op::TypePointer, &[13, STORAGE_OUTPUT, 5]));
    words.extend(inst(Op::Constant, &[3, 14, 0]));
    words.extend(inst(Op::TypeFunction, &[15, 2]));
    words.extend(inst(Op::Constant, &[4, 16, 0]));
    words.extend(inst(Op::ConstantComposite, &[5, 17, 16, 16, 16, 16]));
    words.extend(inst(Op::ConstantComposite, &[6, 18, 16, 16]));
    words.extend(inst(Op::Function, &[2, 1, 0, 15]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::AccessChain, &[13, 21, 30, 14]));
    words.extend(inst(Op::Store, &[21, 17]));
    words.extend(inst(Op::Store, &[40, 18]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

fn mapping() -> VertexMapping {
    VertexMapping {
        span: 8,
        vertex_base: 2,
        instance_base: 1,
    }
}

#[test]
fn instrument_rejects_non_vertex_modules() {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::GLCompute as u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(Op::EntryPoint, &entry));
    let error = instrument_vertex(&words, &mapping(), None).expect_err("compute rejected");
    assert!(matches!(
        error,
        lampas_shader::Error::NoStageEntry {
            stage: "vertex or tessellation evaluation"
        }
    ));
}

#[test]
fn instrument_accepts_tessellation_evaluation_modules() {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::TessellationEvaluation as u32, 1];
    entry.extend(pack_name("main"));
    entry.extend_from_slice(&[30, 40]);
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(name(30, "position"));
    words.extend(name(40, "uv"));
    words.extend(inst(
        Op::Decorate,
        &[30, Decoration::BuiltIn as u32, BuiltIn::Position as u32],
    ));
    words.extend(inst(Op::Decorate, &[40, Decoration::Location as u32, 0]));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeInt, &[3, 32, 0]));
    words.extend(inst(Op::TypeFloat, &[4, 32]));
    words.extend(inst(Op::TypeVector, &[5, 4, 4]));
    words.extend(inst(Op::TypeVector, &[6, 4, 2]));
    words.extend(inst(Op::TypePointer, &[9, STORAGE_OUTPUT, 5]));
    words.extend(inst(Op::Variable, &[9, 30, STORAGE_OUTPUT]));
    words.extend(inst(Op::TypePointer, &[11, STORAGE_OUTPUT, 6]));
    words.extend(inst(Op::Variable, &[11, 40, STORAGE_OUTPUT]));
    words.extend(inst(Op::TypeFunction, &[15, 2]));
    words.extend(inst(Op::Constant, &[4, 16, 0]));
    words.extend(inst(Op::ConstantComposite, &[5, 17, 16, 16, 16, 16]));
    words.extend(inst(Op::ConstantComposite, &[6, 18, 16, 16]));
    words.extend(inst(Op::Function, &[2, 1, 0, 15]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::Store, &[30, 17]));
    words.extend(inst(Op::Store, &[40, 18]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    let instrumented = instrument_vertex(&words, &mapping(), None).expect("instrumented");
    assert_eq!(instrumented.output.slot.len(), 2);
    let loaded = load_module(&instrumented.spirv).expect("instrumented module parses");
    let vertex_inputs: Vec<u32> = loaded
        .types_global_values
        .iter()
        .filter(|instruction| instruction.class.opcode == Op::Variable)
        .filter_map(|instruction| instruction.result_id)
        .filter(|variable| {
            loaded.annotations.iter().any(|annotation| {
                instruction_targets_built_in(annotation, *variable, BuiltIn::VertexIndex)
            })
        })
        .collect();
    assert_eq!(vertex_inputs.len(), 1, "gl_VertexIndex input was injected");
}

#[test]
fn instrument_rejects_geometry_modules() {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::Capability, &[Capability::Geometry as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::Geometry as u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(Op::EntryPoint, &entry));
    let error = instrument_vertex(&words, &mapping(), None).expect_err("geometry rejected");
    assert!(matches!(
        error,
        lampas_shader::Error::NoStageEntry {
            stage: "vertex or tessellation evaluation"
        }
    ));
}

#[test]
fn instrument_assigns_packed_slot_layout() {
    let words = vertex_module_with_outputs();
    let instrumented = instrument_vertex(&words, &mapping(), None).expect("instrumented");
    let output = &instrumented.output;
    assert_eq!(output.slot.len(), 2);
    let position = output
        .slot
        .iter()
        .find(|slot| slot.name == "per_vertex")
        .expect("per-vertex slot");
    let uv = output
        .slot
        .iter()
        .find(|slot| slot.name == "uv")
        .expect("uv slot");
    assert_eq!(position.offset, 0);
    assert_eq!(position.leaf.len(), 1);
    assert_eq!(position.leaf[0].path, vec![0]);
    assert_eq!(uv.offset, 16);
    assert_eq!(output.stride, 32);
    assert!(
        position
            .leaf
            .iter()
            .any(|leaf| leaf.member_built_in == Some(lampas_shader::MeshBuiltIn::Position))
    );
    assert_eq!(uv.location, Some(0));
}

#[test]
fn instrumented_module_is_valid_physical_storage_buffer_spirv() {
    let words = vertex_module_with_outputs();
    let instrumented = instrument_vertex(&words, &mapping(), None).expect("instrumented");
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
    assert_eq!(convert_count, 2, "one buffer store per output leaf");
    assert_eq!(aligned_store_count, 2);
    let vertex_inputs: Vec<u32> = loaded
        .types_global_values
        .iter()
        .filter(|instruction| instruction.class.opcode == Op::Variable)
        .filter_map(|instruction| instruction.result_id)
        .filter(|variable| {
            loaded.annotations.iter().any(|annotation| {
                instruction_targets_built_in(annotation, *variable, BuiltIn::VertexIndex)
            })
        })
        .collect();
    assert_eq!(vertex_inputs.len(), 1, "gl_VertexIndex input was injected");
    let instance_inputs: Vec<u32> = loaded
        .types_global_values
        .iter()
        .filter(|instruction| instruction.class.opcode == Op::Variable)
        .filter_map(|instruction| instruction.result_id)
        .filter(|variable| {
            loaded.annotations.iter().any(|annotation| {
                instruction_targets_built_in(annotation, *variable, BuiltIn::InstanceIndex)
            })
        })
        .collect();
    assert_eq!(
        instance_inputs.len(),
        1,
        "gl_InstanceIndex input was injected"
    );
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
fn instrument_uses_existing_vertex_index_input() {
    let words = vertex_module_with_outputs();
    let injection = inst(Op::TypePointer, &[50, STORAGE_INPUT, 3]);
    let variable = inst(Op::Variable, &[50, 51, STORAGE_INPUT]);
    let decoration = inst(
        Op::Decorate,
        &[51, Decoration::BuiltIn as u32, BuiltIn::VertexIndex as u32],
    );
    let mut rebuilt = words[..5].to_vec();
    let mut cursor = 5usize;
    let mut injected_type = false;
    let mut injected_decoration = false;
    while cursor < words.len() {
        let length = (words[cursor] >> 16) as usize;
        let opcode = words[cursor] & 0xffff;
        if opcode == Op::TypeVoid as u32 && !injected_type {
            rebuilt.extend_from_slice(&decoration);
            injected_decoration = true;
        }
        if opcode == Op::TypePointer as u32 && words[cursor + 2] == STORAGE_OUTPUT && !injected_type
        {
            rebuilt.extend_from_slice(&injection);
            rebuilt.extend_from_slice(&variable);
            injected_type = true;
        }
        rebuilt.extend_from_slice(&words[cursor..cursor + length]);
        cursor += length;
    }
    assert!(injected_type && injected_decoration);
    let instrumented = instrument_vertex(&rebuilt, &mapping(), None).expect("instrumented");
    let loaded = load_module(&instrumented.spirv).expect("parses");
    let vertex_inputs: Vec<u32> = loaded
        .types_global_values
        .iter()
        .filter(|instruction| instruction.class.opcode == Op::Variable)
        .filter_map(|instruction| instruction.result_id)
        .filter(|variable| {
            loaded.annotations.iter().any(|annotation| {
                instruction_targets_built_in(annotation, *variable, BuiltIn::VertexIndex)
            })
        })
        .collect();
    assert_eq!(vertex_inputs.len(), 1, "existing input was reused");
    assert_eq!(vertex_inputs[0], 51);
}

#[test]
fn instrument_loads_existing_signed_instance_index_as_signed_and_bitcasts() {
    let words = vertex_module_with_outputs();
    let signed_type = inst(Op::TypeInt, &[52, 32, 1]);
    let pointer = inst(Op::TypePointer, &[53, STORAGE_INPUT, 52]);
    let variable = inst(Op::Variable, &[53, 54, STORAGE_INPUT]);
    let decoration = inst(
        Op::Decorate,
        &[
            54,
            Decoration::BuiltIn as u32,
            BuiltIn::InstanceIndex as u32,
        ],
    );
    let mut rebuilt = words[..5].to_vec();
    let mut cursor = 5usize;
    let mut injected = false;
    while cursor < words.len() {
        let length = (words[cursor] >> 16) as usize;
        let opcode = words[cursor] & 0xffff;
        if opcode == Op::TypeVoid as u32 && !injected {
            rebuilt.extend_from_slice(&decoration);
            rebuilt.extend_from_slice(&signed_type);
            rebuilt.extend_from_slice(&pointer);
            rebuilt.extend_from_slice(&variable);
            injected = true;
        }
        rebuilt.extend_from_slice(&words[cursor..cursor + length]);
        cursor += length;
    }
    assert!(injected);
    let instrumented = instrument_vertex(&rebuilt, &mapping(), None).expect("instrumented");
    let loaded = load_module(&instrumented.spirv).expect("parses");
    let mut loads = 0usize;
    for function in &loaded.functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                if instruction.class.opcode == Op::Load
                    && matches!(instruction.operands.as_slice(), [Operand::IdRef(54)])
                {
                    loads += 1;
                    assert_eq!(
                        instruction.result_type,
                        Some(52),
                        "signed builtin must be loaded with its declared pointee type"
                    );
                }
            }
        }
    }
    assert_eq!(loads, 1, "instance input is loaded exactly once");
    let load_id = loaded
        .functions
        .iter()
        .flat_map(|function| function.blocks.iter())
        .flat_map(|block| block.instructions.iter())
        .find(|instruction| {
            instruction.class.opcode == Op::Load
                && matches!(instruction.operands.as_slice(), [Operand::IdRef(54)])
        })
        .and_then(|instruction| instruction.result_id)
        .expect("signed instance load");
    let bitcasted = loaded
        .functions
        .iter()
        .flat_map(|function| function.blocks.iter())
        .flat_map(|block| block.instructions.iter())
        .any(|instruction| {
            instruction.class.opcode == Op::Bitcast
                && matches!(instruction.operands.as_slice(), [Operand::IdRef(id)] if *id == load_id)
        });
    assert!(bitcasted, "signed instance index must be bitcast to uint");
}

#[test]
fn slot_index_mapping_follows_instance_then_vertex() {
    let mapping = mapping();
    assert_eq!(slot_index_of(&mapping, 1, 2), 0);
    assert_eq!(slot_index_of(&mapping, 1, 9), 7);
    assert_eq!(slot_index_of(&mapping, 2, 2), 8);
    assert_eq!(slot_index_of(&mapping, 3, 5), 19);
}

#[test]
fn leaf_offsets_match_stride_math() {
    let words = vertex_module_with_outputs();
    let instrumented = instrument_vertex(&words, &mapping(), None).expect("instrumented");
    let output = &instrumented.output;
    assert_eq!(output.vertex_offset(3), 96);
    let position = output
        .slot
        .iter()
        .find(|slot| slot.name == "per_vertex")
        .expect("position slot");
    assert_eq!(position.offset, 0);
    let uv = output
        .slot
        .iter()
        .find(|slot| slot.name == "uv")
        .expect("uv slot");
    assert_eq!(uv.offset, 16);
    assert!(output.stride.is_multiple_of(16));
}
