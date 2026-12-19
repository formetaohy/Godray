use std::collections::BTreeMap;

use crate::error::{Error, Result};

use super::ir::*;

fn unsupported(message: impl Into<String>) -> Error {
    Error::MetallibUnsupported(message.into())
}

struct BitWriter {
    bytes: Vec<u8>,
    bit: usize,
    blocks: Vec<(u32, usize)>,
    abbrevs: Vec<u32>,
}

enum AbbrevOp {
    Literal(u64),
    Fixed(u32),
    Vbr(u32),
    Blob,
}

impl BitWriter {
    fn new() -> Self {
        BitWriter {
            bytes: b"BC\xc0\xde".to_vec(),
            bit: 32,
            blocks: Vec::new(),
            abbrevs: Vec::new(),
        }
    }

    fn ensure(&mut self, bit: usize) {
        let bytes = bit.div_ceil(8);
        if bytes > self.bytes.len() {
            self.bytes.resize(bytes, 0);
        }
    }

    fn write_bits(&mut self, value: u64, width: u32) {
        if width == 0 {
            return;
        }
        self.ensure(self.bit + width as usize);
        for index in 0..width as usize {
            if (value >> index) & 1 == 1 {
                self.bytes[(self.bit + index) / 8] |= 1 << ((self.bit + index) % 8);
            }
        }
        self.bit += width as usize;
    }

    fn write_vbr(&mut self, mut value: u64, width: u32) {
        let payload = width - 1;
        loop {
            let chunk = value & ((1u64 << payload) - 1);
            value >>= payload;
            let continuation = u64::from(value != 0) << payload;
            self.write_bits(chunk | continuation, width);
            if value == 0 {
                break;
            }
        }
    }

    fn align32(&mut self) {
        if !self.bit.is_multiple_of(32) {
            let next = self.bit.div_ceil(32) * 32;
            self.ensure(next);
            self.bit = next;
        }
    }

    fn width(&self) -> u32 {
        self.blocks.last().map(|(width, _)| *width).unwrap_or(2)
    }

    fn begin_block(&mut self, id: u32, width: u32) {
        self.write_bits(1, self.width());
        self.write_vbr(u64::from(id), 8);
        self.write_vbr(u64::from(width), 4);
        self.align32();
        let len_pos = self.bit / 8;
        self.write_bits(0, 32);
        self.blocks.push((width, len_pos));
        self.abbrevs.push(0);
    }

    fn end_block(&mut self) {
        let width = self.width();
        self.write_bits(0, width);
        self.align32();
        let (_, len_pos) = self.blocks.pop().expect("balanced block");
        self.abbrevs.pop();
        let words = u32::try_from((self.bit / 8 - len_pos - 4) / 4).expect("block size fits");
        let base = len_pos;
        for index in 0..4 {
            self.bytes[base + index] = (words >> (index * 8)) as u8;
        }
    }

    fn patch(&mut self, pos: usize, value: u64, width: u32) {
        self.ensure(pos + width as usize);
        for index in 0..width as usize {
            let bit = pos + index;
            if (value >> index) & 1 == 1 {
                self.bytes[bit / 8] |= 1 << (bit % 8);
            } else {
                self.bytes[bit / 8] &= !(1 << (bit % 8));
            }
        }
    }

    fn record(&mut self, code: u32, fields: &[u64]) {
        let width = self.width();
        self.write_bits(3, width);
        self.write_vbr(u64::from(code), 6);
        self.write_vbr(fields.len() as u64, 6);
        for field in fields {
            self.write_vbr(*field, 6);
        }
    }

    fn define_abbrev(&mut self, operands: &[AbbrevOp]) -> u32 {
        let width = self.width();
        self.write_bits(2, width);
        self.write_vbr(operands.len() as u64, 5);
        for operand in operands {
            match operand {
                AbbrevOp::Literal(value) => {
                    self.write_bits(1, 1);
                    self.write_vbr(*value, 8);
                }
                AbbrevOp::Fixed(bits) => {
                    self.write_bits(0, 1);
                    self.write_bits(1, 3);
                    self.write_vbr(u64::from(*bits), 5);
                }
                AbbrevOp::Vbr(bits) => {
                    self.write_bits(0, 1);
                    self.write_bits(2, 3);
                    self.write_vbr(u64::from(*bits), 5);
                }
                AbbrevOp::Blob => {
                    self.write_bits(0, 1);
                    self.write_bits(5, 3);
                }
            }
        }
        let count = self.abbrevs.last_mut().expect("block scope");
        *count += 1;
        4 + *count - 1
    }

    fn emit_abbrev_blob(&mut self, abbrev: u32, values: &[u64], blob: &[u8]) {
        let width = self.width();
        self.write_bits(u64::from(abbrev), width);
        for value in values {
            self.write_vbr(*value, 6);
        }
        self.write_vbr(blob.len() as u64, 6);
        self.align32();
        let byte = self.bit / 8;
        self.ensure(self.bit + blob.len() * 8);
        self.bytes[byte..byte + blob.len()].copy_from_slice(blob);
        self.bit += blob.len() * 8;
        self.align32();
    }

