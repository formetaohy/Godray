use std::collections::HashMap;

use rspirv::dr::{Instruction, Operand};
use rspirv::spirv::{BuiltIn, Decoration, ExecutionModel, MemoryAccess, Op, StorageClass, Word};

use crate::error::{Error, Result};
use crate::interface::{ShapeSolver, collect_output_variables};
use crate::meshout::{OutputLeaf, collect_leaves};
use crate::rewrite::{
    ConstantIndex, DecorationIndex, EditModule, Insertions, TypeIndex, apply_insertions,
    emit_address_spec_constant, inst, prepare_physical_module, resolve_instrument_spec_id,
};
use crate::stage::{Emitter, acquire_uint_input, emit_bool_mirror, leaf_type_of, mirror_leaf_type};

#[derive(Clone, PartialEq, Debug)]
pub struct VertexSlot {
    pub variable: u32,
    pub name: String,
    pub location: Option<u32>,
    pub component: Option<u32>,
    pub built_in: Option<crate::interface::MeshBuiltIn>,
    pub flat: bool,
    pub offset: u32,
    pub leaf: Vec<OutputLeaf>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct VertexOutput {
    pub stride: u32,
    pub slot: Vec<VertexSlot>,
    pub spec_id: u32,
}

impl VertexOutput {
    pub fn vertex_offset(&self, slot_index: u64) -> u64 {
        slot_index * u64::from(self.stride)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct VertexMapping {
    pub span: u32,
    pub vertex_base: u32,
    pub instance_base: u32,
    pub instance_span: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct InstrumentedVertex {
    pub spirv: Vec<u32>,
    pub output: VertexOutput,
}

fn vertex_entries(edit: &EditModule) -> Vec<Word> {
    edit.module
        .entry_points
        .iter()
        .filter_map(|instruction| {
            let [Operand::ExecutionModel(model), Operand::IdRef(function), ..] =
                instruction.operands.as_slice()
            else {
                return None;
            };
            if matches!(
                *model,
                ExecutionModel::Vertex | ExecutionModel::TessellationEvaluation
            ) {
                Some(*function)
            } else {
                None
            }
        })
        .collect()
}

struct VertexLeafType {
    type_id: Word,
}

pub fn instrument_vertex(
    words: &[u32],
    mapping: &VertexMapping,
    spec_id: Option<u32>,
) -> Result<InstrumentedVertex> {
    let mut edit = EditModule::parse(words)?;
    let entries = vertex_entries(&edit);
    if entries.is_empty() {
        return Err(Error::NoStageEntry {
            stage: "vertex or tessellation evaluation",
        });
    }
    let types = edit.type_index();
    let decorations = DecorationIndex::collect(&edit.module);
    let constants = ConstantIndex::collect(&edit.module, &decorations);
    let mut solver = ShapeSolver {
        types: &types,
        decorations: &decorations,
        constants: &constants,
        depth: 0,
    };
    let mut slot: Vec<(VertexSlot, Word)> = Vec::new();
    for variable in collect_output_variables(&edit.module, &types) {
        let shape = solver.shape(variable.pointee)?;
        let leaf = collect_leaves(&shape)?;
        slot.push((
            VertexSlot {
                variable: variable.id,
                name: variable.name.clone(),
                location: decorations.lit(variable.id, Decoration::Location),
                component: decorations.lit(variable.id, Decoration::Component),
                built_in: decorations
                    .built_in(variable.id)
                    .map(crate::interface::MeshBuiltIn::from_spirv),
                flat: decorations.has(variable.id, Decoration::Flat),
                offset: 0,
                leaf,
            },
            variable.pointee,
        ));
    }
    let mut cursor = 0u32;
    for (entry, _) in slot.iter_mut() {
        let align = entry
            .leaf
            .iter()
            .map(|leaf| leaf.kind.align())
            .max()
            .unwrap_or(1);
        entry.offset = crate::align_up(cursor, align)?;
        cursor = entry.offset;
        for leaf in &entry.leaf {
            cursor = cursor.max(
                entry
                    .offset
                    .checked_add(leaf.offset)
                    .and_then(|base| base.checked_add(leaf.kind.size()))
                    .ok_or(Error::LayoutOverflow)?,
            );
        }
    }
    let stride = crate::align_up(cursor, 16)?.max(16);
    prepare_physical_module(&mut edit);
    let resolved_spec = resolve_instrument_spec_id(&edit, spec_id)?;
    let base_addr = emit_address_spec_constant(&mut edit, resolved_spec);
    let slots: Vec<VertexSlot> = slot.iter().map(|(entry, _)| entry.clone()).collect();
    let leaf_types: HashMap<(Word, usize), VertexLeafType> = {
        let mut map = HashMap::new();
        for (entry, pointee) in &slot {
            for (leaf_index, leaf) in entry.leaf.iter().enumerate() {
                let type_id = leaf_type_of(&types, *pointee, &leaf.path)?;
                map.insert((entry.variable, leaf_index), VertexLeafType { type_id });
            }
        }
        map
    };
    let vertex_index = acquire_uint_input(&mut edit, &decorations, BuiltIn::VertexIndex, &entries);
    let instance_index =
        acquire_uint_input(&mut edit, &decorations, BuiltIn::InstanceIndex, &entries);
    let output = VertexOutput {
        stride,
        slot: slots.clone(),
        spec_id: resolved_spec,
    };
    let mut positions = Vec::new();
    for (function_index, function) in edit.module.functions.iter().enumerate() {
        let Some(function_id) = function.def_id() else {
            continue;
        };
        if !entries.contains(&function_id) {
            continue;
        }
        for (block_index, block) in function.blocks.iter().enumerate() {
            for (instruction_index, instruction) in block.instructions.iter().enumerate() {
                if instruction.class.opcode == Op::Return {
                    positions.push((function_index, block_index, instruction_index));
                }
            }
        }
    }
    let mut insertions = Insertions::default();
    for (function_index, block_index, instruction_index) in positions {
        let instructions = emit_epilogue(
            &mut edit,
            &types,
            vertex_index,
            instance_index,
            base_addr,
            mapping,
            stride,
            &slots,
            &leaf_types,
        )?;
        insertions.before(function_index, block_index, instruction_index, instructions);
    }
    apply_insertions(&mut edit.module, insertions);
    Ok(InstrumentedVertex {
        spirv: edit.assemble(),
        output,
    })
}

fn emit_epilogue(
    edit: &mut EditModule,
    types: &TypeIndex,
    vertex_index: Word,
    instance_index: Word,
    base_addr: Word,
    mapping: &VertexMapping,
    stride: u32,
    slots: &[VertexSlot],
    leaf_types: &HashMap<(Word, usize), VertexLeafType>,
) -> Result<Vec<Instruction>> {
    let mut emitter = Emitter::new(edit);
    let mut out = Vec::new();
    let uint = emitter.edit.type_int(32, false);
    let ulong = emitter.ulong();
    let vertex32 =
        crate::rewrite::load_uint_builtin(&mut *emitter.edit, types, &mut out, vertex_index, uint)?;
    let instance32 = crate::rewrite::load_uint_builtin(
        &mut *emitter.edit,
        types,
        &mut out,
        instance_index,
        uint,
    )?;
    let vertex_base32 = emitter.edit.constant_u32(mapping.vertex_base);
    let instance_base32 = emitter.edit.constant_u32(mapping.instance_base);
    let rel_vertex32 = emitter.append(
        &mut out,
        Op::ISub,
        uint,
        vec![Operand::IdRef(vertex32), Operand::IdRef(vertex_base32)],
    );
    let rel_instance32 = emitter.append(
        &mut out,
        Op::ISub,
        uint,
        vec![Operand::IdRef(instance32), Operand::IdRef(instance_base32)],
    );
    let span32 = emitter.edit.constant_u32(mapping.span.max(1));
    let instance_span32 = emitter.edit.constant_u32(mapping.instance_span.max(1));
    let scaled32 = emitter.append(
        &mut out,
        Op::IMul,
        uint,
        vec![Operand::IdRef(rel_instance32), Operand::IdRef(span32)],
    );
    let slot32 = emitter.append(
        &mut out,
        Op::IAdd,
        uint,
        vec![Operand::IdRef(scaled32), Operand::IdRef(rel_vertex32)],
    );
    let bool_type = emitter.edit.type_bool();
    let vertex_valid = emitter.append(
        &mut out,
        Op::ULessThan,
        bool_type,
        vec![Operand::IdRef(rel_vertex32), Operand::IdRef(span32)],
    );
    let instance_valid = emitter.append(
        &mut out,
        Op::ULessThan,
        bool_type,
        vec![
            Operand::IdRef(rel_instance32),
            Operand::IdRef(instance_span32),
        ],
    );
    let valid = emitter.append(
        &mut out,
        Op::LogicalAnd,
        bool_type,
        vec![Operand::IdRef(vertex_valid), Operand::IdRef(instance_valid)],
    );
    let total_slots =
        u64::from(mapping.span.max(1)).saturating_mul(u64::from(mapping.instance_span.max(1)));
    let dummy32 = emitter
        .edit
        .constant_u32(u32::try_from(total_slots).unwrap_or(u32::MAX));
    let slot32 = emitter.append(
        &mut out,
        Op::Select,
        uint,
        vec![
            Operand::IdRef(valid),
            Operand::IdRef(slot32),
            Operand::IdRef(dummy32),
        ],
    );
    let slot_index = emitter.append(&mut out, Op::UConvert, ulong, vec![Operand::IdRef(slot32)]);
    let stride64 = emitter.c64(u64::from(stride));
    let vertex_bytes = emitter.append(
        &mut out,
        Op::IMul,
        ulong,
        vec![Operand::IdRef(slot_index), Operand::IdRef(stride64)],
    );
    let vertex_addr = emitter.append(
        &mut out,
        Op::IAdd,
        ulong,
        vec![Operand::IdRef(base_addr), Operand::IdRef(vertex_bytes)],
    );
    for slot in slots {
        let Some(variable_type) = types
            .variables
            .get(&slot.variable)
            .and_then(|(pointer, _)| types.pointee(*pointer))
        else {
            return Err(Error::UnmirrorableStore {
                variable: slot.variable,
            });
        };
        let value = emitter.append(
            &mut out,
            Op::Load,
            variable_type,
            vec![Operand::IdRef(slot.variable)],
        );
        for (leaf_index, leaf) in slot.leaf.iter().enumerate() {
            let key = (slot.variable, leaf_index);
            let leaf_type_id = leaf_types
                .get(&key)
                .ok_or(Error::UnmirrorableStore {
                    variable: slot.variable,
                })?
                .type_id;
            let extracted = if leaf.path.is_empty() {
                value
            } else {
                let mut operands = vec![Operand::IdRef(value)];
                operands.extend(leaf.path.iter().map(|index| Operand::LiteralBit32(*index)));
                emitter.append(&mut out, Op::CompositeExtract, leaf_type_id, operands)
            };
            let byte_offset = u64::from(slot.offset) + u64::from(leaf.offset);
            let addr = if byte_offset == 0 {
                vertex_addr
            } else {
                let constant = emitter.c64(byte_offset);
                emitter.append(
                    &mut out,
                    Op::IAdd,
                    ulong,
                    vec![Operand::IdRef(vertex_addr), Operand::IdRef(constant)],
                )
            };
            let mirror_type = mirror_leaf_type(&mut emitter, types, leaf_type_id)?;
            let stored = if leaf_type_id == mirror_type {
                extracted
            } else {
                emit_bool_mirror(&mut emitter, &mut out, types, leaf_type_id, extracted)?
            };
            let pointer_type = emitter
                .edit
                .type_pointer(StorageClass::PhysicalStorageBuffer, mirror_type);
            let pointer = emitter.append(
                &mut out,
                Op::ConvertUToPtr,
                pointer_type,
                vec![Operand::IdRef(addr)],
            );
            out.push(inst(
                Op::Store,
                None,
                None,
                vec![
                    Operand::IdRef(pointer),
                    Operand::IdRef(stored),
                    Operand::MemoryAccess(MemoryAccess::ALIGNED),
                    Operand::LiteralBit32(leaf.kind.align()),
                ],
            ));
        }
    }
    Ok(out)
}

pub fn slot_index_of(mapping: &VertexMapping, instance: u32, vertex_index: u32) -> u64 {
    u64::from(instance.wrapping_sub(mapping.instance_base))
        .wrapping_mul(u64::from(mapping.span.max(1)))
        .wrapping_add(u64::from(vertex_index.wrapping_sub(mapping.vertex_base)))
}
