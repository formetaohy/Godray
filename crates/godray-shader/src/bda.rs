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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReferenceLayout {
    layouts: HashMap<u32, PointerPattern>,
    push: Vec<PointerPattern>,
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
        let mut builder = PatternBuilder {
            types: &types,
            decorations: &decorations,
            constants: &constants,
            layouts: HashMap::new(),
            active: Vec::new(),
        };
        let mut push = Vec::new();
        for &(variable_type, storage) in types.variables.values() {
            if storage != StorageClass::PushConstant {
                continue;
            }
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
        }
        Some(Self {
            layouts: builder.layouts,
            push,
        })
    }

    pub fn layout(&self, target: u32) -> Option<&PointerPattern> {
        self.layouts.get(&target)
    }

    pub fn push(&self) -> &[PointerPattern] {
        &self.push
    }
}

struct PatternBuilder<'a> {
    types: &'a TypeIndex,
    decorations: &'a DecorationIndex,
    constants: &'a ConstantIndex,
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
                    let Some(child) = self.ensure(*member) else {
                        continue;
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
