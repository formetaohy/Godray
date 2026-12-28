use std::collections::{BTreeSet, HashMap, HashSet};

use rspirv::dr::{Instruction, Operand};
use rspirv::spirv::{Decoration, Dim, Op, StorageClass};

use crate::cooperative;
use crate::heap::HeapKind;
use crate::rewrite::{
    DecorationIndex, PreservedEdits, TypeIndex, TypeNode, id_ref, load_analysis_module,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BindingClass {
    ConstantBuffer,
    ShaderResource,
    UnorderedAccess,
    Buffer,
    Texture,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Binding {
    pub class: BindingClass,
    pub space: u32,
    pub binding: u32,
}

impl Binding {
    pub const fn new(class: BindingClass, space: u32, binding: u32) -> Self {
        Self {
            class,
            space,
            binding,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BindingSpan {
    pub class: BindingClass,
    pub space: u32,
    pub lower: u32,
    pub upper: u32,
}

impl BindingSpan {
    pub const fn new(class: BindingClass, space: u32, lower: u32, upper: u32) -> Self {
        Self {
            class,
            space,
            lower,
            upper,
        }
    }

    pub const fn contains(&self, class: BindingClass, space: u32, binding: u32) -> bool {
        matches!(
            (self.class, class),
            (BindingClass::UnorderedAccess, BindingClass::UnorderedAccess)
                | (BindingClass::ConstantBuffer, BindingClass::ConstantBuffer)
                | (BindingClass::ShaderResource, BindingClass::ShaderResource)
        ) && self.space == space
            && binding >= self.lower
            && binding <= self.upper
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HeapIndex {
    pub heap: HeapKind,
    pub index: Option<u32>,
}

impl HeapIndex {
    pub const fn new(heap: HeapKind, index: Option<u32>) -> Self {
        Self { heap, index }
    }

    pub fn matches(self, heap: HeapKind, index: u32) -> bool {
        self.heap == heap && (self.index.is_none() || self.index == Some(index))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ElementAccess {
    pub reads: BTreeSet<u32>,
    pub writes: BTreeSet<u32>,
    pub reads_all: bool,
    pub writes_all: bool,
}

impl ElementAccess {
    pub fn used(&self) -> bool {
        self.reads_all || self.writes_all || !self.reads.is_empty() || !self.writes.is_empty()
    }

    pub fn access(&self, element: u32) -> BindingAccess {
        BindingAccess::from_bools(
            self.reads_all || self.reads.contains(&element),
            self.writes_all || self.writes.contains(&element),
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccessSet {
    pub reads: BTreeSet<Binding>,
    pub writes: BTreeSet<Binding>,
    pub read_ranges: BTreeSet<BindingSpan>,
    pub write_ranges: BTreeSet<BindingSpan>,
    pub heap_reads: BTreeSet<HeapIndex>,
    pub heap_writes: BTreeSet<HeapIndex>,
    pub elements: std::collections::BTreeMap<Binding, ElementAccess>,
    pub complete: bool,
    pub atomics: bool,
    pub push_indexed: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct BindingAccess {
    pub read: bool,
    pub write: bool,
}

impl BindingAccess {
    pub fn from_bools(read: bool, write: bool) -> Self {
        Self { read, write }
    }

    pub fn used(self) -> bool {
        self.read || self.write
    }
}

impl AccessSet {
    pub fn complete(reads: BTreeSet<Binding>, writes: BTreeSet<Binding>) -> Self {
        Self {
            reads,
            writes,
            read_ranges: BTreeSet::new(),
            write_ranges: BTreeSet::new(),
            heap_reads: BTreeSet::new(),
            heap_writes: BTreeSet::new(),
            elements: std::collections::BTreeMap::new(),
            complete: true,
            atomics: false,
            push_indexed: false,
        }
    }

    pub fn unknown() -> Self {
        Self::default()
    }

    pub fn writes_binding(&self, class: BindingClass, space: u32, binding: u32) -> Option<bool> {
        if !self.complete {
            return None;
        }
        Some(
            self.writes.contains(&Binding::new(class, space, binding))
                || self
                    .write_ranges
                    .iter()
                    .any(|range| range.contains(class, space, binding)),
        )
    }

    pub fn reads_binding(&self, class: BindingClass, space: u32, binding: u32) -> Option<bool> {
        if !self.complete {
            return None;
        }
        Some(
            self.reads.contains(&Binding::new(class, space, binding))
                || self
                    .read_ranges
                    .iter()
                    .any(|range| range.contains(class, space, binding)),
        )
    }

    pub fn access(&self, class: BindingClass, space: u32, binding: u32) -> Option<BindingAccess> {
        Some(BindingAccess::from_bools(
            self.reads_binding(class, space, binding)?,
            self.writes_binding(class, space, binding)?,
        ))
    }

    pub fn element_accesses(
        &self,
        class: BindingClass,
        space: u32,
        binding: u32,
    ) -> Option<ElementAccess> {
        if !self.complete {
            return None;
        }
        let key = Binding::new(class, space, binding);
        if let Some(elements) = self.elements.get(&key) {
            return Some(elements.clone());
        }
        let role = self.access(class, space, binding)?;
        Some(ElementAccess {
            reads_all: role.read,
            writes_all: role.write,
            ..ElementAccess::default()
        })
    }

    pub fn element_access(
        &self,
        class: BindingClass,
        space: u32,
        binding: u32,
        element: u32,
    ) -> Option<BindingAccess> {
        Some(
            self.element_accesses(class, space, binding)?
                .access(element),
        )
    }

    pub fn any_access(&self, space: u32, binding: u32) -> Option<BindingAccess> {
        if !self.complete {
            return None;
        }
        let matches = |entry: &Binding| entry.space == space && entry.binding == binding;
        let range_matches = |range: &BindingSpan| {
            range.space == space && binding >= range.lower && binding <= range.upper
        };
        Some(BindingAccess::from_bools(
            self.reads.iter().any(matches) || self.read_ranges.iter().any(range_matches),
            self.writes.iter().any(matches) || self.write_ranges.iter().any(range_matches),
        ))
    }

    pub fn push_read_range(&mut self, range: BindingSpan) {
        self.read_ranges.insert(range);
    }

    pub fn push_write_range(&mut self, range: BindingSpan) {
        self.write_ranges.insert(range);
    }

    pub fn heap_access(&self, heap: HeapKind, index: Option<u32>) -> Option<BindingAccess> {
        if !self.complete {
            return None;
        }
        let matches = |entry: &HeapIndex| {
            entry.heap == heap
                && match (entry.index, index) {
                    (None, _) | (_, None) => true,
                    (Some(left), Some(right)) => left == right,
                }
        };
        Some(BindingAccess::from_bools(
            self.heap_reads.iter().any(matches),
            self.heap_writes.iter().any(matches),
        ))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scalar {
    Bool(bool),
    U32(u32),
    I32(i32),
    U64(u64),
    I64(i64),
}

impl Scalar {
    fn bits(self) -> Option<u64> {
        Some(match self {
            Self::Bool(value) => u64::from(value),
            Self::U32(value) => u64::from(value),
            Self::I32(value) => u64::from(value as u32),
            Self::U64(value) => value,
            Self::I64(value) => value as u64,
        })
    }

    fn as_i64(self) -> Option<i64> {
        Some(match self {
            Self::U32(value) => i64::from(value),
            Self::I32(value) => i64::from(value),
            Self::U64(value) => i64::try_from(value).ok()?,
            Self::I64(value) => value,
            Self::Bool(_) => return None,
        })
    }

    fn as_bool(self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(value),
            _ => None,
        }
    }
}

fn scalar_of(types: &TypeIndex, type_id: u32, bits: u64) -> Option<Scalar> {
    Some(match types.node(type_id)? {
        TypeNode::Bool => Scalar::Bool(bits != 0),
        TypeNode::Int {
            width: 32,
            signed: false,
        } => Scalar::U32(bits as u32),
        TypeNode::Int {
            width: 32,
            signed: true,
        } => Scalar::I32(bits as i32),
        TypeNode::Int {
            width: 64,
            signed: false,
        } => Scalar::U64(bits),
        TypeNode::Int {
            width: 64,
            signed: true,
        } => Scalar::I64(bits as i64),
        _ => return None,
    })
}

fn literal_bits(operands: &[Operand]) -> Option<u64> {
    match operands {
        [Operand::LiteralBit32(value)] => Some(u64::from(*value)),
        [Operand::LiteralBit64(value)] => Some(*value),
        _ => None,
    }
}

fn operand_scalar(
    operands: &[Operand],
    index: usize,
    values: &HashMap<u32, Scalar>,
) -> Option<Scalar> {
    let id = operands.get(index).and_then(id_ref)?;
    values.get(&id).copied()
}

fn evaluate_instruction(
    instruction: &Instruction,
    types: &TypeIndex,
    decorations: &DecorationIndex,
    overrides: &HashMap<u32, u64>,
    values: &HashMap<u32, Scalar>,
) -> Option<Scalar> {
    let opcode = instruction.class.opcode;
    let result_id = instruction.result_id?;
    let result_type = instruction.result_type?;
    let operands = instruction.operands.as_slice();
    if opcode == Op::SpecConstantOp {
        let [
            Operand::LiteralSpecConstantOpInteger(spec_opcode),
            rest @ ..,
        ] = operands
        else {
            return None;
        };
        if *spec_opcode == Op::SpecConstantOp {
            return None;
        }
        let substituted = Instruction::new(
            *spec_opcode,
            Some(result_type),
            Some(result_id),
            rest.to_vec(),
        );
        return evaluate_instruction(&substituted, types, decorations, overrides, values);
    }
    let override_value = |result_id: u32| {
        decorations
            .lit(result_id, Decoration::SpecId)
            .and_then(|id| overrides.get(&id).copied())
    };
    match opcode {
        Op::ConstantTrue => Some(Scalar::Bool(true)),
        Op::ConstantFalse => Some(Scalar::Bool(false)),
        Op::SpecConstantTrue | Op::SpecConstantFalse => {
            let default = opcode == Op::SpecConstantTrue;
            let value = override_value(result_id).map_or(default, |value| value != 0);
            Some(Scalar::Bool(value))
        }
        Op::ConstantNull => scalar_of(types, result_type, 0),
        Op::Constant => {
            let bits = literal_bits(operands)?;
            scalar_of(types, result_type, bits)
        }
        Op::SpecConstant => {
            let bits = override_value(result_id).or_else(|| literal_bits(operands))?;
            scalar_of(types, result_type, bits)
        }
        Op::IEqual | Op::INotEqual => {
            let left = operand_scalar(operands, 0, values)?.bits()?;
            let right = operand_scalar(operands, 1, values)?.bits()?;
            let equal = left == right;
            Some(Scalar::Bool(match opcode {
                Op::IEqual => equal,
                _ => !equal,
            }))
        }
        Op::UGreaterThan | Op::UGreaterThanEqual | Op::ULessThan | Op::ULessThanEqual => {
            let left = operand_scalar(operands, 0, values)?.bits()?;
            let right = operand_scalar(operands, 1, values)?.bits()?;
            Some(Scalar::Bool(match opcode {
                Op::UGreaterThan => left > right,
                Op::UGreaterThanEqual => left >= right,
                Op::ULessThan => left < right,
                _ => left <= right,
            }))
        }
        Op::SGreaterThan | Op::SGreaterThanEqual | Op::SLessThan | Op::SLessThanEqual => {
            let left = operand_scalar(operands, 0, values)?.as_i64()?;
            let right = operand_scalar(operands, 1, values)?.as_i64()?;
            Some(Scalar::Bool(match opcode {
                Op::SGreaterThan => left > right,
                Op::SGreaterThanEqual => left >= right,
                Op::SLessThan => left < right,
                _ => left <= right,
            }))
        }
        Op::LogicalEqual | Op::LogicalNotEqual => {
            let left = operand_scalar(operands, 0, values)?.as_bool()?;
            let right = operand_scalar(operands, 1, values)?.as_bool()?;
            Some(Scalar::Bool(match opcode {
                Op::LogicalEqual => left == right,
                _ => left != right,
            }))
        }
        Op::LogicalAnd | Op::LogicalOr => {
            let left = operand_scalar(operands, 0, values)?.as_bool()?;
            let right = operand_scalar(operands, 1, values)?.as_bool()?;
            Some(Scalar::Bool(match opcode {
                Op::LogicalAnd => left && right,
                _ => left || right,
            }))
        }
        Op::LogicalNot => {
            let value = operand_scalar(operands, 0, values)?.as_bool()?;
            Some(Scalar::Bool(!value))
        }
        Op::Select => {
            let condition = operand_scalar(operands, 0, values)?.as_bool()?;
            operand_scalar(operands, if condition { 1 } else { 2 }, values)
        }
        Op::CopyObject => operand_scalar(operands, 0, values),
        Op::Bitcast => {
            let bits = operand_scalar(operands, 0, values)?.bits()?;
            scalar_of(types, result_type, bits)
        }
        Op::IAdd | Op::ISub | Op::IMul | Op::BitwiseAnd | Op::BitwiseOr | Op::BitwiseXor => {
            let left = operand_scalar(operands, 0, values)?.bits()?;
            let right = operand_scalar(operands, 1, values)?.bits()?;
            let bits = match opcode {
                Op::IAdd => left.wrapping_add(right),
                Op::ISub => left.wrapping_sub(right),
                Op::IMul => left.wrapping_mul(right),
                Op::BitwiseAnd => left & right,
                Op::BitwiseOr => left | right,
                _ => left ^ right,
            };
            scalar_of(types, result_type, bits)
        }
        Op::ShiftLeftLogical | Op::ShiftRightLogical | Op::ShiftRightArithmetic => {
            let left = operand_scalar(operands, 0, values)?.bits()?;
            let right = operand_scalar(operands, 1, values)?.bits()?;
            let shift = (right & 63) as u32;
            let bits = match opcode {
                Op::ShiftLeftLogical => left.wrapping_shl(shift),
                Op::ShiftRightLogical => left.wrapping_shr(shift),
                _ => match types.node(result_type) {
                    Some(TypeNode::Int { width: 32, .. }) => {
                        ((left as u32 as i32) >> (shift & 31)) as u32 as u64
                    }
                    _ => ((left as i64) >> (shift & 63)) as u64,
                },
            };
            scalar_of(types, result_type, bits)
        }
        Op::Not => {
            let bits = !operand_scalar(operands, 0, values)?.bits()?;
            scalar_of(types, result_type, bits)
        }
        Op::SNegate => {
            let bits = operand_scalar(operands, 0, values)?.bits()?;
            scalar_of(types, result_type, 0u64.wrapping_sub(bits))
        }
        _ => None,
    }
}

fn evaluate_instructions(
    module: &rspirv::dr::Module,
    types: &TypeIndex,
    decorations: &DecorationIndex,
    overrides: &HashMap<u32, u64>,
) -> HashMap<u32, Scalar> {
    let mut values = HashMap::new();
    let evaluate = |instruction: &Instruction, values: &mut HashMap<u32, Scalar>| {
        if let Some(result_id) = instruction.result_id
            && let Some(value) =
                evaluate_instruction(instruction, types, decorations, overrides, values)
        {
            values.insert(result_id, value);
        }
    };
    for instruction in &module.types_global_values {
        evaluate(instruction, &mut values);
    }
    for function in &module.functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                evaluate(instruction, &mut values);
            }
        }
    }
    values
}

struct Reachability {
    functions: BTreeSet<u32>,
    blocks: HashMap<u32, BTreeSet<usize>>,
}

fn block_reachable(reachability: &Option<Reachability>, function: u32, block: usize) -> bool {
    match reachability {
        None => true,
        Some(reachability) => {
            reachability.functions.contains(&function)
                && reachability
                    .blocks
                    .get(&function)
                    .is_some_and(|blocks| blocks.contains(&block))
        }
    }
}

fn reachable_blocks(
    module: &rspirv::dr::Module,
    values: &HashMap<u32, Scalar>,
) -> Option<Reachability> {
    if module.entry_points.is_empty() {
        return None;
    }
    let mut functions = HashMap::new();
    for (index, function) in module.functions.iter().enumerate() {
        if let Some(id) = function
            .def
            .as_ref()
            .and_then(|definition| definition.result_id)
        {
            functions.insert(id, index);
        }
    }
    let mut reachability = Reachability {
        functions: BTreeSet::new(),
        blocks: HashMap::new(),
    };
    let mut worklist = Vec::new();
    for entry in &module.entry_points {
        if let Some(id) = entry.operands.get(1).and_then(id_ref)
            && functions.contains_key(&id)
            && reachability.functions.insert(id)
        {
            worklist.push(id);
        }
    }
    if worklist.is_empty() {
        return None;
    }
    while let Some(function_id) = worklist.pop() {
        let function = &module.functions[functions[&function_id]];
        let mut labels = HashMap::new();
        for (index, block) in function.blocks.iter().enumerate() {
            if let Some(label) = block.label.as_ref().and_then(|label| label.result_id) {
                labels.insert(label, index);
            }
        }
        let mut reached = BTreeSet::new();
        let mut queue = vec![0usize];
        while let Some(block_index) = queue.pop() {
            if !reached.insert(block_index) {
                continue;
            }
            let Some(block) = function.blocks.get(block_index) else {
                continue;
            };
            for instruction in &block.instructions {
                if instruction.class.opcode == Op::FunctionCall
                    && let Some(callee) = instruction.operands.first().and_then(id_ref)
                    && functions.contains_key(&callee)
                    && reachability.functions.insert(callee)
                {
                    worklist.push(callee);
                }
            }
            let Some(terminator) = block.instructions.last() else {
                continue;
            };
            let target = |label: Option<u32>, queue: &mut Vec<usize>| {
                if let Some(label) = label
                    && let Some(index) = labels.get(&label)
                {
                    queue.push(*index);
                }
            };
            match terminator.class.opcode {
                Op::Branch => target(terminator.operands.first().and_then(id_ref), &mut queue),
                Op::BranchConditional => {
                    let condition = terminator
                        .operands
                        .first()
                        .and_then(id_ref)
                        .and_then(|id| values.get(&id))
                        .and_then(|value| value.as_bool());
                    match condition {
                        Some(true) => {
                            target(terminator.operands.get(1).and_then(id_ref), &mut queue)
                        }
                        Some(false) => {
                            target(terminator.operands.get(2).and_then(id_ref), &mut queue)
                        }
                        None => {
                            target(terminator.operands.get(1).and_then(id_ref), &mut queue);
                            target(terminator.operands.get(2).and_then(id_ref), &mut queue);
                        }
                    }
                }
                Op::Switch => {
                    let selector = terminator
                        .operands
                        .first()
                        .and_then(id_ref)
                        .and_then(|id| values.get(&id))
                        .and_then(|value| value.bits());
                    let operands = terminator.operands.as_slice();
                    let default = operands.get(1).and_then(id_ref);
                    if let Some(selector) = selector {
                        let mut selected = default;
                        let mut index = 2;
                        while index + 1 < operands.len() {
                            let literal = match operands[index] {
                                Operand::LiteralBit32(value) => Some(u64::from(value)),
                                Operand::LiteralBit64(value) => Some(value),
                                _ => None,
                            };
                            if literal == Some(selector) {
                                selected = operands.get(index + 1).and_then(id_ref);
                                break;
                            }
                            index += 2;
                        }
                        target(selected, &mut queue);
                    } else {
                        target(default, &mut queue);
                        let mut index = 3;
                        while index < operands.len() {
                            target(operands.get(index).and_then(id_ref), &mut queue);
                            index += 2;
                        }
                    }
                }
                _ => {}
            }
        }
        reachability.blocks.insert(function_id, reached);
    }
    Some(reachability)
}

fn push_constant_values(
    module: &rspirv::dr::Module,
    types: &TypeIndex,
    decorations: &DecorationIndex,
    constants: &HashMap<u32, u32>,
    push: &[u8],
) -> (HashMap<u32, u32>, HashSet<u32>) {
    let mut pointers: HashMap<u32, (u32, u32)> = HashMap::new();
    for (variable, (pointer, storage)) in &types.variables {
        if *storage == StorageClass::PushConstant
            && let Some(pointee) = types.pointee(*pointer)
        {
            pointers.insert(*variable, (pointee, 0));
        }
    }
    for (variable, entry) in &types.untyped_variables {
        if entry.storage == StorageClass::PushConstant
            && let Some(data_type) = entry.data_type
        {
            pointers.insert(*variable, (data_type, 0));
        }
    }
    if pointers.is_empty() {
        return (HashMap::new(), HashSet::new());
    }
    let mut function_params: HashMap<u32, Vec<u32>> = HashMap::new();
    for function in &module.functions {
        if let Some(definition) = &function.def
            && let Some(function_id) = definition.result_id
        {
            function_params.insert(
                function_id,
                function
                    .parameters
                    .iter()
                    .filter_map(|parameter| parameter.result_id)
                    .collect(),
            );
        }
    }
    let instructions: Vec<&Instruction> = module
        .types_global_values
        .iter()
        .chain(module.functions.iter().flat_map(|function| {
            function
                .blocks
                .iter()
                .flat_map(|block| block.instructions.iter())
        }))
        .collect();
    let mut values: HashMap<u32, u32> = HashMap::new();
    let mut derived: HashSet<u32> = HashSet::new();
    loop {
        let mut changed = false;
        for instruction in &instructions {
            let Some(result) = instruction.result_id else {
                continue;
            };
            let opcode = instruction.class.opcode;
            match opcode {
                Op::AccessChain | Op::InBoundsAccessChain => {
                    let Some(base) = instruction.operands.first().and_then(id_ref) else {
                        continue;
                    };
                    let Some(&(mut current_type, mut offset)) = pointers.get(&base) else {
                        continue;
                    };
                    let mut resolved = true;
                    for operand in instruction.operands.iter().skip(1) {
                        let Some(index_id) = id_ref(operand) else {
                            resolved = false;
                            break;
                        };
                        let Some(&index) =
                            constants.get(&index_id).or_else(|| values.get(&index_id))
                        else {
                            resolved = false;
                            break;
                        };
                        let Some(node) = types.node(current_type) else {
                            resolved = false;
                            break;
                        };
                        match node {
                            TypeNode::Struct { members } => {
                                let Some(&member) = members.get(index as usize) else {
                                    resolved = false;
                                    break;
                                };
                                let Some(member_offset) =
                                    decorations.member_lit(current_type, index, Decoration::Offset)
                                else {
                                    resolved = false;
                                    break;
                                };
                                let Some(next) = offset.checked_add(member_offset) else {
                                    resolved = false;
                                    break;
                                };
                                offset = next;
                                current_type = member;
                            }
                            TypeNode::Array { element, .. }
                            | TypeNode::RuntimeArray { element } => {
                                let Some(stride) =
                                    decorations.lit(current_type, Decoration::ArrayStride)
                                else {
                                    resolved = false;
                                    break;
                                };
                                let Some(advance) = index.checked_mul(stride) else {
                                    resolved = false;
                                    break;
                                };
                                let Some(next) = offset.checked_add(advance) else {
                                    resolved = false;
                                    break;
                                };
                                offset = next;
                                current_type = *element;
                            }
                            _ => {
                                resolved = false;
                                break;
                            }
                        }
                    }
                    if resolved && pointers.get(&result) != Some(&(current_type, offset)) {
                        pointers.insert(result, (current_type, offset));
                        changed = true;
                    }
                }
                Op::CopyObject | Op::Bitcast => {
                    if let Some(source) = instruction.operands.first().and_then(id_ref) {
                        if let Some(entry) = pointers.get(&source).copied()
                            && pointers.get(&result) != Some(&entry)
                        {
                            pointers.insert(result, entry);
                            changed = true;
                        }
                        if derived.contains(&source) && derived.insert(result) {
                            changed = true;
                        }
                    }
                }
                Op::Load => {
                    let Some(pointer) = instruction.operands.first().and_then(id_ref) else {
                        continue;
                    };
                    let Some(&(pointee, offset)) = pointers.get(&pointer) else {
                        continue;
                    };
                    if derived.insert(result) {
                        changed = true;
                    }
                    if matches!(types.node(pointee), Some(TypeNode::Int { width: 32, .. }))
                        && let Some(bytes) = push.get(offset as usize..offset as usize + 4)
                    {
                        let value = u32::from_le_bytes(bytes.try_into().expect("four bytes"));
                        if values.insert(result, value) != Some(value) {
                            changed = true;
                        }
                    }
                }
                Op::FunctionCall => {
                    if let Some(function) = instruction.operands.first().and_then(id_ref)
                        && let Some(params) = function_params.get(&function)
                    {
                        for (position, parameter) in params.iter().enumerate() {
                            if let Some(argument) =
                                instruction.operands.get(position + 1).and_then(id_ref)
                                && derived.contains(&argument)
                                && derived.insert(*parameter)
                            {
                                changed = true;
                            }
                        }
                    }
                    if instruction
                        .operands
                        .iter()
                        .skip(1)
                        .filter_map(id_ref)
                        .any(|id| derived.contains(&id))
                        && derived.insert(result)
                    {
                        changed = true;
                    }
                }
                _ => {
                    if instruction
                        .operands
                        .iter()
                        .filter_map(id_ref)
                        .any(|id| derived.contains(&id))
                        && derived.insert(result)
                    {
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    (values, derived)
}

pub fn spirv(words: &[u32]) -> Option<AccessSet> {
    spirv_specialized_with_push(words, &[], &[])
}

pub fn spirv_specialized(words: &[u32], specialization: &[(u32, u64)]) -> Option<AccessSet> {
    spirv_specialized_with_push(words, specialization, &[])
}

pub fn spirv_specialized_with_push(
    words: &[u32],
    specialization: &[(u32, u64)],
    push: &[u8],
) -> Option<AccessSet> {
    let analysis = load_analysis_module(words).ok()?;
    let module = analysis.module;
    let edits = analysis.edits;
    let types = TypeIndex::collect_preserved(&module, Some(&edits));
    let decorations = DecorationIndex::collect(&module);
    let overrides: HashMap<u32, u64> = specialization.iter().copied().collect();
    let scalars = evaluate_instructions(&module, &types, &decorations, &overrides);
    let reachability = reachable_blocks(&module, &scalars);
    let constants: HashMap<u32, u32> = scalars
        .iter()
        .filter_map(|(&id, value)| match value {
            Scalar::U32(bits) => Some((id, *bits)),
            Scalar::I32(bits) => Some((id, *bits as u32)),
            _ => None,
        })
        .collect();
    let (push_values, push_derived) =
        push_constant_values(&module, &types, &decorations, &constants, push);
    let mut constants = constants;
    constants.extend(push_values);
    let mut variables: HashMap<u32, Binding> = HashMap::new();
    let mut array_variables: HashMap<u32, bool> = HashMap::new();
    for variable in types
        .variables
        .keys()
        .chain(types.untyped_variables.keys())
        .copied()
    {
        let (Some(space), Some(binding)) = (
            decorations.lit(variable, Decoration::DescriptorSet),
            decorations.lit(variable, Decoration::Binding),
        ) else {
            continue;
        };
        let storage = types.variable_storage(variable)?;
        let pointee = types.variable_pointee(variable);
        let class = classify_variable(&types, &decorations, variable, storage, pointee)?;
        variables.insert(variable, Binding::new(class, space, binding));
        let array = pointee.is_some_and(|pointee| {
            types.node(pointee).is_some_and(|node| {
                matches!(node, TypeNode::Array { .. } | TypeNode::RuntimeArray { .. })
            })
        });
        array_variables.insert(variable, array);
    }
    let atomics = module_uses_atomics(&module);
    if variables.is_empty() {
        let mut set = AccessSet::complete(BTreeSet::new(), BTreeSet::new());
        set.atomics = atomics;
        return Some(set);
    }
    if module.functions.is_empty() {
        let mut set = AccessSet::unknown();
        set.atomics = atomics;
        return Some(set);
    }
    let mut origins: HashMap<u32, BTreeSet<Origin>> = HashMap::new();
    for variable in variables.keys() {
        origins.entry(*variable).or_default().insert(Origin {
            variable: *variable,
            pointer: true,
            element: Element::Unindexed,
        });
    }
    let mut function_params: HashMap<u32, Vec<u32>> = HashMap::new();
    for function in &module.functions {
        let Some(definition) = &function.def else {
            continue;
        };
        let Some(function_id) = definition.result_id else {
            continue;
        };
        let params = function
            .parameters
            .iter()
            .filter_map(|parameter| parameter.result_id)
            .collect();
        function_params.insert(function_id, params);
    }
    let mut returns: HashMap<u32, BTreeSet<Origin>> = HashMap::new();
    let mut incomplete = false;
    let mut push_indexed = false;
    for _ in 0..128 {
        let mut changed = false;
        for instruction in &module.types_global_values {
            changed |= propagate(
                instruction,
                None,
                &edits,
                &function_params,
                &array_variables,
                &constants,
                &push_derived,
                &mut push_indexed,
                &mut origins,
                &mut returns,
            );
        }
        for function in &module.functions {
            let function_id = function
                .def
                .as_ref()
                .and_then(|definition| definition.result_id)
                .unwrap_or(0);
            for (block_index, block) in function.blocks.iter().enumerate() {
                if !block_reachable(&reachability, function_id, block_index) {
                    continue;
                }
                for instruction in &block.instructions {
                    changed |= propagate(
                        instruction,
                        Some(function_id),
                        &edits,
                        &function_params,
                        &array_variables,
                        &constants,
                        &push_derived,
                        &mut push_indexed,
                        &mut origins,
                        &mut returns,
                    );
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut pointer_storage: HashMap<u32, StorageClass> = HashMap::new();
    for (variable, storage) in &types.variables {
        pointer_storage.insert(*variable, storage.1);
    }
    for (variable, entry) in &types.untyped_variables {
        pointer_storage.insert(*variable, entry.storage);
    }
    for instruction in module.all_inst_iter() {
        if let (Some(result), Some(result_type)) = (instruction.result_id, instruction.result_type)
            && let Some(storage) = types.pointer_storage(result_type)
        {
            pointer_storage.insert(result, storage);
        }
    }
    let mut reads = BTreeSet::new();
    let mut writes = BTreeSet::new();
    let mut elements: std::collections::BTreeMap<Binding, ElementAccess> =
        std::collections::BTreeMap::new();
    let mut instructions: Vec<&Instruction> = Vec::new();
    instructions.extend(module.types_global_values.iter());
    for function in &module.functions {
        let function_id = function
            .def
            .as_ref()
            .and_then(|definition| definition.result_id)
            .unwrap_or(0);
        for (block_index, block) in function.blocks.iter().enumerate() {
            if !block_reachable(&reachability, function_id, block_index) {
                continue;
            }
            instructions.extend(block.instructions.iter());
        }
    }
    let mut record = |id: u32, pointer_only: bool, write: bool| {
        if let Some(entries) = origins.get(&id) {
            for origin in entries {
                if pointer_only && !origin.pointer {
                    continue;
                }
                let Some(binding) = variables.get(&origin.variable) else {
                    continue;
                };
                if write {
                    writes.insert(*binding);
                } else {
                    reads.insert(*binding);
                }
                let entry = elements.entry(*binding).or_default();
                let side = if write {
                    &mut entry.writes
                } else {
                    &mut entry.reads
                };
                match origin.element {
                    Element::Known(index) => {
                        side.insert(index);
                    }
                    Element::Unindexed | Element::Unknown => {
                        if write {
                            entry.writes_all = true;
                        } else {
                            entry.reads_all = true;
                        }
                    }
                }
            }
        }
    };
    for instruction in &instructions {
        let opcode = instruction.class.opcode;
        if opcode == Op::Undef
            && let Some(raw) = instruction
                .result_id
                .and_then(|result| edits.raw().instruction(result))
        {
            let (pointer_index, write) = match raw.opcode {
                crate::raw::OP_COOPERATIVE_MATRIX_LOAD_TENSOR_NV => (3usize, false),
                crate::raw::OP_COOPERATIVE_MATRIX_STORE_TENSOR_NV => (1usize, true),
                _ => (usize::MAX, false),
            };
            if pointer_index != usize::MAX
                && let Some(pointer) = raw.words.get(pointer_index).copied()
            {
                record(pointer, true, write);
                if origins.get(&pointer).is_none_or(BTreeSet::is_empty)
                    && pointer_storage.get(&pointer).is_some_and(|storage| {
                        matches!(
                            storage,
                            StorageClass::StorageBuffer
                                | StorageClass::Uniform
                                | StorageClass::UniformConstant
                        )
                    })
                {
                    incomplete = true;
                }
            }
        }
        match opcode {
            Op::Store => {
                if let Some(pointer) = instruction.operands.first().and_then(id_ref) {
                    record(pointer, true, true);
                    if origins.get(&pointer).is_none_or(BTreeSet::is_empty)
                        && pointer_storage.get(&pointer).is_some_and(|storage| {
                            matches!(
                                storage,
                                StorageClass::StorageBuffer
                                    | StorageClass::Uniform
                                    | StorageClass::UniformConstant
                            )
                        })
                    {
                        incomplete = true;
                    }
                }
            }
            Op::Load => {
                if let Some(pointer) = instruction.operands.first().and_then(id_ref) {
                    let has_pointer = origins
                        .get(&pointer)
                        .is_some_and(|entries| entries.iter().any(|origin| origin.pointer));
                    if has_pointer {
                        record(pointer, true, false);
                    } else if pointer_storage.get(&pointer).is_some_and(|storage| {
                        matches!(storage, StorageClass::StorageBuffer | StorageClass::Uniform)
                    }) {
                        incomplete = true;
                    }
                }
            }
            Op::TensorReadARM | Op::TensorQuerySizeARM | Op::TensorWriteARM => {
                if let Some(tensor) = instruction.operands.first().and_then(id_ref) {
                    record(tensor, false, opcode == Op::TensorWriteARM);
                    if origins.get(&tensor).is_none_or(BTreeSet::is_empty) {
                        incomplete = true;
                    }
                }
            }
            Op::ImageWrite => {
                if let Some(image) = instruction.operands.first().and_then(id_ref) {
                    record(image, false, true);
                    if origins.get(&image).is_none_or(BTreeSet::is_empty) {
                        incomplete = true;
                    }
                }
            }
            Op::ImageRead
            | Op::ImageSparseRead
            | Op::ImageSampleImplicitLod
            | Op::ImageSampleExplicitLod
            | Op::ImageSampleDrefImplicitLod
            | Op::ImageSampleDrefExplicitLod
            | Op::ImageSampleProjImplicitLod
            | Op::ImageSampleProjExplicitLod
            | Op::ImageSampleProjDrefImplicitLod
            | Op::ImageSampleProjDrefExplicitLod
            | Op::ImageFetch
            | Op::ImageGather
            | Op::ImageDrefGather
            | Op::ImageSparseSampleImplicitLod
            | Op::ImageSparseSampleExplicitLod
            | Op::ImageSparseSampleDrefImplicitLod
            | Op::ImageSparseSampleDrefExplicitLod
            | Op::ImageSparseFetch
            | Op::ImageSparseGather
            | Op::ImageSparseDrefGather
            | Op::ImageQuerySizeLod
            | Op::ImageQuerySize
            | Op::ImageQueryLod
            | Op::ImageQueryLevels
            | Op::ImageQuerySamples => {
                if let Some(image) = instruction.operands.first().and_then(id_ref) {
                    record(image, false, false);
                }
            }
            opcode if ray_tracing_acceleration_operand(opcode).is_some() => {
                let index = ray_tracing_acceleration_operand(opcode).unwrap_or(0);
                if let Some(acceleration) = instruction.operands.get(index).and_then(id_ref) {
                    record(acceleration, false, false);
                    if origins.get(&acceleration).is_none_or(BTreeSet::is_empty) {
                        incomplete = true;
                    }
                }
            }
            Op::CopyMemory | Op::CopyMemorySized => {
                if let Some(target) = instruction.operands.first().and_then(id_ref) {
                    record(target, true, true);
                }
                if let Some(source) = instruction.operands.get(1).and_then(id_ref) {
                    record(source, true, false);
                }
            }
            Op::ArrayLength | Op::UntypedPrefetchKHR => {
                if let Some(pointer) = instruction.operands.first().and_then(id_ref) {
                    record(pointer, true, false);
                }
            }
            Op::UntypedArrayLengthKHR => {
                if let Some(pointer) = instruction.operands.get(1).and_then(id_ref) {
                    record(pointer, true, false);
                }
            }
            opcode if cooperative::is_memory_opcode(opcode) => {
                for operand in cooperative::memory_operands(opcode) {
                    let Some(pointer) = instruction.operands.get(operand.index).and_then(id_ref)
                    else {
                        continue;
                    };
                    let has_pointer = origins
                        .get(&pointer)
                        .is_some_and(|entries| entries.iter().any(|origin| origin.pointer));
                    if has_pointer {
                        if operand.read {
                            record(pointer, true, false);
                        }
                        if operand.write {
                            record(pointer, true, true);
                        }
                    } else if pointer_storage.get(&pointer).is_some_and(|storage| {
                        matches!(
                            storage,
                            StorageClass::StorageBuffer
                                | StorageClass::Uniform
                                | StorageClass::UniformConstant
                        )
                    }) {
                        incomplete = true;
                    }
                }
            }
            opcode if is_atomic_opcode(opcode) => {
                if let Some(pointer) = instruction.operands.first().and_then(id_ref) {
                    record(pointer, true, opcode != Op::AtomicLoad);
                    if origins.get(&pointer).is_none_or(BTreeSet::is_empty)
                        && pointer_storage.get(&pointer).is_some_and(|storage| {
                            matches!(
                                storage,
                                StorageClass::StorageBuffer
                                    | StorageClass::Uniform
                                    | StorageClass::UniformConstant
                            )
                        })
                    {
                        incomplete = true;
                    }
                }
            }
            Op::SampledImage
            | Op::AccessChain
            | Op::InBoundsAccessChain
            | Op::PtrAccessChain
            | Op::InBoundsPtrAccessChain
            | Op::UntypedAccessChainKHR
            | Op::UntypedInBoundsAccessChainKHR
            | Op::UntypedPtrAccessChainKHR
            | Op::UntypedInBoundsPtrAccessChainKHR
            | Op::CopyObject
            | Op::Bitcast
            | Op::Phi
            | Op::Select
            | Op::FunctionCall
            | Op::ReturnValue
            | Op::Return
            | Op::BufferPointerEXT
            | Op::UntypedImageTexelPointerEXT
            | Op::RawAccessChainNV
            | Op::FmaKHR
            | Op::ConstantCompositeReplicateEXT
            | Op::SpecConstantCompositeReplicateEXT
            | Op::CompositeConstructReplicateEXT
            | Op::CooperativeMatrixConvertNV
            | Op::CooperativeMatrixReduceNV
            | Op::CooperativeMatrixPerElementOpNV
            | Op::CooperativeMatrixTransposeNV
            | Op::Function
            | Op::Label
            | Op::Variable
            | Op::Image
            | Op::ImageTexelPointer
            | Op::ColorAttachmentReadEXT
            | Op::DepthAttachmentReadEXT
            | Op::StencilAttachmentReadEXT => {}
            _ => {
                for id in instruction.operands.iter().filter_map(id_ref) {
                    if origins
                        .get(&id)
                        .is_some_and(|entries| entries.iter().any(|origin| origin.pointer))
                    {
                        incomplete = true;
                    }
                }
            }
        }
    }
    for instruction in module.types_global_values.iter() {
        if let Some(result) = instruction.result_id
            && let Some(result_type) = instruction.result_type
            && let Some(storage) = types.pointer_storage(result_type)
            && matches!(
                storage,
                StorageClass::StorageBuffer | StorageClass::Uniform | StorageClass::UniformConstant
            )
            && !matches!(instruction.class.opcode, Op::Variable | Op::Undef)
            && origins.get(&result).is_none_or(BTreeSet::is_empty)
        {
            incomplete = true;
        }
    }
    Some(AccessSet {
        reads,
        writes,
        read_ranges: BTreeSet::new(),
        write_ranges: BTreeSet::new(),
        heap_reads: BTreeSet::new(),
        heap_writes: BTreeSet::new(),
        elements,
        complete: !incomplete,
        atomics,
        push_indexed,
    })
}

fn module_uses_atomics(module: &rspirv::dr::Module) -> bool {
    module
        .types_global_values
        .iter()
        .chain(module.functions.iter().flat_map(|function| {
            function
                .blocks
                .iter()
                .flat_map(|block| block.instructions.iter())
        }))
        .any(|instruction| {
            matches!(
                instruction.class.opcode,
                Op::AtomicStore
                    | Op::AtomicExchange
                    | Op::AtomicCompareExchange
                    | Op::AtomicCompareExchangeWeak
                    | Op::AtomicIIncrement
                    | Op::AtomicIDecrement
                    | Op::AtomicIAdd
                    | Op::AtomicISub
                    | Op::AtomicSMin
                    | Op::AtomicUMin
                    | Op::AtomicSMax
                    | Op::AtomicUMax
                    | Op::AtomicAnd
                    | Op::AtomicOr
                    | Op::AtomicXor
                    | Op::AtomicFlagTestAndSet
                    | Op::AtomicFlagClear
                    | Op::AtomicFAddEXT
                    | Op::AtomicFMinEXT
                    | Op::AtomicFMaxEXT
            )
        })
}

pub(crate) fn is_read_only(
    decorations: &DecorationIndex,
    types: &TypeIndex,
    variable: u32,
    layout_type: Option<u32>,
) -> bool {
    if decorations.has(variable, Decoration::NonWritable) {
        return true;
    }
    let Some(layout_type) = layout_type else {
        return false;
    };
    if decorations.has(layout_type, Decoration::NonWritable) {
        return true;
    }
    let Some(TypeNode::Struct { members }) = types.node(layout_type) else {
        return false;
    };
    !members.is_empty()
        && members.iter().enumerate().all(|(index, _)| {
            decorations.member_has(layout_type, index as u32, Decoration::NonWritable)
        })
}

fn read_only_storage_class(
    types: &TypeIndex,
    decorations: &DecorationIndex,
    variable: u32,
    pointee: Option<u32>,
) -> BindingClass {
    let layout = pointee.and_then(|ty| peel_array(types, ty));
    match is_read_only(decorations, types, variable, layout) {
        true => BindingClass::ShaderResource,
        false => BindingClass::UnorderedAccess,
    }
}

pub(crate) fn classify_variable(
    types: &TypeIndex,
    decorations: &DecorationIndex,
    variable: u32,
    storage: StorageClass,
    pointee: Option<u32>,
) -> Option<BindingClass> {
    match storage {
        StorageClass::StorageBuffer => Some(read_only_storage_class(
            types,
            decorations,
            variable,
            pointee,
        )),
        StorageClass::Uniform => {
            let layout = pointee.and_then(|ty| peel_array(types, ty));
            if layout.is_some_and(|ty| decorations.has(ty, Decoration::BufferBlock)) {
                Some(read_only_storage_class(
                    types,
                    decorations,
                    variable,
                    pointee,
                ))
            } else {
                Some(BindingClass::ConstantBuffer)
            }
        }
        StorageClass::UniformConstant => {
            let ty = peel_array(types, pointee?)?;
            match types.node(ty)? {
                TypeNode::Image { dim, sampled, .. } => Some(if *dim == Dim::DimSubpassData {
                    BindingClass::ShaderResource
                } else if *sampled == 2 {
                    match decorations.has(variable, Decoration::NonWritable) {
                        true => BindingClass::ShaderResource,
                        false => BindingClass::UnorderedAccess,
                    }
                } else {
                    BindingClass::ShaderResource
                }),
                TypeNode::SampledImage { .. }
                | TypeNode::Sampler
                | TypeNode::AccelerationStructure => Some(BindingClass::ShaderResource),
                TypeNode::TensorArm { .. }
                    if decorations.has(variable, Decoration::NonWritable) =>
                {
                    Some(BindingClass::ShaderResource)
                }
                TypeNode::TensorArm { .. } => Some(BindingClass::UnorderedAccess),
                _ => None,
            }
        }
        _ => None,
    }
}

pub(crate) fn peel_array(types: &TypeIndex, mut ty: u32) -> Option<u32> {
    for _ in 0..16 {
        match types.node(ty)? {
            TypeNode::Array { element, .. } => ty = *element,
            TypeNode::RuntimeArray { element } => ty = *element,
            _ => return Some(ty),
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Element {
    Unindexed,
    Known(u32),
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Origin {
    variable: u32,
    pointer: bool,
    element: Element,
}

fn add_origins(
    map: &mut HashMap<u32, BTreeSet<Origin>>,
    id: u32,
    incoming: impl IntoIterator<Item = Origin>,
) -> bool {
    let entry = map.entry(id).or_default();
    let before = entry.len();
    entry.extend(incoming);
    entry.len() != before
}

fn origins_of(origins: &HashMap<u32, BTreeSet<Origin>>, id: u32) -> Vec<Origin> {
    origins
        .get(&id)
        .map(|entries| entries.iter().copied().collect())
        .unwrap_or_default()
}

fn index_origin(
    origin: Origin,
    array_variables: &HashMap<u32, bool>,
    constants: &HashMap<u32, u32>,
    push_derived: &HashSet<u32>,
    push_indexed: &mut bool,
    index_operand: Option<&Operand>,
    dynamic: bool,
) -> Origin {
    if !origin.pointer
        || origin.element != Element::Unindexed
        || !array_variables
            .get(&origin.variable)
            .copied()
            .unwrap_or(false)
    {
        return origin;
    }
    let index_id = index_operand.and_then(id_ref);
    if index_id.is_some_and(|id| push_derived.contains(&id)) {
        *push_indexed = true;
    }
    let element = if dynamic {
        Element::Unknown
    } else {
        index_id
            .and_then(|id| constants.get(&id).copied())
            .map_or(Element::Unknown, Element::Known)
    };
    Origin { element, ..origin }
}

fn propagate(
    instruction: &Instruction,
    current_function: Option<u32>,
    edits: &PreservedEdits,
    function_params: &HashMap<u32, Vec<u32>>,
    array_variables: &HashMap<u32, bool>,
    constants: &HashMap<u32, u32>,
    push_derived: &HashSet<u32>,
    push_indexed: &mut bool,
    origins: &mut HashMap<u32, BTreeSet<Origin>>,
    returns: &mut HashMap<u32, BTreeSet<Origin>>,
) -> bool {
    let opcode = instruction.class.opcode;
    let Some(result_id) = instruction.result_id else {
        if opcode == Op::ReturnValue
            && let Some(function) = current_function
            && let Some(value) = instruction.operands.first().and_then(id_ref)
        {
            let incoming = origins_of(origins, value);
            return add_origins(returns, function, incoming);
        }
        return false;
    };
    if opcode == Op::Undef
        && let Some(raw) = edits.raw().instruction(result_id)
    {
        let incoming: Vec<Origin> = raw
            .words
            .iter()
            .skip(3)
            .flat_map(|id| origins_of(origins, *id))
            .map(|origin| Origin {
                variable: origin.variable,
                pointer: false,
                element: Element::Unknown,
            })
            .collect();
        return add_origins(origins, result_id, incoming);
    }
    match opcode {
        Op::AccessChain | Op::InBoundsAccessChain => {
            let Some(base) = instruction.operands.first().and_then(id_ref) else {
                return false;
            };
            let incoming: Vec<Origin> = origins_of(origins, base)
                .into_iter()
                .map(|origin| {
                    index_origin(
                        origin,
                        array_variables,
                        constants,
                        push_derived,
                        push_indexed,
                        instruction.operands.get(1),
                        false,
                    )
                })
                .collect();
            add_origins(origins, result_id, incoming)
        }
        Op::PtrAccessChain | Op::InBoundsPtrAccessChain => {
            let Some(base) = instruction.operands.first().and_then(id_ref) else {
                return false;
            };
            let incoming: Vec<Origin> = origins_of(origins, base)
                .into_iter()
                .map(|origin| {
                    index_origin(
                        origin,
                        array_variables,
                        constants,
                        push_derived,
                        push_indexed,
                        None,
                        true,
                    )
                })
                .collect();
            add_origins(origins, result_id, incoming)
        }
        Op::UntypedAccessChainKHR | Op::UntypedInBoundsAccessChainKHR => {
            let Some(base) = instruction.operands.get(1).and_then(id_ref) else {
                return false;
            };
            let incoming: Vec<Origin> = origins_of(origins, base)
                .into_iter()
                .map(|origin| {
                    index_origin(
                        origin,
                        array_variables,
                        constants,
                        push_derived,
                        push_indexed,
                        instruction.operands.get(2),
                        false,
                    )
                })
                .collect();
            add_origins(origins, result_id, incoming)
        }
        Op::UntypedPtrAccessChainKHR | Op::UntypedInBoundsPtrAccessChainKHR => {
            let Some(base) = instruction.operands.get(1).and_then(id_ref) else {
                return false;
            };
            let incoming: Vec<Origin> = origins_of(origins, base)
                .into_iter()
                .map(|origin| {
                    index_origin(
                        origin,
                        array_variables,
                        constants,
                        push_derived,
                        push_indexed,
                        None,
                        true,
                    )
                })
                .collect();
            add_origins(origins, result_id, incoming)
        }
        Op::CopyObject
        | Op::Bitcast
        | Op::BufferPointerEXT
        | Op::RawAccessChainNV
        | Op::CompositeConstructReplicateEXT => {
            let Some(source) = instruction.operands.first().and_then(id_ref) else {
                return false;
            };
            let incoming = origins_of(origins, source);
            add_origins(origins, result_id, incoming)
        }
        Op::Phi => {
            let incoming: Vec<Origin> = instruction
                .operands
                .iter()
                .step_by(2)
                .filter_map(id_ref)
                .flat_map(|id| origins_of(origins, id))
                .collect();
            add_origins(origins, result_id, incoming)
        }
        Op::Select => {
            let incoming: Vec<Origin> = instruction
                .operands
                .iter()
                .skip(1)
                .take(2)
                .filter_map(id_ref)
                .flat_map(|id| origins_of(origins, id))
                .collect();
            add_origins(origins, result_id, incoming)
        }
        Op::Load => {
            let Some(pointer) = instruction.operands.first().and_then(id_ref) else {
                return false;
            };
            let incoming: Vec<Origin> = origins_of(origins, pointer)
                .into_iter()
                .map(|origin| Origin {
                    pointer: false,
                    ..origin
                })
                .collect();
            add_origins(origins, result_id, incoming)
        }
        opcode if cooperative::is_load(opcode) => {
            let Some(pointer) = instruction.operands.first().and_then(id_ref) else {
                return false;
            };
            let incoming: Vec<Origin> = origins_of(origins, pointer)
                .into_iter()
                .map(|origin| Origin {
                    pointer: false,
                    ..origin
                })
                .collect();
            add_origins(origins, result_id, incoming)
        }
        Op::SampledImage => {
            let Some(image) = instruction.operands.first().and_then(id_ref) else {
                return false;
            };
            let incoming = origins_of(origins, image);
            add_origins(origins, result_id, incoming)
        }
        Op::UntypedImageTexelPointerEXT | Op::ImageTexelPointer => {
            let image_index = usize::from(opcode == Op::UntypedImageTexelPointerEXT) + 1;
            let Some(image) = instruction.operands.get(image_index).and_then(id_ref) else {
                return false;
            };
            let incoming: Vec<Origin> = origins_of(origins, image)
                .into_iter()
                .map(|origin| Origin {
                    pointer: true,
                    ..origin
                })
                .collect();
            add_origins(origins, result_id, incoming)
        }
        Op::FunctionCall => {
            let Some(function) = instruction.operands.first().and_then(id_ref) else {
                return false;
            };
            let mut changed = false;
            if let Some(returned) = returns.get(&function) {
                let incoming: Vec<Origin> = returned.iter().copied().collect();
                changed |= add_origins(origins, result_id, incoming);
            }
            if let Some(params) = function_params.get(&function) {
                for (index, parameter) in params.iter().enumerate() {
                    let Some(argument) = instruction.operands.get(index + 1).and_then(id_ref)
                    else {
                        continue;
                    };
                    let incoming = origins_of(origins, argument);
                    changed |= add_origins(origins, *parameter, incoming);
                }
            }
            changed
        }
        _ => false,
    }
}

pub(crate) fn ray_tracing_acceleration_operand(opcode: Op) -> Option<usize> {
    match opcode {
        Op::TraceRayKHR | Op::TraceNV | Op::TraceMotionNV | Op::TraceRayMotionNV => Some(0),
        Op::RayQueryInitializeKHR => Some(1),
        Op::HitObjectTraceRayEXT
        | Op::HitObjectTraceRayMotionEXT
        | Op::HitObjectTraceReorderExecuteEXT
        | Op::HitObjectTraceMotionReorderExecuteEXT
        | Op::HitObjectTraceRayNV
        | Op::HitObjectTraceRayMotionNV => Some(1),
        _ => None,
    }
}

pub(crate) fn commutative_atomic(opcode: Op) -> bool {
    matches!(
        opcode,
        Op::AtomicIAdd
            | Op::AtomicIIncrement
            | Op::AtomicSMin
            | Op::AtomicUMin
            | Op::AtomicSMax
            | Op::AtomicUMax
            | Op::AtomicAnd
            | Op::AtomicOr
            | Op::AtomicXor
    )
}

pub(crate) fn is_atomic_opcode(opcode: Op) -> bool {
    commutative_atomic(opcode)
        || matches!(
            opcode,
            Op::AtomicLoad
                | Op::AtomicStore
                | Op::AtomicExchange
                | Op::AtomicCompareExchange
                | Op::AtomicCompareExchangeWeak
                | Op::AtomicIDecrement
                | Op::AtomicISub
                | Op::AtomicFlagTestAndSet
                | Op::AtomicFlagClear
        )
}

pub fn dxbc(code: &[u8]) -> Option<AccessSet> {
    crate::dxbc::access(code)
}

pub fn dxil_ir(ir: &str) -> Option<AccessSet> {
    crate::dxil::access(ir)
}

pub fn msl(
    source: &str,
    function: &str,
    options: &crate::msl::CompileOptions,
) -> Option<AccessSet> {
    crate::msl::binding_access(source, function, options)
}

pub fn air(module: &crate::metallib::air::Module, function: &str) -> Option<AccessSet> {
    crate::metallib::air::access(module, function)
}

pub fn metallib(data: &[u8], function: &str) -> Option<AccessSet> {
    let library = crate::metallib::Library::parse(data).ok()?;
    let entry = library
        .functions
        .iter()
        .find(|entry| entry.name == function)?;
    let bitcode = entry.bitcode.as_deref()?;
    let module = crate::metallib::air::decode(bitcode).ok()?;
    air(&module, function)
}
