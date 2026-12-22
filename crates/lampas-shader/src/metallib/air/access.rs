use std::collections::{BTreeSet, HashMap};

use crate::access::{AccessSet, Binding, BindingClass};

use super::interface::{self, Access};
use super::ir::{Instruction, Module, Type};

fn pointer_address_space(module: &Module, body: &super::ir::FunctionBody, id: u32) -> Option<u32> {
    let ty = module.value_type(Some(body), id)?;
    match module.types.get(ty as usize)? {
        Type::Pointer { address_space } => Some(*address_space),
        Type::TypedPointer { address_space, .. } => Some(*address_space),
        _ => None,
    }
}

fn add_origins(
    origins: &mut HashMap<u32, BTreeSet<u32>>,
    id: u32,
    incoming: impl IntoIterator<Item = u32>,
) -> bool {
    let entry = origins.entry(id).or_default();
    let before = entry.len();
    entry.extend(incoming);
    entry.len() != before
}

fn origins_of(origins: &HashMap<u32, BTreeSet<u32>>, id: u32) -> Vec<u32> {
    origins
        .get(&id)
        .map(|entries| entries.iter().copied().collect())
        .unwrap_or_default()
}

pub(crate) fn access(module: &Module, function: &str) -> Option<AccessSet> {
    let interface = interface::parse(module);
    let entry = interface.by_name(function)?;
    let body = module.function_body(entry.global_index)?;
    let module_count = module.module_value_count();
    let mut bindings: HashMap<u32, Binding> = HashMap::new();
    let mut origins: HashMap<u32, BTreeSet<u32>> = HashMap::new();
    let mut reads = BTreeSet::new();
    let mut writes = BTreeSet::new();
    for argument in &entry.arguments {
        let Some(location) = argument.location_index else {
            continue;
        };
        match argument.kind.as_str() {
            "air.buffer" | "air.constant" | "air.indirect_buffer" | "air.indirect_constant" => {
                if argument.address_space == Some(3) {
                    continue;
                }
                let binding = Binding::new(BindingClass::Buffer, 0, location);
                bindings.insert(argument.param_index, binding);
                origins.insert(
                    module_count + argument.param_index,
                    BTreeSet::from([argument.param_index]),
                );
            }
            "air.texture" | "air.texture_buffer" => {
                let binding = Binding::new(BindingClass::Texture, 0, location);
                match argument.access {
                    Access::Write => {
                        writes.insert(binding);
                    }
                    Access::ReadWrite => {
                        reads.insert(binding);
                        writes.insert(binding);
                    }
                    Access::Read | Access::Sample | Access::None => {
                        reads.insert(binding);
                    }
                }
            }
            _ => {}
        }
    }
    let mut incomplete = false;
    for _ in 0..32 {
        let mut changed = false;
        for (index, instruction) in body.instructions.iter().enumerate() {
            let result = body.instruction_values.get(index).copied().flatten();
            match instruction {
                Instruction::Gep { operands, .. } => {
                    if let Some(result) = result
                        && let Some(base) = operands.first()
                    {
                        let incoming = origins_of(&origins, *base);
                        changed |= add_origins(&mut origins, result, incoming);
                    }
                }
                Instruction::Cast {
                    operand, result_ty, ..
                } => {
                    if let Some(result) = result
                        && module.types.get(*result_ty as usize).is_some_and(|ty| {
                            matches!(ty, Type::Pointer { .. } | Type::TypedPointer { .. })
                        })
                    {
                        let incoming = origins_of(&origins, *operand);
                        changed |= add_origins(&mut origins, result, incoming);
                    }
                }
                Instruction::Phi { incoming, .. } => {
                    if let Some(result) = result {
                        let values: Vec<u32> = incoming
                            .iter()
                            .flat_map(|(value, _)| origins_of(&origins, *value))
                            .collect();
                        changed |= add_origins(&mut origins, result, values);
                    }
                }
                Instruction::Select {
                    true_value,
                    false_value,
                    ..
                } => {
                    if let Some(result) = result {
                        let mut values = origins_of(&origins, *true_value);
                        values.extend(origins_of(&origins, *false_value));
                        changed |= add_origins(&mut origins, result, values);
                    }
                }
                _ => {}
            }
        }
        if !changed {
            break;
        }
    }
    for (index, instruction) in body.instructions.iter().enumerate() {
        let record = |pointer: u32, target: &mut BTreeSet<Binding>, incomplete: &mut bool| {
            let origins = origins_of(&origins, pointer);
            if origins.is_empty() {
                if pointer_address_space(module, body, pointer) == Some(1) {
                    *incomplete = true;
                }
                return;
            }
            for param in origins {
                if let Some(binding) = bindings.get(&param) {
                    target.insert(*binding);
                }
            }
        };
        match instruction {
            Instruction::Load { pointer, .. } => {
                record(*pointer, &mut reads, &mut incomplete);
                if let Some(result) = body.instruction_values.get(index).copied().flatten()
                    && module
                        .types
                        .get(module.value_type(Some(body), result).unwrap_or(u32::MAX) as usize)
                        .is_some_and(|ty| {
                            matches!(ty, Type::Pointer { .. } | Type::TypedPointer { .. })
                        })
                {
                    let incoming = origins_of(&origins, *pointer);
                    add_origins(&mut origins, result, incoming);
                }
            }
            Instruction::Store { pointer, .. }
            | Instruction::CmpXchg { pointer, .. }
            | Instruction::AtomicRmw { pointer, .. } => {
                record(*pointer, &mut writes, &mut incomplete);
            }
            Instruction::Call { args, .. } | Instruction::Invoke { args, .. } => {
                for arg in args {
                    if !origins_of(&origins, *arg).is_empty() {
                        incomplete = true;
                    }
                }
            }
            Instruction::CallBr { args, .. } => {
                for arg in args {
                    if !origins_of(&origins, *arg).is_empty() {
                        incomplete = true;
                    }
                }
            }
            _ => {}
        }
    }
    Some(AccessSet {
        reads,
        writes,
        read_ranges: BTreeSet::new(),
        write_ranges: BTreeSet::new(),
        heap_reads: BTreeSet::new(),
        heap_writes: BTreeSet::new(),
        elements: std::collections::BTreeMap::new(),
        complete: !incomplete,
    })
}
