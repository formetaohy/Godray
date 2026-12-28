use std::collections::HashMap;

use rspirv::dr::{Instruction, Operand};
use rspirv::spirv::{Capability, Decoration, Op, StorageClass};

use crate::cooperative;
use crate::rewrite::{
    ConstantIndex, DecorationIndex, TypeIndex, TypeNode, id_ref, load_analysis_module,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PointerPattern {
    Pointer {
        target: u32,
    },
    Struct {
        size: u32,
        members: Vec<(u32, PointerPattern)>,
    },
    Array {
        stride: u32,
        count: Option<u32>,
        element: Box<PointerPattern>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindingPattern {
    pub set: u32,
    pub binding: u32,
    pub pattern: PointerPattern,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReferenceLayout {
    layouts: HashMap<u32, PointerPattern>,
    push: Vec<PointerPattern>,
    bindings: Vec<BindingPattern>,
}

impl ReferenceLayout {
    pub fn parse(words: &[u32]) -> Option<Self> {
        let analysis = load_analysis_module(words).ok()?;
        if analysis.edits.altered_semantics {
            return None;
        }
        let module = analysis.module;
        if !physical(&module.capabilities) {
            return Some(Self::default());
        }
        let decorations = DecorationIndex::collect(&module);
        let constants = ConstantIndex::collect(&module, &decorations);
        let types = TypeIndex::collect(&module);
        let member_pointers = discover_member_pointers(&module, &types, &constants);
        let mut builder = PatternBuilder {
            types: &types,
            decorations: &decorations,
            constants: &constants,
            member_pointers,
            layouts: HashMap::new(),
            active: Vec::new(),
        };
        let mut push = Vec::new();
        let mut bindings = Vec::new();
        for (&variable, &(variable_type, storage)) in &types.variables {
            if storage == StorageClass::PushConstant {
                let Some(TypeNode::Pointer {
                    storage: StorageClass::PushConstant,
                    pointee,
                }) = types.nodes.get(&variable_type)
                else {
                    continue;
                };
                if let Some(pattern) = builder.ensure(*pointee) {
                    push.push(pattern);
                }
                continue;
            }
            if !matches!(storage, StorageClass::Uniform | StorageClass::StorageBuffer) {
                continue;
            }
            let Some(TypeNode::Pointer { pointee, .. }) = types.nodes.get(&variable_type) else {
                continue;
            };
            let Some(set) = decorations.lit(variable, Decoration::DescriptorSet) else {
                continue;
            };
            let Some(binding) = decorations.lit(variable, Decoration::Binding) else {
                continue;
            };
            if let Some(pattern) = builder.ensure(*pointee) {
                bindings.push(BindingPattern {
                    set,
                    binding,
                    pattern,
                });
            }
        }
        Some(Self {
            layouts: builder.layouts,
            push,
            bindings,
        })
    }

    pub fn layout(&self, target: u32) -> Option<&PointerPattern> {
        self.layouts.get(&target)
    }

    pub fn push(&self) -> &[PointerPattern] {
        &self.push
    }

    pub fn bindings(&self) -> &[BindingPattern] {
        &self.bindings
    }
}

struct PatternBuilder<'a> {
    types: &'a TypeIndex,
    decorations: &'a DecorationIndex,
    constants: &'a ConstantIndex,
    member_pointers: HashMap<(u32, u32), u32>,
    layouts: HashMap<u32, PointerPattern>,
    active: Vec<u32>,
}

impl PatternBuilder<'_> {
    fn ensure(&mut self, type_id: u32) -> Option<PointerPattern> {
        if let Some(pattern) = self.layouts.get(&type_id) {
            return Some(pattern.clone());
        }
        if self.active.contains(&type_id) {
            return None;
        }
        self.active.push(type_id);
        let pattern = self.build(type_id);
        self.active.pop();
        if let Some(pattern) = &pattern {
            self.layouts.insert(type_id, pattern.clone());
        }
        pattern
    }

    fn build(&mut self, type_id: u32) -> Option<PointerPattern> {
        match self.types.nodes.get(&type_id)? {
            TypeNode::Pointer {
                storage: StorageClass::PhysicalStorageBuffer,
                pointee,
            } => {
                let target = *pointee;
                self.ensure(target);
                Some(PointerPattern::Pointer { target })
            }
            TypeNode::Struct { members } => {
                let size = self.type_size(type_id).unwrap_or(0);
                let mut fields = Vec::new();
                for (index, member) in members.iter().enumerate() {
                    let child = if let Some(target) =
                        self.member_pointers.get(&(type_id, index as u32)).copied()
                    {
                        self.ensure(target);
                        PointerPattern::Pointer { target }
                    } else {
                        let Some(child) = self.ensure(*member) else {
                            continue;
                        };
                        child
                    };
                    let offset = self
                        .decorations
                        .member_lit(type_id, index as u32, Decoration::Offset)
                        .or_else(|| {
                            self.decorations
                                .member_id_lit(type_id, index as u32, Decoration::OffsetIdEXT)
                                .and_then(|id| self.constants.u32(id))
                        })
                        .unwrap_or(0);
                    fields.push((offset, child));
                }
                (!fields.is_empty()).then_some(PointerPattern::Struct {
                    size,
                    members: fields,
                })
            }
            TypeNode::Array { element, length } => {
                let stride = self.stride(type_id)?;
                let count = self.constants.u32(*length)?;
                let child = self.ensure(*element)?;
                Some(PointerPattern::Array {
                    stride,
                    count: Some(count),
                    element: Box::new(child),
                })
            }
            TypeNode::RuntimeArray { element } => {
                let stride = self.stride(type_id)?;
                let child = self.ensure(*element)?;
                Some(PointerPattern::Array {
                    stride,
                    count: None,
                    element: Box::new(child),
                })
            }
            _ => None,
        }
    }

    fn stride(&self, type_id: u32) -> Option<u32> {
        self.decorations
            .lit(type_id, Decoration::ArrayStride)
            .or_else(|| {
                self.decorations
                    .id_lit(type_id, Decoration::ArrayStrideIdEXT)
                    .and_then(|id| self.constants.u32(id))
            })
    }

    fn type_size(&self, type_id: u32) -> Option<u32> {
        let mut active = Vec::new();
        self.type_layout(type_id, &mut active).map(|(size, _)| size)
    }

    fn type_layout(&self, type_id: u32, active: &mut Vec<u32>) -> Option<(u32, u32)> {
        if active.contains(&type_id) {
            return None;
        }
        active.push(type_id);
        let node = self.types.nodes.get(&type_id)?;
        let layout = match node {
            TypeNode::Bool => Some((4, 4)),
            TypeNode::Int { width, .. } | TypeNode::Float { width, .. } => {
                let bytes = width.checked_div(8)?;
                Some((bytes, bytes))
            }
            TypeNode::Vector { component, count } => {
                let (component_size, _) = self.type_layout(*component, active)?;
                let alignment = component_size.checked_mul(count.next_power_of_two())?;
                Some((component_size.checked_mul(*count)?, alignment))
            }
            TypeNode::Matrix { column, count } => {
                let (column_size, alignment) = self.type_layout(*column, active)?;
                Some((column_size.checked_mul(*count)?, alignment))
            }
            TypeNode::Array { element, length } => {
                let stride = self.stride(type_id)?;
                let count = self.constants.u32(*length)?;
                let (_, alignment) = self.type_layout(*element, active)?;
                Some((stride.checked_mul(count)?, alignment))
            }
            TypeNode::Struct { members } => {
                let mut end = 0u32;
                let mut alignment = 1u32;
                for (index, member) in members.iter().enumerate() {
                    let offset = self
                        .decorations
                        .member_lit(type_id, index as u32, Decoration::Offset)
                        .or_else(|| {
                            self.decorations
                                .member_id_lit(type_id, index as u32, Decoration::OffsetIdEXT)
                                .and_then(|id| self.constants.u32(id))
                        })?;
                    let (member_size, member_alignment) = self.type_layout(*member, active)?;
                    end = end.max(offset.checked_add(member_size)?);
                    alignment = alignment.max(member_alignment);
                }
                let size = end.checked_add(alignment - 1)? / alignment * alignment;
                Some((size, alignment))
            }
            TypeNode::Pointer {
                storage: StorageClass::PhysicalStorageBuffer,
                ..
            } => Some((8, 8)),
            _ => None,
        };
        active.pop();
        layout
    }
}

fn canonical_type(aliases: &HashMap<u32, u32>, mut type_id: u32) -> u32 {
    for _ in 0..16 {
        match aliases.get(&type_id) {
            Some(next) if *next != type_id => type_id = *next,
            _ => break,
        }
    }
    type_id
}

fn address_width(types: &TypeIndex, type_id: u32) -> bool {
    match types.nodes.get(&type_id) {
        Some(TypeNode::Int { width: 64, .. }) => true,
        Some(TypeNode::Vector {
            component,
            count: 2,
        }) => matches!(
            types.nodes.get(component),
            Some(TypeNode::Int { width: 32, .. })
        ),
        _ => false,
    }
}

fn struct_member(type_id: u32, index: u32, types: &TypeIndex) -> Option<u32> {
    match types.nodes.get(&type_id) {
        Some(TypeNode::Struct { members }) => members.get(index as usize).copied(),
        _ => None,
    }
}

fn element_type(type_id: u32, types: &TypeIndex) -> Option<u32> {
    match types.nodes.get(&type_id) {
        Some(TypeNode::Array { element, .. } | TypeNode::RuntimeArray { element }) => {
            Some(*element)
        }
        Some(TypeNode::Vector { component, .. }) => Some(*component),
        Some(TypeNode::Matrix { column, .. }) => Some(*column),
        _ => None,
    }
}

fn discover_member_pointers(
    module: &rspirv::dr::Module,
    types: &TypeIndex,
    constants: &ConstantIndex,
) -> HashMap<(u32, u32), u32> {
    let mut id_types: HashMap<u32, u32> = HashMap::new();
    for instruction in module.types_global_values.iter() {
        if let (Some(id), Some(value_type)) = (instruction.result_id, instruction.result_type) {
            id_types.insert(id, value_type);
        }
    }
    for function in &module.functions {
        for instruction in function.all_inst_iter() {
            if let (Some(id), Some(value_type)) = (instruction.result_id, instruction.result_type) {
                id_types.insert(id, value_type);
            }
        }
    }
    let mut aliases: HashMap<u32, u32> = HashMap::new();
    let mut field_of: HashMap<u32, (u32, u32)> = HashMap::new();
    let mut pointer_field: HashMap<u32, (u32, u32)> = HashMap::new();
    let mut member_pointers: HashMap<(u32, u32), u32> = HashMap::new();
    for instruction in all_instructions(module) {
        let opcode = instruction.class.opcode;
        let result = instruction.result_id;
        match opcode {
            Op::CopyLogical => {
                let (Some(result), Some(value_type)) = (result, instruction.result_type) else {
                    continue;
                };
                let Some(Operand::IdRef(source)) = instruction.operands.first() else {
                    continue;
                };
                let Some(&source_type) = id_types.get(source) else {
                    continue;
                };
                let canonical = canonical_type(&aliases, source_type);
                if types
                    .nodes
                    .get(&canonical)
                    .is_some_and(|node| matches!(node, TypeNode::Struct { .. }))
                {
                    aliases.insert(value_type, canonical);
                }
                if let Some(field) = field_of.get(source) {
                    field_of.insert(result, *field);
                }
            }
            Op::AccessChain | Op::InBoundsAccessChain => {
                let (Some(result), Some(value_type)) = (result, instruction.result_type) else {
                    continue;
                };
                let Some(Operand::IdRef(base)) = instruction.operands.first() else {
                    continue;
                };
                let Some(&base_type) = id_types.get(base) else {
                    continue;
                };
                let Some(TypeNode::Pointer { pointee, .. }) =
                    types.nodes.get(&canonical_type(&aliases, base_type))
                else {
                    continue;
                };
                let mut current = *pointee;
                let mut last = None;
                for operand in instruction.operands.iter().skip(1) {
                    let Operand::IdRef(index) = operand else {
                        break;
                    };
                    current = canonical_type(&aliases, current);
                    if let Some(value) = constants.u32(*index)
                        && let Some(member) = struct_member(current, value, types)
                    {
                        last = Some((current, value));
                        current = member;
                        continue;
                    }
                    last = None;
                    let Some(next) = element_type(current, types) else {
                        break;
                    };
                    current = next;
                }
                let _ = value_type;
                if let Some(field) = last {
                    pointer_field.insert(result, field);
                }
            }
            Op::Load => {
                let (Some(result), Some(pointer)) = (result, instruction.operands.first()) else {
                    continue;
                };
                let Operand::IdRef(pointer) = pointer else {
                    continue;
                };
                if let Some(field) = pointer_field.get(pointer) {
                    field_of.insert(result, *field);
                }
            }
            Op::CompositeExtract => {
                let Some(result) = result else {
                    continue;
                };
                let Some(Operand::IdRef(composite)) = instruction.operands.first() else {
                    continue;
                };
                let Some(&composite_type) = id_types.get(composite) else {
                    continue;
                };
                let mut current = canonical_type(&aliases, composite_type);
                let mut last = None;
                for operand in instruction.operands.iter().skip(1) {
                    let Operand::LiteralBit32(index) = operand else {
                        break;
                    };
                    if let Some(member) = struct_member(current, *index, types) {
                        last = Some((current, *index));
                        current = member;
                        continue;
                    }
                    last = None;
                    let Some(next) = element_type(current, types) else {
                        break;
                    };
                    current = next;
                }
                if let Some(field) = last {
                    field_of.insert(result, field);
                }
            }
            Op::CopyObject => {
                let (Some(result), Some(Operand::IdRef(source))) =
                    (result, instruction.operands.first())
                else {
                    continue;
                };
                if let Some(field) = field_of.get(source) {
                    field_of.insert(result, *field);
                }
                if let Some(field) = pointer_field.get(source) {
                    pointer_field.insert(result, *field);
                }
            }
            Op::Bitcast | Op::ConvertUToPtr => {
                let (Some(_), Some(value_type)) = (result, instruction.result_type) else {
                    continue;
                };
                let Some(TypeNode::Pointer {
                    storage: StorageClass::PhysicalStorageBuffer,
                    pointee,
                }) = types.nodes.get(&value_type)
                else {
                    continue;
                };
                let Some(Operand::IdRef(source)) = instruction.operands.first() else {
                    continue;
                };
                let Some(&source_type) = id_types.get(source) else {
                    continue;
                };
                if !address_width(types, canonical_type(&aliases, source_type)) {
                    continue;
                }
                if let Some(&(owner, member)) = field_of.get(source) {
                    member_pointers.insert((owner, member), *pointee);
                }
            }
            _ => {}
        }
    }
    member_pointers
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteTargets {
    Never,
    Push(Vec<u32>),
    Unknown,
}

#[derive(Clone, Debug, Default)]
struct Origin {
    push: std::collections::BTreeSet<u32>,
    unknown: bool,
}

impl Origin {
    fn unknown() -> Self {
        Self {
            push: std::collections::BTreeSet::new(),
            unknown: true,
        }
    }

    fn value() -> Self {
        Self::default()
    }

    fn push(offset: u32) -> Self {
        let mut push = std::collections::BTreeSet::new();
        push.insert(offset);
        Self {
            push,
            unknown: false,
        }
    }

    fn merge(&mut self, other: Self) {
        self.push.extend(other.push);
        self.unknown |= other.unknown;
    }
}

fn physical(capabilities: &[Instruction]) -> bool {
    capabilities.iter().any(|instruction| {
        instruction.class.opcode == Op::Capability
            && matches!(
                instruction.operands.first(),
                Some(Operand::Capability(
                    Capability::PhysicalStorageBufferAddresses
                ))
            )
    })
}

fn memory_writes(opcode: Op) -> bool {
    cooperative::memory_operands(opcode)
        .iter()
        .any(|operand| operand.write && operand.index == 0)
        || matches!(
            opcode,
            Op::Store
                | Op::AtomicStore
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
                | Op::AtomicFAddEXT
                | Op::AtomicFMinEXT
                | Op::AtomicFMaxEXT
                | Op::CopyMemory
                | Op::CopyMemorySized
        )
}

fn all_instructions(module: &rspirv::dr::Module) -> impl Iterator<Item = &Instruction> {
    module.global_inst_iter().chain(
        module
            .functions
            .iter()
            .flat_map(|function| function.all_inst_iter()),
    )
}

struct WriteAnalyzer<'a> {
    types: TypeIndex,
    decorations: DecorationIndex,
    constants: ConstantIndex,
    value_types: HashMap<u32, u32>,
    defs: HashMap<u32, &'a Instruction>,
    stores: HashMap<u32, Vec<u32>>,
    push_vars: HashMap<u32, (u32, u32)>,
    origins: HashMap<u32, Origin>,
    variables: HashMap<u32, Origin>,
    visiting: std::collections::HashSet<u32>,
}

impl<'a> WriteAnalyzer<'a> {
    fn member_offset(&self, structure: u32, member: u32) -> Option<u32> {
        self.decorations
            .member_lit(structure, member, Decoration::Offset)
            .or_else(|| {
                self.decorations
                    .member_id_lit(structure, member, Decoration::OffsetIdEXT)
                    .and_then(|id| self.constants.u32(id))
            })
    }

    fn array_stride(&self, type_id: u32) -> Option<u32> {
        self.decorations
            .lit(type_id, Decoration::ArrayStride)
            .or_else(|| {
                self.decorations
                    .id_lit(type_id, Decoration::ArrayStrideIdEXT)
                    .and_then(|id| self.constants.u32(id))
            })
    }

    fn push_address(&mut self, id: u32) -> Option<u32> {
        let def = *self.defs.get(&id)?;
        match def.class.opcode {
            Op::Variable => {
                let &(_, base) = self.push_vars.get(&id)?;
                if self.decorations.lit(id, Decoration::BankNV).unwrap_or(0) != 0 {
                    return None;
                }
                Some(base)
            }
            Op::AccessChain | Op::InBoundsAccessChain => {
                let base = def.operands.first().and_then(id_ref)?;
                let mut offset = self.push_address(base)?;
                let base_type = self.value_types.get(&base).copied()?;
                let mut current = self.types.pointee(base_type)?;
                for operand in def.operands.iter().skip(1) {
                    let index_id = id_ref(operand)?;
                    let index = self.constants.u32(index_id)?;
                    match self.types.nodes.get(&current)? {
                        TypeNode::Struct { members } => {
                            let member = *members.get(index as usize)?;
                            offset = offset.checked_add(self.member_offset(current, index)?)?;
                            current = member;
                        }
                        TypeNode::Array { element, .. } | TypeNode::RuntimeArray { element } => {
                            let stride = self.array_stride(current)?;
                            offset = offset.checked_add(stride.checked_mul(index)?)?;
                            current = *element;
                        }
                        _ => return None,
                    }
                }
                Some(offset)
            }
            Op::CopyObject => self.push_address(def.operands.first().and_then(id_ref)?),
            _ => None,
        }
    }

    fn variable_origin(&mut self, variable: u32) -> Origin {
        if let Some(origin) = self.variables.get(&variable) {
            return origin.clone();
        }
        if !self.visiting.insert(variable) {
            return Origin::unknown();
        }
        let values = self.stores.get(&variable).cloned().unwrap_or_default();
        let result = if values.is_empty() {
            Origin::unknown()
        } else {
            let mut merged = Origin::value();
            let mut first = true;
            for value in values {
                let origin = self.pointer_origin(value);
                if first {
                    merged = origin;
                    first = false;
                } else {
                    merged.merge(origin);
                }
            }
            merged
        };
        self.visiting.remove(&variable);
        self.variables.insert(variable, result.clone());
        result
    }

    fn pointer_origin(&mut self, id: u32) -> Origin {
        if let Some(origin) = self.origins.get(&id) {
            return origin.clone();
        }
        if !self.visiting.insert(id) {
            return Origin::unknown();
        }
        let result = self.pointer_origin_inner(id);
        self.visiting.remove(&id);
        self.origins.insert(id, result.clone());
        result
    }

    fn pointer_origin_inner(&mut self, id: u32) -> Origin {
        let Some(def) = self.defs.get(&id).copied() else {
            return Origin::unknown();
        };
        match def.class.opcode {
            Op::AccessChain | Op::InBoundsAccessChain => {
                let Some(base) = def.operands.first().and_then(id_ref) else {
                    return Origin::unknown();
                };
                let storage = self
                    .value_types
                    .get(&base)
                    .and_then(|type_id| self.types.pointer_storage(*type_id));
                match storage {
                    Some(StorageClass::PhysicalStorageBuffer) => self.pointer_origin(base),
                    _ => Origin::unknown(),
                }
            }
            Op::PtrAccessChain | Op::InBoundsPtrAccessChain => {
                let Some(base) = def.operands.first().and_then(id_ref) else {
                    return Origin::unknown();
                };
                self.pointer_origin(base)
            }
            Op::CopyObject | Op::Bitcast | Op::ConvertUToPtr | Op::ConvertPtrToU | Op::UConvert => {
                def.operands
                    .first()
                    .and_then(id_ref)
                    .map_or_else(Origin::unknown, |source| self.pointer_origin(source))
            }
            Op::IAdd | Op::ISub | Op::BitwiseOr | Op::BitwiseAnd => {
                let mut merged = Origin::value();
                let mut first = true;
                for operand in def.operands.iter().take(2) {
                    let Some(source) = id_ref(operand) else {
                        return Origin::unknown();
                    };
                    let origin = self.pointer_origin(source);
                    if first {
                        merged = origin;
                        first = false;
                    } else {
                        merged.merge(origin);
                    }
                }
                merged
            }
            Op::Load => {
                let Some(pointer) = def.operands.first().and_then(id_ref) else {
                    return Origin::unknown();
                };
                if let Some(offset) = self.push_address(pointer) {
                    return Origin::push(offset);
                }
                let storage = self
                    .value_types
                    .get(&pointer)
                    .and_then(|type_id| self.types.pointer_storage(*type_id));
                match storage {
                    Some(StorageClass::Function | StorageClass::Private) => {
                        self.variable_origin(pointer)
                    }
                    _ => Origin::unknown(),
                }
            }
            Op::Phi => {
                let mut merged: Option<Origin> = None;
                for pair in def.operands.chunks(2) {
                    let Some(value) = pair.first().and_then(id_ref) else {
                        return Origin::unknown();
                    };
                    let origin = self.pointer_origin(value);
                    match merged.as_mut() {
                        Some(existing) => existing.merge(origin),
                        None => merged = Some(origin),
                    }
                }
                merged.unwrap_or_else(Origin::unknown)
            }
            Op::Select => {
                let mut merged: Option<Origin> = None;
                for operand in def.operands.iter().skip(1).take(2) {
                    let Some(value) = id_ref(operand) else {
                        return Origin::unknown();
                    };
                    let origin = self.pointer_origin(value);
                    match merged.as_mut() {
                        Some(existing) => existing.merge(origin),
                        None => merged = Some(origin),
                    }
                }
                merged.unwrap_or_else(Origin::unknown)
            }
            Op::Constant
            | Op::ConstantNull
            | Op::ConstantTrue
            | Op::ConstantFalse
            | Op::SpecConstant
            | Op::ConstantComposite => Origin::value(),
            _ => Origin::unknown(),
        }
    }
}

pub fn write_targets(words: &[u32]) -> WriteTargets {
    let Ok(analysis) = load_analysis_module(words) else {
        return WriteTargets::Unknown;
    };
    if analysis.edits.altered_function || analysis.edits.altered_semantics {
        return WriteTargets::Unknown;
    }
    let edits = analysis.edits;
    let module = analysis.module;
    if !physical(&module.capabilities) {
        return WriteTargets::Never;
    }
    let types = TypeIndex::collect(&module);
    let decorations = DecorationIndex::collect(&module);
    let constants = ConstantIndex::collect(&module, &decorations);
    let value_types = crate::rewrite::value_types(&module);
    for raw in edits.raw().instructions.values() {
        let Some(word_index) = crate::raw::write_pointer_word(raw.opcode) else {
            continue;
        };
        let Some(pointer) = raw.words.get(word_index).copied() else {
            return WriteTargets::Unknown;
        };
        let Some(pointer_type) = value_types.get(&pointer).copied() else {
            return WriteTargets::Unknown;
        };
        match types.pointer_storage(pointer_type) {
            Some(StorageClass::PhysicalStorageBuffer) => return WriteTargets::Unknown,
            Some(_) => {}
            None => return WriteTargets::Unknown,
        }
    }
    let mut defs: HashMap<u32, &Instruction> = HashMap::new();
    let mut stores: HashMap<u32, Vec<u32>> = HashMap::new();
    for instruction in all_instructions(&module) {
        if let Some(result_id) = instruction.result_id {
            defs.insert(result_id, instruction);
        }
        if instruction.class.opcode == Op::Store
            && let (Some(pointer), Some(value)) = (
                instruction.operands.first().and_then(id_ref),
                instruction.operands.get(1).and_then(id_ref),
            )
        {
            stores.entry(pointer).or_default().push(value);
        }
    }
    let mut push_vars = HashMap::new();
    for (&variable, &(pointer_type, storage)) in &types.variables {
        if storage != StorageClass::PushConstant {
            continue;
        }
        let Some(pointee) = types.pointee(pointer_type) else {
            continue;
        };
        let base = decorations
            .lit(variable, Decoration::MemberOffsetNV)
            .unwrap_or(0);
        push_vars.insert(variable, (pointee, base));
    }
    let mut analyzer = WriteAnalyzer {
        types,
        decorations,
        constants,
        value_types,
        defs,
        stores,
        push_vars,
        origins: HashMap::new(),
        variables: HashMap::new(),
        visiting: std::collections::HashSet::new(),
    };
    let mut offsets = std::collections::BTreeSet::new();
    let mut any_write = false;
    for instruction in all_instructions(&module) {
        if !memory_writes(instruction.class.opcode) {
            continue;
        }
        let Some(pointer) = instruction.operands.first().and_then(id_ref) else {
            return WriteTargets::Unknown;
        };
        let Some(pointer_type) = analyzer.value_types.get(&pointer).copied() else {
            return WriteTargets::Unknown;
        };
        match analyzer.types.pointer_storage(pointer_type) {
            Some(StorageClass::PhysicalStorageBuffer) => {}
            Some(_) => continue,
            None => return WriteTargets::Unknown,
        }
        any_write = true;
        let origin = analyzer.pointer_origin(pointer);
        if origin.unknown || origin.push.is_empty() {
            return WriteTargets::Unknown;
        }
        offsets.extend(origin.push);
    }
    if !any_write {
        return WriteTargets::Never;
    }
    if offsets.is_empty() {
        return WriteTargets::Unknown;
    }
    WriteTargets::Push(offsets.into_iter().collect())
}
