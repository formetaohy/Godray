use std::collections::HashMap;

use rspirv::dr::{Instruction, Operand};
use rspirv::spirv::{
    BuiltIn, Decoration, ExecutionMode, ExecutionModel, MemoryAccess, Op, StorageClass, Word,
};

use crate::error::{Error, Result};
use crate::interface::ShapeSolver;
use crate::meshout::collect_leaves;
use crate::rewrite::{
    ConstantIndex, DecorationIndex, EditModule, Insertions, TypeIndex, TypeNode, apply_insertions,
    emit_address_spec_constant, inst, prepare_physical_module, resolve_instrument_spec_id,
};
use crate::vsout::VertexSlot;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PatchMapping {
    pub span: u32,
    pub patch_base: u32,
    pub instance_span: u32,
    pub instance_input: Option<u32>,
}

pub fn control_slot_index(
    output_vertices: u32,
    mapping: &PatchMapping,
    patch: u32,
    control_point: u32,
) -> u64 {
    u64::from(patch.wrapping_sub(mapping.patch_base))
        .wrapping_mul(u64::from(output_vertices.max(1)))
        .wrapping_add(u64::from(control_point))
}

fn control_entries(edit: &EditModule) -> Vec<Word> {
    edit.module
        .entry_points
        .iter()
        .filter_map(|instruction| {
            let [Operand::ExecutionModel(model), Operand::IdRef(function), ..] =
                instruction.operands.as_slice()
            else {
                return None;
            };
            (*model == ExecutionModel::TessellationControl).then_some(*function)
        })
        .collect()
}

fn output_vertices_of(edit: &EditModule, entry: Word) -> Result<u32> {
    for instruction in &edit.module.execution_modes {
        let [
            Operand::IdRef(entry_point),
            Operand::ExecutionMode(mode),
            rest @ ..,
        ] = instruction.operands.as_slice()
        else {
            continue;
        };
        if *entry_point == entry
            && *mode == ExecutionMode::OutputVertices
            && let Some(Operand::LiteralBit32(value)) = rest.first()
            && *value > 0
        {
            return Ok(*value);
        }
    }
    Err(Error::NoExecutionMode {
        mode: "OutputVertices",
    })
}

fn align_up(value: u32, alignment: u32) -> Result<u32> {
    value
        .div_ceil(alignment.max(1))
        .checked_mul(alignment.max(1))
        .ok_or(Error::LayoutOverflow)
}

struct ControlVariable {
    slot: VertexSlot,
    pointee: Word,
    element_type: Word,
    patch: bool,
}

struct ChainWalker<'a> {
    types: &'a TypeIndex,
}

