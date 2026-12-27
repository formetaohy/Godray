use std::collections::HashMap;

use rspirv::dr::{Instruction, Operand};
use rspirv::spirv::{Capability, Decoration, Op, StorageClass};

use crate::cooperative;
use crate::rewrite::{ConstantIndex, DecorationIndex, TypeIndex, TypeNode, load_analysis_module};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PointerPattern {
    Pointer {
        target: u32,
    },
    Struct(Vec<(u32, PointerPattern)>),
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
                (!fields.is_empty()).then_some(PointerPattern::Struct(fields))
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BdaUse {
    Never,
    Writes,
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

fn writes_to_pointer(opcode: Op) -> bool {
    cooperative::memory_operands(opcode)
        .iter()
        .any(|operand| operand.write && operand.index == 0)
        || matches!(
            opcode,
            Op::Store
                | Op::AtomicLoad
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

fn storage_of(types: &HashMap<u32, u32>, values: &HashMap<u32, u32>, id: u32) -> Option<u32> {
    let value_type = values.get(&id).copied()?;
    types.get(&value_type).copied()
}

fn storage_bits(pointer: &Instruction) -> Option<u32> {
    match pointer.operands.first() {
        Some(Operand::StorageClass(storage)) => Some(*storage as u32),
        _ => None,
    }
}

fn all_instructions(module: &rspirv::dr::Module) -> impl Iterator<Item = &Instruction> {
    module.global_inst_iter().chain(
        module
            .functions
            .iter()
            .flat_map(|function| function.all_inst_iter()),
    )
}

pub fn classify(words: &[u32]) -> BdaUse {
    let Ok(analysis) = load_analysis_module(words) else {
        return BdaUse::Writes;
    };
    if analysis.edits.altered_function || analysis.edits.altered_semantics {
        return BdaUse::Writes;
    }
    let module = analysis.module;
    if !physical(&module.capabilities) {
        return BdaUse::Never;
    }
    let mut types: HashMap<u32, u32> = HashMap::new();
    let mut values: HashMap<u32, u32> = HashMap::new();
    for instruction in all_instructions(&module) {
        if instruction.class.opcode == Op::TypePointer
            && let Some(id) = instruction.result_id
        {
            match storage_bits(instruction) {
                Some(bits) => {
                    types.insert(id, bits);
                }
                None => {
                    types.insert(id, u32::MAX);
                }
            }
        }
        if let (Some(id), Some(value_type)) = (instruction.result_id, instruction.result_type) {
            values.insert(id, value_type);
        }
    }
    let physical_bits = StorageClass::PhysicalStorageBuffer as u32;
    for instruction in analysis.edits.raw().instructions.values() {
        let Some(word_index) = crate::raw::write_pointer_word(instruction.opcode) else {
            continue;
        };
        let Some(pointer) = instruction.words.get(word_index).copied() else {
            return BdaUse::Writes;
        };
        match storage_of(&types, &values, pointer) {
            Some(bits) if bits == physical_bits => return BdaUse::Writes,
            Some(bits) if bits != u32::MAX => {}
            _ => return BdaUse::Writes,
        }
    }
    for instruction in all_instructions(&module) {
        if !writes_to_pointer(instruction.class.opcode) {
            continue;
        }
        let Some(Operand::IdRef(pointer)) = instruction.operands.first() else {
            return BdaUse::Writes;
        };
        match storage_of(&types, &values, *pointer) {
            Some(bits) if bits == physical_bits => return BdaUse::Writes,
            Some(bits) if bits != u32::MAX => {}
            _ => return BdaUse::Writes,
        }
    }
    BdaUse::Never
}
