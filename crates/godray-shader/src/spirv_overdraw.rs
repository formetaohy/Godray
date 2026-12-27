use rspirv::dr::{Instruction, Operand};
use rspirv::spirv::{
    BuiltIn, Decoration, ExecutionModel, MemorySemantics, Op, Scope, StorageClass, Word,
};

use crate::error::{Error, Result};
use crate::rewrite::{
    DecorationIndex, EditModule, TypeIndex, emit_address_spec_constant, emit_u32_spec_constant,
    inst, prepare_physical_module, resolve_instrument_spec_id, resolve_instrument_spec_id_after,
};

pub struct Instrumented {
    pub spirv: Vec<Word>,
    pub spec_id: u32,
}

pub struct InstrumentedLog {
    pub spirv: Vec<Word>,
    pub spec_id: u32,
    pub tag_spec_id: u32,
}

struct Emitter<'a> {
    edit: &'a mut EditModule,
    base: Word,
    uint: Word,
    ulong: Word,
    float: Word,
    pointer: Word,
    scope: Word,
    semantics: Word,
    one: Word,
    width: Word,
    height: Word,
    four: Word,
}

impl<'a> Emitter<'a> {
    fn new(edit: &'a mut EditModule, base: Word, width: u32, height: u32) -> Self {
        let uint = edit.type_int(32, false);
        let ulong = edit.type_int(64, false);
        let float = edit.type_float(32);
        let pointer = edit.type_pointer(StorageClass::PhysicalStorageBuffer, uint);
        let scope = edit.constant_u32(Scope::Device as u32);
        let semantics = edit.constant_u32(MemorySemantics::RELAXED.bits());
        let one = edit.constant_u32(1);
        let width = edit.constant_u32(width);
        let height = edit.constant_u32(height);
        let four = edit.constant_u32(4);
        Self {
            edit,
            base,
            uint,
            ulong,
            float,
            pointer,
            scope,
            semantics,
            one,
            width,
            height,
            four,
        }
    }

    fn append(
        &mut self,
        out: &mut Vec<Instruction>,
        opcode: Op,
        result_type: Word,
        operands: Vec<Operand>,
    ) -> Word {
        let id = self.edit.fresh_id();
        out.push(inst(opcode, Some(result_type), Some(id), operands));
        id
    }

    fn fragment_index(&mut self, out: &mut Vec<Instruction>, frag_coord: Word) -> Result<Word> {
        let coordinate_type = self.edit.type_vector(self.float, 4);
        let coordinate = self.append(
            out,
            Op::Load,
            coordinate_type,
            vec![Operand::IdRef(frag_coord)],
        );
        let x = self.append(
            out,
            Op::CompositeExtract,
            self.float,
            vec![Operand::IdRef(coordinate), Operand::LiteralBit32(0)],
        );
        let y = self.append(
            out,
            Op::CompositeExtract,
            self.float,
            vec![Operand::IdRef(coordinate), Operand::LiteralBit32(1)],
        );
        let ux = self.append(out, Op::ConvertFToU, self.uint, vec![Operand::IdRef(x)]);
        let uy = self.append(out, Op::ConvertFToU, self.uint, vec![Operand::IdRef(y)]);
        let mx = self.append(
            out,
            Op::UMod,
            self.uint,
            vec![Operand::IdRef(ux), Operand::IdRef(self.width)],
        );
        let my = self.append(
            out,
            Op::UMod,
            self.uint,
            vec![Operand::IdRef(uy), Operand::IdRef(self.height)],
        );
        let row = self.append(
            out,
            Op::IMul,
            self.uint,
            vec![Operand::IdRef(my), Operand::IdRef(self.width)],
        );
        Ok(self.append(
            out,
            Op::IAdd,
            self.uint,
            vec![Operand::IdRef(row), Operand::IdRef(mx)],
        ))
    }

    fn increment(&mut self, out: &mut Vec<Instruction>, frag_coord: Word) -> Result<()> {
        let index = self.fragment_index(out, frag_coord)?;
        let bytes = self.append(
            out,
            Op::IMul,
            self.uint,
            vec![Operand::IdRef(index), Operand::IdRef(self.four)],
        );
        let offset = self.append(out, Op::UConvert, self.ulong, vec![Operand::IdRef(bytes)]);
        let address = self.append(
            out,
            Op::IAdd,
            self.ulong,
            vec![Operand::IdRef(self.base), Operand::IdRef(offset)],
        );
        let pointer = self.append(
            out,
            Op::ConvertUToPtr,
            self.pointer,
            vec![Operand::IdRef(address)],
        );
        self.append(
            out,
            Op::AtomicIAdd,
            self.uint,
            vec![
                Operand::IdRef(pointer),
                Operand::IdScope(self.scope),
                Operand::IdMemorySemantics(self.semantics),
                Operand::IdRef(self.one),
            ],
        );
        Ok(())
    }
}