    fn emit_abbrev_fixed32(&mut self, abbrev: u32, value: u32) -> usize {
        let width = self.width();
        self.write_bits(u64::from(abbrev), width);
        let pos = self.bit;
        self.write_bits(u64::from(value), 32);
        pos
    }

    fn finish(mut self) -> Vec<u8> {
        self.align32();
        self.bytes.truncate(self.bit / 8);
        self.bytes
    }
}

fn string_bytes(value: &str) -> Vec<u64> {
    value.bytes().map(u64::from).collect()
}

struct Encode<'a> {
    module: &'a Module,
    writer: BitWriter,
    strtab: Vec<u8>,
    names: BTreeMap<String, (u64, u64)>,
}

impl<'a> Encode<'a> {
    fn new(module: &'a Module) -> Self {
        Encode {
            module,
            writer: BitWriter::new(),
            strtab: Vec::new(),
            names: BTreeMap::new(),
        }
    }

    fn name(&mut self, value: &str) -> (u64, u64) {
        if let Some(pair) = self.names.get(value) {
            return *pair;
        }
        let offset = self.strtab.len() as u64;
        self.strtab.extend_from_slice(value.as_bytes());
        let size = value.len() as u64;
        self.names.insert(value.to_owned(), (offset, size));
        (offset, size)
    }

    fn write_types(&mut self) -> Result<()> {
        self.writer.begin_block(17, 4);
        self.writer.record(1, &[self.module.types.len() as u64]);
        for ty in &self.module.types {
            match ty {
                Type::Void => self.writer.record(2, &[]),
                Type::Float => self.writer.record(3, &[]),
                Type::Double => self.writer.record(4, &[]),
                Type::Label => self.writer.record(5, &[]),
                Type::Integer(width) => self.writer.record(7, &[u64::from(*width)]),
                Type::TypedPointer {
                    pointee,
                    address_space,
                } => self
                    .writer
                    .record(8, &[u64::from(*pointee), u64::from(*address_space)]),
                Type::Half => self.writer.record(10, &[]),
                Type::Array { count, element } => {
                    self.writer.record(11, &[*count, u64::from(*element)])
                }
                Type::Vector {
                    count,
                    element,
                    scalable,
                } => {
                    let mut fields = vec![*count, u64::from(*element)];
                    if *scalable {
                        fields.push(1);
                    }
                    self.writer.record(12, &fields);
                }
                Type::X86Fp80 => self.writer.record(13, &[]),
                Type::Fp128 => self.writer.record(14, &[]),
                Type::PpcFp128 => self.writer.record(15, &[]),
                Type::Metadata => self.writer.record(16, &[]),
                Type::Token => self.writer.record(22, &[]),
                Type::BFloat => self.writer.record(23, &[]),
                Type::Pointer { address_space } => {
                    self.writer.record(25, &[u64::from(*address_space)]);
                }
                Type::Struct {
                    name,
                    packed,
                    elements,
                    opaque,
                } => {
                    if !name.is_empty() {
                        self.writer.record(19, &string_bytes(name));
                    }
                    if *opaque {
                        self.writer.record(6, &[]);
                    } else if name.is_empty() {
                        let mut fields = vec![u64::from(*packed)];
                        fields.extend(elements.iter().map(|element| u64::from(*element)));
                        self.writer.record(18, &fields);
                    } else {
                        let mut fields = vec![u64::from(*packed)];
                        fields.extend(elements.iter().map(|element| u64::from(*element)));
                        self.writer.record(20, &fields);
                    }
                }
                Type::Function {
                    vararg,
                    result,
                    params,
                } => {
                    let mut fields = vec![u64::from(*vararg), u64::from(*result)];
                    fields.extend(params.iter().map(|param| u64::from(*param)));
                    self.writer.record(21, &fields);
                }
                Type::Target {
                    name,
                    type_params,
                    int_params,
                } => {
                    self.writer.record(19, &string_bytes(name));
                    let mut fields = vec![type_params.len() as u64];
                    fields.extend(type_params.iter().map(|param| u64::from(*param)));
                    fields.extend(int_params.iter().map(|param| u64::from(*param)));
                    self.writer.record(26, &fields);
                }
                Type::Other(code) => {
                    return Err(unsupported(format!(
                        "AIR type record {code} cannot be encoded"
                    )));
                }
            }
        }
        self.writer.end_block();
        Ok(())
    }

    fn value_type(&self, body: Option<&FunctionBody>, id: u32) -> Result<u32> {
        let module_count = (self.module.globals.len() + self.module.constants.len()) as u32;
        if id < module_count {
            return self
                .module
                .value_types
                .get(id as usize)
                .copied()
                .ok_or_else(|| unsupported("module value type is missing"));
        }
        let body = body.ok_or_else(|| unsupported("function value used at module scope"))?;
        let index = id
            .checked_sub(module_count)
            .ok_or_else(|| unsupported("value id underflow"))?;
        body.local_types
            .get(index as usize)
            .copied()
            .ok_or_else(|| unsupported("function value type is missing"))
    }

