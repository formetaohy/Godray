use std::collections::BTreeSet;

use crate::access::{AccessSet, Binding, BindingClass};

use super::mnemonics::mnemonic;
use super::operand::parse_instruction;
use super::trace::{Container, parse_instructions};

const OPERAND_TYPE_RESOURCE: u32 = 7;
const OPERAND_TYPE_CONSTANT_BUFFER: u32 = 8;
const OPERAND_TYPE_UNORDERED_ACCESS_VIEW: u32 = 30;

fn is_write(name: &str) -> bool {
    name.starts_with("store_") || name.starts_with("atomic_") || name.starts_with("imm_atomic_")
}

fn register_of(operand: &super::operand::Operand) -> Option<u32> {
    operand.index.first().copied().flatten()
}

pub(crate) fn access(code: &[u8]) -> Option<AccessSet> {
    let container = Container::parse(code).ok()?;
    let data = container
        .chunks
        .iter()
        .find(|(id, _)| id == b"SHEX" || id == b"SHDR")?
        .1
        .clone();
    let (words, remainder) = data.as_chunks::<4>();
    if !remainder.is_empty() {
        return None;
    }
    let tokens: Vec<u32> = words.iter().map(|word| u32::from_le_bytes(*word)).collect();
    if tokens.len() < 2 {
        return None;
    }
    let major = (tokens[0] >> 4) & 0xf;
    let minor = tokens[0] & 0xf;
    if major < 4 {
        return Some(AccessSet::unknown());
    }
    if major == 5 && minor >= 1 {
        return Some(AccessSet::unknown());
    }
    let instructions = parse_instructions(&tokens).ok()?;
    let mut reads = BTreeSet::new();
    let mut writes = BTreeSet::new();
    let mut complete = true;
    for instruction in &instructions {
        let name = mnemonic(instruction.opcode);
        if name.starts_with("dcl_") || name == "customdata" {
            continue;
        }
        let operands = parse_instruction(
            &tokens,
            instruction.start,
            instruction.len,
            instruction.operand_start,
        )
        .ok()?;
        let write = is_write(name);
        for operand in operands {
            let class = match operand.register_type {
                OPERAND_TYPE_CONSTANT_BUFFER => BindingClass::ConstantBuffer,
                OPERAND_TYPE_RESOURCE => BindingClass::ShaderResource,
                OPERAND_TYPE_UNORDERED_ACCESS_VIEW => BindingClass::UnorderedAccess,
                _ => continue,
            };
            let Some(register) = register_of(&operand) else {
                complete = false;
                continue;
            };
            let binding = Binding::new(class, 0, register);
            match class {
                BindingClass::UnorderedAccess if write => {
                    writes.insert(binding);
                }
                _ => {
                    reads.insert(binding);
                }
            }
        }
    }
    Some(AccessSet {
        reads,
        writes,
        read_ranges: BTreeSet::new(),
        write_ranges: BTreeSet::new(),
        complete,
    })
}