struct LogEmitter<'a> {
    edit: &'a mut EditModule,
    base: Word,
    tag: Word,
    uint: Word,
    ulong: Word,
    boolean: Word,
    float: Word,
    pointer: Word,
    scope: Word,
    semantics: Word,
    one: Word,
    width: Word,
    height: Word,
    capacity: Word,
    last_slot: Word,
    record_bytes: Word,
    header_bytes: Word,
    four64: Word,
}

impl<'a> LogEmitter<'a> {
    fn new(
        edit: &'a mut EditModule,
        base: Word,
        tag: Word,
        width: u32,
        height: u32,
        capacity: u32,
    ) -> Self {
        let uint = edit.type_int(32, false);
        let ulong = edit.type_int(64, false);
        let boolean = edit.type_bool();
        let float = edit.type_float(32);
        let pointer = edit.type_pointer(StorageClass::PhysicalStorageBuffer, uint);
        let scope = edit.constant_u32(Scope::Device as u32);
        let semantics = edit.constant_u32(MemorySemantics::RELAXED.bits());
        let one = edit.constant_u32(1);
        let width = edit.constant_u32(width);
        let height = edit.constant_u32(height);
        let capacity = edit.constant_u32(capacity);
        let last_slot = edit.constant_u32(capacity.saturating_sub(1));
        let record_bytes = edit.constant_u32(crate::overdraw::LOG_RECORD_BYTES as u32);
        let header_bytes = edit.constant_u32(crate::overdraw::LOG_HEADER_BYTES as u32);
        let four64 = edit.constant_u64(4);
        Self {
            edit,
            base,
            tag,
            uint,
            ulong,
            boolean,
            float,
            pointer,
            scope,
            semantics,
            one,
            width,
            height,
            capacity,
            last_slot,
            record_bytes,
            header_bytes,
            four64,
        }
    }

    fn append(
        &mut self,
        out: &mut Vec<Instruction>,
        opcode: Op,
        result_type: Word,
        operands: Vec<Operand>,
    ) -> Word {
        let id = self.edit.fresh_id();
        out.push(inst(opcode, Some(result_type), Some(id), operands));
        id
    }

    fn fragment_index(&mut self, out: &mut Vec<Instruction>, frag_coord: Word) -> Result<Word> {
        let coordinate_type = self.edit.type_vector(self.float, 4);
        let coordinate = self.append(
            out,
            Op::Load,
            coordinate_type,
            vec![Operand::IdRef(frag_coord)],
        );
        let x = self.append(
            out,
            Op::CompositeExtract,
            self.float,
            vec![Operand::IdRef(coordinate), Operand::LiteralBit32(0)],
        );
        let y = self.append(
            out,
            Op::CompositeExtract,
            self.float,
            vec![Operand::IdRef(coordinate), Operand::LiteralBit32(1)],
        );
        let ux = self.append(out, Op::ConvertFToU, self.uint, vec![Operand::IdRef(x)]);
        let uy = self.append(out, Op::ConvertFToU, self.uint, vec![Operand::IdRef(y)]);
        let mx = self.append(
            out,
            Op::UMod,
            self.uint,
            vec![Operand::IdRef(ux), Operand::IdRef(self.width)],
        );
        let my = self.append(
            out,
            Op::UMod,
            self.uint,
            vec![Operand::IdRef(uy), Operand::IdRef(self.height)],
        );
        let row = self.append(
            out,
            Op::IMul,
            self.uint,
            vec![Operand::IdRef(my), Operand::IdRef(self.width)],
        );
        Ok(self.append(
            out,
            Op::IAdd,
            self.uint,
            vec![Operand::IdRef(row), Operand::IdRef(mx)],
        ))
    }

