use rspirv::dr::{Instruction, Operand};
use rspirv::spirv::{BuiltIn, Decoration, MemoryAccess, Op, StorageClass, Word};

use crate::error::{Error, Result};
use crate::rewrite::{ConstantIndex, DecorationIndex, EditModule, TypeIndex, TypeNode, inst};

pub(crate) struct Emitter<'a> {
    pub(crate) edit: &'a mut EditModule,
}

impl<'a> Emitter<'a> {
    pub(crate) fn new(edit: &'a mut EditModule) -> Self {
        Self { edit }
    }

    pub(crate) fn id(&mut self) -> Word {
        self.edit.fresh_id()
    }

    pub(crate) fn append(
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

    pub(crate) fn c32(&mut self, value: u32) -> Word {
        self.edit.constant_u32(value)
    }

    pub(crate) fn c64(&mut self, value: u64) -> Word {
        self.edit.constant_u64(value)
    }

    pub(crate) fn uint(&mut self) -> Word {
        self.edit.type_int(32, false)
    }

    pub(crate) fn ulong(&mut self) -> Word {
        self.edit.type_int(64, false)
    }

    pub(crate) fn boolean(&mut self) -> Word {
        self.edit.type_bool()
    }

    pub(crate) fn float(&mut self) -> Word {
        self.edit.type_float(32)
    }

    pub(crate) fn convert_ptr(
        &mut self,
        out: &mut Vec<Instruction>,
        pointer_type: Word,
        address: Word,
    ) -> Word {
        self.append(
            out,
            Op::ConvertUToPtr,
            pointer_type,
            vec![Operand::IdRef(address)],
        )
    }

    pub(crate) fn access_chain(
        &mut self,
        out: &mut Vec<Instruction>,
        pointer_type: Word,
        base: Word,
        indices: &[Word],
    ) -> Word {
        let mut operands = vec![Operand::IdRef(base)];
        operands.extend(indices.iter().map(|index| Operand::IdRef(*index)));
        self.append(out, Op::AccessChain, pointer_type, operands)
    }

    pub(crate) fn load_u32(&mut self, out: &mut Vec<Instruction>, pointer: Word) -> Word {
        let uint = self.uint();
        self.append(out, Op::Load, uint, vec![Operand::IdRef(pointer)])
    }

    pub(crate) fn extract_u32(
        &mut self,
        out: &mut Vec<Instruction>,
        composite: Word,
        index: u32,
    ) -> Word {
        let uint = self.uint();
        self.append(
            out,
            Op::CompositeExtract,
            uint,
            vec![Operand::IdRef(composite), Operand::LiteralBit32(index)],
        )
    }

    pub(crate) fn imul_u32(&mut self, out: &mut Vec<Instruction>, a: Word, b: Word) -> Word {
        let uint = self.uint();
        self.append(
            out,
            Op::IMul,
            uint,
            vec![Operand::IdRef(a), Operand::IdRef(b)],
        )
    }

    pub(crate) fn iadd_u32(&mut self, out: &mut Vec<Instruction>, a: Word, b: Word) -> Word {
        let uint = self.uint();
        self.append(
            out,
            Op::IAdd,
            uint,
            vec![Operand::IdRef(a), Operand::IdRef(b)],
        )
    }

    pub(crate) fn iadd_u64(&mut self, out: &mut Vec<Instruction>, a: Word, b: Word) -> Word {
        let ulong = self.ulong();
        self.append(
            out,
            Op::IAdd,
            ulong,
            vec![Operand::IdRef(a), Operand::IdRef(b)],
        )
    }

    pub(crate) fn imul_u64(&mut self, out: &mut Vec<Instruction>, a: Word, b: Word) -> Word {
        let ulong = self.ulong();
        self.append(
            out,
            Op::IMul,
            ulong,
            vec![Operand::IdRef(a), Operand::IdRef(b)],
        )
    }

    pub(crate) fn uconvert_u64(&mut self, out: &mut Vec<Instruction>, value: Word) -> Word {
        let ulong = self.ulong();
        self.append(out, Op::UConvert, ulong, vec![Operand::IdRef(value)])
    }

    pub(crate) fn store_raw(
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
        let pointer = self.convert_ptr(out, pointer_type, address);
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

    pub(crate) fn store_u32(&mut self, out: &mut Vec<Instruction>, address: Word, value: Word) {
        let uint = self.uint();
        self.store_raw(out, uint, address, value, 4);
    }

    pub(crate) fn load_u32_ptr(&mut self, out: &mut Vec<Instruction>, address: Word) -> Word {
        let uint = self.uint();
        let pointer_type = self
            .edit
            .type_pointer(StorageClass::PhysicalStorageBuffer, uint);
        let pointer = self.convert_ptr(out, pointer_type, address);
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

    pub(crate) fn store_aligned(
        &mut self,
        out: &mut Vec<Instruction>,
        pointer: Word,
        object: Word,
        alignment: u32,
    ) {
        out.push(inst(
            Op::Store,
            None,
            None,
            vec![
                Operand::IdRef(pointer),
                Operand::IdRef(object),
                Operand::MemoryAccess(MemoryAccess::ALIGNED),
                Operand::LiteralBit32(alignment),
            ],
        ));
    }
}

pub(crate) fn mirror_leaf_type(
    emitter: &mut Emitter,
    types: &TypeIndex,
    type_id: Word,
) -> Result<Word> {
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

pub(crate) fn emit_bool_mirror(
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

pub(crate) fn leaf_type_of(types: &TypeIndex, root: Word, path: &[u32]) -> Result<Word> {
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

pub(crate) fn acquire_input(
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

pub(crate) fn acquire_uint_input(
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

pub(crate) fn acquire_forwarded_input(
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
