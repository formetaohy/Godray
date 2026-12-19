use crate::error::{Error, Result};

use super::ir::*;

const NEW_RESULT: u32 = 0x8000_0000;

fn unsupported(message: impl Into<String>) -> Error {
    Error::MetallibUnsupported(message.into())
}

pub struct PendingInstruction {
    pub instruction: Instruction,
    pub result_ty: Option<u32>,
}

#[derive(Default)]
pub struct Code {
    pub items: Vec<PendingInstruction>,
}

impl Code {
    pub fn new() -> Self {
        Code::default()
    }

    fn marker(&self) -> u32 {
        let ordinal = self
            .items
            .iter()
            .filter(|item| item.result_ty.is_some())
            .count() as u32;
        NEW_RESULT | ordinal
    }

    pub fn add(&mut self, instruction: Instruction, result_ty: Option<u32>) -> u32 {
        let marker = if result_ty.is_some() {
            self.marker()
        } else {
            0
        };
        self.items.push(PendingInstruction {
            instruction,
            result_ty,
        });
        marker
    }

    pub fn void(&mut self, instruction: Instruction) {
        let _ = self.add(instruction, None);
    }

    pub fn gep(&mut self, pointee_ty: u32, result_ty: u32, base: u32, indices: &[u32]) -> u32 {
        let mut operands = vec![base];
        operands.extend_from_slice(indices);
        self.add(
            Instruction::Gep {
                flags: 1,
                pointee_ty,
                result_type: result_ty,
                operands,
            },
            Some(result_ty),
        )
    }

    pub fn load(&mut self, result_ty: u32, pointer: u32) -> u32 {
        self.add(
            Instruction::Load {
                result_ty,
                pointer,
                alignment: 3,
                volatile: false,
                ordering: 0,
                syncscope: 0,
            },
            Some(result_ty),
        )
    }

    pub fn load_aligned(&mut self, result_ty: u32, pointer: u32, alignment: u64) -> u32 {
        self.add(
            Instruction::Load {
                result_ty,
                pointer,
                alignment,
                volatile: false,
                ordering: 0,
                syncscope: 0,
            },
            Some(result_ty),
        )
    }

    pub fn store(&mut self, value: u32, pointer: u32) {
        self.store_aligned(value, pointer, 3);
    }

    pub fn store_aligned(&mut self, value: u32, pointer: u32, alignment: u64) {
        self.void(Instruction::Store {
            value,
            pointer,
            alignment,
            volatile: false,
            ordering: 0,
            syncscope: 0,
        });
    }

    pub fn extract_value(&mut self, aggregate: u32, indices: &[u64], result_ty: u32) -> u32 {
        self.add(
            Instruction::ExtractValue {
                aggregate,
                indices: indices.to_vec(),
                result_ty,
            },
            Some(result_ty),
        )
    }

    pub fn binop(&mut self, kind: BinopKind, result_ty: u32, lhs: u32, rhs: u32) -> u32 {
        self.add(
            Instruction::Binop {
                kind,
                flags: 0,
                result_type: result_ty,
                operands: [lhs, rhs],
            },
            Some(result_ty),
        )
    }

    pub fn cmp(
        &mut self,
        predicate: u64,
        operand_ty: u32,
        lhs: u32,
        rhs: u32,
        result_ty: u32,
        floating: bool,
    ) -> u32 {
        self.add(
            Instruction::Cmp {
                predicate,
                flags: 0,
                operands: [lhs, rhs],
                operand_ty,
                result_ty,
                floating,
            },
            Some(result_ty),
        )
    }

    pub fn cast(&mut self, opcode: u64, result_ty: u32, operand: u32) -> u32 {
        self.add(
            Instruction::Cast {
                opcode,
                flags: 0,
                source_ty: 0,
                operand,
                result_ty,
            },
            Some(result_ty),
        )
    }