    fn record(&mut self, out: &mut Vec<Instruction>, frag_coord: Word) -> Result<()> {
        let pixel = self.fragment_index(out, frag_coord)?;
        let counter = self.append(
            out,
            Op::ConvertUToPtr,
            self.pointer,
            vec![Operand::IdRef(self.base)],
        );
        let slot = self.append(
            out,
            Op::AtomicIAdd,
            self.uint,
            vec![
                Operand::IdRef(counter),
                Operand::IdScope(self.scope),
                Operand::IdMemorySemantics(self.semantics),
                Operand::IdRef(self.one),
            ],
        );
        let fits = self.append(
            out,
            Op::ULessThan,
            self.boolean,
            vec![Operand::IdRef(slot), Operand::IdRef(self.capacity)],
        );
        let slot = self.append(
            out,
            Op::Select,
            self.uint,
            vec![
                Operand::IdRef(fits),
                Operand::IdRef(slot),
                Operand::IdRef(self.last_slot),
            ],
        );
        let record = self.append(
            out,
            Op::IMul,
            self.uint,
            vec![Operand::IdRef(slot), Operand::IdRef(self.record_bytes)],
        );
        let offset32 = self.append(
            out,
            Op::IAdd,
            self.uint,
            vec![Operand::IdRef(record), Operand::IdRef(self.header_bytes)],
        );
        let offset64 = self.append(
            out,
            Op::UConvert,
            self.ulong,
            vec![Operand::IdRef(offset32)],
        );
        let address = self.append(
            out,
            Op::IAdd,
            self.ulong,
            vec![Operand::IdRef(self.base), Operand::IdRef(offset64)],
        );
        let pointer = self.append(
            out,
            Op::ConvertUToPtr,
            self.pointer,
            vec![Operand::IdRef(address)],
        );
        out.push(inst(
            Op::Store,
            None,
            None,
            vec![Operand::IdRef(pointer), Operand::IdRef(pixel)],
        ));
        let tag_address = self.append(
            out,
            Op::IAdd,
            self.ulong,
            vec![Operand::IdRef(address), Operand::IdRef(self.four64)],
        );
        let tag_pointer = self.append(
            out,
            Op::ConvertUToPtr,
            self.pointer,
            vec![Operand::IdRef(tag_address)],
        );
        out.push(inst(
            Op::Store,
            None,
            None,
            vec![Operand::IdRef(tag_pointer), Operand::IdRef(self.tag)],
        ));
        Ok(())
    }
}

fn insertion_point(instructions: &[Instruction]) -> usize {
    let mut at = 0usize;
    for (index, instruction) in instructions.iter().enumerate() {
        match instruction.class.opcode {
            Op::Variable | Op::Phi | Op::Line | Op::NoLine => at = index + 1,
            _ => break,
        }
    }
    at
}

fn acquire_frag_coord(edit: &mut EditModule, entries: &[Word]) -> Result<(Word, Word)> {
    let types = TypeIndex::collect(&edit.module);
    let decorations = DecorationIndex::collect(&edit.module);
    let existing = types
        .variables
        .iter()
        .find_map(|(variable, (pointer_type, storage))| {
            (*storage == StorageClass::Input
                && decorations.built_in(*variable) == Some(BuiltIn::FragCoord))
            .then(|| {
                types
                    .pointee(*pointer_type)
                    .map(|pointee| (*variable, pointee))
            })
            .flatten()
        });
    if let Some(found) = existing {
        return Ok(found);
    }
    let float = edit.type_float(32);
    let coordinate = edit.type_vector(float, 4);
    let pointer = edit.type_pointer(StorageClass::Input, coordinate);
    let variable = edit.add_global_variable(pointer, StorageClass::Input);
    edit.add_decoration(
        variable,
        Decoration::BuiltIn,
        vec![Operand::BuiltIn(BuiltIn::FragCoord)],
    );
    for entry in entries {
        edit.append_entry_point_interface(*entry, variable);
    }
    Ok((variable, coordinate))
}

fn fragment_entries(edit: &EditModule) -> Vec<Word> {
    edit.module
        .entry_points
        .iter()
        .filter_map(|instruction| match instruction.operands.as_slice() {
            [
                Operand::ExecutionModel(ExecutionModel::Fragment),
                Operand::IdRef(function),
                ..,
            ] => Some(*function),
            _ => None,
        })
        .collect()
}

fn splices_increments(
    edit: &mut EditModule,
    entries: &[Word],
    increments: &mut [Vec<Instruction>],
) -> Result<()> {
    let mut increment_index = 0usize;
    for function in &mut edit.module.functions {
        if !function.def_id().is_some_and(|id| entries.contains(&id)) {
            continue;
        }
        let Some(block) = function.blocks.first_mut() else {
            return Err(Error::TraceEntry {
                function: function.def_id().unwrap_or(0),
            });
        };
        let at = insertion_point(&block.instructions);
        let instructions = std::mem::take(&mut increments[increment_index]);
        block.instructions.splice(at..at, instructions);
        increment_index += 1;
    }
    Ok(())
}

