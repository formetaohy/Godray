use crate::error::{Error, Result};

use super::ir::*;

fn unsupported(message: impl Into<String>) -> Error {
    Error::MetallibUnsupported(message.into())
}

fn map_u64<F: Fn(u32) -> u32>(value: &mut u64, map: &F) -> Result<()> {
    let id = u32::try_from(*value).map_err(|_| unsupported("value id exceeds u32"))?;
    *value = u64::from(map(id));
    Ok(())
}

impl Constant {
    pub(crate) fn map_ids<F: Fn(u32) -> u32>(&mut self, map: &F) -> Result<()> {
        match self {
            Constant::Aggregate { elements } => {
                for element in elements {
                    map_u64(element, map)?;
                }
            }
            Constant::Binop { operands, .. } | Constant::Cmp { operands, .. } => {
                for operand in operands {
                    map_u64(operand, map)?;
                }
            }
            Constant::Unop { operand, .. }
            | Constant::Cast { operand, .. }
            | Constant::DsoLocalEquivalent { value: operand }
            | Constant::NoCfi { value: operand } => map_u64(operand, map)?,
            Constant::Gep { operands, .. } => {
                for operand in operands {
                    map_u64(operand, map)?;
                }
            }
            Constant::Select { operands }
            | Constant::InsertElement { operands }
            | Constant::ShuffleVector { operands } => {
                for operand in operands {
                    map_u64(operand, map)?;
                }
            }
            Constant::ExtractElement { vector, index } => {
                map_u64(vector, map)?;
                map_u64(index, map)?;
            }
            Constant::BlockAddress { function, block } => {
                map_u64(function, map)?;
                map_u64(block, map)?;
            }
            Constant::Undef
            | Constant::Poison
            | Constant::Null
            | Constant::Integer { .. }
            | Constant::WideInteger { .. }
            | Constant::Float { .. }
            | Constant::Data { .. }
            | Constant::ZeroString { .. }
            | Constant::InlineAsm { .. }
            | Constant::Other => {}
        }
        Ok(())
    }
}

impl Instruction {
    pub(crate) fn map_ids<F: Fn(u32) -> u32>(&mut self, map: &F) -> Result<()> {
        match self {
            Instruction::Binop { operands, .. } => {
                operands[0] = map(operands[0]);
                operands[1] = map(operands[1]);
            }
            Instruction::Unop { operand, .. } => *operand = map(*operand),
            Instruction::Cast { operand, .. } => *operand = map(*operand),
            Instruction::Gep { operands, .. } => {
                for operand in operands {
                    *operand = map(*operand);
                }
            }
            Instruction::ExtractValue { aggregate, .. } => *aggregate = map(*aggregate),
            Instruction::InsertValue {
                aggregate,
                inserted,
                ..
            } => {
                *aggregate = map(*aggregate);
                *inserted = map(*inserted);
            }
            Instruction::Select {
                cond,
                true_value,
                false_value,
                ..
            } => {
                *cond = map(*cond);
                *true_value = map(*true_value);
                *false_value = map(*false_value);
            }
            Instruction::ExtractElement { vector, index, .. } => {
                *vector = map(*vector);
                *index = map(*index);
            }
            Instruction::InsertElement {
                vector,
                element,
                index,
                ..
            } => {
                *vector = map(*vector);
                *element = map(*element);
                *index = map(*index);
            }
            Instruction::ShuffleVector {
                first,
                second,
                mask,
                ..
            } => {
                *first = map(*first);
                *second = map(*second);
                *mask = map(*mask);
            }
            Instruction::Cmp { operands, .. } => {
                operands[0] = map(operands[0]);
                operands[1] = map(operands[1]);
            }
            Instruction::Ret { operand } => {
                if let Some(operand) = operand {
                    *operand = map(*operand);
                }
            }
            Instruction::Br { condition, .. } => {
                if let Some(condition) = condition {
                    *condition = map(*condition);
                }
            }
            Instruction::Switch {
                condition, cases, ..
            } => {
                *condition = map(*condition);
                for (value, _) in cases {
                    *value = map(*value);
                }
            }
            Instruction::IndirectBr { address, .. } => *address = map(*address),
            Instruction::Invoke {
                callee,
                args,
                varargs,
                ..
            } => {
                *callee = map(*callee);
                for arg in args {
                    *arg = map(*arg);
                }
                for arg in varargs {
                    *arg = map(*arg);
                }
            }
            Instruction::Resume { operand } => *operand = map(*operand),
            Instruction::Phi { incoming, .. } => {
                for (value, _) in incoming {
                    *value = map(*value);
                }
            }
            Instruction::LandingPad { clauses, .. } => {
                for (_, value) in clauses {
                    *value = map(*value);
                }
            }
            Instruction::Alloca { size, .. } => {
                if let Ok(id) = u32::try_from(*size)
                    && id < 1 << 20
                {
                    let mapped = map(id);
                    *size = u64::from(mapped);
                }
            }
            Instruction::Load { pointer, .. } => *pointer = map(*pointer),
            Instruction::Store { value, pointer, .. } => {
                *value = map(*value);
                *pointer = map(*pointer);
            }
            Instruction::CmpXchg {
                pointer,
                comparison,
                value,
                ..
            } => {
                *pointer = map(*pointer);
                *comparison = map(*comparison);
                *value = map(*value);
            }
            Instruction::AtomicRmw { pointer, value, .. } => {
                *pointer = map(*pointer);
                *value = map(*value);
            }
            Instruction::Call {
                callee,
                args,
                varargs,
                ..
            } => {
                *callee = map(*callee);
                for arg in args {
                    *arg = map(*arg);
                }
                for arg in varargs {
                    *arg = map(*arg);
                }
            }
            Instruction::CallBr { callee, args, .. } => {
                *callee = map(*callee);
                for arg in args {
                    *arg = map(*arg);
                }
            }
            Instruction::VaArg { list, .. } => *list = map(*list),
            Instruction::Freeze { operand, .. } => *operand = map(*operand),
            Instruction::CatchPad { parent, args, .. } => {
                *parent = map(*parent);
                for arg in args {
                    *arg = map(*arg);
                }
            }
            Instruction::CleanupRet { pad, .. } => *pad = map(*pad),
            Instruction::CatchRet { pad, .. } => *pad = map(*pad),
            Instruction::CatchSwitch { parent, .. } => *parent = map(*parent),
            Instruction::BitInsert { operands, .. } => {
                operands[0] = map(operands[0]);
                operands[1] = map(operands[1]);
                operands[2] = map(operands[2]);
            }
            Instruction::BitExtract { operands, .. } => {
                operands[0] = map(operands[0]);
                operands[1] = map(operands[1]);
            }
            Instruction::Fence { .. } | Instruction::Unreachable | Instruction::Unknown { .. } => {}
        }
        Ok(())
    }
}