    fn write_constant_fields(
        &self,
        entry: &ConstantEntry,
        body: Option<&FunctionBody>,
    ) -> Result<(u32, Vec<u64>)> {
        let fields = match &entry.constant {
            Constant::Undef => (3, Vec::new()),
            Constant::Poison => (26, Vec::new()),
            Constant::Null => (2, Vec::new()),
            Constant::Integer { value, .. } => (4, vec![signed_encode(*value)]),
            Constant::WideInteger { limbs, .. } => (
                5,
                limbs
                    .iter()
                    .map(|limb| signed_encode(*limb as i64))
                    .collect(),
            ),
            Constant::Float { bits, .. } => (6, vec![*bits]),
            Constant::Aggregate { elements } => (7, elements.clone()),
            Constant::Data { elements, .. } => (22, elements.clone()),
            Constant::ZeroString { bytes, nul } => (
                if *nul { 9 } else { 8 },
                bytes.iter().map(|byte| u64::from(*byte)).collect(),
            ),
            Constant::Binop {
                opcode,
                operands,
                flags,
            } => {
                let mut fields = vec![*opcode, operands[0], operands[1]];
                if *flags != 0 {
                    fields.push(*flags);
                }
                (10, fields)
            }
            Constant::Unop { opcode, operand } => (25, vec![*opcode, *operand]),
            Constant::Cast { opcode, operand } => {
                let source_ty = self.value_type(body, id32(*operand)?)?;
                (11, vec![*opcode, u64::from(source_ty), *operand])
            }
            Constant::Gep {
                flags,
                pointee_type,
                operands,
            } => {
                let code = if *flags & 1 != 0 { 20 } else { 12 };
                let mut fields = vec![u64::from(*pointee_type)];
                for operand in operands {
                    let ty = self.value_type(body, id32(*operand)?)?;
                    fields.push(u64::from(ty));
                    fields.push(*operand);
                }
                (code, fields)
            }
            Constant::Cmp {
                predicate,
                operands,
            } => {
                let operand_ty = self.value_type(body, id32(operands[0])?)?;
                (
                    17,
                    vec![u64::from(operand_ty), operands[0], operands[1], *predicate],
                )
            }
            Constant::Select { operands } => (13, operands.to_vec()),
            Constant::ExtractElement { vector, index } => {
                let vector_ty = self.value_type(body, id32(*vector)?)?;
                let index_ty = self.value_type(body, id32(*index)?)?;
                (
                    14,
                    vec![u64::from(vector_ty), *vector, u64::from(index_ty), *index],
                )
            }
            Constant::InsertElement { operands } => (15, operands.to_vec()),
            Constant::ShuffleVector { operands } => (16, operands.to_vec()),
            Constant::BlockAddress { function, block } => (21, vec![0, *function, *block]),
            Constant::DsoLocalEquivalent { value } => (27, vec![0, *value]),
            Constant::NoCfi { value } => (29, vec![0, *value]),
            Constant::InlineAsm {
                flags,
                asm,
                constraints,
            } => {
                let mut fields = vec![*flags];
                fields.extend(asm.bytes().map(u64::from));
                fields.push(0);
                fields.extend(constraints.bytes().map(u64::from));
                (18, fields)
            }
            Constant::Other => {
                return Err(unsupported("AIR constant expression cannot be encoded"));
            }
        };
        Ok(fields)
    }

