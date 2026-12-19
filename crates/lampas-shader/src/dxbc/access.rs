use std::collections::BTreeSet;

use crate::access::{AccessSet, Binding, BindingClass};

use super::mnemonics::mnemonic;
use super::operand::parse_instruction;
use super::trace::{Container, parse_instructions};

const OPERAND_TYPE_UNORDERED_ACCESS_VIEW: u32 = 30;

fn is_write(name: &str) -> bool {
    name.starts_with("store_") || name.starts_with("atomic_") || name.starts_with("imm_atomic_")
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
        for operand in operands {
            if operand.register_type != OPERAND_TYPE_UNORDERED_ACCESS_VIEW {
                continue;
            }
            let register = if operand.relative || operand.index.len() != 1 {
                complete = false;
                None
            } else {
                operand.index.first().copied().flatten()
            };
            let Some(register) = register else {
                continue;
            };
            let binding = Binding::new(BindingClass::UnorderedAccess, 0, register);
            if is_write(name) {
                writes.insert(binding);
            } else {
                reads.insert(binding);
            }
        }
    }
    Some(AccessSet {
        reads,
        writes,
        complete,
    })
}