pub fn empty_fragment() -> Vec<Word> {
    const OP_CAPABILITY: u32 = 17;
    const OP_MEMORY_MODEL: u32 = 14;
    const OP_ENTRY_POINT: u32 = 15;
    const OP_EXECUTION_MODE: u32 = 16;
    const OP_TYPE_VOID: u32 = 19;
    const OP_TYPE_FUNCTION: u32 = 33;
    const OP_FUNCTION: u32 = 54;
    const OP_FUNCTION_END: u32 = 56;
    const OP_LABEL: u32 = 248;
    const OP_RETURN: u32 = 253;
    const fn inst(word_count: u32, opcode: u32) -> u32 {
        (word_count << 16) | opcode
    }
    vec![
        0x0723_0203,
        0x0001_0000,
        0,
        5,
        0,
        inst(2, OP_CAPABILITY),
        1,
        inst(3, OP_MEMORY_MODEL),
        0,
        1,
        inst(5, OP_ENTRY_POINT),
        4,
        3,
        u32::from_le_bytes(*b"main"),
        0,
        inst(3, OP_EXECUTION_MODE),
        3,
        7,
        inst(2, OP_TYPE_VOID),
        1,
        inst(3, OP_TYPE_FUNCTION),
        2,
        1,
        inst(5, OP_FUNCTION),
        1,
        3,
        0,
        2,
        inst(2, OP_LABEL),
        4,
        inst(1, OP_RETURN),
        inst(1, OP_FUNCTION_END),
    ]
}

pub fn instrument(
    words: &[Word],
    width: u32,
    height: u32,
    spec_id: Option<u32>,
) -> Result<Instrumented> {
    if width == 0 || height == 0 {
        return Err(Error::OverdrawBuffer {
            bytes: 0,
            needed: 4,
        });
    }
    let mut edit = EditModule::parse(words)?;
    let spec_id = resolve_instrument_spec_id(&edit, spec_id)?;
    prepare_physical_module(&mut edit);
    let base = emit_address_spec_constant(&mut edit, spec_id);
    let entries = fragment_entries(&edit);
    if entries.is_empty() {
        return Err(Error::NoStageEntry { stage: "fragment" });
    }
    let (frag_coord, _) = acquire_frag_coord(&mut edit, &entries)?;
    let mut increments = Vec::with_capacity(entries.len());
    {
        let mut emitter = Emitter::new(&mut edit, base, width, height);
        for _ in &entries {
            let mut out = Vec::new();
            emitter.increment(&mut out, frag_coord)?;
            increments.push(out);
        }
    }
    splices_increments(&mut edit, &entries, &mut increments)?;
    Ok(Instrumented {
        spirv: edit.assemble(),
        spec_id,
    })
}

pub fn instrument_log(
    words: &[Word],
    width: u32,
    height: u32,
    capacity: u32,
    spec_id: Option<u32>,
) -> Result<InstrumentedLog> {
    if width == 0 || height == 0 || capacity == 0 {
        return Err(Error::OverdrawBuffer {
            bytes: 0,
            needed: crate::overdraw::LOG_HEADER_BYTES as usize
                + crate::overdraw::LOG_RECORD_BYTES as usize,
        });
    }
    let mut edit = EditModule::parse(words)?;
    let spec_id = resolve_instrument_spec_id(&edit, spec_id)?;
    let tag_spec_id = resolve_instrument_spec_id_after(&edit, spec_id);
    prepare_physical_module(&mut edit);
    let base = emit_address_spec_constant(&mut edit, spec_id);
    let tag = emit_u32_spec_constant(&mut edit, tag_spec_id, 0);
    let entries = fragment_entries(&edit);
    if entries.is_empty() {
        return Err(Error::NoStageEntry { stage: "fragment" });
    }
    let (frag_coord, _) = acquire_frag_coord(&mut edit, &entries)?;
    let mut records = Vec::with_capacity(entries.len());
    {
        let mut emitter = LogEmitter::new(&mut edit, base, tag, width, height, capacity);
        for _ in &entries {
            let mut out = Vec::new();
            emitter.record(&mut out, frag_coord)?;
            records.push(out);
        }
    }
    splices_increments(&mut edit, &entries, &mut records)?;
    Ok(InstrumentedLog {
        spirv: edit.assemble(),
        spec_id,
        tag_spec_id,
    })
}
