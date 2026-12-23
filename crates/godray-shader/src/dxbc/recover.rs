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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

#[derive(Clone, Default, PartialEq, Eq)]
struct TempValue {
    components: [BTreeSet<ConstantRef>; 4],
    ranges: [Option<IndexRange>; 4],
    conditions: [Option<Comparison>; 4],
}

impl TempValue {
    fn merge(&mut self, other: &Self) {
        for component in 0..4 {
            self.components[component].extend(other.components[component].iter().copied());
            self.ranges[component] = match (self.ranges[component], other.ranges[component]) {
                (Some(left), Some(right)) => Some(left.union(right)),
                _ => None,
            };
            self.conditions[component] =
                match (self.conditions[component], other.conditions[component]) {
                    (Some(left), Some(right)) if left == right => Some(left),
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
            target_value.conditions = Default::default();
        }
    }
}

type State = BTreeMap<u32, TempValue>;

fn merge_states(mut left: State, right: State) -> State {
    merge_temps(&mut left, &right);
    left
}

fn merge_options(left: Option<State>, right: Option<State>) -> Option<State> {
    match (left, right) {
        (Some(left), Some(right)) => Some(merge_states(left, right)),
        (Some(state), None) | (None, Some(state)) => Some(state),
        (None, None) => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CompareOp {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

impl CompareOp {
    fn invert(self) -> Self {
        match self {
            Self::Lt => Self::Ge,
            Self::Le => Self::Gt,
            Self::Gt => Self::Le,
            Self::Ge => Self::Lt,
            Self::Eq => Self::Ne,
            Self::Ne => Self::Eq,
        }
    }

    fn swap(self) -> Self {
        match self {
            Self::Lt => Self::Gt,
            Self::Le => Self::Ge,
            Self::Gt => Self::Lt,
            Self::Ge => Self::Le,
            Self::Eq => Self::Eq,
            Self::Ne => Self::Ne,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ValueRef {
    Temp { register: u32, component: u32 },
    Range(IndexRange),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Comparison {
    op: CompareOp,
    left: ValueRef,
    right: ValueRef,
}

fn index_range_end(range: IndexRange) -> u32 {
    range.offset.saturating_add(range.span)
}

fn multiply_range(left: IndexRange, right: IndexRange) -> Option<IndexRange> {
    let start = u64::from(left.offset).checked_mul(u64::from(right.offset))?;
    let end = u64::from(index_range_end(left)).checked_mul(u64::from(index_range_end(right)))?;
    let start = u32::try_from(start).ok()?;
    let end = u32::try_from(end).ok()?;
    Some(IndexRange {
        offset: start,
        span: end.saturating_sub(start),
    })
}

fn scale_range(range: IndexRange, factor: u32) -> Option<IndexRange> {
    multiply_range(range, IndexRange::point(factor))
}

fn shift_right_range(range: IndexRange, shift: u32) -> IndexRange {
    let offset = range.offset >> shift;
    let end = index_range_end(range) >> shift;
    IndexRange {
        offset,
        span: end.saturating_sub(offset),
    }
}

fn operand_single_component(operand: &Operand) -> Option<(u32, u32)> {
    if operand.register_type != OPERAND_TEMP || operand.relative {
        return None;
    }
    let register = operand.index.first().copied().flatten()?;
    let mask = operand.component_mask();
    if mask.count_ones() != 1 {
        return None;
    }
    let component = match operand.selection_mode() {
        1 => (operand.header >> 4) & 3,
        2 => (operand.header >> 4) & 3,
        _ => mask.trailing_zeros(),
    };
    Some((register, component))
}

fn source_component_for_lane(operand: &Operand, lane: usize) -> u32 {
    match operand.selection_mode() {
        1 => (operand.header >> (4 + 2 * lane as u32)) & 3,
        2 => (operand.header >> 4) & 3,
        _ => {
            let components: Vec<u32> = mask_bits(operand.component_mask()).collect();
            components
                .get(lane)
                .copied()
                .or_else(|| components.last().copied())
                .unwrap_or(0)
        }
    }
}

fn immediate_range(operand: &Operand) -> Option<IndexRange> {
    let count = operand.immediate_count as usize;
    if count == 0 {
        return operand.immediate.map(IndexRange::point);
    }
    let first = operand.immediates[0];
    if count == 1
        || operand.immediates[..count]
            .iter()
            .all(|&value| value == first)
    {
        Some(IndexRange::point(first))
    } else {
        None
    }
}

fn immediate_bound(operand: &Operand) -> Option<u32> {
    let count = operand.immediate_count as usize;
    if count == 0 {
        return operand.immediate;
    }
    operand.immediates[..count].iter().copied().max()
}

fn source_range(operand: &Operand, temps: &State) -> Option<IndexRange> {
    if let Some(range) = immediate_range(operand) {
        return Some(range);
    }
    let (register, component) = operand_single_component(operand)?;
    temps.get(&register)?.ranges[component as usize]
}

fn source_component_range(operand: &Operand, lane: usize, temps: &State) -> Option<IndexRange> {
    if let Some(range) = immediate_range(operand) {
        return Some(range);
    }
    if operand.register_type != OPERAND_TEMP || operand.relative {
        return None;
    }
    let register = operand.index.first().copied().flatten()?;
    let component = source_component_for_lane(operand, lane);
    temps.get(&register)?.ranges[component as usize]
}

fn source_component_condition(operand: &Operand, lane: usize, temps: &State) -> Option<Comparison> {
    if operand.register_type != OPERAND_TEMP || operand.relative {
        return None;
    }
    let register = operand.index.first().copied().flatten()?;
    let component = source_component_for_lane(operand, lane);
    temps.get(&register)?.conditions[component as usize]
}

fn value_ref(operand: &Operand, temps: &State) -> Option<ValueRef> {
    if let Some((register, component)) = operand_single_component(operand) {
        return Some(ValueRef::Temp {
            register,
            component,
        });
    }
    source_range(operand, temps).map(ValueRef::Range)
}

fn comparison_for(instruction: &Instruction, temps: &State) -> Option<Comparison> {
    let (op, _) = match instruction.op_name {
        "ilt" => (CompareOp::Lt, true),
        "ige" => (CompareOp::Ge, true),
        "ieq" => (CompareOp::Eq, true),
        "ine" => (CompareOp::Ne, true),
        "ult" => (CompareOp::Lt, false),
        "uge" => (CompareOp::Ge, false),
        "ueq" => (CompareOp::Eq, false),
        "une" => (CompareOp::Ne, false),
        _ => return None,
    };
    let sources = instruction.sources();
    let left = value_ref(sources.first()?, temps)?;
    let right = value_ref(sources.get(1)?, temps)?;
    Some(Comparison { op, left, right })
}

fn constrain_range(
    state: &mut State,
    register: u32,
    component: u32,
    lower: Option<u32>,
    upper: Option<u32>,
) {
    if lower.is_none() && upper.is_none() {
        return;
    }
    let existing = state
        .get(&register)
        .and_then(|value| value.ranges[component as usize]);
    let range = match existing {
        Some(existing) => {
            let low = existing.offset.max(lower.unwrap_or(0));
            let high = upper.map_or_else(
                || index_range_end(existing),
                |value| index_range_end(existing).min(value),
            );
            if low > high {
                return;
            }
            Some(IndexRange {
                offset: low,
                span: high - low,
            })
        }
        None => {
            let Some(high) = upper else {
                return;
            };
            let low = lower.unwrap_or(0);
            if low > high {
                return;
            }
            Some(IndexRange {
                offset: low,
                span: high - low,
            })
        }
    };
    if let Some(range) = range {
        state.entry(register).or_default().ranges[component as usize] = Some(range);
    }
}

fn relation_bounds(op: CompareOp, other: IndexRange) -> (Option<u32>, Option<u32>) {
    let end = index_range_end(other);
    match op {
        CompareOp::Lt => match end.checked_sub(1) {
            Some(upper) => (None, Some(upper)),
            None => (None, None),
        },
        CompareOp::Le => (None, Some(end)),
        CompareOp::Gt => (other.offset.checked_add(1), None),
        CompareOp::Ge => (Some(other.offset), None),
        CompareOp::Eq => (Some(other.offset), Some(end)),
        CompareOp::Ne => (None, None),
    }
}

fn refined_operand_range(state: &State, operand: ValueRef) -> Option<IndexRange> {
    match operand {
        ValueRef::Range(range) => Some(range),
        ValueRef::Temp {
            register,
            component,
        } => state
            .get(&register)
            .and_then(|value| value.ranges[component as usize]),
    }
}

fn apply_relation(state: &mut State, left: ValueRef, right: ValueRef, op: CompareOp) {
    if let ValueRef::Temp {
        register,
        component,
    } = left
        && let Some(other) = refined_operand_range(state, right)
    {
        let (lower, upper) = relation_bounds(op, other);
        constrain_range(state, register, component, lower, upper);
    }
    if let ValueRef::Temp {
        register,
        component,
    } = right
        && let Some(other) = refined_operand_range(state, left)
    {
        let (lower, upper) = relation_bounds(op.swap(), other);
        constrain_range(state, register, component, lower, upper);
    }
}

fn refine_state(mut state: State, operand: &Operand, truth: bool) -> State {
    let Some((register, component)) = operand_single_component(operand) else {
        return state;
    };
    let Some(comparison) = state
        .get(&register)
        .and_then(|value| value.conditions[component as usize])
    else {
        return state;
    };
    let op = if truth {
        comparison.op
    } else {
        comparison.op.invert()
    };
    apply_relation(&mut state, comparison.left, comparison.right, op);
    state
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

    struct MatrixCandidate {
        slot: u32,
        width: u32,
        mask: u8,
        scalar: ScalarType,
        conservative: bool,
        row_major: bool,
        column_major: bool,
    }
    let ordered: Vec<MatrixCandidate> = entry
        .slots
        .iter()
        .filter_map(|(&slot, usage)| {
            if covered.contains_key(&slot) || usage.mask == 0 {
                return None;
            }
            if !mask_scalar_consistent(&usage.hints, usage.mask) {
                return None;
            }
            let components = usage.mask.count_ones();
            let prefix = usage.mask == ((1u8 << components) - 1);
            let conservative = usage.reads.len() > 1 || !prefix;
            let width = if conservative { 4 } else { components };
            if width < 2 {
                return None;
            }
            Some(MatrixCandidate {
                slot,
                width,
                mask: usage.mask,
                scalar: scalar_for_hints(&usage.hints, usage.mask),
                conservative,
                row_major: usage.row_major_evidence,
                column_major: usage.column_major_evidence,
            })
        })
        .collect();
    let mut matrix_slots = BTreeSet::new();
    let mut cursor = 0usize;
    while cursor < ordered.len() {
        let scalar = ordered[cursor].scalar;
        let width = ordered[cursor].width;
        let mask_key = ordered[cursor].mask;
        let conservative = ordered[cursor].conservative;
        let mut end = cursor + 1;
        while end < ordered.len()
            && ordered[end].slot == ordered[end - 1].slot + 1
            && ordered[end].scalar == scalar
            && ordered[end].width == width
            && ordered[end].mask == mask_key
            && ordered[end].conservative == conservative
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
                let next_row = row_evidence || candidate.row_major;
                let next_column = column_evidence || candidate.column_major;
                if chunk_end > chunk_start && next_row && next_column {
                    break;
                }
                row_evidence = next_row;
                column_evidence = next_column;
                chunk_end += 1;
            }
            let row_major = row_evidence && !column_evidence;
            let explicit_orientation = row_evidence ^ column_evidence;
            let effective_width = if explicit_orientation { width } else { 4 };
            let count = chunk_end - chunk_start;
            if count < 2 {
                chunk_start = chunk_end;
                continue;
            }
            let mut units = count;
            let slot = ordered[chunk_start].slot;
            let last_slot = ordered[chunk_end - 1].slot;
            if let Some(gap) = unused_gap(entry, &covered, last_slot + 1) {
                let gap = usize::try_from(gap).unwrap_or(usize::MAX);
                let remaining = 4 - count;
                if gap <= remaining {
                    units += gap;
                }
            }
            let shape = if row_major {
                (units as u32, effective_width, true)
            } else {
                (effective_width, units as u32, false)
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

struct Instruction {
    opcode: u32,
    op_name: &'static str,
    test_nonzero: bool,
    operands: Vec<Operand>,
    dest_index: Option<usize>,
}

impl Instruction {
    fn sources(&self) -> &[Operand] {
        match self.dest_index {
            Some(index) => self.operands.get(index + 1..).unwrap_or(&[]),
            None => &self.operands,
        }
    }
}

enum Statement {
    Instruction(Instruction),
    If {
        instruction: Instruction,
        then_body: Vec<Statement>,
        else_body: Vec<Statement>,
    },
    Loop {
        body: Vec<Statement>,
    },
    Switch {
        instruction: Instruction,
        cases: Vec<Vec<Statement>>,
    },
}

struct StatementParser {
    instructions: Vec<Instruction>,
    cursor: usize,
}

impl StatementParser {
    fn take(&mut self) -> Option<Instruction> {
        let instruction = self.instructions.get(self.cursor).cloned();
        if instruction.is_some() {
            self.cursor += 1;
        }
        instruction
    }

    fn parse_block(&mut self) -> Result<(Vec<Statement>, Option<&'static str>)> {
        let mut statements = Vec::new();
        while let Some(instruction) = self.instructions.get(self.cursor) {
            let name = instruction.op_name;
            if matches!(
                name,
                "else" | "endif" | "endloop" | "case" | "default" | "endswitch"
            ) {
                return Ok((statements, Some(name)));
            }
            match name {
                "if" => {
                    let instruction = self
                        .take()
                        .ok_or(Error::DxbcMalformed("missing if instruction"))?;
                    let (then_body, terminator) = self.parse_block()?;
                    let (else_body, terminator) = if terminator == Some("else") {
                        self.cursor += 1;
                        self.parse_block()?
                    } else {
                        (Vec::new(), terminator)
                    };
                    if terminator != Some("endif") {
                        return Err(Error::DxbcMalformed("unterminated Direct3D if block"));
                    }
                    self.cursor += 1;
                    statements.push(Statement::If {
                        instruction,
                        then_body,
                        else_body,
                    });
                }
                "loop" => {
                    self.cursor += 1;
                    let (body, terminator) = self.parse_block()?;
                    if terminator != Some("endloop") {
                        return Err(Error::DxbcMalformed("unterminated Direct3D loop block"));
                    }
                    self.cursor += 1;
                    statements.push(Statement::Loop { body });
                }
                "switch" => {
                    let instruction = self
                        .take()
                        .ok_or(Error::DxbcMalformed("missing switch instruction"))?;
                    let mut cases = Vec::new();
                    loop {
                        match self.instructions.get(self.cursor).map(|item| item.op_name) {
                            Some("case") | Some("default") => {
                                self.cursor += 1;
                                let (body, terminator) = self.parse_block()?;
                                cases.push(body);
                                match terminator {
                                    Some("case") | Some("default") => {}
                                    Some("endswitch") => {
                                        self.cursor += 1;
                                        break;
                                    }
                                    _ => {
                                        return Err(Error::DxbcMalformed(
                                            "unterminated Direct3D switch block",
                                        ));
                                    }
                                }
                            }
                            Some("endswitch") => {
                                self.cursor += 1;
                                break;
                            }
                            _ => {
                                return Err(Error::DxbcMalformed(
                                    "Direct3D switch block has no case",
                                ));
                            }
                        }
                    }
                    statements.push(Statement::Switch { instruction, cases });
                }
                _ => {
                    if let Some(instruction) = self.take() {
                        statements.push(Statement::Instruction(instruction));
                    }
                }
            }
        }
        Ok((statements, None))
    }
}

impl Clone for Instruction {
    fn clone(&self) -> Self {
        Self {
            opcode: self.opcode,
            op_name: self.op_name,
            test_nonzero: self.test_nonzero,
            operands: self.operands.clone(),
            dest_index: self.dest_index,
        }
    }
}

struct ScannedProgram {
    instructions: Vec<Instruction>,
    constant_buffers: BTreeMap<(u32, u32), ConstantBufferUsage>,
    cbuffer_identifiers: BTreeMap<u32, (u32, u32)>,
    bindings: BTreeMap<(u32, u32, String), ResourceBinding>,
}

fn scan_program(tokens: &[u32], five_one: bool) -> Result<Option<ScannedProgram>> {
    let mut instructions = Vec::new();
    let mut constant_buffers: BTreeMap<(u32, u32), ConstantBufferUsage> = BTreeMap::new();
    let mut cbuffer_identifiers: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
    let mut bindings: BTreeMap<(u32, u32, String), ResourceBinding> = BTreeMap::new();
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
                                        layout: None,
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
                                    layout: None,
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
                                        layout: None,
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
                                    layout: None,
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
                                        layout: None,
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
                                    layout: None,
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
                                        layout: None,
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
                                    layout: None,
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
                                        layout: None,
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
                                    layout: None,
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
        let parsed = parse_instruction(tokens, cursor, length, operand_start)?;
        let dest_index = has_dest(opcode as u16)
            .then_some(0usize)
            .filter(|_| !parsed.is_empty());
        instructions.push(Instruction {
            opcode,
            op_name: mnemonic(opcode as u16),
            test_nonzero: token & (1 << 18) != 0,
            operands: parsed,
            dest_index,
        });
        cursor = end;
    }
    Ok(Some(ScannedProgram {
        instructions,
        constant_buffers,
        cbuffer_identifiers,
        bindings,
    }))
}

struct Analyzer {
    five_one: bool,
    cbuffer_identifiers: BTreeMap<u32, (u32, u32)>,
    constant_buffers: BTreeMap<(u32, u32), ConstantBufferUsage>,
}

#[derive(Default)]
struct Flow {
    normal: Option<State>,
    breaks: Option<State>,
    continues: Option<State>,
    returns: Option<State>,
}

impl Flow {
    fn from_normal(state: State) -> Self {
        Self {
            normal: Some(state),
            ..Self::default()
        }
    }
}

fn absorb(slot: &mut Option<State>, incoming: Option<State>) {
    let current = slot.take();
    *slot = merge_options(current, incoming);
}

fn merge_flow(target: &mut Flow, other: &mut Flow) {
    absorb(&mut target.normal, other.normal.take());
    absorb(&mut target.breaks, other.breaks.take());
    absorb(&mut target.continues, other.continues.take());
    absorb(&mut target.returns, other.returns.take());
}

fn record_instruction_reads(analyzer: &mut Analyzer, instruction: &Instruction, state: &State) {
    let hint = source_hint(instruction.opcode);
    let dest_index = instruction.dest_index;
    for (index, operand) in instruction.operands.iter().enumerate() {
        if Some(index) == dest_index {
            continue;
        }
        let mask = operand.component_mask();
        if mask == 0 {
            continue;
        }
        if let Some(((space, register), base)) =
            constant_buffer_access(operand, analyzer.five_one, &analyzer.cbuffer_identifiers)
        {
            let Some(entry) = analyzer.constant_buffers.get_mut(&(space, register)) else {
                continue;
            };
            if operand.relative {
                let max = operand
                    .relative_operand
                    .as_deref()
                    .and_then(|relative| source_range(relative, state))
                    .map(|range| base.saturating_add(range.offset).saturating_add(range.span));
                let usage = entry.dynamic.entry(base).or_default();
                usage.record(mask, hint, None);
                if let Some(max) = max {
                    let current = entry.dynamic_max.entry(base).or_insert(max);
                    *current = (*current).max(max);
                }
            } else {
                let role = matrix_role(
                    instruction.op_name,
                    &instruction.operands,
                    dest_index,
                    index,
                );
                let usage = entry.slots.entry(base).or_default();
                usage.record(mask, hint, role);
            }
        } else if let Some(hint) = hint
            && operand.register_type == OPERAND_TEMP
        {
            let refs: Vec<ConstantRef> = source_refs(
                operand,
                state,
                analyzer.five_one,
                &analyzer.cbuffer_identifiers,
            )
            .into_iter()
            .flatten()
            .collect();
            for reference in refs {
                if let Some(entry) = analyzer
                    .constant_buffers
                    .get_mut(&(reference.space, reference.register))
                    && let Some(usage) = entry.slots.get_mut(&reference.slot)
                {
                    usage.hints[reference.component as usize] |= hint;
                }
            }
        }
    }
}

fn evaluate_instruction(analyzer: &mut Analyzer, instruction: &Instruction, state: &mut State) {
    record_instruction_reads(analyzer, instruction, state);
    let Some(dest_index) = instruction.dest_index else {
        return;
    };
    let Some(dest) = instruction.operands.get(dest_index) else {
        return;
    };
    if dest.register_type != OPERAND_TEMP || dest.relative {
        return;
    }
    let Some(register) = dest.index.first().copied().flatten() else {
        return;
    };
    let mask = dest.component_mask();
    if mask == 0 {
        return;
    }
    let sources = instruction.sources();
    let op_name = instruction.op_name;
    let mut value = state.get(&register).cloned().unwrap_or_default();
    for component in mask_bits(mask) {
        value.components[component as usize].clear();
        value.ranges[component as usize] = None;
        value.conditions[component as usize] = None;
    }
    let dest_components: Vec<u32> = mask_bits(mask).collect();
    match op_name {
        "mov" => {
            if let Some(source) = sources.first() {
                let refs = source_refs(
                    source,
                    state,
                    analyzer.five_one,
                    &analyzer.cbuffer_identifiers,
                );
                for (lane, &dest_component) in dest_components.iter().enumerate() {
                    let source_component = source_component_for_lane(source, lane);
                    value.components[dest_component as usize]
                        .extend(refs[source_component as usize].iter().copied());
                    value.ranges[dest_component as usize] =
                        source_component_range(source, lane, state);
                    value.conditions[dest_component as usize] =
                        source_component_condition(source, lane, state);
                }
            }
        }
        "movc" => {
            let true_source = sources.get(1);
            let false_source = sources.get(2);
            let true_refs = true_source.map(|source| {
                source_refs(
                    source,
                    state,
                    analyzer.five_one,
                    &analyzer.cbuffer_identifiers,
                )
            });
            let false_refs = false_source.map(|source| {
                source_refs(
                    source,
                    state,
                    analyzer.five_one,
                    &analyzer.cbuffer_identifiers,
                )
            });
            for (lane, &dest_component) in dest_components.iter().enumerate() {
                if let (Some(source), Some(refs)) = (true_source, true_refs.as_ref()) {
                    let source_component = source_component_for_lane(source, lane);
                    value.components[dest_component as usize]
                        .extend(refs[source_component as usize].iter().copied());
                }
                if let (Some(source), Some(refs)) = (false_source, false_refs.as_ref()) {
                    let source_component = source_component_for_lane(source, lane);
                    value.components[dest_component as usize]
                        .extend(refs[source_component as usize].iter().copied());
                }
                let true_range =
                    true_source.and_then(|source| source_component_range(source, lane, state));
                let false_range =
                    false_source.and_then(|source| source_component_range(source, lane, state));
                value.ranges[dest_component as usize] = match (true_range, false_range) {
                    (Some(left), Some(right)) => Some(left.union(right)),
                    _ => None,
                };
                let true_condition =
                    true_source.and_then(|source| source_component_condition(source, lane, state));
                let false_condition =
                    false_source.and_then(|source| source_component_condition(source, lane, state));
                value.conditions[dest_component as usize] = match (true_condition, false_condition)
                {
                    (Some(left), Some(right)) if left == right => Some(left),
                    _ => None,
                };
            }
        }
        "and" => {
            if let Some(bits) = sources.iter().filter_map(immediate_bound).max() {
                let range = IndexRange {
                    offset: 0,
                    span: bits,
                };
                for &dest_component in &dest_components {
                    value.ranges[dest_component as usize] = Some(range);
                }
            }
        }
        "iadd" | "uadd" => {
            if let (Some(left), Some(right)) = (sources.first(), sources.get(1)) {
                for (lane, &dest_component) in dest_components.iter().enumerate() {
                    if let (Some(left), Some(right)) = (
                        source_component_range(left, lane, state),
                        source_component_range(right, lane, state),
                    ) {
                        value.ranges[dest_component as usize] = Some(left.add(right));
                    }
                }
            }
        }
        "imul" | "umul" => {
            if let (Some(left), Some(right)) = (sources.first(), sources.get(1)) {
                for (lane, &dest_component) in dest_components.iter().enumerate() {
                    if let (Some(left), Some(right)) = (
                        source_component_range(left, lane, state),
                        source_component_range(right, lane, state),
                    ) {
                        value.ranges[dest_component as usize] = multiply_range(left, right);
                    }
                }
            }
        }
        "imad" | "umad" => {
            if let (Some(a), Some(b), Some(c)) = (sources.first(), sources.get(1), sources.get(2)) {
                for (lane, &dest_component) in dest_components.iter().enumerate() {
                    let product = source_component_range(a, lane, state)
                        .zip(source_component_range(b, lane, state))
                        .and_then(|(left, right)| multiply_range(left, right));
                    let addend = source_component_range(c, lane, state);
                    value.ranges[dest_component as usize] = product
                        .zip(addend)
                        .map(|(product, addend)| product.add(addend));
                }
            }
        }
        "ishl" => {
            if let (Some(left), Some(right)) = (sources.first(), sources.get(1))
                && let Some(shift) = immediate_bound(right)
                && shift < 32
            {
                let factor = 1u32 << shift;
                for (lane, &dest_component) in dest_components.iter().enumerate() {
                    value.ranges[dest_component as usize] =
                        source_component_range(left, lane, state)
                            .and_then(|range| scale_range(range, factor));
                }
            }
        }
        "ishr" | "ushr" => {
            if let (Some(left), Some(right)) = (sources.first(), sources.get(1))
                && let Some(shift) = immediate_bound(right)
                && shift < 32
            {
                for (lane, &dest_component) in dest_components.iter().enumerate() {
                    value.ranges[dest_component as usize] =
                        source_component_range(left, lane, state)
                            .map(|range| shift_right_range(range, shift));
                }
            }
        }
        "min" | "imin" | "umin" | "max" | "imax" | "umax" => {
            if let (Some(left), Some(right)) = (sources.first(), sources.get(1)) {
                let minimum = op_name.contains("min");
                for (lane, &dest_component) in dest_components.iter().enumerate() {
                    if let (Some(left), Some(right)) = (
                        source_component_range(left, lane, state),
                        source_component_range(right, lane, state),
                    ) {
                        let (offset, span) = if minimum {
                            let offset = left.offset.min(right.offset);
                            let end = index_range_end(left).min(index_range_end(right));
                            (offset, end.saturating_sub(offset))
                        } else {
                            let offset = left.offset.max(right.offset);
                            let end = index_range_end(left).max(index_range_end(right));
                            (offset, end.saturating_sub(offset))
                        };
                        value.ranges[dest_component as usize] = Some(IndexRange { offset, span });
                    }
                }
            }
        }
        "ilt" | "ige" | "ieq" | "ine" | "ult" | "uge" | "ueq" | "une" => {
            let comparison = comparison_for(instruction, state);
            let range = IndexRange { offset: 0, span: 1 };
            for &dest_component in &dest_components {
                value.ranges[dest_component as usize] = Some(range);
                value.conditions[dest_component as usize] = comparison;
            }
        }
        _ => {}
    }
    state.insert(register, value);
}

fn eval_sequence(analyzer: &mut Analyzer, statements: &[Statement], state: State) -> Flow {
    let mut escaped = Flow::default();
    let mut normal = Some(state);
    for statement in statements {
        let Some(current) = normal.take() else {
            break;
        };
        let mut outcome = eval_statement(analyzer, statement, current);
        absorb(&mut escaped.breaks, outcome.breaks.take());
        absorb(&mut escaped.continues, outcome.continues.take());
        absorb(&mut escaped.returns, outcome.returns.take());
        normal = outcome.normal;
    }
    escaped.normal = normal;
    escaped
}

fn eval_statement(analyzer: &mut Analyzer, statement: &Statement, state: State) -> Flow {
    match statement {
        Statement::Instruction(instruction) => eval_control(analyzer, instruction, state),
        Statement::If {
            instruction,
            then_body,
            else_body,
        } => {
            record_instruction_reads(analyzer, instruction, &state);
            let Some(condition) = instruction.operands.first() else {
                return Flow::from_normal(state);
            };
            let then_state = refine_state(state.clone(), condition, instruction.test_nonzero);
            let else_state = refine_state(state, condition, !instruction.test_nonzero);
            let mut then_flow = eval_sequence(analyzer, then_body, then_state);
            let mut else_flow = if else_body.is_empty() {
                Flow::from_normal(else_state)
            } else {
                eval_sequence(analyzer, else_body, else_state)
            };
            merge_flow(&mut then_flow, &mut else_flow);
            then_flow
        }
        Statement::Loop { body } => eval_loop(analyzer, body, state),
        Statement::Switch { instruction, cases } => {
            eval_switch(analyzer, instruction, cases, state)
        }
    }
}

fn eval_control(analyzer: &mut Analyzer, instruction: &Instruction, state: State) -> Flow {
    match instruction.op_name {
        "break" => Flow {
            breaks: Some(state),
            ..Flow::default()
        },
        "breakc" => {
            record_instruction_reads(analyzer, instruction, &state);
            let Some(condition) = instruction.operands.first() else {
                return Flow {
                    breaks: Some(state),
                    ..Flow::default()
                };
            };
            let break_state = refine_state(state.clone(), condition, instruction.test_nonzero);
            let continue_state = refine_state(state, condition, !instruction.test_nonzero);
            Flow {
                normal: Some(continue_state),
                breaks: Some(break_state),
                ..Flow::default()
            }
        }
        "continue" => Flow {
            continues: Some(state),
            ..Flow::default()
        },
        "continuec" => {
            record_instruction_reads(analyzer, instruction, &state);
            let Some(condition) = instruction.operands.first() else {
                return Flow {
                    continues: Some(state),
                    ..Flow::default()
                };
            };
            let continue_state = refine_state(state.clone(), condition, instruction.test_nonzero);
            let normal_state = refine_state(state, condition, !instruction.test_nonzero);
            Flow {
                normal: Some(normal_state),
                continues: Some(continue_state),
                ..Flow::default()
            }
        }
        "ret" => Flow {
            returns: Some(state),
            ..Flow::default()
        },
        "retc" => {
            record_instruction_reads(analyzer, instruction, &state);
            let Some(condition) = instruction.operands.first() else {
                return Flow {
                    returns: Some(state),
                    ..Flow::default()
                };
            };
            let return_state = refine_state(state.clone(), condition, instruction.test_nonzero);
            let normal_state = refine_state(state, condition, !instruction.test_nonzero);
            Flow {
                normal: Some(normal_state),
                returns: Some(return_state),
                ..Flow::default()
            }
        }
        "call" | "callc" | "interface_call" => {
            let mut state = state;
            evaluate_instruction(analyzer, instruction, &mut state);
            for value in state.values_mut() {
                value.ranges = Default::default();
                value.conditions = Default::default();
            }
            Flow::from_normal(state)
        }
        _ => {
            let mut state = state;
            evaluate_instruction(analyzer, instruction, &mut state);
            Flow::from_normal(state)
        }
    }
}

fn eval_switch(
    analyzer: &mut Analyzer,
    instruction: &Instruction,
    cases: &[Vec<Statement>],
    state: State,
) -> Flow {
    record_instruction_reads(analyzer, instruction, &state);
    let mut exit: Option<State> = None;
    let mut continues: Option<State> = None;
    let mut returns: Option<State> = None;
    let mut fallthrough: Option<State> = None;
    for body in cases {
        let entry = match fallthrough.take() {
            Some(fallthrough) => merge_states(state.clone(), fallthrough),
            None => state.clone(),
        };
        let mut outcome = eval_sequence(analyzer, body, entry);
        absorb(&mut exit, outcome.breaks.take());
        absorb(&mut continues, outcome.continues.take());
        absorb(&mut returns, outcome.returns.take());
        fallthrough = outcome.normal;
    }
    absorb(&mut exit, fallthrough);
    Flow {
        normal: exit,
        breaks: None,
        continues,
        returns,
    }
}

fn eval_loop(analyzer: &mut Analyzer, body: &[Statement], entry: State) -> Flow {
    const MAX_ITERATIONS: usize = 64;
    let mut header = Some(entry.clone());
    let mut breaks: Option<State> = None;
    let mut returns: Option<State> = None;
    let mut widened = false;
    for iteration in 0..MAX_ITERATIONS {
        let Some(current) = header.clone() else {
            break;
        };
        let mut outcome = eval_sequence(analyzer, body, current);
        absorb(&mut breaks, outcome.breaks.take());
        absorb(&mut returns, outcome.returns.take());
        let back = merge_options(outcome.normal, outcome.continues);
        let mut next = match back {
            Some(back) => merge_states(entry.clone(), back),
            None => entry.clone(),
        };
        if header.as_ref() == Some(&next) {
            break;
        }
        if iteration >= 8 {
            widened = true;
        }
        if widened {
            for value in next.values_mut() {
                value.ranges = Default::default();
                value.conditions = Default::default();
            }
        }
        header = Some(next);
    }
    Flow {
        normal: breaks,
        breaks: None,
        continues: None,
        returns,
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
    let Some(scanned) = scan_program(&tokens, five_one)? else {
        return Ok(None);
    };
    let mut parser = StatementParser {
        instructions: scanned.instructions,
        cursor: 0,
    };
    let (statements, terminator) = parser.parse_block()?;
    if terminator.is_some() || parser.cursor != parser.instructions.len() {
        return Err(Error::DxbcMalformed("unbalanced structured control flow"));
    }
    let mut analyzer = Analyzer {
        five_one,
        cbuffer_identifiers: scanned.cbuffer_identifiers,
        constant_buffers: scanned.constant_buffers,
    };
    let _ = eval_sequence(&mut analyzer, &statements, State::new());
    let constant_buffers = analyzer
        .constant_buffers
        .into_iter()
        .filter(|((space, register), _)| {
            scanned.bindings.values().any(|binding| {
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
                count: 1,
            }
        })
        .collect();
    Ok(Some(Reflection {
        stage,
        constant_buffers,
        bindings: scanned.bindings.into_values().collect(),
        linalg_matrices: Vec::new(),
        shader_model: None,
        entries: Vec::new(),
        features: Vec::new(),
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