    pub fn select(&mut self, cond: u32, true_value: u32, false_value: u32, result_ty: u32) -> u32 {
        self.add(
            Instruction::Select {
                cond,
                true_value,
                false_value,
                result_ty,
                flags: 0,
            },
            Some(result_ty),
        )
    }

    pub fn extract_element(&mut self, vector: u32, index: u32, result_ty: u32) -> u32 {
        self.add(
            Instruction::ExtractElement {
                vector,
                index,
                result_ty,
            },
            Some(result_ty),
        )
    }

    pub fn call(
        &mut self,
        function_ty: u32,
        callee: u32,
        args: Vec<u32>,
        result_ty: Option<u32>,
    ) -> u32 {
        self.add(
            Instruction::Call {
                calling_convention: 0,
                tail_kind: 0,
                fast_math: 0,
                function_ty,
                callee,
                args,
                varargs: Vec::new(),
            },
            result_ty,
        )
    }

    pub fn alloca(&mut self, allocated_ty: u32, size_ty: u32, size: u32, result_ty: u32) -> u32 {
        self.add(
            Instruction::Alloca {
                ty: allocated_ty,
                size_ty,
                size: u64::from(size),
                alignment: 3,
                in_alloca: false,
                swift_error: false,
                address_space: 0,
                result_ty,
            },
            Some(result_ty),
        )
    }
}

pub struct BodyEditor<'a> {
    pub module: &'a mut Module,
    pub global_index: usize,
}

impl<'a> BodyEditor<'a> {
    pub fn new(module: &'a mut Module, global_index: usize) -> Result<Self> {
        let global = module
            .globals
            .get(global_index)
            .ok_or_else(|| unsupported("function global is missing"))?;
        if module.function_body(global_index).is_none() {
            return Err(unsupported("function body is missing"));
        }
        let Some(Type::Function { .. }) = module.types.get(global.type_id as usize) else {
            return Err(unsupported("function global type is not a function type"));
        };
        Ok(BodyEditor {
            module,
            global_index,
        })
    }

    pub fn module_count(&self) -> u32 {
        self.module.module_value_count()
    }

    pub fn insert(&mut self, index: usize, code: Code) -> Result<Vec<u32>> {
        let module_count = self.module_count();
        let body = self
            .module
            .function_body_mut(self.global_index)
            .ok_or_else(|| unsupported("function body is missing"))?;
        if index > body.instructions.len() {
            return Err(unsupported("instruction insertion index is out of range"));
        }
        let threshold = body
            .instruction_values
            .iter()
            .skip(index)
            .find_map(|value| *value)
            .unwrap_or(module_count + body.local_types.len() as u32);
        let result_count = code
            .items
            .iter()
            .filter(|item| item.result_ty.is_some())
            .count() as u32;
        if result_count > 0 {
            body.map_ids(&|id| {
                if id >= threshold {
                    id + result_count
                } else {
                    id
                }
            })?;
        }
        let mut results = Vec::new();
        let mut local_index = (threshold - module_count) as usize;
        let mut ordinal = 0u32;
        for (position, pending) in (index..).zip(code.items) {
            let mut instruction = pending.instruction;
            instruction.map_ids(&|id| {
                if id >= NEW_RESULT {
                    threshold + (id - NEW_RESULT)
                } else if id >= threshold {
                    id + result_count
                } else {
                    id
                }
            })?;
            let aligned = body.instruction_sources.len() == body.instructions.len();
            if aligned {
                body.instruction_sources.insert(position, None);
            }
            body.instructions.insert(position, instruction);
            if let Some(ty) = pending.result_ty {
                let value = threshold + ordinal;
                ordinal += 1;
                body.instruction_values.insert(position, Some(value));
                body.local_types.insert(local_index, ty);
                body.local_kinds.insert(local_index, ValueKind::Instruction);
                local_index += 1;
                results.push(value);
            } else {
                body.instruction_values.insert(position, None);
            }
        }
        Ok(results)
    }
}
