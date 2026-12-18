use std::collections::HashMap;

use rspirv::dr::{Instruction, Operand};
use rspirv::spirv::{
    BuiltIn, Decoration, ExecutionMode, ExecutionModel, MemoryAccess, Op, Scope, StorageClass, Word,
};

use crate::error::{Error, Result};
use crate::interface::ShapeSolver;
use crate::meshout::collect_leaves;
use crate::rewrite::{
    ConstantIndex, DecorationIndex, EditModule, Insertions, TypeIndex, TypeNode, apply_insertions,
    emit_address_spec_constant, inst, prepare_physical_module, resolve_instrument_spec_id,
};
use crate::vsout::VertexSlot;

pub const VERTEX_KEY_OFFSET: u32 = 0;
pub const VERTEX_PATCH_OFFSET: u32 = 12;
pub const VERTEX_PRESENT_OFFSET: u32 = 16;
pub const VERTEX_PRESENT_MARK: u32 = 0x74c0_0bad;
pub const VERTEX_DATA_OFFSET: u32 = 32;

pub const TABLE_HEADER_BYTES: u64 = 16;
pub const TABLE_ENTRY_BYTES: u64 = 16;
pub const TABLE_COUNT_OFFSET: u64 = 0;
pub const TABLE_KEY_OFFSET: u64 = 0;
pub const TABLE_BASE_OFFSET: u64 = 4;
pub const TABLE_CAPACITY_OFFSET: u64 = 8;
pub const TABLE_CURSOR_OFFSET: u64 = 12;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct EvaluationConfig {
    pub patch_span: u32,
    pub patch_base: u32,
    pub instance_span: u32,
    pub instance_input: Option<u32>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct InstrumentedEvaluation {
    pub spirv: Vec<u32>,
    pub stride: u32,
    pub slot: Vec<VertexSlot>,
    pub record_bytes: u32,
    pub spec_id: u32,
}

fn entries_of(edit: &EditModule) -> Vec<Word> {
    edit.module
        .entry_points
        .iter()
        .filter_map(|instruction| {
            let [Operand::ExecutionModel(model), Operand::IdRef(function), ..] =
                instruction.operands.as_slice()
            else {
                return None;
            };
            (*model == ExecutionModel::TessellationEvaluation).then_some(*function)
        })
        .collect()
}

struct Emitter<'a> {
    edit: &'a mut EditModule,
}

impl<'a> Emitter<'a> {
    fn id(&mut self) -> Word {
        self.edit.fresh_id()
    }

    fn append(
        &mut self,
        out: &mut Vec<Instruction>,
        opcode: Op,
        result_type: Word,
        operands: Vec<Operand>,
    ) -> Word {
        let id = self.id();
        out.push(inst(opcode, Some(result_type), Some(id), operands));
        id
    }

    fn c32(&mut self, value: u32) -> Word {
        self.edit.constant_u32(value)
    }

    fn c64(&mut self, value: u64) -> Word {
        self.edit.constant_u64(value)
    }

    fn uint(&mut self) -> Word {
        self.edit.type_int(32, false)
    }

    fn ulong(&mut self) -> Word {
        self.edit.type_int(64, false)
    }

    fn boolean(&mut self) -> Word {
        self.edit.type_bool()
    }

    fn float(&mut self) -> Word {
        self.edit.type_float(32)
    }

    fn iadd_u64(&mut self, out: &mut Vec<Instruction>, a: Word, b: Word) -> Word {
        let ulong = self.ulong();
        self.append(
            out,
            Op::IAdd,
            ulong,
            vec![Operand::IdRef(a), Operand::IdRef(b)],
        )
    }