impl<'a> ChainWalker<'a> {
    fn leaf_type(&self, root: Word, path: &[u32]) -> Result<Word> {
        let mut current = root;
        for index in path {
            current = match self.types.node(current) {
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
}

fn acquire_builtin_input(
    edit: &mut EditModule,
    decorations: &DecorationIndex,
    built_in: BuiltIn,
    entries: &[Word],
) -> Word {
    let existing = edit
        .module
        .types_global_values
        .iter()
        .filter(|instruction| instruction.class.opcode == Op::Variable)
        .filter_map(|instruction| instruction.result_id)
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
        Some(TypeNode::Bool) => Ok(emitter.edit.type_int(32, false)),
        Some(TypeNode::Vector { component, count }) => {
            let component_mirror = match types.node(*component) {
                Some(TypeNode::Bool) => emitter.edit.type_int(32, false),
                Some(TypeNode::Int { .. }) | Some(TypeNode::Float { .. }) => *component,
                _ => return Err(Error::UnmirrorableType { type_id }),
            };
            Ok(emitter.edit.type_vector(component_mirror, *count))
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
    let uint = emitter.edit.type_int(32, false);
    match types.node(type_id) {
        Some(TypeNode::Bool) => {
            let one = emitter.edit.constant_u32(1);
            let zero = emitter.edit.constant_u32(0);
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
            let mut components = Vec::new();
            let boolean = emitter.edit.type_bool();
            let one = emitter.edit.constant_u32(1);
            let zero = emitter.edit.constant_u32(0);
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

#[derive(Clone, PartialEq, Debug)]
pub struct InstrumentedControl {
    pub spirv: Vec<u32>,
    pub stride: u32,
    pub slot: Vec<VertexSlot>,
    pub output_vertices: u32,
    pub spec_id: u32,
}

pub struct ForwardedTessInstance {
    pub spirv: Vec<u32>,
    pub location: u32,
}

pub fn forward_instance(words: &[u32], input_location: u32) -> Result<ForwardedTessInstance> {
    let mut edit = EditModule::parse(words)?;
    let entries = control_entries(&edit);
    if entries.is_empty() {
        return Err(Error::NoStageEntry {
            stage: "tessellation control",
        });
    }
    let output_vertices = output_vertices_of(&edit, entries[0])?;
    let types = TypeIndex::collect(&edit.module);
    let decorations = DecorationIndex::collect(&edit.module);
    let constants = ConstantIndex::collect(&edit.module, &decorations);
    let input_variable = acquire_forwarded_input(
        &mut edit,
        &types,
        &decorations,
        &constants,
        &entries,
        input_location,
    )?;
    let (output_variable, location) =
        acquire_forwarded_output(&mut edit, &decorations, &entries, output_vertices)?;
    let invocation_input =
        acquire_builtin_input(&mut edit, &decorations, BuiltIn::InvocationId, &entries);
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
        let uint = emitter.edit.type_int(32, false);
        let invocation = crate::rewrite::load_uint_builtin(
            &mut *emitter.edit,
            &types,
            &mut out,
            invocation_input,
            uint,
        )?;
        let zero = emitter.edit.constant_u32(0);
        let input_element_type = emitter.edit.type_pointer(StorageClass::Input, uint);
        let source = emitter.append(
            &mut out,
            Op::AccessChain,
            input_element_type,
            vec![Operand::IdRef(input_variable), Operand::IdRef(zero)],
        );
        let instance = emitter.append(&mut out, Op::Load, uint, vec![Operand::IdRef(source)]);
        let output_element_type = emitter.edit.type_pointer(StorageClass::Output, uint);
        let target = emitter.append(
            &mut out,
            Op::AccessChain,
            output_element_type,
            vec![Operand::IdRef(output_variable), Operand::IdRef(invocation)],
        );
        out.push(inst(
            Op::Store,
            None,
            None,
            vec![Operand::IdRef(target), Operand::IdRef(instance)],
        ));
        insertions.before(function_index, block_index, instruction_index, out);
    }
    apply_insertions(&mut edit.module, insertions);
    Ok(ForwardedTessInstance {
        spirv: edit.assemble(),
        location,
    })
}

pub fn analyze_output_vertices(words: &[u32]) -> Result<u32> {
    let edit = EditModule::parse(words)?;
    let entries = control_entries(&edit);
    let entry = entries.first().copied().ok_or(Error::NoStageEntry {
        stage: "tessellation control",
    })?;
    output_vertices_of(&edit, entry)
}

pub fn instrument_control(
    words: &[u32],
    mapping: &PatchMapping,
    spec_id: Option<u32>,
) -> Result<InstrumentedControl> {
    let mut edit = EditModule::parse(words)?;
    let entries = control_entries(&edit);
    if entries.is_empty() {
        return Err(Error::NoStageEntry {
            stage: "tessellation control",
        });
    }
    let declared = output_vertices_of(&edit, entries[0])?;
    let output_vertices = declared;
    let types = TypeIndex::collect(&edit.module);
    let decorations = DecorationIndex::collect(&edit.module);
    let constants = ConstantIndex::collect(&edit.module, &decorations);
    let mut solver = ShapeSolver {
        types: &types,
        decorations: &decorations,
        constants: &constants,
        depth: 0,
    };
    let mut collected: Vec<ControlVariable> = Vec::new();
    for variable in crate::interface::collect_output_variables(&edit.module, &types) {
        let patch = decorations.has(variable.id, Decoration::Patch);
        let (shape_type, element_type) = if patch {
            (variable.pointee, variable.pointee)
        } else {
            match types.node(variable.pointee) {
                Some(TypeNode::Array { element, length }) => {
                    let array_length = constants
                        .u32(*length)
                        .ok_or(Error::UnknownArrayLength { length: *length })?;
                    if array_length != output_vertices {
                        return Err(Error::ControlVertexCount {
                            variable: variable.id,
                            array_length,
                            output_vertices,
                        });
                    }
                    (*element, *element)
                }
                _ => {
                    return Err(Error::OutputNotArray {
                        variable: variable.id,
                        type_id: variable.pointee,
                    });
                }
            }
        };
        let shape = solver.shape(shape_type)?;
        let leaf = collect_leaves(&shape)?;
        collected.push(ControlVariable {
            slot: VertexSlot {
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
            pointee: shape_type,
            element_type,
            patch,
        });
    }
    let mut cursor = 0u32;
    for entry in collected.iter_mut() {
        let align = entry
            .slot
            .leaf
            .iter()
            .map(|leaf| leaf.kind.align())
            .max()
            .unwrap_or(1);
        entry.slot.offset = align_up(cursor, align)?;
        cursor = entry.slot.offset;
        for leaf in &entry.slot.leaf {
            cursor = cursor.max(
                entry
                    .slot
                    .offset
                    .checked_add(leaf.offset)
                    .and_then(|base| base.checked_add(leaf.kind.size()))
                    .ok_or(Error::LayoutOverflow)?,
            );
        }
    }
    let stride = align_up(cursor, 16)?.max(16);
    prepare_physical_module(&mut edit);
    let resolved_spec = resolve_instrument_spec_id(&edit, spec_id)?;
    let base_addr = emit_address_spec_constant(&mut edit, resolved_spec);
    let walker = ChainWalker { types: &types };
    let mut leaf_types = HashMap::new();
    for entry in &collected {
        for (leaf_index, leaf) in entry.slot.leaf.iter().enumerate() {
            let type_id = walker.leaf_type(entry.pointee, &leaf.path)?;
            leaf_types.insert((entry.slot.variable, leaf_index), type_id);
        }
    }
    let invocation_input =
        acquire_builtin_input(&mut edit, &decorations, BuiltIn::InvocationId, &entries);
    let primitive_input =
        acquire_builtin_input(&mut edit, &decorations, BuiltIn::PrimitiveId, &entries);
    let instance_input = match mapping.instance_input {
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
    let slots: Vec<VertexSlot> = collected.iter().map(|entry| entry.slot.clone()).collect();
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
        let instructions = emit_control_epilogue(
            &mut edit,
            &types,
            invocation_input,
            primitive_input,
            instance_input,
            base_addr,
            mapping.patch_base,
            mapping.instance_span,
            output_vertices,
            stride,
            &collected,
            &leaf_types,
        )?;
        insertions.before(function_index, block_index, instruction_index, instructions);
    }
    apply_insertions(&mut edit.module, insertions);
    Ok(InstrumentedControl {
        spirv: edit.assemble(),
        stride,
        slot: slots,
        output_vertices,
        spec_id: resolved_spec,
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

fn acquire_forwarded_output(
    edit: &mut EditModule,
    decorations: &DecorationIndex,
    entries: &[Word],
    output_vertices: u32,
) -> Result<(Word, u32)> {
    let location =
        crate::interface::free_interface_location(edit, decorations, StorageClass::Output)?;
    let uint = edit.type_int(32, false);
    let length = edit.constant_u32(output_vertices.max(1));
    let array = edit.type_array(uint, length);
    let pointer = edit.type_pointer(StorageClass::Output, array);
    let variable = edit.add_global_variable(pointer, StorageClass::Output);
    edit.add_decoration(
        variable,
        Decoration::Location,
        vec![Operand::LiteralBit32(location)],
    );
    for entry in entries {
        edit.append_entry_point_interface(*entry, variable);
    }
    Ok((variable, location))
}

#[allow(clippy::too_many_arguments)]
fn emit_control_epilogue(
    edit: &mut EditModule,
    types: &TypeIndex,
    invocation_input: Word,
    primitive_input: Word,
    instance_input: Option<Word>,
    base_addr: Word,
    patch_base: u32,
    instance_span: u32,
    output_vertices: u32,
    stride: u32,
    collected: &[ControlVariable],
    leaf_types: &HashMap<(Word, usize), Word>,
) -> Result<Vec<Instruction>> {
    let mut emitter = Emitter { edit };
    let mut out = Vec::new();
    let uint = emitter.edit.type_int(32, false);
    let ulong = emitter.edit.type_int(64, false);
    let invocation32 = crate::rewrite::load_uint_builtin(
        &mut *emitter.edit,
        types,
        &mut out,
        invocation_input,
        uint,
    )?;
    let primitive32 = crate::rewrite::load_uint_builtin(
        &mut *emitter.edit,
        types,
        &mut out,
        primitive_input,
        uint,
    )?;
    let instance32 = match instance_input {
        Some(variable) => {
            let zero = emitter.edit.constant_u32(0);
            let pointer_type = emitter.edit.type_pointer(StorageClass::Input, uint);
            let slot = emitter.append(
                &mut out,
                Op::AccessChain,
                pointer_type,
                vec![Operand::IdRef(variable), Operand::IdRef(zero)],
            );
            emitter.append(&mut out, Op::Load, uint, vec![Operand::IdRef(slot)])
        }
        None => emitter.edit.constant_u32(0),
    };
    let instance_span32 = emitter.edit.constant_u32(instance_span.max(1));
    let spread32 = emitter.append(
        &mut out,
        Op::IMul,
        uint,
        vec![Operand::IdRef(instance32), Operand::IdRef(instance_span32)],
    );
    let global32 = emitter.append(
        &mut out,
        Op::IAdd,
        uint,
        vec![Operand::IdRef(spread32), Operand::IdRef(primitive32)],
    );
    let patch_base32 = emitter.edit.constant_u32(patch_base);
    let rel_patch32 = emitter.append(
        &mut out,
        Op::ISub,
        uint,
        vec![Operand::IdRef(global32), Operand::IdRef(patch_base32)],
    );
    let vertices32 = emitter.edit.constant_u32(output_vertices.max(1));
    let scaled32 = emitter.append(
        &mut out,
        Op::IMul,
        uint,
        vec![Operand::IdRef(rel_patch32), Operand::IdRef(vertices32)],
    );
    let slot32 = emitter.append(
        &mut out,
        Op::IAdd,
        uint,
        vec![Operand::IdRef(scaled32), Operand::IdRef(invocation32)],
    );
    let slot_index = emitter.append(&mut out, Op::UConvert, ulong, vec![Operand::IdRef(slot32)]);
    let stride64 = emitter.edit.constant_u64(u64::from(stride));
    let control_bytes = emitter.append(
        &mut out,
        Op::IMul,
        ulong,
        vec![Operand::IdRef(slot_index), Operand::IdRef(stride64)],
    );
    let control_addr = emitter.append(
        &mut out,
        Op::IAdd,
        ulong,
        vec![Operand::IdRef(base_addr), Operand::IdRef(control_bytes)],
    );
    for entry in collected {
        let element_pointer = if entry.patch {
            entry.slot.variable
        } else {
            let pointer_type = emitter
                .edit
                .type_pointer(StorageClass::Output, entry.element_type);
            emitter.append(
                &mut out,
                Op::AccessChain,
                pointer_type,
                vec![
                    Operand::IdRef(entry.slot.variable),
                    Operand::IdRef(invocation32),
                ],
            )
        };
        let value = emitter.append(
            &mut out,
            Op::Load,
            entry.element_type,
            vec![Operand::IdRef(element_pointer)],
        );
        for (leaf_index, leaf) in entry.slot.leaf.iter().enumerate() {
            let leaf_type_id = leaf_types
                .get(&(entry.slot.variable, leaf_index))
                .copied()
                .ok_or(Error::UnmirrorableStore {
                    variable: entry.slot.variable,
                })?;
            let extracted = if leaf.path.is_empty() {
                value
            } else {
                let mut operands = vec![Operand::IdRef(value)];
                operands.extend(leaf.path.iter().map(|index| Operand::LiteralBit32(*index)));
                emitter.append(&mut out, Op::CompositeExtract, leaf_type_id, operands)
            };
            let byte_offset = u64::from(entry.slot.offset) + u64::from(leaf.offset);
            let addr = if byte_offset == 0 {
                control_addr
            } else {
                let constant = emitter.edit.constant_u64(byte_offset);
                emitter.append(
                    &mut out,
                    Op::IAdd,
                    ulong,
                    vec![Operand::IdRef(control_addr), Operand::IdRef(constant)],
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
