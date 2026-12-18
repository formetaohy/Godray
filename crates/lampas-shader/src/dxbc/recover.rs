use std::collections::{BTreeMap, BTreeSet};

use crate::binding::BindingKind;
use crate::error::{Error, Result};
use crate::interface::{ScalarKind, ScalarType};
use crate::layout::{LayoutMember, LayoutOrigin, LayoutType};
use crate::reflect::ShaderStage;

use super::mnemonics::mnemonic;
use super::operand::{Operand, parse_instruction};
use super::reflect::{ConstantBuffer, Reflection, ResourceBinding};
use super::trace::has_dest;

const OPCODE_DCL_RESOURCE: u32 = 88;
const OPCODE_DCL_CONSTANT_BUFFER: u32 = 89;
const OPCODE_DCL_SAMPLER: u32 = 90;
const OPCODE_DCL_UAV_TYPED: u32 = 156;
const OPCODE_DCL_UAV_RAW: u32 = 157;
const OPCODE_DCL_UAV_STRUCTURED: u32 = 158;
const OPCODE_DCL_RESOURCE_RAW: u32 = 161;
const OPCODE_DCL_RESOURCE_STRUCTURED: u32 = 162;
const OPCODE_CUSTOM_DATA: u32 = 53;
const OPCODE_DCL_TESSELLATOR_DOMAIN: u32 = 149;
const OPCODE_DCL_TESSELLATOR_OUTPUT_PRIMITIVE: u32 = 151;
const OPCODE_DCL_MAX_OUTPUT_VERTEX_COUNT: u32 = 94;
const OPCODE_DCL_GS_INPUT_PRIMITIVE: u32 = 93;

const OPERAND_TEMP: u32 = 0;
const OPERAND_CONSTANT_BUFFER: u32 = 8;
const OPERAND_SAMPLER: u32 = 6;
const OPERAND_RESOURCE: u32 = 7;
const OPERAND_UAV: u32 = 30;

const HINT_FLOAT: u8 = 1;
const HINT_SIGNED: u8 = 2;
const HINT_UNSIGNED: u8 = 4;
const HINT_INTEGER: u8 = 8;

fn shader_chunk(code: &[u8]) -> Option<&[u8]> {
    if code.len() < 32 || &code[..4] != b"DXBC" {
        return None;
    }
    let read = |offset: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            code.get(offset..offset.checked_add(4)?)?.try_into().ok()?,
        ))
    };
    let count = read(28)? as usize;
    for index in 0..count {
        let offset = read(32usize.checked_add(index.checked_mul(4)?)?)? as usize;
        let fourcc = code.get(offset..offset.checked_add(4)?)?;
        if fourcc != b"SHEX" && fourcc != b"SHDR" {
            continue;
        }
        let size = read(offset.checked_add(4)?)? as usize;
        let start = offset.checked_add(8)?;
        return code.get(start..start.checked_add(size)?);
    }
    None
}

fn stage(program_type: u32) -> Option<ShaderStage> {
    Some(match program_type {
        0 => ShaderStage::Fragment,
        1 => ShaderStage::Vertex,
        2 => ShaderStage::Geometry,
        3 => ShaderStage::TessellationControl,
        4 => ShaderStage::TessellationEvaluation,
        5 => ShaderStage::Compute,
        _ => return None,
    })
}

fn register_type(operand: u32) -> u32 {
    (operand >> 12) & 0xff
}

fn operand_dimension(operand: u32) -> u32 {
    (operand >> 20) & 3
}

fn sampled_kind(dimension: u32) -> BindingKind {
    BindingKind::SampledImage {
        depth: false,
        arrayed: matches!(dimension, 7..=10),
        multisampled: matches!(dimension, 4 | 9),
        combined: false,
    }
}

fn is_declaration(opcode: u32) -> bool {
    matches!(opcode, 88..=106 | 143..=162 | 206)
}

fn component_letter(component: u32) -> char {
    ['x', 'y', 'z', 'w']
        .get(component as usize)
        .copied()
        .unwrap_or('?')
}

fn component_name(start: u32, count: u32) -> String {
    (start..start + count)
        .map(component_letter)
        .collect::<String>()
}

fn mask_bits(mask: u8) -> impl Iterator<Item = u32> {
    (0..4u32).filter(move |component| mask & (1 << component) != 0)
}

fn float_scalar() -> ScalarType {
    ScalarType {
        kind: ScalarKind::Float,
        width: 32,
    }
}

fn resolve_hint(bits: u8) -> ScalarType {
    if bits & HINT_SIGNED != 0 {
        ScalarType {
            kind: ScalarKind::SignedInt,
            width: 32,
        }
    } else if bits & HINT_UNSIGNED != 0 {
        ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 32,
        }
    } else if bits & HINT_INTEGER != 0 {
        ScalarType {
            kind: ScalarKind::SignedInt,
            width: 32,
        }
    } else {
        float_scalar()
    }
}

