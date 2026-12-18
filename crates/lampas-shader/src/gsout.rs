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

pub const CURSOR_OFFSET: u64 = 0;
pub const CAPACITY_OFFSET: u64 = 4;
pub const RECORD_BASE_OFFSET: u64 = 16;
pub const RECORD_INSTANCE_OFFSET: u32 = 0;
pub const RECORD_PRIMITIVE_OFFSET: u32 = 4;
pub const RECORD_INVOCATION_OFFSET: u32 = 8;
pub const RECORD_ORDINAL_OFFSET: u32 = 12;
pub const RECORD_DATA_OFFSET: u32 = 32;
pub const CUT_BIT: u32 = 0x8000_0000;
pub const INSTANCE_FORWARD_NAME: &str = "lampas_instance_forward";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GeometryTopology {
    Point,
    LineStrip,
    TriangleStrip,
}

impl GeometryTopology {
    pub fn vertices_per_primitive(&self) -> u32 {
        match self {
            GeometryTopology::Point => 1,
            GeometryTopology::LineStrip => 2,
            GeometryTopology::TriangleStrip => 3,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InputPrimitive {
    Point,
    Line,
    LineAdjacency,
    Triangle,
    TriangleAdjacency,
}

impl InputPrimitive {
    pub fn vertices(&self) -> u32 {
        match self {
            InputPrimitive::Point => 1,
            InputPrimitive::Line => 2,
            InputPrimitive::LineAdjacency => 4,
            InputPrimitive::Triangle => 3,
            InputPrimitive::TriangleAdjacency => 6,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GeometryModes {
    pub input: InputPrimitive,
    pub output: GeometryTopology,
    pub invocations: u32,
    pub max_vertices: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct InstrumentedGeometry {
    pub spirv: Vec<u32>,
    pub stride: u32,
    pub record_bytes: u32,
    pub slot: Vec<VertexSlot>,
    pub spec_id: u32,
    pub mode: GeometryModes,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ForwardedInstance {
    pub spirv: Vec<u32>,
    pub location: u32,
}

fn entries_of(edit: &EditModule, model: ExecutionModel) -> Vec<Word> {
    edit.module
        .entry_points
        .iter()
        .filter_map(|instruction| {
            let [
                Operand::ExecutionModel(entry_model),
                Operand::IdRef(function),
                ..,
            ] = instruction.operands.as_slice()
            else {
                return None;
            };
            (*entry_model == model).then_some(*function)
        })
        .collect()
}

pub fn geometry_modes(words: &[u32]) -> Result<GeometryModes> {
    let edit = EditModule::parse(words)?;
    let entries = entries_of(&edit, ExecutionModel::Geometry);
    if entries.is_empty() {
        return Err(Error::NoStageEntry { stage: "geometry" });
    }
    let mut input = None;
    let mut output = None;
    let mut max_vertices = None;
    let mut invocations = 1u32;
    for entry in entries {
        for instruction in &edit.module.execution_modes {
            let [
                Operand::IdRef(target),
                Operand::ExecutionMode(mode),
                rest @ ..,
            ] = instruction.operands.as_slice()
            else {
                continue;
            };
            if *target != entry {
                continue;
            }
            match mode {
                ExecutionMode::InputPoints => input = Some(InputPrimitive::Point),
                ExecutionMode::InputLines => input = Some(InputPrimitive::Line),
                ExecutionMode::InputLinesAdjacency => input = Some(InputPrimitive::LineAdjacency),
                ExecutionMode::Triangles => input = Some(InputPrimitive::Triangle),
                ExecutionMode::InputTrianglesAdjacency => {
                    input = Some(InputPrimitive::TriangleAdjacency);
                }
                ExecutionMode::OutputPoints => output = Some(GeometryTopology::Point),
                ExecutionMode::OutputLineStrip => output = Some(GeometryTopology::LineStrip),
                ExecutionMode::OutputTriangleStrip => {
                    output = Some(GeometryTopology::TriangleStrip);
                }
                ExecutionMode::OutputVertices => {
                    if let Some(Operand::LiteralBit32(value)) = rest.first() {
                        max_vertices = Some(*value);
                    }
                }
                ExecutionMode::Invocations => {
                    if let Some(Operand::LiteralBit32(value)) = rest.first() {
                        invocations = (*value).max(1);
                    }
                }
                ExecutionMode::Xfb => return Err(Error::GeometryStream),
                _ => {}
            }
        }
    }
    let input = input.ok_or(Error::NoExecutionMode {
        mode: "an input primitive topology",
    })?;
    let output = output.ok_or(Error::NoExecutionMode {
        mode: "an output primitive topology",
    })?;
    let max_vertices = max_vertices
        .filter(|value| *value > 0)
        .ok_or(Error::NoExecutionMode {
            mode: "OutputVertices",
        })?;
    Ok(GeometryModes {
        input,
        output,
        invocations,
        max_vertices,
    })
}

fn align_up(value: u32, alignment: u32) -> Result<u32> {
    value
        .div_ceil(alignment.max(1))
        .checked_mul(alignment.max(1))
        .ok_or(Error::LayoutOverflow)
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

    fn store_raw(
        &mut self,
        out: &mut Vec<Instruction>,
        type_id: Word,
        address: Word,
        value: Word,
        align: u32,
    ) {
        let pointer_type = self
            .edit
            .type_pointer(StorageClass::PhysicalStorageBuffer, type_id);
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
                Operand::LiteralBit32(align),
            ],
        ));
    }

    fn store_u32(&mut self, out: &mut Vec<Instruction>, address: Word, value: Word) {
        let uint = self.uint();
        self.store_raw(out, uint, address, value, 4);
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
}

fn acquire_input(
    edit: &mut EditModule,
    types: &TypeIndex,
    decorations: &DecorationIndex,
    built_in: BuiltIn,
    entries: &[Word],
) -> Word {
    let existing = types
        .variables
        .iter()
        .filter(|(_, (_, storage))| *storage == StorageClass::Input)
        .map(|(variable, _)| *variable)
        .find(|variable| decorations.built_in(*variable) == Some(built_in));
    let variable = match existing {
        Some(variable) => variable,
        None => {
            let uint = edit.type_int(32, false);
            let pointer = edit.type_pointer(StorageClass::Input, uint);
            let variable = edit.add_global_variable(pointer, StorageClass::Input);
            edit.add_decoration(
                variable,
                Decoration::BuiltIn,
                vec![Operand::BuiltIn(built_in)],
            );
            variable
        }
    };
    for entry in entries {
        edit.append_entry_point_interface(*entry, variable);
    }
    variable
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
            let boolean = emitter.edit.type_bool();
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

fn used_output_locations(edit: &EditModule, decorations: &DecorationIndex) -> Vec<u32> {
    let mut locations = Vec::new();
    for instruction in &edit.module.types_global_values {
        if instruction.class.opcode != Op::Variable {
            continue;
        }
        let Some(result_id) = instruction.result_id else {
            continue;
        };
        if matches!(
            instruction.operands.first(),
            Some(Operand::StorageClass(StorageClass::Output))
        ) && let Some(location) = decorations.lit(result_id, Decoration::Location)
        {
            locations.push(location);
        }
    }
    locations
}

fn free_location(mut taken: Vec<u32>) -> Result<u32> {
    taken.sort_unstable();
    taken.dedup();
    let mut candidate = 0u32;
    while taken.contains(&candidate) {
        candidate = candidate.checked_add(1).ok_or(Error::LayoutOverflow)?;
    }
    if candidate > 31 {
        return Err(Error::GeometryNoForwardLocation);
    }
    Ok(candidate)
}

pub fn forward_instance(words: &[u32], instance_base: u32) -> Result<Option<ForwardedInstance>> {
    let mut edit = EditModule::parse(words)?;
    let mut entries = entries_of(&edit, ExecutionModel::Vertex);
    entries.extend(entries_of(&edit, ExecutionModel::TessellationEvaluation));
    if entries.is_empty() {
        return Ok(None);
    }
    let decorations = DecorationIndex::collect(&edit.module);
    let types = TypeIndex::collect(&edit.module);
    let location = free_location(used_output_locations(&edit, &decorations))?;
    let uint = edit.type_int(32, false);
    let output_pointer = edit.type_pointer(StorageClass::Output, uint);
    let forward_output = edit.add_global_variable(output_pointer, StorageClass::Output);
    edit.add_decoration(
        forward_output,
        Decoration::Location,
        vec![Operand::LiteralBit32(location)],
    );
    edit.module.debug_names.push(inst(
        Op::Name,
        None,
        None,
        vec![
            Operand::IdRef(forward_output),
            Operand::LiteralString(INSTANCE_FORWARD_NAME.to_owned()),
        ],
    ));
    for entry in &entries {
        edit.append_entry_point_interface(*entry, forward_output);
    }
    let instance_input = acquire_input(
        &mut edit,
        &types,
        &decorations,
        BuiltIn::InstanceIndex,
        &entries,
    );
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
        let mut emitter = Emitter { edit: &mut edit };
        let mut out = Vec::new();
        let uint = emitter.uint();
        let value = crate::rewrite::load_uint_builtin(
            &mut *emitter.edit,
            &types,
            &mut out,
            instance_input,
            uint,
        )?;
        let normalized = match instance_base {
            0 => value,
            base => {
                let base_word = emitter.c32(base);
                emitter.append(
                    &mut out,
                    Op::ISub,
                    uint,
                    vec![Operand::IdRef(value), Operand::IdRef(base_word)],
                )
            }
        };
        out.push(inst(
            Op::Store,
            None,
            None,
            vec![Operand::IdRef(forward_output), Operand::IdRef(normalized)],
        ));
        insertions.before(function_index, block_index, instruction_index, out);
    }
    apply_insertions(&mut edit.module, insertions);
    Ok(Some(ForwardedInstance {
        spirv: edit.assemble(),
        location,
    }))
}

fn forward_array_input(
    edit: &mut EditModule,
    entries: &[Word],
    input_vertices: u32,
    location: u32,
) -> Word {
    let uint = edit.type_int(32, false);
    let length = edit.constant_u32(input_vertices.max(1));
    let array = edit.type_array(uint, length);
    let pointer = edit.type_pointer(StorageClass::Input, array);
    let variable = edit.add_global_variable(pointer, StorageClass::Input);
    edit.add_decoration(
        variable,
        Decoration::Location,
        vec![Operand::LiteralBit32(location)],
    );
    edit.module.debug_names.push(inst(
        Op::Name,
        None,
        None,
        vec![
            Operand::IdRef(variable),
            Operand::LiteralString(INSTANCE_FORWARD_NAME.to_owned()),
        ],
    ));
    for entry in entries {
        edit.append_entry_point_interface(*entry, variable);
    }
    variable
}

fn load_instance(
    emitter: &mut Emitter,
    out: &mut Vec<Instruction>,
    forward_variable: Option<Word>,
    uint: Word,
) -> Word {
    let Some(variable) = forward_variable else {
        return emitter.c32(0);
    };
    let element_pointer = emitter.edit.type_pointer(StorageClass::Input, uint);
    let zero = emitter.c32(0);
    let address = emitter.append(
        out,
        Op::AccessChain,
        element_pointer,
        vec![Operand::IdRef(variable), Operand::IdRef(zero)],
    );
    emitter.append(out, Op::Load, uint, vec![Operand::IdRef(address)])
}

fn counter_increment(emitter: &mut Emitter, out: &mut Vec<Instruction>, counter: Word) -> Word {
    let uint = emitter.uint();
    let one = emitter.c32(1);
    let value = emitter.append(out, Op::Load, uint, vec![Operand::IdRef(counter)]);
    let next = emitter.append(
        out,
        Op::IAdd,
        uint,
        vec![Operand::IdRef(value), Operand::IdRef(one)],
    );
    out.push(inst(
        Op::Store,
        None,
        None,
        vec![Operand::IdRef(counter), Operand::IdRef(next)],
    ));
    value
}

#[allow(clippy::too_many_arguments)]
fn emit_record_write(
    emitter: &mut Emitter,
    types: &TypeIndex,
    slots: &[VertexSlot],
    leaf_types: &HashMap<(Word, usize), Word>,
    base_addr: Word,
    instance_value: Word,
    primitive_input: Word,
    invocation_input: Word,
    emit_counter: Word,
    cut: bool,
    record_bytes: u32,
    primitives_per_instance: u32,
) -> Result<Vec<Instruction>> {
    let mut out = Vec::new();
    let uint = emitter.uint();
    let ulong = emitter.ulong();
    let ordinal = if cut {
        let advanced = counter_increment(emitter, &mut out, emit_counter);
        let bit = emitter.c32(CUT_BIT);
        emitter.append(
            &mut out,
            Op::BitwiseOr,
            uint,
            vec![Operand::IdRef(advanced), Operand::IdRef(bit)],
        )
    } else {
        counter_increment(emitter, &mut out, emit_counter)
    };
    let ptr_u32 = emitter
        .edit
        .type_pointer(StorageClass::PhysicalStorageBuffer, uint);
    let cursor_offset = emitter.c64(CURSOR_OFFSET);
    let cursor_addr = emitter.iadd_u64(&mut out, base_addr, cursor_offset);
    let cursor_pointer = emitter.append(
        &mut out,
        Op::ConvertUToPtr,
        ptr_u32,
        vec![Operand::IdRef(cursor_addr)],
    );
    let device = emitter.c32(Scope::Device as u32);
    let relaxed = emitter.c32(0);
    let one = emitter.c32(1);
    let record_index = emitter.append(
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
    let capacity_offset = emitter.c64(CAPACITY_OFFSET);
    let capacity_addr = emitter.iadd_u64(&mut out, base_addr, capacity_offset);
    let capacity_pointer = emitter.append(
        &mut out,
        Op::ConvertUToPtr,
        ptr_u32,
        vec![Operand::IdRef(capacity_addr)],
    );
    let capacity = emitter.append(
        &mut out,
        Op::Load,
        uint,
        vec![
            Operand::IdRef(capacity_pointer),
            Operand::MemoryAccess(MemoryAccess::ALIGNED),
            Operand::LiteralBit32(4),
        ],
    );
    let boolean = emitter.boolean();
    let fits = emitter.append(
        &mut out,
        Op::ULessThan,
        boolean,
        vec![Operand::IdRef(record_index), Operand::IdRef(capacity)],
    );
    let zero = emitter.c32(0);
    let record_index = emitter.append(
        &mut out,
        Op::Select,
        uint,
        vec![
            Operand::IdRef(fits),
            Operand::IdRef(record_index),
            Operand::IdRef(zero),
        ],
    );
    let record64 = emitter.append(
        &mut out,
        Op::UConvert,
        ulong,
        vec![Operand::IdRef(record_index)],
    );
    let record_bytes64 = emitter.c64(u64::from(record_bytes));
    let record_offset = emitter.append(
        &mut out,
        Op::IMul,
        ulong,
        vec![Operand::IdRef(record64), Operand::IdRef(record_bytes64)],
    );
    let base_offset = emitter.c64(RECORD_BASE_OFFSET);
    let region = emitter.append(
        &mut out,
        Op::IAdd,
        ulong,
        vec![Operand::IdRef(base_offset), Operand::IdRef(record_offset)],
    );
    let record_addr = emitter.append(
        &mut out,
        Op::IAdd,
        ulong,
        vec![Operand::IdRef(base_addr), Operand::IdRef(region)],
    );
    emitter.store_u32(&mut out, record_addr, instance_value);
    let primitive = emitter.append(
        &mut out,
        Op::Load,
        uint,
        vec![Operand::IdRef(primitive_input)],
    );
    let per_instance_constant = emitter.c32(primitives_per_instance.max(1));
    let accumulated = emitter.append(
        &mut out,
        Op::IMul,
        uint,
        vec![
            Operand::IdRef(instance_value),
            Operand::IdRef(per_instance_constant),
        ],
    );
    let primitive = emitter.append(
        &mut out,
        Op::ISub,
        uint,
        vec![Operand::IdRef(primitive), Operand::IdRef(accumulated)],
    );
    let primitive_byte = emitter.c64(u64::from(RECORD_PRIMITIVE_OFFSET));
    let primitive_addr = emitter.iadd_u64(&mut out, record_addr, primitive_byte);
    emitter.store_u32(&mut out, primitive_addr, primitive);
    let invocation = emitter.append(
        &mut out,
        Op::Load,
        uint,
        vec![Operand::IdRef(invocation_input)],
    );
    let invocation_byte = emitter.c64(u64::from(RECORD_INVOCATION_OFFSET));
    let invocation_addr = emitter.iadd_u64(&mut out, record_addr, invocation_byte);
    emitter.store_u32(&mut out, invocation_addr, invocation);
    let ordinal_byte = emitter.c64(u64::from(RECORD_ORDINAL_OFFSET));
    let ordinal_addr = emitter.iadd_u64(&mut out, record_addr, ordinal_byte);
    emitter.store_u32(&mut out, ordinal_addr, ordinal);
    if cut {
        return Ok(out);
    }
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
                u64::from(RECORD_DATA_OFFSET) + u64::from(slot.offset) + u64::from(leaf.offset);
            let constant = emitter.c64(byte_offset);
            let addr = emitter.iadd_u64(&mut out, record_addr, constant);
            let mirror_type = mirror_leaf_type(emitter, types, leaf_type)?;
            let stored = if leaf_type == mirror_type {
                extracted
            } else {
                emit_bool_mirror(emitter, &mut out, types, leaf_type, extracted)?
            };
            emitter.store_raw(&mut out, mirror_type, addr, stored, leaf.kind.align());
        }
    }
    Ok(out)
}

pub fn instrument_geometry(
    words: &[u32],
    instance_location: Option<u32>,
    spec_id: Option<u32>,
    primitives_per_instance: u32,
) -> Result<InstrumentedGeometry> {
    let mut edit = EditModule::parse(words)?;
    let entries = entries_of(&edit, ExecutionModel::Geometry);
    if entries.is_empty() {
        return Err(Error::NoStageEntry { stage: "geometry" });
    }
    let mode = geometry_modes(words)?;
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
        RECORD_DATA_OFFSET
            .checked_add(stride)
            .ok_or(Error::LayoutOverflow)?,
        16,
    )?;
    let mut emit_sites = Vec::new();
    let mut end_sites = Vec::new();
    let mut return_sites = Vec::new();
    let mut entry_function_index = None;
    for (function_index, function) in edit.module.functions.iter().enumerate() {
        let Some(function_id) = function.def_id() else {
            continue;
        };
        if entries.contains(&function_id) {
            entry_function_index = Some(function_index);
        }
        for (block_index, block) in function.blocks.iter().enumerate() {
            for (instruction_index, instruction) in block.instructions.iter().enumerate() {
                match instruction.class.opcode {
                    Op::EmitVertex => {
                        if !entries.contains(&function_id) {
                            return Err(Error::GeometryEmitOutsideEntry {
                                function: function_id,
                            });
                        }
                        emit_sites.push((function_index, block_index, instruction_index));
                    }
                    Op::EndPrimitive => {
                        if !entries.contains(&function_id) {
                            return Err(Error::GeometryEmitOutsideEntry {
                                function: function_id,
                            });
                        }
                        end_sites.push((function_index, block_index, instruction_index));
                    }
                    Op::Return => {
                        if entries.contains(&function_id) {
                            let after_end_primitive = instruction_index > 0
                                && block.instructions[instruction_index - 1].class.opcode
                                    == Op::EndPrimitive;
                            if !after_end_primitive {
                                return_sites.push((function_index, block_index, instruction_index));
                            }
                        }
                    }
                    Op::EmitStreamVertex | Op::EndStreamPrimitive => {
                        return Err(Error::GeometryStream);
                    }
                    _ => {}
                }
            }
        }
    }
    if emit_sites.is_empty() {
        return Err(Error::GeometryNoEmit);
    }
    prepare_physical_module(&mut edit);
    let resolved = resolve_instrument_spec_id(&edit, spec_id)?;
    let base_addr = emit_address_spec_constant(&mut edit, resolved);
    let types = TypeIndex::collect(&edit.module);
    let primitive_input = acquire_input(
        &mut edit,
        &types,
        &decorations,
        BuiltIn::PrimitiveId,
        &entries,
    );
    let invocation_input = acquire_input(
        &mut edit,
        &types,
        &decorations,
        BuiltIn::InvocationId,
        &entries,
    );
    let forward_variable = instance_location
        .map(|location| forward_array_input(&mut edit, &entries, mode.input.vertices(), location));
    let uint = edit.type_int(32, false);
    let pointer_function = edit.type_pointer(StorageClass::Function, uint);
    let zero = edit.constant_u32(0);
    let emit_counter = edit.fresh_id();
    let function_index = entry_function_index.ok_or(Error::NoStageEntry { stage: "geometry" })?;
    let block = edit.module.functions[function_index]
        .blocks
        .first_mut()
        .ok_or(Error::TraceEntry {
            function: entries[0],
        })?;
    let mut leading = 0usize;
    while leading < block.instructions.len()
        && block.instructions[leading].class.opcode == Op::Variable
    {
        leading += 1;
    }
    block.instructions.insert(
        leading,
        inst(
            Op::Variable,
            Some(pointer_function),
            Some(emit_counter),
            vec![
                Operand::StorageClass(StorageClass::Function),
                Operand::IdRef(zero),
            ],
        ),
    );
    let shift = |site: (usize, usize, usize)| -> (usize, usize, usize) {
        let (function, block_index, instruction) = site;
        if function == function_index && block_index == 0 {
            (function, block_index, instruction + 1)
        } else {
            site
        }
    };
    let mut insertions = Insertions::default();
    for site in end_sites {
        let (function, block_index, instruction) = shift(site);
        let mut emitter = Emitter { edit: &mut edit };
        let mut prefix = Vec::new();
        let uint = emitter.uint();
        let instance_value = load_instance(&mut emitter, &mut prefix, forward_variable, uint);
        let mut instructions = prefix;
        instructions.extend(emit_record_write(
            &mut emitter,
            &types,
            &slots,
            &leaf_types,
            base_addr,
            instance_value,
            primitive_input,
            invocation_input,
            emit_counter,
            true,
            record_bytes,
            primitives_per_instance,
        )?);
        insertions.before(function, block_index, instruction, instructions);
    }
    for site in return_sites {
        let (function, block_index, instruction) = shift(site);
        let mut emitter = Emitter { edit: &mut edit };
        let mut prefix = Vec::new();
        let uint = emitter.uint();
        let instance_value = load_instance(&mut emitter, &mut prefix, forward_variable, uint);
        let mut instructions = prefix;
        instructions.extend(emit_record_write(
            &mut emitter,
            &types,
            &slots,
            &leaf_types,
            base_addr,
            instance_value,
            primitive_input,
            invocation_input,
            emit_counter,
            true,
            record_bytes,
            primitives_per_instance,
        )?);
        insertions.before(function, block_index, instruction, instructions);
    }
    for site in emit_sites {
        let (function, block_index, instruction) = shift(site);
        let mut emitter = Emitter { edit: &mut edit };
        let mut prefix = Vec::new();
        let uint = emitter.uint();
        let instance_value = load_instance(&mut emitter, &mut prefix, forward_variable, uint);
        let mut instructions = prefix;
        instructions.extend(emit_record_write(
            &mut emitter,
            &types,
            &slots,
            &leaf_types,
            base_addr,
            instance_value,
            primitive_input,
            invocation_input,
            emit_counter,
            false,
            record_bytes,
            primitives_per_instance,
        )?);
        insertions.before(function, block_index, instruction, instructions);
    }
    apply_insertions(&mut edit.module, insertions);
    Ok(InstrumentedGeometry {
        spirv: edit.assemble(),
        stride,
        record_bytes,
        slot: slots,
        spec_id: resolved,
        mode,
    })
}