impl FunctionBody {
    pub fn map_ids<F: Fn(u32) -> u32>(&mut self, map: &F) -> Result<()> {
        self.slot = map(self.slot);
        for entry in &mut self.local_constants {
            entry.constant.map_ids(map)?;
        }
        for instruction in &mut self.instructions {
            instruction.map_ids(map)?;
        }
        for value in self.instruction_values.iter_mut().flatten() {
            *value = map(*value);
        }
        for (id, _) in &mut self.value_names {
            *id = map(*id);
        }
        Ok(())
    }

    pub fn local_type(&self, module_count: u32, id: u32) -> Option<u32> {
        let index = id.checked_sub(module_count)? as usize;
        self.local_types.get(index).copied()
    }
}

impl Module {
    pub fn remap_value_ids<F: Fn(u32) -> u32>(&mut self, map: F) -> Result<()> {
        for entry in &mut self.constants {
            entry.constant.map_ids(&map)?;
        }
        for global in &mut self.globals {
            if let Some(init) = global.initializer.as_mut() {
                map_u64(init, &map)?;
            }
            map_u64(&mut global.aliasee, &map)?;
        }
        for item in &mut self.metadata.items {
            if let MetadataItem::Value { value, .. } = item {
                *value = map(*value);
            }
        }
        for body in &mut self.functions {
            body.map_ids(&map)?;
        }
        Ok(())
    }

    pub fn append_global(&mut self, global: GlobalValue) -> Result<u32> {
        let old_globals = self.globals.len() as u32;
        self.remap_value_ids(|id| if id < old_globals { id } else { id + 1 })?;
        let id = old_globals;
        let type_id = global.type_id;
        let address_space = global.address_space;
        let kind = global.kind;
        self.globals.push(global);
        self.value_kinds
            .insert(id as usize, ValueKind::Global(id as usize));
        let pointer = self.ensure_type(Type::TypedPointer {
            pointee: type_id,
            address_space: if kind == GlobalKind::Variable {
                address_space
            } else {
                0
            },
        });
        self.value_types.insert(id as usize, pointer);
        let module_count = self.module_value_count();
        for body in &mut self.functions {
            body.first_local = module_count;
        }
        Ok(id)
    }