    fn write_constants(
        &mut self,
        entries: &[ConstantEntry],
        body: Option<&FunctionBody>,
    ) -> Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        self.writer.begin_block(11, 4);
        let mut last_ty = None;
        for entry in entries {
            if last_ty != Some(entry.ty) {
                last_ty = Some(entry.ty);
                self.writer.record(1, &[u64::from(entry.ty)]);
            }
            let (code, fields) = self.write_constant_fields(entry, body)?;
            self.writer.record(code, &fields);
        }
        self.writer.end_block();
        Ok(())
    }

    fn write_metadata(&mut self) -> Result<()> {
        let metadata = &self.module.metadata;
        let strings = metadata.strings.len();
        if strings == 0 && metadata.named.is_empty() && metadata.items.is_empty() {
            return Ok(());
        }
        let mut valid = vec![true; metadata.items.len()];
        for (index, item) in metadata.items.iter().enumerate() {
            if matches!(item, MetadataItem::Other { .. }) {
                valid[index] = false;
            }
        }
        loop {
            let mut changed = false;
            for (index, item) in metadata.items.iter().enumerate() {
                if !valid[index] {
                    continue;
                }
                if let MetadataItem::Node { operands, .. } = item {
                    let intact = operands.iter().all(|operand| match operand {
                        MdRef::Item(child) => valid.get(*child as usize).copied().unwrap_or(false),
                        MdRef::Null | MdRef::String(_) => true,
                    });
                    if !intact {
                        valid[index] = false;
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        let mut reachable = vec![false; metadata.items.len()];
        let mut stack: Vec<u32> = Vec::new();
        for (_, operands) in &metadata.named {
            for reference in operands {
                if let MdRef::Item(index) = reference
                    && valid.get(*index as usize).copied().unwrap_or(false)
                {
                    stack.push(*index);
                }
            }
        }
        while let Some(index) = stack.pop() {
            let slot = index as usize;
            if slot >= metadata.items.len() || reachable[slot] || !valid[slot] {
                continue;
            }
            reachable[slot] = true;
            if let MetadataItem::Node { operands, .. } = &metadata.items[slot] {
                for reference in operands {
                    if let MdRef::Item(child) = reference {
                        stack.push(*child);
                    }
                }
            }
        }
        let mut item_ids: Vec<Option<u32>> = vec![None; metadata.items.len()];
        let mut next_item = strings as u32;
        for (index, reachable) in reachable.iter().enumerate() {
            if *reachable {
                item_ids[index] = Some(next_item + 1);
                next_item += 1;
            }
        }
        let resolve = |reference: &MdRef| -> Option<u64> {
            match reference {
                MdRef::Null => Some(0),
                MdRef::String(index) => {
                    if (*index as usize) < strings {
                        Some(u64::from(*index) + 1)
                    } else {
                        None
                    }
                }
                MdRef::Item(index) => item_ids
                    .get(*index as usize)
                    .copied()
                    .flatten()
                    .map(u64::from),
            }
        };

        self.writer.begin_block(15, 4);
        if strings > 0 {
            let abbrev = self.writer.define_abbrev(&[
                AbbrevOp::Literal(35),
                AbbrevOp::Vbr(6),
                AbbrevOp::Vbr(6),
                AbbrevOp::Blob,
            ]);
            let mut lengths = Vec::new();
            let mut bit = 0usize;
            for text in &metadata.strings {
                let mut value = text.len() as u64;
                loop {
                    let chunk = value & 0x1f;
                    value >>= 5;
                    let emitted = chunk | (u64::from(value != 0) << 5);
                    while lengths.len() < (bit + 6).div_ceil(8) {
                        lengths.push(0u8);
                    }
                    for index in 0..6usize {
                        if (emitted >> index) & 1 == 1 {
                            lengths[(bit + index) / 8] |= 1 << ((bit + index) % 8);
                        }
                    }
                    bit += 6;
                    if value == 0 {
                        break;
                    }
                }
            }
            while lengths.len() % 4 != 0 {
                lengths.push(0);
            }
            let offsets = lengths.len();
            let mut blob = lengths;
            for text in &metadata.strings {
                blob.extend_from_slice(text.as_bytes());
            }
            self.writer
                .write_bits(u64::from(abbrev), self.writer.width());
            self.writer.write_vbr(strings as u64, 6);
            self.writer.write_vbr(offsets as u64, 6);
            self.writer.write_vbr(blob.len() as u64, 6);
            self.writer.align32();
            let byte = self.writer.bit / 8;
            self.writer.ensure(self.writer.bit + blob.len() * 8);
            self.writer.bytes[byte..byte + blob.len()].copy_from_slice(&blob);
            self.writer.bit += blob.len() * 8;
            self.writer.align32();
        }
        for (index, item) in metadata.items.iter().enumerate() {
            if item_ids[index].is_none() {
                continue;
            }
            match item {
                MetadataItem::Value { ty, value } => {
                    self.writer.record(2, &[u64::from(*ty), u64::from(*value)]);
                }
                MetadataItem::Node { distinct, operands } => {
                    let mut fields = Vec::with_capacity(operands.len());
                    for operand in operands {
                        fields.push(
                            resolve(operand)
                                .ok_or_else(|| unsupported("metadata reference is invalid"))?,
                        );
                    }
                    self.writer.record(if *distinct { 5 } else { 3 }, &fields);
                }
                MetadataItem::Other { .. } => unreachable!("skipped above"),
            }
        }
        for (name, operands) in &metadata.named {
            let mut fields = Vec::with_capacity(operands.len());
            let mut complete = true;
            for operand in operands {
                let Some(id) = resolve(operand) else {
                    complete = false;
                    break;
                };
                fields.push(
                    id.checked_sub(1)
                        .ok_or_else(|| unsupported("invalid named metadata reference"))?,
                );
            }
            if !complete {
                continue;
            }
            self.writer.record(4, &string_bytes(name));
            self.writer.record(10, &fields);
        }
        self.writer.end_block();
        Ok(())
    }

    fn write_global_record(&mut self, global: &GlobalValue) {
        let (offset, size) = self.name(&global.name);
        match global.kind {
            GlobalKind::Variable => {
                let flags = (u64::from(global.address_space) << 2) | 2 | u64::from(global.constant);
                let initid = global.initializer.map(|value| value + 1).unwrap_or(0);
                let comdat = global.comdat.map(|index| index as u64 + 1).unwrap_or(0);
                let fields = vec![
                    offset,
                    size,
                    u64::from(global.type_id),
                    flags,
                    initid,
                    global.linkage,
                    global.alignment,
                    global.section.map(|index| index as u64 + 1).unwrap_or(0),
                    global.visibility,
                    global.thread_local,
                    global.unnamed_addr,
                    0,
                    global.dll_storage,
                    comdat,
                    global.attributes,
                    global.dso_local,
                ];
                self.writer.record(7, &fields);
            }
            GlobalKind::Function => {
                let comdat = global.comdat.map(|index| index as u64 + 1).unwrap_or(0);
                let fields = vec![
                    offset,
                    size,
                    u64::from(global.type_id),
                    global.calling_convention,
                    u64::from(global.is_proto),
                    global.linkage,
                    global.attributes,
                    global.alignment,
                    global.section.map(|index| index as u64 + 1).unwrap_or(0),
                    global.visibility,
                    0,
                    global.unnamed_addr,
                    0,
                    global.dll_storage,
                    comdat,
                    0,
                    0,
                    global.dso_local,
                    u64::from(global.address_space),
                ];
                self.writer.record(8, &fields);
            }
            GlobalKind::Alias | GlobalKind::IFunc => {
                let code = if global.kind == GlobalKind::Alias {
                    14
                } else {
                    18
                };
                let fields = vec![
                    offset,
                    size,
                    u64::from(global.type_id),
                    u64::from(global.address_space),
                    global.aliasee,
                    global.linkage,
                    global.visibility,
                    global.dll_storage,
                    global.thread_local,
                    global.unnamed_addr,
                    global.dso_local,
                ];
                self.writer.record(code, &fields);
            }
        }
    }

    fn write_function_block(&mut self, body: &FunctionBody) -> Result<usize> {
        let start_bit = self.writer.bit;
        self.writer.begin_block(12, 4);
        self.writer.record(1, &[u64::from(body.block_count)]);
        self.write_constants(&body.local_constants, Some(body))?;
        let module_count = (self.module.globals.len() + self.module.constants.len()) as u32;
        let global = self
            .module
            .globals
            .get(body.slot as usize)
            .ok_or_else(|| unsupported("function body references a missing global"))?;
        let arg_count = match self.module.types.get(global.type_id as usize) {
            Some(Type::Function { params, .. }) => params.len() as u32,
            _ => 0,
        };
        let mut next = module_count + arg_count + body.local_constants.len() as u32;
        if let Some(first) = body.instruction_values.first().copied().flatten()
            && first != next
        {
            return Err(unsupported(format!(
                "function body value numbering is inconsistent: expected {next}, found {first}"
            )));
        }
        for (position, instruction) in body.instructions.iter().enumerate() {
            self.write_instruction(body, instruction, next)?;
            if body
                .instruction_values
                .get(position)
                .copied()
                .flatten()
                .is_some()
            {
                next += 1;
            }
        }
        self.writer.end_block();
        Ok(start_bit)
    }

    fn push_value_and_type(
        &self,
        fields: &mut Vec<u64>,
        body: &FunctionBody,
        next: u32,
        id: u32,
    ) -> Result<()> {
        fields.push((i64::from(next) - i64::from(id)) as u64);
        if id >= next {
            let ty = self.value_type(Some(body), id)?;
            fields.push(u64::from(ty));
        }
        Ok(())
    }

    fn push_value(&self, fields: &mut Vec<u64>, next: u32, id: u32) -> Result<()> {
        fields.push((i64::from(next) - i64::from(id)) as u64);
        Ok(())
    }

    fn push_signed(fields: &mut Vec<u64>, next: u32, id: u32) {
        let diff = i64::from(next) - i64::from(id);
        fields.push(signed_encode(diff));
    }

    fn write_instruction(
        &mut self,
        body: &FunctionBody,
        instruction: &Instruction,
        next: u32,
    ) -> Result<()> {
        let mut fields = Vec::new();
        let code: u32;
        match instruction {
            Instruction::Binop {
                kind,
                flags,
                result_type,
                operands,
            } => {
                code = 2;
                let floating = match self.module.types.get(*result_type as usize) {
                    Some(Type::Float | Type::Double | Type::Half | Type::BFloat) => true,
                    Some(Type::Vector { element, .. }) => matches!(
                        self.module.types.get(*element as usize),
                        Some(Type::Float | Type::Double | Type::Half | Type::BFloat)
                    ),
                    _ => false,
                };
                self.push_value_and_type(&mut fields, body, next, operands[0])?;
                self.push_value(&mut fields, next, operands[1])?;
                fields.push(encode_binop(kind, floating)?);
                if *flags != 0 {
                    fields.push(*flags);
                }
            }
            Instruction::Unop {
                opcode,
                flags,
                operand,
                ..
            } => {
                code = 56;
                self.push_value_and_type(&mut fields, body, next, *operand)?;
                fields.push(*opcode);
                if *flags != 0 {
                    fields.push(*flags);
                }
            }
            Instruction::Cast {
                opcode,
                flags,
                operand,
                result_ty,
                ..
            } => {
                code = 3;
                self.push_value_and_type(&mut fields, body, next, *operand)?;
                fields.push(u64::from(*result_ty));
                fields.push(*opcode);
                if *flags != 0 {
                    fields.push(*flags);
                }
            }
            Instruction::Gep {
                flags,
                pointee_ty,
                operands,
                ..
            } => {
                code = 43;
                fields.push(*flags);
                fields.push(u64::from(*pointee_ty));
                for operand in operands {
                    self.push_value_and_type(&mut fields, body, next, *operand)?;
                }
            }
            Instruction::ExtractValue {
                aggregate, indices, ..
            } => {
                code = 26;
                self.push_value_and_type(&mut fields, body, next, *aggregate)?;
                fields.extend(indices.iter().copied());
            }
            Instruction::InsertValue {
                aggregate,
                inserted,
                indices,
                ..
            } => {
                code = 27;
                self.push_value_and_type(&mut fields, body, next, *aggregate)?;
                self.push_value_and_type(&mut fields, body, next, *inserted)?;
                fields.extend(indices.iter().copied());
            }
            Instruction::Select {
                cond,
                true_value,
                false_value,
                flags,
                ..
            } => {
                code = 29;
                self.push_value_and_type(&mut fields, body, next, *true_value)?;
                self.push_value(&mut fields, next, *false_value)?;
                self.push_value_and_type(&mut fields, body, next, *cond)?;
                if *flags != 0 {
                    fields.push(*flags);
                }
            }
            Instruction::ExtractElement { vector, index, .. } => {
                code = 6;
                self.push_value_and_type(&mut fields, body, next, *vector)?;
                self.push_value_and_type(&mut fields, body, next, *index)?;
            }
            Instruction::InsertElement {
                vector,
                element,
                index,
                ..
            } => {
                code = 7;
                self.push_value_and_type(&mut fields, body, next, *vector)?;
                self.push_value_and_type(&mut fields, body, next, *element)?;
                self.push_value_and_type(&mut fields, body, next, *index)?;
            }
            Instruction::ShuffleVector {
                first,
                second,
                mask,
                ..
            } => {
                code = 8;
                self.push_value_and_type(&mut fields, body, next, *first)?;
                self.push_value(&mut fields, next, *second)?;
                self.push_value(&mut fields, next, *mask)?;
            }
            Instruction::Cmp {
                predicate,
                flags,
                operands,
                ..
            } => {
                code = 28;
                self.push_value_and_type(&mut fields, body, next, operands[0])?;
                self.push_value(&mut fields, next, operands[1])?;
                fields.push(*predicate);
                if *flags != 0 {
                    fields.push(*flags);
                }
            }
            Instruction::Ret { operand } => {
                code = 10;
                if let Some(operand) = operand {
                    self.push_value_and_type(&mut fields, body, next, *operand)?;
                }
            }
            Instruction::Br { targets, condition } => {
                code = 11;
                fields.push(u64::from(targets[0]));
                if let Some(condition) = condition {
                    fields.push(u64::from(targets[1]));
                    self.push_value(&mut fields, next, *condition)?;
                }
            }
            Instruction::Switch {
                condition,
                default,
                cases,
            } => {
                code = 12;
                let cond_ty = self.value_type(Some(body), *condition)?;
                fields.push(u64::from(cond_ty));
                self.push_value(&mut fields, next, *condition)?;
                fields.push(u64::from(*default));
                for (value, block) in cases {
                    fields.push(u64::from(*value));
                    fields.push(u64::from(*block));
                }
            }
            Instruction::IndirectBr { address, targets } => {
                code = 31;
                let ty = self.value_type(Some(body), *address)?;
                fields.push(u64::from(ty));
                self.push_value(&mut fields, next, *address)?;
                fields.extend(targets.iter().map(|target| u64::from(*target)));
            }
            Instruction::Invoke {
                calling_convention,
                normal,
                unwind,
                function_ty,
                callee,
                args,
                varargs,
            } => {
                code = 13;
                fields.push(0);
                fields.push(calling_convention | (1 << 13));
                fields.push(u64::from(*normal));
                fields.push(u64::from(*unwind));
                fields.push(u64::from(*function_ty));
                self.push_value_and_type(&mut fields, body, next, *callee)?;
                for arg in args {
                    self.push_value(&mut fields, next, *arg)?;
                }
                for arg in varargs {
                    self.push_value_and_type(&mut fields, body, next, *arg)?;
                }
            }
            Instruction::Resume { operand } => {
                code = 39;
                self.push_value_and_type(&mut fields, body, next, *operand)?;
            }
            Instruction::Unreachable => code = 15,
            Instruction::Phi {
                result_ty,
                flags,
                incoming,
            } => {
                code = 16;
                fields.push(u64::from(*result_ty));
                for (value, block) in incoming {
                    Self::push_signed(&mut fields, next, *value);
                    fields.push(u64::from(*block));
                }
                if *flags != 0 {
                    fields.push(*flags);
                }
            }
            Instruction::LandingPad {
                result_ty,
                cleanup,
                clauses,
            } => {
                code = 47;
                fields.push(u64::from(*result_ty));
                fields.push(u64::from(*cleanup));
                fields.push(clauses.len() as u64);
                for (clause_type, value) in clauses {
                    fields.push(*clause_type);
                    self.push_value(&mut fields, next, *value)?;
                }
            }
            Instruction::Alloca {
                ty,
                size_ty,
                size,
                alignment,
                in_alloca,
                swift_error,
                address_space,
                ..
            } => {
                code = 19;
                let packed = (alignment & 0x1f)
                    | (u64::from(*in_alloca) << 5)
                    | (1 << 6)
                    | (u64::from(*swift_error) << 7)
                    | (((alignment >> 5) & 0x7) << 8);
                fields.extend([u64::from(*ty), u64::from(*size_ty), *size, packed]);
                if *address_space != 0 {
                    fields.push(*address_space);
                }
            }
            Instruction::Load {
                result_ty,
                pointer,
                alignment,
                volatile,
                ordering,
                syncscope,
            } => {
                code = if *ordering != 0 { 41 } else { 20 };
                self.push_value_and_type(&mut fields, body, next, *pointer)?;
                fields.push(u64::from(*result_ty));
                fields.push(*alignment);
                fields.push(u64::from(*volatile));
                if *ordering != 0 {
                    fields.push(*ordering);
                    fields.push(*syncscope);
                }
            }
            Instruction::Store {
                value,
                pointer,
                alignment,
                volatile,
                ordering,
                syncscope,
            } => {
                code = if *ordering != 0 { 45 } else { 44 };
                self.push_value_and_type(&mut fields, body, next, *pointer)?;
                self.push_value_and_type(&mut fields, body, next, *value)?;
                fields.push(*alignment);
                fields.push(u64::from(*volatile));
                if *ordering != 0 {
                    fields.push(*ordering);
                    fields.push(*syncscope);
                }
            }
            Instruction::CmpXchg {
                pointer,
                comparison,
                value,
                volatile,
                success_ordering,
                syncscope,
                failure_ordering,
                weak,
                alignment,
                ..
            } => {
                code = 46;
                self.push_value_and_type(&mut fields, body, next, *pointer)?;
                self.push_value_and_type(&mut fields, body, next, *comparison)?;
                self.push_value(&mut fields, next, *value)?;
                fields.push(u64::from(*volatile));
                fields.push(*success_ordering);
                fields.push(*syncscope);
                fields.push(*failure_ordering);
                fields.push(u64::from(*weak));
                fields.push(*alignment);
            }
            Instruction::AtomicRmw {
                operation,
                pointer,
                value,
                volatile,
                ordering,
                syncscope,
                alignment,
                ..
            } => {
                code = 59;
                self.push_value_and_type(&mut fields, body, next, *pointer)?;
                self.push_value_and_type(&mut fields, body, next, *value)?;
                fields.push(*operation);
                fields.push(u64::from(*volatile));
                fields.push(*ordering);
                fields.push(*syncscope);
                fields.push(*alignment);
            }
            Instruction::Fence {
                ordering,
                syncscope,
            } => {
                code = 36;
                fields.push(*ordering);
                fields.push(*syncscope);
            }
            Instruction::Call {
                calling_convention,
                tail_kind,
                fast_math,
                function_ty,
                callee,
                args,
                varargs,
            } => {
                code = 34;
                let mut ccinfo = (calling_convention & 0x7ff) << 1;
                ccinfo |= match tail_kind {
                    1 => 1,
                    2 => 1 << 14,
                    3 => 1 << 16,
                    _ => 0,
                };
                ccinfo |= 1 << 15;
                if *fast_math != 0 {
                    ccinfo |= 1 << 17;
                }
                fields.push(0);
                fields.push(ccinfo);
                if *fast_math != 0 {
                    fields.push(*fast_math);
                }
                fields.push(u64::from(*function_ty));
                self.push_value_and_type(&mut fields, body, next, *callee)?;
                for arg in args {
                    self.push_value(&mut fields, next, *arg)?;
                }
                for arg in varargs {
                    self.push_value_and_type(&mut fields, body, next, *arg)?;
                }
            }
            Instruction::CallBr {
                calling_convention,
                default_dest,
                indirect,
                function_ty,
                callee,
                args,
            } => {
                code = 57;
                fields.push(0);
                fields.push((calling_convention & 0x7ff) << 1 | (1 << 15));
                fields.push(u64::from(*default_dest));
                fields.push(indirect.len() as u64);
                fields.extend(indirect.iter().map(|target| u64::from(*target)));
                fields.push(u64::from(*function_ty));
                self.push_value_and_type(&mut fields, body, next, *callee)?;
                for arg in args {
                    self.push_value(&mut fields, next, *arg)?;
                }
            }
            Instruction::VaArg { list, result_ty } => {
                code = 23;
                let ty = self.value_type(Some(body), *list)?;
                fields.push(u64::from(ty));
                self.push_value(&mut fields, next, *list)?;
                fields.push(u64::from(*result_ty));
            }
            Instruction::Freeze { operand, .. } => {
                code = 58;
                self.push_value_and_type(&mut fields, body, next, *operand)?;
            }
            Instruction::CatchPad {
                catch,
                parent,
                args,
            } => {
                code = if *catch { 50 } else { 51 };
                self.push_value(&mut fields, next, *parent)?;
                fields.push(args.len() as u64);
                for arg in args {
                    self.push_value_and_type(&mut fields, body, next, *arg)?;
                }
            }
            Instruction::CleanupRet { pad, unwind } => {
                code = 48;
                self.push_value(&mut fields, next, *pad)?;
                if let Some(unwind) = unwind {
                    fields.push(u64::from(*unwind));
                }
            }
            Instruction::CatchRet { pad, target } => {
                code = 49;
                self.push_value(&mut fields, next, *pad)?;
                fields.push(u64::from(*target));
            }
            Instruction::CatchSwitch {
                parent,
                handlers,
                unwind,
            } => {
                code = 52;
                self.push_value(&mut fields, next, *parent)?;
                fields.push(handlers.len() as u64);
                fields.extend(handlers.iter().map(|handler| u64::from(*handler)));
                if let Some(unwind) = unwind {
                    fields.push(u64::from(*unwind));
                }
            }
            Instruction::BitInsert { operands, .. } => {
                code = 67;
                self.push_value_and_type(&mut fields, body, next, operands[0])?;
                self.push_value(&mut fields, next, operands[1])?;
                self.push_value(&mut fields, next, operands[2])?;
            }
            Instruction::BitExtract {
                operands,
                result_ty,
            } => {
                code = 68;
                fields.push(u64::from(*result_ty));
                self.push_value(&mut fields, next, operands[0])?;
                self.push_value(&mut fields, next, operands[1])?;
            }
            Instruction::Unknown { code: unknown } => {
                return Err(unsupported(format!(
                    "AIR instruction record {unknown} cannot be encoded"
                )));
            }
        }
        self.writer.record(code, &fields);
        Ok(())
    }
}

fn id32(value: u64) -> Result<u32> {
    u32::try_from(value).map_err(|_| unsupported("AIR value id exceeds u32"))
}

fn signed_encode(value: i64) -> u64 {
    if value < 0 {
        ((-value) as u64) << 1 | 1
    } else {
        (value as u64) << 1
    }
}

fn encode_binop(kind: &BinopKind, floating: bool) -> Result<u64> {
    if floating {
        return Ok(match kind {
            BinopKind::FAdd => 0,
            BinopKind::FSub => 1,
            BinopKind::FMul => 2,
            BinopKind::FDiv => 4,
            BinopKind::FRem => 6,
            BinopKind::Unknown(other) => *other,
            _ => return Err(unsupported("AIR binop kind does not match operand type")),
        });
    }
    Ok(match kind {
        BinopKind::Add => 0,
        BinopKind::Sub => 1,
        BinopKind::Mul => 2,
        BinopKind::Udiv => 3,
        BinopKind::Sdiv => 4,
        BinopKind::Urem => 5,
        BinopKind::Srem => 6,
        BinopKind::Shl => 7,
        BinopKind::Lshr => 8,
        BinopKind::Ashr => 9,
        BinopKind::And => 10,
        BinopKind::Or => 11,
        BinopKind::Xor => 12,
        BinopKind::Unknown(other) => *other,
        _ => return Err(unsupported("AIR binop kind does not match operand type")),
    })
}

pub fn encode(module: &Module) -> Result<Vec<u8>> {
    let mut encoder = Encode::new(module);
    encoder.writer.begin_block(13, 3);
    encoder.writer.record(1, &[76, 76, 86, 77]);
    encoder.writer.record(2, &[0]);
    encoder.writer.end_block();

    encoder.writer.begin_block(8, 3);
    encoder.writer.record(1, &[2]);
    encoder.write_types()?;
    if !module.attribute_groups.is_empty() {
        encoder.writer.begin_block(10, 3);
        for fields in &module.attribute_groups {
            encoder.writer.record(3, fields);
        }
        encoder.writer.end_block();
    }
    if !module.attribute_lists.is_empty() {
        encoder.writer.begin_block(9, 3);
        for fields in &module.attribute_lists {
            encoder.writer.record(2, fields);
        }
        encoder.writer.end_block();
    }
    for comdat in &module.comdats {
        let (offset, size) = encoder.name(&comdat.name);
        encoder.writer.record(12, &[offset, size, comdat.kind]);
    }
    if !module.triple.is_empty() {
        encoder.writer.record(2, &string_bytes(&module.triple));
    }
    if !module.datalayout.is_empty() {
        encoder.writer.record(3, &string_bytes(&module.datalayout));
    }
    if !module.module_asm.is_empty() {
        encoder.writer.record(4, &string_bytes(&module.module_asm));
    }
    for section in &module.sections {
        encoder.writer.record(5, &string_bytes(section));
    }
    if !module.source_filename.is_empty() {
        encoder
            .writer
            .record(16, &string_bytes(&module.source_filename));
    }
    for global in &module.globals {
        encoder.write_global_record(global);
    }
    let vst_offset_abbrev = encoder
        .writer
        .define_abbrev(&[AbbrevOp::Literal(13), AbbrevOp::Fixed(32)]);
    let vst_placeholder = encoder.writer.emit_abbrev_fixed32(vst_offset_abbrev, 0);
    encoder.write_constants(&module.constants, None)?;
    encoder.write_metadata()?;

    let mut function_offsets: Vec<(u32, u64)> = Vec::new();
    for body in &module.functions {
        let start_bit = encoder.write_function_block(body)?;
        let word = ((start_bit as u64 - 32) / 32) + 1;
        function_offsets.push((body.slot, word));
    }

    let vst_block_bit = encoder.writer.bit;
    encoder.writer.begin_block(14, 4);
    for (slot, word) in &function_offsets {
        encoder.writer.record(3, &[u64::from(*slot), *word]);
    }
    encoder.writer.end_block();
    let vst_word = ((vst_block_bit as u64 - 32) / 32) + 1;
    encoder.writer.patch(vst_placeholder, vst_word, 32);
    encoder.writer.end_block();

    if !encoder.strtab.is_empty() {
        encoder.writer.begin_block(23, 3);
        let abbrev = encoder
            .writer
            .define_abbrev(&[AbbrevOp::Literal(1), AbbrevOp::Blob]);
        let blob = encoder.strtab.clone();
        encoder.writer.emit_abbrev_blob(abbrev, &[], &blob);
        encoder.writer.end_block();
    }
    Ok(encoder.writer.finish())
}