    fn store_u32(&mut self, out: &mut Vec<Instruction>, address: Word, value: Word) {
        let uint = self.uint();
        let pointer_type = self
            .edit
            .type_pointer(StorageClass::PhysicalStorageBuffer, uint);
        let pointer = self.append(
            out,
            Op::ConvertUToPtr,
            pointer_type,
            vec![Operand::IdRef(address)],
        );
        out.push(inst(
            Op::Store,
            None,
            None,
            vec![
                Operand::IdRef(pointer),
                Operand::IdRef(value),
                Operand::MemoryAccess(MemoryAccess::ALIGNED),
                Operand::LiteralBit32(4),
            ],
        ));
    }

    fn load_u32_ptr(&mut self, out: &mut Vec<Instruction>, address: Word) -> Word {
        let uint = self.uint();
        let pointer_type = self
            .edit
            .type_pointer(StorageClass::PhysicalStorageBuffer, uint);
        let pointer = self.append(
            out,
            Op::ConvertUToPtr,
            pointer_type,
            vec![Operand::IdRef(address)],
        );
        self.append(
            out,
            Op::Load,
            uint,
            vec![
                Operand::IdRef(pointer),
                Operand::MemoryAccess(MemoryAccess::ALIGNED),
                Operand::LiteralBit32(4),
            ],
        )
    }
}

fn acquire_input(
    edit: &mut EditModule,
    types: &TypeIndex,
    decorations: &DecorationIndex,
    built_in: BuiltIn,
    entries: &[Word],
    pointee: Word,
) -> (Word, Word) {
    let existing = types
        .variables
        .iter()
        .filter(|(_, (_, storage))| *storage == StorageClass::Input)
        .map(|(variable, _)| *variable)
        .find(|variable| decorations.built_in(*variable) == Some(built_in));
    let (variable, pointee) = match existing {
        Some(variable) => (
            variable,
            types.variable_pointee(variable).unwrap_or(pointee),
        ),
        None => {
            let pointer = edit.type_pointer(StorageClass::Input, pointee);
            let variable = edit.add_global_variable(pointer, StorageClass::Input);
            edit.add_decoration(
                variable,
                Decoration::BuiltIn,
                vec![Operand::BuiltIn(built_in)],
            );
            (variable, pointee)
        }
    };
    for entry in entries {
        edit.append_entry_point_interface(*entry, variable);
    }
    (variable, pointee)
}

fn mirror_leaf_type(emitter: &mut Emitter, types: &TypeIndex, type_id: Word) -> Result<Word> {
    match types.node(type_id) {
        Some(TypeNode::Bool) => Ok(emitter.uint()),
        Some(TypeNode::Vector { component, count }) => {
            let mirror = match types.node(*component) {
                Some(TypeNode::Bool) => emitter.uint(),
                Some(TypeNode::Int { .. }) | Some(TypeNode::Float { .. }) => *component,
                _ => return Err(Error::UnmirrorableType { type_id }),
            };
            Ok(emitter.edit.type_vector(mirror, *count))
        }
        Some(TypeNode::Int { .. }) | Some(TypeNode::Float { .. }) => Ok(type_id),
        _ => Err(Error::UnmirrorableType { type_id }),
    }
}

fn emit_bool_mirror(
    emitter: &mut Emitter,
    out: &mut Vec<Instruction>,
    types: &TypeIndex,
    type_id: Word,
    value: Word,
) -> Result<Word> {
    let uint = emitter.uint();
    match types.node(type_id) {
        Some(TypeNode::Bool) => {
            let one = emitter.c32(1);
            let zero = emitter.c32(0);
            Ok(emitter.append(
                out,
                Op::Select,
                uint,
                vec![
                    Operand::IdRef(value),
                    Operand::IdRef(one),
                    Operand::IdRef(zero),
                ],
            ))
        }
        Some(TypeNode::Vector { count, .. }) => {
            let boolean = emitter.boolean();
            let one = emitter.c32(1);
            let zero = emitter.c32(0);
            let mut components = Vec::new();
            for index in 0..*count {
                let component = emitter.append(
                    out,
                    Op::CompositeExtract,
                    boolean,
                    vec![Operand::IdRef(value), Operand::LiteralBit32(index)],
                );
                let mirrored = emitter.append(
                    out,
                    Op::Select,
                    uint,
                    vec![
                        Operand::IdRef(component),
                        Operand::IdRef(one),
                        Operand::IdRef(zero),
                    ],
                );
                components.push(mirrored);
            }
            let vector = emitter.edit.type_vector(uint, *count);
            Ok(emitter.append(
                out,
                Op::CompositeConstruct,
                vector,
                components.iter().map(|id| Operand::IdRef(*id)).collect(),
            ))
        }
        _ => Ok(value),
    }
}