    pub fn append_constants(&mut self, entries: Vec<ConstantEntry>) -> Result<u32> {
        let count = entries.len() as u32;
        if count == 0 {
            return Ok(self.module_value_count());
        }
        let old_count = self.module_value_count();
        self.remap_value_ids(|id| if id >= old_count { id + count } else { id })?;
        let first = self.constants.len() as u32 + self.globals.len() as u32;
        for entry in entries {
            self.value_kinds
                .push(ValueKind::Constant(entry.constant.clone()));
            self.value_types.push(entry.ty);
            self.constants.push(entry);
        }
        let module_count = self.module_value_count();
        for body in &mut self.functions {
            body.first_local = module_count;
        }
        Ok(first)
    }

    pub fn add_module_constant(&mut self, ty: u32, constant: Constant) -> Result<u32> {
        if let Some(index) = self
            .constants
            .iter()
            .position(|entry| entry.ty == ty && entry.constant == constant)
        {
            return Ok((self.globals.len() + index) as u32);
        }
        let first = self.append_constants(vec![ConstantEntry { ty, constant }])?;
        Ok(first)
    }

    pub fn i32_constant(&mut self, value: i64) -> Result<u32> {
        let ty = self.ensure_type(Type::Integer(32));
        self.add_module_constant(ty, Constant::Integer { value, width: 32 })
    }

    pub fn append_parameters(&mut self, global_index: usize, params: Vec<u32>) -> Result<Vec<u32>> {
        if params.is_empty() {
            return Ok(Vec::new());
        }
        let global = self
            .globals
            .get(global_index)
            .cloned()
            .ok_or_else(|| unsupported("function global is missing"))?;
        let old_type = self
            .types
            .get(global.type_id as usize)
            .cloned()
            .ok_or_else(|| unsupported("function type is missing"))?;
        let Type::Function {
            vararg,
            result,
            params: mut old_params,
        } = old_type
        else {
            return Err(unsupported("function global type is not a function type"));
        };
        let old_args = old_params.len() as u32;
        let new_params = params.len() as u32;
        let arg_types = params.clone();
        old_params.extend(params);
        let new_type = self.ensure_type(Type::Function {
            vararg,
            result,
            params: old_params,
        });
        self.globals[global_index].type_id = new_type;
        let module_count = self.module_value_count();
        let cutoff = module_count + old_args;
        let body = self
            .functions
            .iter_mut()
            .find(|body| body.slot as usize == global_index)
            .ok_or_else(|| unsupported("function definition is missing"))?;
        body.map_ids(&|id| if id >= cutoff { id + new_params } else { id })?;
        let insert_at = old_args as usize;
        for (offset, ty) in arg_types.into_iter().enumerate() {
            body.local_types.insert(insert_at + offset, ty);
            body.local_kinds
                .insert(insert_at + offset, ValueKind::Argument);
        }
        body.first_local = module_count;
        Ok((0..new_params).map(|offset| cutoff + offset).collect())
    }

    pub fn i32_metadata(&mut self, constant: u32) -> MdRef {
        let ty = self
            .types
            .iter()
            .position(|ty| matches!(ty, Type::Integer(32)))
            .unwrap_or(0) as u32;
        if let Some(index) = self.metadata.items.iter().position(|item| {
            matches!(item, MetadataItem::Value { ty: value_ty, value } if *value_ty == ty && *value == constant)
        }) {
            return MdRef::Item(index as u32);
        }
        MdRef::Item(self.metadata.value(ty, constant))
    }

    pub fn metadata_string(&mut self, text: &str) -> MdRef {
        MdRef::String(self.metadata.string_id(text))
    }

    pub fn entry_argument_node(&self, function: &str) -> Option<usize> {
        for (name, named) in &self.metadata.named {
            if !matches!(
                name.as_str(),
                "air.kernel"
                    | "air.vertex"
                    | "air.fragment"
                    | "air.mesh"
                    | "air.object"
                    | "air.tile"
            ) {
                continue;
            }
            for operand in named {
                let MdRef::Item(entry_index) = operand else {
                    continue;
                };
                let Some(MetadataItem::Node { operands, .. }) =
                    self.metadata.items.get(*entry_index as usize)
                else {
                    continue;
                };
                if operands.len() < 3 {
                    continue;
                }
                let Some(MetadataItem::Value { value, .. }) = self.metadata.resolve(operands[0])
                else {
                    continue;
                };
                let matches_function = self
                    .globals
                    .get(*value as usize)
                    .is_some_and(|global| global.name == function);
                if matches_function && let MdRef::Item(arguments) = operands[2] {
                    return Some(arguments as usize);
                }
            }
        }
        None
    }
}