fn source_hint(opcode: u32) -> Option<u8> {
    Some(match mnemonic(opcode as u16) {
        "add" | "div" | "dp2" | "dp3" | "dp4" | "eq" | "exp" | "frc" | "ftoi" | "ftou" | "ge"
        | "log" | "lt" | "mad" | "max" | "min" | "mul" | "ne" | "rcp" | "round_ne" | "round_ni"
        | "round_pi" | "round_z" | "rsq" | "sqrt" | "sincos" | "deriv_rtx" | "deriv_rty"
        | "deriv_rtx_coarse" | "deriv_rtx_fine" | "deriv_rty_coarse" | "deriv_rty_fine" => {
            HINT_FLOAT
        }
        "itof" | "itod" | "ilt" | "ige" | "ishr" | "imax" | "imin" | "ineg" | "ibfe"
        | "firstbit_shi" => HINT_SIGNED,
        "utof" | "utod" | "dtou" | "ult" | "uge" | "ushr" | "umax" | "umin" | "umul" | "umad"
        | "countbits" | "ubfe" | "bfi" | "bfrev" | "swapc" | "and" | "or" | "xor" | "not"
        | "uaddc" | "usubb" => HINT_UNSIGNED,
        "iadd" | "imul" | "imad" | "ieq" | "ine" | "ishl" | "firstbit_hi" | "firstbit_lo" => {
            HINT_INTEGER
        }
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct ConstantRef {
    space: u32,
    register: u32,
    slot: u32,
    component: u32,
}

struct DeclarationOperand {
    register_type: u32,
    indices: Vec<u32>,
    next: usize,
}

fn declaration_operand(operands: &[u32]) -> Option<DeclarationOperand> {
    let header = *operands.first()?;
    let mut cursor = 1usize;
    if header & 0x8000_0000 != 0 {
        loop {
            let extended = *operands.get(cursor)?;
            cursor += 1;
            if extended & 0x8000_0000 == 0 {
                break;
            }
        }
    }
    let register_type = (header >> 12) & 0xff;
    let dimension = (header >> 20) & 3;
    let mut indices = Vec::with_capacity(dimension as usize);
    for axis in 0..dimension {
        let representation = (header >> (22 + 3 * axis)) & 7;
        let words = match representation {
            0 | 3 => 1usize,
            1 | 4 => 2usize,
            _ => return None,
        };
        indices.push(*operands.get(cursor)?);
        cursor = cursor.checked_add(words)?;
    }
    Some(DeclarationOperand {
        register_type,
        indices,
        next: cursor,
    })
}

fn declaration_field(operands: &[u32], index: usize) -> u32 {
    operands.get(index).copied().unwrap_or(0)
}

fn declaration_range_count(indices: &[u32]) -> u32 {
    let Some(&start) = indices.get(1) else {
        return 1;
    };
    let Some(&end) = indices.get(2) else {
        return 1;
    };
    if end == u32::MAX {
        0
    } else {
        end.saturating_sub(start).saturating_add(1).max(1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MatrixRole {
    RowMajor,
    ColumnMajor,
}

#[derive(Default)]
struct SlotUsage {
    mask: u8,
    reads: BTreeSet<u8>,
    hints: [u8; 4],
    row_major_evidence: bool,
    column_major_evidence: bool,
}

impl SlotUsage {
    fn record(&mut self, mask: u8, hint: Option<u8>, role: Option<MatrixRole>) {
        self.mask |= mask;
        self.reads.insert(mask);
        if let Some(hint) = hint {
            for component in mask_bits(mask) {
                self.hints[component as usize] |= hint;
            }
        }
        match role {
            Some(MatrixRole::RowMajor) => self.row_major_evidence = true,
            Some(MatrixRole::ColumnMajor) => self.column_major_evidence = true,
            None => {}
        }
    }
}

#[derive(Default)]
struct ConstantBufferUsage {
    count: u32,
    slots: BTreeMap<u32, SlotUsage>,
    dynamic: BTreeMap<u32, SlotUsage>,
    dynamic_max: BTreeMap<u32, u32>,
}

#[derive(Clone, Copy, Debug)]
struct IndexRange {
    offset: u32,
    span: u32,
}

impl IndexRange {
    fn point(value: u32) -> Self {
        Self {
            offset: value,
            span: 0,
        }
    }

    fn add(self, other: Self) -> Self {
        Self {
            offset: self.offset.saturating_add(other.offset),
            span: self.span.saturating_add(other.span),
        }
    }

    fn union(self, other: Self) -> Self {
        let start = self.offset.min(other.offset);
        let end = self
            .offset
            .saturating_add(self.span)
            .max(other.offset.saturating_add(other.span));
        Self {
            offset: start,
            span: end.saturating_sub(start),
        }
    }
}

#[derive(Clone, Default)]
struct TempValue {
    components: [BTreeSet<ConstantRef>; 4],
    ranges: [Option<IndexRange>; 4],
}

impl TempValue {
    fn merge(&mut self, other: &Self) {
        for component in 0..4 {
            self.components[component].extend(other.components[component].iter().copied());
            self.ranges[component] = match (self.ranges[component], other.ranges[component]) {
                (Some(left), Some(right)) => Some(left.union(right)),
                _ => None,
            };
        }
    }
}

fn merge_temps(target: &mut BTreeMap<u32, TempValue>, other: &BTreeMap<u32, TempValue>) {
    for (register, other_value) in other {
        target.entry(*register).or_default().merge(other_value);
    }
    for (register, target_value) in target.iter_mut() {
        if !other.contains_key(register) {
            target_value.ranges = Default::default();
        }
    }
}

#[derive(Clone)]
struct BranchState {
    before: BTreeMap<u32, TempValue>,
    then_end: Option<BTreeMap<u32, TempValue>>,
}

fn source_range(operand: &Operand, temps: &BTreeMap<u32, TempValue>) -> Option<IndexRange> {
    if let Some(immediate) = operand.immediate {
        return Some(IndexRange::point(immediate));
    }
    if operand.register_type != OPERAND_TEMP {
        return None;
    }
    let register = operand.index.first().copied().flatten()?;
    let mask = operand.component_mask();
    if mask.count_ones() != 1 {
        return None;
    }
    let component = mask.trailing_zeros() as usize;
    temps.get(&register)?.ranges[component]
}

fn vector_type(scalar: ScalarType, count: u32) -> LayoutType {
    if count == 1 {
        LayoutType::Scalar(scalar)
    } else {
        LayoutType::Vector { scalar, count }
    }
}

fn scalar_for_hints(hints: &[u8; 4], mask: u8) -> ScalarType {
    let mut bits = 0u8;
    for component in mask_bits(mask) {
        bits |= hints[component as usize];
    }
    resolve_hint(bits)
}

fn mask_scalar_consistent(hints: &[u8; 4], mask: u8) -> bool {
    let mut resolved = None;
    for component in mask_bits(mask) {
        let scalar = resolve_hint(hints[component as usize]);
        match resolved {
            None => resolved = Some(scalar),
            Some(previous) if previous != scalar => return false,
            Some(_) => {}
        }
    }
    true
}

fn append_static_members(
    members: &mut Vec<LayoutMember>,
    name: &str,
    slot: u32,
    mask: u8,
    hints: &[u8; 4],
) {
    let mut remaining = mask;
    let mut first = true;
    while remaining != 0 {
        let start = remaining.trailing_zeros();
        let scalar = resolve_hint(hints[start as usize]);
        let mut count = 0;
        while start + count < 4
            && remaining & (1 << (start + count)) != 0
            && resolve_hint(hints[(start + count) as usize]) == scalar
        {
            remaining &= !(1 << (start + count));
            count += 1;
        }
        let offset = slot
            .saturating_mul(16)
            .saturating_add(start.saturating_mul(4));
        let member_name = if first && start == 0 {
            format!("{name}[{slot}]")
        } else {
            format!("{name}[{slot}].{}", component_name(start, count))
        };
        first = false;
        members.push(LayoutMember {
            name: member_name,
            offset,
            ty: vector_type(scalar, count),
            origin: LayoutOrigin::Inferred,
        });
    }
}

fn element_layout(mask: u8, hints: &[u8; 4]) -> LayoutType {
    if mask_scalar_consistent(hints, mask) && mask.trailing_zeros() == 0 {
        let count = mask_bits(mask)
            .map(|component| component + 1)
            .max()
            .unwrap_or(0);
        return vector_type(scalar_for_hints(hints, mask), count);
    }
    let mut members = Vec::new();
    let mut remaining = mask;
    while remaining != 0 {
        let start = remaining.trailing_zeros();
        let scalar = resolve_hint(hints[start as usize]);
        let mut count = 0;
        while start + count < 4
            && remaining & (1 << (start + count)) != 0
            && resolve_hint(hints[(start + count) as usize]) == scalar
        {
            remaining &= !(1 << (start + count));
            count += 1;
        }
        members.push(LayoutMember {
            name: component_name(start, count),
            offset: start * 4,
            ty: vector_type(scalar, count),
            origin: LayoutOrigin::Inferred,
        });
    }
    let size = members
        .iter()
        .map(|member| member.offset.saturating_add(member.ty.size()))
        .max()
        .unwrap_or(0);
    LayoutType::Struct {
        name: "element".to_owned(),
        members,
        size,
    }
}

fn unused_gap(entry: &ConstantBufferUsage, covered: &BTreeMap<u32, u8>, from: u32) -> Option<u32> {
    let mut slot = from;
    while slot < entry.count && !entry.slots.contains_key(&slot) && !covered.contains_key(&slot) {
        slot += 1;
    }
    (slot < entry.count).then_some(slot - from)
}

fn matrix_role(
    op_name: &str,
    parsed: &[Operand],
    dest_index: Option<usize>,
    operand_index: usize,
) -> Option<MatrixRole> {
    let source_start = dest_index?.checked_add(1)?;
    if operand_index < source_start {
        return None;
    }
    let source_position = operand_index - source_start;
    let sources = parsed.get(source_start..).unwrap_or(&[]);
    match op_name {
        "dp2" | "dp3" | "dp4" => match source_position {
            0 => Some(MatrixRole::RowMajor),
            1 => Some(MatrixRole::ColumnMajor),
            _ => None,
        },
        "mad" => {
            let other_position = match source_position {
                0 => Some(1),
                1 => Some(0),
                _ => None,
            };
            let other = other_position.and_then(|position| sources.get(position))?;
            if other.component_mask().count_ones() != 1 {
                return None;
            }
            match source_position {
                0 => Some(MatrixRole::ColumnMajor),
                1 => Some(MatrixRole::RowMajor),
                _ => None,
            }
        }
        _ => None,
    }
}

fn constant_layout(name: &str, entry: &ConstantBufferUsage) -> LayoutType {
    let mut members = Vec::new();
    let mut covered: BTreeMap<u32, u8> = BTreeMap::new();
    let mut arrays = Vec::new();
    for (&base, usage) in &entry.dynamic {
        if base >= entry.count {
            continue;
        }
        let mask = usage.mask;
        if mask == 0 {
            continue;
        }
        let mut length = entry.count - base;
        if let Some(&max) = entry.dynamic_max.get(&base) {
            length = length.min(max.saturating_sub(base).saturating_add(1).max(1));
        }
        let element = element_layout(mask, &usage.hints);
        let array = LayoutType::Array {
            element: Box::new(element),
            length: Some(length),
            stride: 16,
        };
        let offset = base.saturating_mul(16);
        arrays.push((base, length, mask, offset, array));
    }
    arrays.sort_by_key(|entry| entry.0);
    for (base, length, mask, offset, array) in &arrays {
        members.push(LayoutMember {
            name: format!("{name}[{base}]"),
            offset: *offset,
            ty: array.clone(),
            origin: LayoutOrigin::Inferred,
        });
        for slot in *base..base.saturating_add(*length) {
            covered
                .entry(slot)
                .and_modify(|value| *value |= *mask)
                .or_insert(*mask);
        }
    }

    let mut matrix_slots = BTreeSet::new();
    let ordered: Vec<(u32, u8, ScalarType, bool, bool)> = entry
        .slots
        .iter()
        .filter_map(|(&slot, usage)| {
            let covered_mask = covered.get(&slot).copied().unwrap_or(0);
            if covered_mask != 0 || usage.mask == 0 || usage.reads.len() != 1 {
                return None;
            }
            let read_mask = *usage.reads.iter().next()?;
            if read_mask != usage.mask {
                return None;
            }
            let components = read_mask.count_ones();
            if !(2..=4).contains(&components) || read_mask != ((1u8 << components) - 1) {
                return None;
            }
            if !mask_scalar_consistent(&usage.hints, read_mask) {
                return None;
            }
            Some((
                slot,
                read_mask,
                scalar_for_hints(&usage.hints, read_mask),
                usage.row_major_evidence,
                usage.column_major_evidence,
            ))
        })
        .collect();
    let mut cursor = 0usize;
    while cursor < ordered.len() {
        let (_, mask, scalar, _, _) = ordered[cursor];
        let mut end = cursor + 1;
        while end < ordered.len()
            && ordered[end].0 == ordered[end - 1].0 + 1
            && ordered[end].1 == mask
            && ordered[end].2 == scalar
        {
            end += 1;
        }
        let mut chunk_start = cursor;
        while chunk_start < end {
            let mut chunk_end = chunk_start;
            let mut row_evidence = false;
            let mut column_evidence = false;
            while chunk_end < end && chunk_end - chunk_start < 4 {
                let candidate = &ordered[chunk_end];
                let next_row = row_evidence || candidate.3;
                let next_column = column_evidence || candidate.4;
                if chunk_end > chunk_start && next_row && next_column {
                    break;
                }
                row_evidence = next_row;
                column_evidence = next_column;
                chunk_end += 1;
            }
            let row_major = row_evidence && !column_evidence;
            let explicit_orientation = row_evidence ^ column_evidence;
            let count = chunk_end - chunk_start;
            let mut units = count;
            let slot = ordered[chunk_start].0;
            if explicit_orientation && chunk_end == end {
                let last_slot = ordered[end - 1].0;
                if let Some(gap) = unused_gap(entry, &covered, last_slot + 1) {
                    let gap = usize::try_from(gap).unwrap_or(usize::MAX);
                    let remaining = 4 - count;
                    if gap <= remaining {
                        units += gap;
                    }
                }
            }
            let shape = if row_major {
                (units as u32, mask.count_ones(), true)
            } else {
                (mask.count_ones(), units as u32, false)
            };
            if shape.0 >= 2 && shape.1 >= 2 {
                members.push(LayoutMember {
                    name: format!("{name}[{slot}]"),
                    offset: slot.saturating_mul(16),
                    ty: LayoutType::Matrix {
                        scalar,
                        rows: shape.0,
                        columns: shape.1,
                        stride: 16,
                        row_major: shape.2,
                    },
                    origin: LayoutOrigin::Inferred,
                });
                for inner in 0..units as u32 {
                    matrix_slots.insert(slot + inner);
                }
            }
            chunk_start = chunk_end;
        }
        cursor = end;
    }

    for (&slot, usage) in &entry.slots {
        if matrix_slots.contains(&slot) {
            continue;
        }
        let covered_mask = covered.get(&slot).copied().unwrap_or(0);
        let mask = usage.mask & !covered_mask;
        if mask == 0 {
            continue;
        }
        append_static_members(&mut members, name, slot, mask, &usage.hints);
    }
    members.sort_by(|left, right| {
        left.offset
            .cmp(&right.offset)
            .then_with(|| left.name.cmp(&right.name))
    });
    LayoutType::Struct {
        name: name.to_owned(),
        members,
        size: entry.count.saturating_mul(16),
    }
}

pub(super) fn recover(code: &[u8]) -> Result<Option<Reflection>> {
    let Some(chunk) = shader_chunk(code) else {
        return Ok(None);
    };
    if chunk.is_empty() || !chunk.len().is_multiple_of(4) {
        return Ok(None);
    }
    let tokens: Vec<u32> = chunk
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .collect();
    if tokens.len() < 2 {
        return Ok(None);
    }
    let Some(stage) = stage(tokens[0] >> 16) else {
        return Ok(None);
    };
    let major = (tokens[0] >> 4) & 0xf;
    let minor = tokens[0] & 0xf;
    let five_one = major == 5 && minor >= 1;
    let mut constant_buffers: BTreeMap<(u32, u32), ConstantBufferUsage> = BTreeMap::new();
    let mut cbuffer_identifiers: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
    let mut bindings: BTreeMap<(u32, u32, String), ResourceBinding> = BTreeMap::new();
    let mut temps: BTreeMap<u32, TempValue> = BTreeMap::new();
    let mut branches: Vec<BranchState> = Vec::new();
    let mut cursor = 2usize;
    while cursor < tokens.len() {
        let token = tokens[cursor];
        let opcode = token & 0x7ff;
        if opcode == OPCODE_CUSTOM_DATA {
            let length = *tokens
                .get(cursor + 1)
                .ok_or(Error::DxbcMalformed("truncated custom data"))?
                as usize;
            if length < 2 {
                return Err(Error::DxbcMalformed("invalid custom data length"));
            }
            cursor = cursor
                .checked_add(length)
                .filter(|next| *next <= tokens.len())
                .ok_or(Error::DxbcMalformed("truncated custom data"))?;
            continue;
        }
        let length = ((token >> 24) & 0x7f) as usize;
        if length == 0 {
            return Ok(None);
        }
        let end = cursor
            .checked_add(length)
            .filter(|next| *next <= tokens.len())
            .ok_or(Error::DxbcMalformed("truncated instruction"))?;
        let mut operand_start = cursor + 1;
        if token & 0x8000_0000 != 0 && operand_start < end {
            operand_start += 1;
            while operand_start < end && tokens[operand_start - 1] & 0x8000_0000 != 0 {
                operand_start += 1;
            }
        }
        let operand_start = operand_start.min(end);
        let operands = tokens.get(operand_start..end).unwrap_or(&[]);
        if is_declaration(opcode) {
            if let Some(first) = operands.first().copied() {
                let declared = declaration_operand(operands);
                match opcode {
                    OPCODE_DCL_CONSTANT_BUFFER => {
                        if five_one {
                            if let Some(declared) = declared
                                && declared.register_type == OPERAND_CONSTANT_BUFFER
                                && declared.indices.len() == 3
                            {
                                let logical = declared.indices[0];
                                let register = declared.indices[1];
                                let count = declaration_field(operands, declared.next);
                                let space = declaration_field(operands, declared.next + 1);
                                let entry = constant_buffers.entry((space, register)).or_default();
                                entry.count = entry.count.max(count);
                                cbuffer_identifiers.insert(logical, (space, register));
                                bindings.insert(
                                    (space, register, "cb".to_owned()),
                                    ResourceBinding {
                                        name: format!("cb{register}"),
                                        kind: BindingKind::UniformBuffer,
                                        register,
                                        space,
                                        count: 1,
                                    },
                                );
                            }
                        } else if register_type(first) == OPERAND_CONSTANT_BUFFER
                            && operand_dimension(first) == 2
                            && operands.len() >= 3
                        {
                            let register = operands[1];
                            let count = operands[2];
                            let entry = constant_buffers.entry((0, register)).or_default();
                            entry.count = entry.count.max(count);
                            cbuffer_identifiers.insert(register, (0, register));
                            bindings.insert(
                                (0, register, "cb".to_owned()),
                                ResourceBinding {
                                    name: format!("cb{register}"),
                                    kind: BindingKind::UniformBuffer,
                                    register,
                                    space: 0,
                                    count: 1,
                                },
                            );
                        }
                    }
                    OPCODE_DCL_RESOURCE => {
                        let dimension = (token >> 11) & 0x1f;
                        let kind = sampled_kind(dimension);
                        if five_one {
                            if let Some(declared) = declared
                                && declared.register_type == OPERAND_RESOURCE
                                && declared.indices.len() == 3
                            {
                                let register = declared.indices[1];
                                let space = declaration_field(operands, declared.next + 1);
                                let count = declaration_range_count(&declared.indices);
                                bindings.insert(
                                    (space, register, format!("{kind:?}")),
                                    ResourceBinding {
                                        name: format!("t{register}"),
                                        kind,
                                        register,
                                        space,
                                        count,
                                    },
                                );
                            }
                        } else if register_type(first) == OPERAND_RESOURCE && operands.len() >= 2 {
                            let register = operands[1];
                            bindings.insert(
                                (0, register, format!("{kind:?}")),
                                ResourceBinding {
                                    name: format!("t{register}"),
                                    kind,
                                    register,
                                    space: 0,
                                    count: 1,
                                },
                            );
                        }
                    }
                    OPCODE_DCL_SAMPLER => {
                        if five_one {
                            if let Some(declared) = declared
                                && declared.register_type == OPERAND_SAMPLER
                                && declared.indices.len() == 3
                            {
                                let register = declared.indices[1];
                                let space = declaration_field(operands, declared.next);
                                let count = declaration_range_count(&declared.indices);
                                bindings.insert(
                                    (space, register, "sampler".to_owned()),
                                    ResourceBinding {
                                        name: format!("s{register}"),
                                        kind: BindingKind::Sampler { comparison: false },
                                        register,
                                        space,
                                        count,
                                    },
                                );
                            }
                        } else if register_type(first) == OPERAND_SAMPLER && operands.len() >= 2 {
                            let register = operands[1];
                            bindings.insert(
                                (0, register, "sampler".to_owned()),
                                ResourceBinding {
                                    name: format!("s{register}"),
                                    kind: BindingKind::Sampler { comparison: false },
                                    register,
                                    space: 0,
                                    count: 1,
                                },
                            );
                        }
                    }
                    OPCODE_DCL_RESOURCE_RAW | OPCODE_DCL_RESOURCE_STRUCTURED => {
                        if five_one {
                            if let Some(declared) = declared
                                && declared.register_type == OPERAND_RESOURCE
                                && declared.indices.len() == 3
                            {
                                let register = declared.indices[1];
                                let space_index = if opcode == OPCODE_DCL_RESOURCE_STRUCTURED {
                                    declared.next + 1
                                } else {
                                    declared.next
                                };
                                let space = declaration_field(operands, space_index);
                                let count = declaration_range_count(&declared.indices);
                                let kind = BindingKind::StorageBuffer { read_only: true };
                                bindings.insert(
                                    (space, register, "structured".to_owned()),
                                    ResourceBinding {
                                        name: format!("t{register}"),
                                        kind,
                                        register,
                                        space,
                                        count,
                                    },
                                );
                            }
                        } else if register_type(first) == OPERAND_RESOURCE && operands.len() >= 2 {
                            let register = operands[1];
                            let kind = BindingKind::StorageBuffer { read_only: true };
                            bindings.insert(
                                (0, register, "structured".to_owned()),
                                ResourceBinding {
                                    name: format!("t{register}"),
                                    kind,
                                    register,
                                    space: 0,
                                    count: 1,
                                },
                            );
                        }
                    }
                    OPCODE_DCL_UAV_TYPED | OPCODE_DCL_UAV_RAW | OPCODE_DCL_UAV_STRUCTURED => {
                        if five_one {
                            if let Some(declared) = declared
                                && declared.register_type == OPERAND_UAV
                                && declared.indices.len() == 3
                            {
                                let register = declared.indices[1];
                                let space_index = if opcode == OPCODE_DCL_UAV_RAW {
                                    declared.next
                                } else {
                                    declared.next + 1
                                };
                                let space = declaration_field(operands, space_index);
                                let count = declaration_range_count(&declared.indices);
                                let kind = if opcode == OPCODE_DCL_UAV_TYPED {
                                    BindingKind::StorageImage { read_only: false }
                                } else {
                                    BindingKind::StorageBuffer { read_only: false }
                                };
                                bindings.insert(
                                    (space, register, format!("{kind:?}")),
                                    ResourceBinding {
                                        name: format!("u{register}"),
                                        kind,
                                        register,
                                        space,
                                        count,
                                    },
                                );
                            }
                        } else if register_type(first) == OPERAND_UAV
                            && let Some(register) = operands.get(1).copied()
                        {
                            let kind = if opcode == OPCODE_DCL_UAV_TYPED {
                                BindingKind::StorageImage { read_only: false }
                            } else {
                                BindingKind::StorageBuffer { read_only: false }
                            };
                            bindings.insert(
                                (0, register, format!("{kind:?}")),
                                ResourceBinding {
                                    name: format!("u{register}"),
                                    kind,
                                    register,
                                    space: 0,
                                    count: 1,
                                },
                            );
                        }
                    }
                    _ => {}
                }
            }
            cursor = end;
            continue;
        }
        if matches!(
            opcode,
            OPCODE_DCL_TESSELLATOR_DOMAIN
                | OPCODE_DCL_TESSELLATOR_OUTPUT_PRIMITIVE
                | OPCODE_DCL_MAX_OUTPUT_VERTEX_COUNT
                | OPCODE_DCL_GS_INPUT_PRIMITIVE
        ) {
            cursor = end;
            continue;
        }
        let parsed = parse_instruction(&tokens, cursor, length, operand_start)?;
        let dest_index = has_dest(opcode as u16)
            .then_some(0usize)
            .filter(|_| !parsed.is_empty());
        let hint = source_hint(opcode);
        let op_name = mnemonic(opcode as u16);
        match op_name {
            "else" => {
                if let Some(branch) = branches.last_mut() {
                    branch.then_end = Some(std::mem::take(&mut temps));
                    temps = branch.before.clone();
                }
            }
            "endif" => {
                if let Some(branch) = branches.pop() {
                    let mut other = branch.then_end.unwrap_or(branch.before);
                    merge_temps(&mut other, &temps);
                    temps = other;
                }
            }
            _ => {}
        }
        if let Some(dest_index) = dest_index {
            let dest = &parsed[dest_index];
            if dest.register_type == OPERAND_TEMP
                && let Some(register) = dest.index.first().copied().flatten()
            {
                let mask = dest.component_mask();
                let mut value = temps.get(&register).cloned().unwrap_or_default();
                for component in mask_bits(mask) {
                    value.components[component as usize].clear();
                    value.ranges[component as usize] = None;
                }
                let sources = parsed.get(dest_index + 1..).unwrap_or(&[]);
                match op_name {
                    "mov" | "movc" => {
                        let dest_components: Vec<u32> = mask_bits(mask).collect();
                        for source in sources.iter().take(if op_name == "movc" { 2 } else { 1 }) {
                            let source_mask = source.component_mask();
                            let source_components: Vec<u32> = mask_bits(source_mask).collect();
                            if source_components.is_empty() {
                                continue;
                            }
                            let source_refs =
                                source_refs(source, &temps, five_one, &cbuffer_identifiers);
                            let source_range_value = source_range(source, &temps);
                            for (lane, component) in dest_components.iter().enumerate() {
                                let source_component = source_components
                                    .get(lane)
                                    .copied()
                                    .unwrap_or(*source_components.last().expect("non-empty"));
                                let slot = (source_component as usize).min(3);
                                value.components[*component as usize]
                                    .extend(source_refs[slot].iter().copied());
                                if value.ranges[*component as usize].is_none()
                                    && let Some(range) = source_range_value
                                {
                                    value.ranges[*component as usize] = Some(range);
                                }
                            }
                        }
                        if op_name == "movc" {
                            let first = sources
                                .first()
                                .and_then(|source| source_range(source, &temps));
                            let second = sources
                                .get(1)
                                .and_then(|source| source_range(source, &temps));
                            if let (Some(first), Some(second)) = (first, second) {
                                let range = first.union(second);
                                for component in dest_components {
                                    value.ranges[component as usize] = Some(range);
                                }
                            }
                        }
                    }
                    "and" => {
                        if let Some(bits) = sources.last().and_then(|source| source.immediate) {
                            let range = IndexRange {
                                offset: 0,
                                span: bits,
                            };
                            for component in mask_bits(mask) {
                                value.ranges[component as usize] = Some(range);
                            }
                        }
                    }
                    "iadd" | "uadd" => {
                        if sources.len() >= 2
                            && let (Some(left), Some(right)) = (
                                source_range(&sources[0], &temps),
                                source_range(&sources[1], &temps),
                            )
                        {
                            let range = left.add(right);
                            for component in mask_bits(mask) {
                                value.ranges[component as usize] = Some(range);
                            }
                        }
                    }
                    _ => {}
                }
                temps.insert(register, value);
            }
        }
        for (index, operand) in parsed.iter().enumerate() {
            if Some(index) == dest_index {
                continue;
            }
            let mask = operand.component_mask();
            if mask == 0 {
                continue;
            }
            if let Some(((space, register), base)) =
                constant_buffer_access(operand, five_one, &cbuffer_identifiers)
            {
                let Some(entry) = constant_buffers.get_mut(&(space, register)) else {
                    continue;
                };
                if operand.relative {
                    let (base, max) = match operand
                        .relative_operand
                        .as_deref()
                        .and_then(|relative| source_range(relative, &temps))
                    {
                        Some(range) => {
                            let start = base.saturating_add(range.offset);
                            let end = start.saturating_add(range.span);
                            (start, Some(end))
                        }
                        None => (base, None),
                    };
                    let usage = entry.dynamic.entry(base).or_default();
                    usage.record(mask, hint, None);
                    if let Some(max) = max {
                        let current = entry.dynamic_max.entry(base).or_insert(max);
                        *current = (*current).max(max);
                    }
                } else {
                    let role = matrix_role(op_name, &parsed, dest_index, index);
                    let usage = entry.slots.entry(base).or_default();
                    usage.record(mask, hint, role);
                }
            } else if let Some(hint) = hint
                && operand.register_type == OPERAND_TEMP
            {
                for reference in source_refs(operand, &temps, five_one, &cbuffer_identifiers)
                    .into_iter()
                    .flatten()
                {
                    if let Some(entry) =
                        constant_buffers.get_mut(&(reference.space, reference.register))
                        && let Some(usage) = entry.slots.get_mut(&reference.slot)
                    {
                        usage.hints[reference.component as usize] |= hint;
                    }
                }
            }
        }
        if op_name == "if" {
            branches.push(BranchState {
                before: temps.clone(),
                then_end: None,
            });
        }
        cursor = end;
    }
    let constant_buffers = constant_buffers
        .into_iter()
        .filter(|((space, register), _)| {
            bindings.values().any(|binding| {
                binding.kind == BindingKind::UniformBuffer
                    && binding.register == *register
                    && binding.space == *space
            })
        })
        .map(|((space, register), entry)| {
            let name = format!("cb{register}");
            ConstantBuffer {
                layout: constant_layout(&name, &entry),
                name,
                register,
                space,
            }
        })
        .collect();
    Ok(Some(Reflection {
        stage,
        constant_buffers,
        bindings: bindings.into_values().collect(),
    }))
}

fn constant_buffer_access(
    operand: &super::operand::Operand,
    five_one: bool,
    identifiers: &BTreeMap<u32, (u32, u32)>,
) -> Option<((u32, u32), u32)> {
    if operand.register_type != OPERAND_CONSTANT_BUFFER {
        return None;
    }
    if five_one && operand.index_dimension == 3 && operand.index.len() >= 3 {
        let logical = operand.index[0]?;
        let slot = operand.index[2].unwrap_or(0);
        let key = *identifiers.get(&logical)?;
        return Some((key, slot));
    }
    if operand.index_dimension == 2 && operand.index.len() >= 2 {
        let logical = operand.index[0]?;
        let slot = operand.index[1].unwrap_or(0);
        let key = identifiers.get(&logical).copied().unwrap_or((0, logical));
        return Some((key, slot));
    }
    None
}

fn source_refs(
    operand: &Operand,
    temps: &BTreeMap<u32, TempValue>,
    five_one: bool,
    identifiers: &BTreeMap<u32, (u32, u32)>,
) -> [BTreeSet<ConstantRef>; 4] {
    let mut refs: [BTreeSet<ConstantRef>; 4] = std::array::from_fn(|_| BTreeSet::new());
    let mask = operand.component_mask();
    if !operand.relative
        && let Some(((space, register), slot)) =
            constant_buffer_access(operand, five_one, identifiers)
    {
        for component in mask_bits(mask) {
            refs[component as usize].insert(ConstantRef {
                space,
                register,
                slot,
                component,
            });
        }
    } else if operand.register_type == OPERAND_TEMP
        && let Some(register) = operand.index.first().copied().flatten()
        && let Some(temp) = temps.get(&register)
    {
        for component in mask_bits(mask) {
            refs[component as usize].extend(temp.components[component as usize].iter().copied());
        }
    }
    refs
}