fn align_up(value: u32, alignment: u32) -> Result<u32> {
    value
        .div_ceil(alignment.max(1))
        .checked_mul(alignment.max(1))
        .ok_or(Error::LayoutOverflow)
}

fn leaf_type_of(types: &TypeIndex, root: Word, path: &[u32]) -> Result<Word> {
    let mut current = root;
    for index in path {
        current = match types.node(current) {
            Some(TypeNode::Struct { members }) => members
                .get(*index as usize)
                .copied()
                .ok_or(Error::UnmirrorableType { type_id: root })?,
            Some(TypeNode::Array { element, .. }) => *element,
            Some(TypeNode::Matrix { column, .. }) => *column,
            _ => return Err(Error::UnmirrorableType { type_id: root }),
        };
    }
    Ok(current)
}

pub fn instrument_evaluation(
    words: &[u32],
    config: &EvaluationConfig,
    spec_id: Option<u32>,
) -> Result<InstrumentedEvaluation> {
    let mut edit = EditModule::parse(words)?;
    let entries = entries_of(&edit);
    if entries.is_empty() {
        return Err(Error::NoStageEntry {
            stage: "tessellation evaluation",
        });
    }
    let types = TypeIndex::collect(&edit.module);
    let decorations = DecorationIndex::collect(&edit.module);
    let constants = ConstantIndex::collect(&edit.module, &decorations);
    let mut solver = ShapeSolver {
        types: &types,
        decorations: &decorations,
        constants: &constants,
        depth: 0,
    };
    let mut slots: Vec<VertexSlot> = Vec::new();
    let mut leaf_types = HashMap::new();
    for variable in crate::interface::collect_output_variables(&edit.module, &types) {
        let shape = solver.shape(variable.pointee)?;
        let leaf = collect_leaves(&shape)?;
        for (leaf_index, output_leaf) in leaf.iter().enumerate() {
            let type_id = leaf_type_of(&types, variable.pointee, &output_leaf.path)?;
            leaf_types.insert((variable.id, leaf_index), type_id);
        }
        slots.push(VertexSlot {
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
        });
    }
    let mut cursor = 0u32;
    for slot in slots.iter_mut() {
        let align = slot
            .leaf
            .iter()
            .map(|leaf| leaf.kind.align())
            .max()
            .unwrap_or(1);
        slot.offset = align_up(cursor, align)?;
        cursor = slot.offset;
        for leaf in &slot.leaf {
            cursor = cursor.max(
                slot.offset
                    .checked_add(leaf.offset)
                    .and_then(|base| base.checked_add(leaf.kind.size()))
                    .ok_or(Error::LayoutOverflow)?,
            );
        }
    }
    let stride = align_up(cursor, 16)?.max(16);
    let record_bytes = align_up(
        VERTEX_DATA_OFFSET
            .checked_add(stride)
            .ok_or(Error::LayoutOverflow)?,
        16,
    )?;
    prepare_physical_module(&mut edit);
    let resolved = resolve_instrument_spec_id(&edit, spec_id)?;
    let base_addr = emit_address_spec_constant(&mut edit, resolved);
    let float3 = {
        let float = edit.type_float(32);
        edit.type_vector(float, 3)
    };
    let (coord_input, coord_pointee) = acquire_input(
        &mut edit,
        &types,
        &decorations,
        BuiltIn::TessCoord,
        &entries,
        float3,
    );
    let uint32 = edit.type_int(32, false);
    let (primitive_input, _) = acquire_input(
        &mut edit,
        &types,
        &decorations,
        BuiltIn::PrimitiveId,
        &entries,
        uint32,
    );
    let instance_input = match config.instance_input {
        Some(location) => Some(acquire_forwarded_input(
            &mut edit,
            &types,
            &decorations,
            &constants,
            &entries,
            location,
        )?),
        None => None,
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
        let instructions = emit_evaluation_epilogue(
            &mut edit,
            &types,
            &slots,
            &leaf_types,
            base_addr,
            coord_input,
            coord_pointee,
            primitive_input,
            instance_input,
            config,
            record_bytes,
        )?;
        insertions.before(function_index, block_index, instruction_index, instructions);
    }
    apply_insertions(&mut edit.module, insertions);
    Ok(InstrumentedEvaluation {
        spirv: edit.assemble(),
        stride,
        slot: slots,
        record_bytes,
        spec_id: resolved,
    })
}

fn acquire_forwarded_input(
    edit: &mut EditModule,
    types: &TypeIndex,
    decorations: &DecorationIndex,
    constants: &ConstantIndex,
    entries: &[Word],
    location: u32,
) -> Result<Word> {
    let uint = edit.type_int(32, false);
    let length =
        crate::interface::per_vertex_input_length(types, decorations, constants).unwrap_or(32);
    let length_constant = edit.constant_u32(length);
    let array = edit.type_array(uint, length_constant);
    let pointer = edit.type_pointer(StorageClass::Input, array);
    let variable = edit.add_global_variable(pointer, StorageClass::Input);
    edit.add_decoration(
        variable,
        Decoration::Location,
        vec![Operand::LiteralBit32(location)],
    );
    for entry in entries {
        edit.append_entry_point_interface(*entry, variable);
    }
    Ok(variable)
}

#[allow(clippy::too_many_arguments)]
fn emit_evaluation_epilogue(
    edit: &mut EditModule,
    types: &TypeIndex,
    slots: &[VertexSlot],
    leaf_types: &HashMap<(Word, usize), Word>,
    base_addr: Word,
    coord_input: Word,
    coord_pointee: Word,
    primitive_input: Word,
    instance_input: Option<Word>,
    config: &EvaluationConfig,
    record_bytes: u32,
) -> Result<Vec<Instruction>> {
    let mut emitter = Emitter { edit };
    let mut out = Vec::new();
    let uint = emitter.uint();
    let ulong = emitter.ulong();
    let boolean = emitter.boolean();
    let patch = crate::rewrite::load_uint_builtin(
        &mut *emitter.edit,
        types,
        &mut out,
        primitive_input,
        uint,
    )?;
    let instance = match instance_input {
        Some(variable) => {
            let zero = emitter.c32(0);
            let pointer_type = emitter.edit.type_pointer(StorageClass::Input, uint);
            let slot = emitter.append(
                &mut out,
                Op::AccessChain,
                pointer_type,
                vec![Operand::IdRef(variable), Operand::IdRef(zero)],
            );
            emitter.append(&mut out, Op::Load, uint, vec![Operand::IdRef(slot)])
        }
        None => emitter.c32(0),
    };
    let instance_span32 = emitter.c32(config.instance_span.max(1));
    let spread_instance = emitter.append(
        &mut out,
        Op::IMul,
        uint,
        vec![Operand::IdRef(instance), Operand::IdRef(instance_span32)],
    );
    let global_patch = emitter.append(
        &mut out,
        Op::IAdd,
        uint,
        vec![Operand::IdRef(spread_instance), Operand::IdRef(patch)],
    );
    let patch_base32 = emitter.c32(config.patch_base);
    let rel_patch = emitter.append(
        &mut out,
        Op::ISub,
        uint,
        vec![Operand::IdRef(global_patch), Operand::IdRef(patch_base32)],
    );
    let knuth = emitter.c32(2654435761);
    let spread = emitter.append(
        &mut out,
        Op::IMul,
        uint,
        vec![Operand::IdRef(rel_patch), Operand::IdRef(knuth)],
    );
    let count_offset = emitter.c64(TABLE_COUNT_OFFSET);
    let header_addr = emitter.iadd_u64(&mut out, base_addr, count_offset);
    let entry_count = emitter.load_u32_ptr(&mut out, header_addr);
    let start_entry = emitter.append(
        &mut out,
        Op::UMod,
        uint,
        vec![Operand::IdRef(spread), Operand::IdRef(entry_count)],
    );
    let one = emitter.c32(1);
    let zero = emitter.c32(0);
    let mut entry = start_entry;
    let mut matched_base: Option<Word> = None;
    let mut matched_capacity: Option<Word> = None;
    let mut matched_cursor: Option<Word> = None;
    for step in 0..8 {
        if step > 0 {
            entry = emitter.append(
                &mut out,
                Op::IAdd,
                uint,
                vec![Operand::IdRef(entry), Operand::IdRef(one)],
            );
            entry = emitter.append(
                &mut out,
                Op::UMod,
                uint,
                vec![Operand::IdRef(entry), Operand::IdRef(entry_count)],
            );
        }
        let entry64 = emitter.append(&mut out, Op::UConvert, ulong, vec![Operand::IdRef(entry)]);
        let entry_bytes = emitter.c64(TABLE_ENTRY_BYTES);
        let entry_offset = emitter.append(
            &mut out,
            Op::IMul,
            ulong,
            vec![Operand::IdRef(entry64), Operand::IdRef(entry_bytes)],
        );
        let header = emitter.c64(TABLE_HEADER_BYTES);
        let table_offset = emitter.append(
            &mut out,
            Op::IAdd,
            ulong,
            vec![Operand::IdRef(header), Operand::IdRef(entry_offset)],
        );
        let entry_addr = emitter.append(
            &mut out,
            Op::IAdd,
            ulong,
            vec![Operand::IdRef(base_addr), Operand::IdRef(table_offset)],
        );
        let key_offset = emitter.c64(TABLE_KEY_OFFSET);
        let key_addr = emitter.iadd_u64(&mut out, entry_addr, key_offset);
        let stored_key = emitter.load_u32_ptr(&mut out, key_addr);
        let key_match = emitter.append(
            &mut out,
            Op::IEqual,
            boolean,
            vec![Operand::IdRef(stored_key), Operand::IdRef(rel_patch)],
        );
        let base_field = emitter.c64(TABLE_BASE_OFFSET);
        let base_word_addr = emitter.iadd_u64(&mut out, entry_addr, base_field);
        let entry_base = emitter.load_u32_ptr(&mut out, base_word_addr);
        let cap_field = emitter.c64(TABLE_CAPACITY_OFFSET);
        let cap_addr = emitter.iadd_u64(&mut out, entry_addr, cap_field);
        let capacity = emitter.load_u32_ptr(&mut out, cap_addr);
        let cursor_field = emitter.c64(TABLE_CURSOR_OFFSET);
        let cursor_addr = emitter.iadd_u64(&mut out, entry_addr, cursor_field);
        if step == 0 {
            matched_base = Some(entry_base);
            matched_capacity = Some(capacity);
            matched_cursor = Some(cursor_addr);
        } else {
            let previous_base = matched_base.expect("probe seed");
            let unresolved = emitter.append(
                &mut out,
                Op::IEqual,
                boolean,
                vec![Operand::IdRef(previous_base), Operand::IdRef(zero)],
            );
            let adopt = emitter.append(
                &mut out,
                Op::LogicalAnd,
                boolean,
                vec![Operand::IdRef(unresolved), Operand::IdRef(key_match)],
            );
            matched_base = Some(emitter.append(
                &mut out,
                Op::Select,
                uint,
                vec![
                    Operand::IdRef(adopt),
                    Operand::IdRef(entry_base),
                    Operand::IdRef(previous_base),
                ],
            ));
            let previous_capacity = matched_capacity.expect("probe seed");
            matched_capacity = Some(emitter.append(
                &mut out,
                Op::Select,
                uint,
                vec![
                    Operand::IdRef(adopt),
                    Operand::IdRef(capacity),
                    Operand::IdRef(previous_capacity),
                ],
            ));
            let previous_cursor = matched_cursor.expect("probe seed");
            matched_cursor = Some(emitter.append(
                &mut out,
                Op::Select,
                ulong,
                vec![
                    Operand::IdRef(adopt),
                    Operand::IdRef(cursor_addr),
                    Operand::IdRef(previous_cursor),
                ],
            ));
        }
    }
    let cursor_addr = matched_cursor.expect("cursor probing always records");
    let base_slot = matched_base.expect("base probing always records");
    let capacity = matched_capacity.expect("capacity probing always records");
    let ptr_u32 = emitter
        .edit
        .type_pointer(StorageClass::PhysicalStorageBuffer, uint);
    let cursor_pointer = emitter.append(
        &mut out,
        Op::ConvertUToPtr,
        ptr_u32,
        vec![Operand::IdRef(cursor_addr)],
    );
    let device = emitter.c32(Scope::Device as u32);
    let relaxed = emitter.c32(0);
    let ordinal = emitter.append(
        &mut out,
        Op::AtomicIAdd,
        uint,
        vec![
            Operand::IdRef(cursor_pointer),
            Operand::IdRef(device),
            Operand::IdRef(relaxed),
            Operand::IdRef(one),
        ],
    );
    let within = emitter.append(
        &mut out,
        Op::ULessThan,
        boolean,
        vec![Operand::IdRef(ordinal), Operand::IdRef(capacity)],
    );
    let clamped_ordinal = emitter.append(
        &mut out,
        Op::Select,
        uint,
        vec![
            Operand::IdRef(within),
            Operand::IdRef(ordinal),
            Operand::IdRef(zero),
        ],
    );
    let base64 = emitter.append(
        &mut out,
        Op::UConvert,
        ulong,
        vec![Operand::IdRef(base_slot)],
    );
    let ordinal64 = emitter.append(
        &mut out,
        Op::UConvert,
        ulong,
        vec![Operand::IdRef(clamped_ordinal)],
    );
    let record64 = emitter.c64(u64::from(record_bytes));
    let vertex_offset = emitter.append(
        &mut out,
        Op::IMul,
        ulong,
        vec![Operand::IdRef(ordinal64), Operand::IdRef(record64)],
    );
    let vertex_region = emitter.append(
        &mut out,
        Op::IAdd,
        ulong,
        vec![Operand::IdRef(base64), Operand::IdRef(vertex_offset)],
    );
    let vertex_addr = emitter.append(
        &mut out,
        Op::IAdd,
        ulong,
        vec![Operand::IdRef(base_addr), Operand::IdRef(vertex_region)],
    );
    let float = emitter.float();
    let coord = emitter.append(
        &mut out,
        Op::Load,
        coord_pointee,
        vec![Operand::IdRef(coord_input)],
    );
    let mut key_components = Vec::new();
    for component in 0..3 {
        let value = emitter.append(
            &mut out,
            Op::CompositeExtract,
            float,
            vec![Operand::IdRef(coord), Operand::LiteralBit32(component)],
        );
        let bits = emitter.append(&mut out, Op::Bitcast, uint, vec![Operand::IdRef(value)]);
        key_components.push(bits);
    }
    for (index, bits) in key_components.iter().enumerate() {
        let byte = emitter.c64(u64::from(VERTEX_KEY_OFFSET) + index as u64 * 4);
        let address = emitter.iadd_u64(&mut out, vertex_addr, byte);
        emitter.store_u32(&mut out, address, *bits);
    }
    let patch_meta = emitter.c64(u64::from(VERTEX_PATCH_OFFSET));
    let patch_addr = emitter.iadd_u64(&mut out, vertex_addr, patch_meta);
    emitter.store_u32(&mut out, patch_addr, rel_patch);
    let mark_meta = emitter.c64(u64::from(VERTEX_PRESENT_OFFSET));
    let mark_addr = emitter.iadd_u64(&mut out, vertex_addr, mark_meta);
    let mark = emitter.c32(VERTEX_PRESENT_MARK);
    emitter.store_u32(&mut out, mark_addr, mark);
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
            let leaf_type = leaf_types
                .get(&(slot.variable, leaf_index))
                .copied()
                .ok_or(Error::UnmirrorableStore {
                    variable: slot.variable,
                })?;
            let extracted = if leaf.path.is_empty() {
                value
            } else {
                let mut operands = vec![Operand::IdRef(value)];
                operands.extend(leaf.path.iter().map(|index| Operand::LiteralBit32(*index)));
                emitter.append(&mut out, Op::CompositeExtract, leaf_type, operands)
            };
            let byte_offset =
                u64::from(VERTEX_DATA_OFFSET) + u64::from(slot.offset) + u64::from(leaf.offset);
            let constant = emitter.c64(byte_offset);
            let addr = emitter.iadd_u64(&mut out, vertex_addr, constant);
            let mirror_type = mirror_leaf_type(&mut emitter, types, leaf_type)?;
            let stored = if leaf_type == mirror_type {
                extracted
            } else {
                emit_bool_mirror(&mut emitter, &mut out, types, leaf_type, extracted)?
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
    let _ = config.patch_span;
    Ok(out)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DomainMode {
    #[default]
    Triangle,
    Quad,
    Isoline,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SpacingMode {
    #[default]
    Equal,
    FractionalEven,
    FractionalOdd,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct TessMode {
    pub domain: DomainMode,
    pub spacing: SpacingMode,
    pub clockwise: bool,
    pub point: bool,
}

pub fn execution_modes(words: &[u32]) -> Result<TessMode> {
    let module = crate::rewrite::load_module(words)?;
    let entry = module
        .entry_points
        .iter()
        .find_map(|instruction| {
            if let [
                Operand::ExecutionModel(ExecutionModel::TessellationEvaluation),
                Operand::IdRef(function),
                ..,
            ] = instruction.operands.as_slice()
            {
                Some(*function)
            } else {
                None
            }
        })
        .ok_or(Error::NoStageEntry {
            stage: "tessellation evaluation",
        })?;
    let mut mode = TessMode::default();
    for instruction in &module.execution_modes {
        let [
            Operand::IdRef(entry_point),
            Operand::ExecutionMode(execution_mode),
            ..,
        ] = instruction.operands.as_slice()
        else {
            continue;
        };
        if *entry_point != entry {
            continue;
        }
        match execution_mode {
            ExecutionMode::Triangles => mode.domain = DomainMode::Triangle,
            ExecutionMode::Quads => mode.domain = DomainMode::Quad,
            ExecutionMode::Isolines => mode.domain = DomainMode::Isoline,
            ExecutionMode::SpacingEqual => mode.spacing = SpacingMode::Equal,
            ExecutionMode::SpacingFractionalEven => mode.spacing = SpacingMode::FractionalEven,
            ExecutionMode::SpacingFractionalOdd => mode.spacing = SpacingMode::FractionalOdd,
            ExecutionMode::VertexOrderCw => mode.clockwise = true,
            ExecutionMode::VertexOrderCcw => mode.clockwise = false,
            ExecutionMode::PointMode => mode.point = true,
            _ => {}
        }
    }
    Ok(mode)
}
