use crate::counts::Plan;
use crate::error::{Error, Result};

use super::mnemonics::mnemonic;
use super::trace::{
    Container, Instruction, ResourceModel, dest_temp, emit, immediate, is_declaration,
    parse_instructions, skip_extended, uav_declaration,
};

const OP_DCL_TEMPS: u16 = 104;
const OP_CUSTOMDATA: u16 = 53;
const OP_IMM_ATOMIC_IADD: u16 = 180;
const MAX_UAV_SLOTS: u32 = 8;

const OP_CASE: u16 = 6;
const OP_DEFAULT: u16 = 10;
const OP_LABEL: u16 = 44;
const OP_HS_DECLS: u16 = 113;
const OP_HS_CONTROL_POINT_PHASE: u16 = 114;
const OP_HS_FORK_PHASE: u16 = 115;
const OP_HS_JOIN_PHASE: u16 = 116;

const OPERAND_TYPE_UNORDERED_ACCESS_VIEW: u32 = 30;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instrumented {
    pub bytecode: Vec<u8>,
    pub plan: Plan,
    pub uav_slot: u32,
}

fn block_boundary(opcode: u16) -> bool {
    matches!(
        opcode,
        2..=9
            | 13
            | 18..=23
            | 31
            | 48
            | 62
            | 63
            | 76
            | 117..=120
            | 144..=146
            | 207
            | 208
    )
}

fn block_marker(opcode: u16) -> bool {
    matches!(
        opcode,
        OP_CASE
            | OP_DEFAULT
            | OP_LABEL
            | OP_HS_DECLS
            | OP_HS_CONTROL_POINT_PHASE
            | OP_HS_FORK_PHASE
            | OP_HS_JOIN_PHASE
    )
}

fn mask_text(mask: u8) -> String {
    ['x', 'y', 'z', 'w']
        .into_iter()
        .enumerate()
        .filter(|(component, _)| mask & (1 << component) != 0)
        .map(|(_, letter)| letter)
        .collect()
}

fn instruction_text(instruction: &Instruction) -> String {
    match instruction.dest {
        Some(dest) => format!(
            "{} r{}.{}",
            mnemonic(instruction.opcode),
            dest.register,
            mask_text(dest.mask)
        ),
        None => format!("{} @{}", mnemonic(instruction.opcode), instruction.start),
    }
}

fn uav_pointer_operand(slot: u32, model: ResourceModel) -> Vec<u32> {
    match model {
        ResourceModel::Legacy => vec![0x0011_e000, slot],
        ResourceModel::FiveOne => vec![0x0021_e000, 0, slot],
    }
}

fn emit_increment(out: &mut Vec<u32>, slot: u32, model: ResourceModel, scratch: u32, block: u32) {
    emit(
        out,
        OP_IMM_ATOMIC_IADD,
        0,
        &[
            dest_temp(scratch, 1),
            uav_pointer_operand(slot, model),
            immediate(block.saturating_mul(4)),
            immediate(1),
        ],
    );
}

fn used_uav_slots(
    tokens: &[u32],
    instructions: &[Instruction],
    model: ResourceModel,
) -> Result<[bool; MAX_UAV_SLOTS as usize]> {
    let mut used = [false; MAX_UAV_SLOTS as usize];
    for instruction in instructions {
        if !matches!(instruction.opcode, 156..=158) {
            continue;
        }
        let end = instruction.start + instruction.len;
        let mut position = instruction.start + 1;
        if tokens[instruction.start] & 0x8000_0000 != 0 {
            position = skip_extended(tokens, position, end)?;
        }
        if model == ResourceModel::FiveOne {
            if position + 3 < end {
                let lower = tokens[position + 2];
                let upper = tokens[position + 3];
                if lower <= upper && lower < MAX_UAV_SLOTS {
                    for slot in lower..=upper.min(MAX_UAV_SLOTS - 1) {
                        used[slot as usize] = true;
                    }
                }
            }
        } else if position + 1 < end {
            let operand = tokens[position];
            let register_type = (operand >> 12) & 0xff;
            let dimension = (operand >> 20) & 3;
            if register_type == OPERAND_TYPE_UNORDERED_ACCESS_VIEW && dimension == 1 {
                let slot = tokens[position + 1];
                if slot < MAX_UAV_SLOTS {
                    used[slot as usize] = true;
                }
            }
        }
    }
    Ok(used)
}

pub fn instrument(code: &[u8], reserved_uav_slots: u32) -> Result<Instrumented> {
    instrument_reserved(code, reserved_uav_slots)
}

pub fn instrument_reserved(code: &[u8], reserved_uav_slots: u32) -> Result<Instrumented> {
    let mut container = Container::parse(code)?;
    let chunk_index = container
        .chunks
        .iter()
        .position(|(id, _)| id == b"SHEX" || id == b"SHDR")
        .ok_or(Error::DxbcMalformed("missing shader chunk"))?;
    let data = container.chunks[chunk_index].1.clone();
    if !data.len().is_multiple_of(4) {
        return Err(Error::DxbcMalformed("unaligned shader chunk"));
    }
    let (words, remainder) = data.as_chunks::<4>();
    if !remainder.is_empty() {
        return Err(Error::DxbcMalformed("unaligned shader chunk"));
    }
    let mut tokens: Vec<u32> = words.iter().map(|word| u32::from_le_bytes(*word)).collect();
    if tokens.len() < 2 {
        return Err(Error::DxbcMalformed("empty shader program"));
    }
    let major = (tokens[0] >> 4) & 0xf;
    if major < 5 {
        return Err(Error::DxbcUnsupported(format!(
            "shader model {major}.{} cannot run bytecode instrumentation",
            tokens[0] & 0xf
        )));
    }
    let model = if major == 5 && (tokens[0] & 0xf) >= 1 {
        ResourceModel::FiveOne
    } else {
        ResourceModel::Legacy
    };
    let instructions = parse_instructions(&tokens)?;

    let mut blocks: Vec<Vec<usize>> = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    for (index, instruction) in instructions.iter().enumerate() {
        if block_marker(instruction.opcode) {
            if !current.is_empty() {
                blocks.push(std::mem::take(&mut current));
            }
            continue;
        }
        if is_declaration(instruction.opcode) || instruction.opcode == OP_CUSTOMDATA {
            continue;
        }
        current.push(index);
        if block_boundary(instruction.opcode) {
            blocks.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        blocks.push(current);
    }
    if blocks.is_empty() {
        return Err(Error::DxbcUnsupported(
            "shader has no executable instructions".to_owned(),
        ));
    }

    let mut base_temp = 0u32;
    let mut temps_declared = false;
    let mut new_decls = Vec::new();
    for instruction in &instructions {
        if instruction.opcode == OP_DCL_TEMPS && instruction.len >= 2 {
            if temps_declared {
                return Err(Error::DxbcMalformed("duplicate temp declaration"));
            }
            temps_declared = true;
            let old = tokens[instruction.start + 1];
            base_temp = old;
            tokens[instruction.start + 1] = old
                .checked_add(1)
                .ok_or(Error::DxbcMalformed("temp register overflow"))?;
        }
    }
    if !temps_declared {
        new_decls.extend_from_slice(&[(2u32 << 24) | u32::from(OP_DCL_TEMPS), 1]);
    }
    let used_uavs = used_uav_slots(&tokens, &instructions, model)?;
    let uav_slot = (0..MAX_UAV_SLOTS)
        .rev()
        .find(|slot| !used_uavs[*slot as usize] && reserved_uav_slots & (1 << slot) == 0)
        .ok_or_else(|| Error::DxbcUnsupported("shader uses every UAV slot".to_owned()))?;
    new_decls.extend_from_slice(&uav_declaration(uav_slot, model));

    let mut plan = Plan::default();
    let mut block_at_start = std::collections::BTreeMap::new();
    for block in &blocks {
        let block_index = plan.append_block(
            block
                .iter()
                .map(|index| instruction_text(&instructions[*index])),
        );
        let first = instructions[block[0]].start;
        block_at_start.insert(first, block_index);
    }

    let mut output = Vec::with_capacity(tokens.len() + blocks.len() * 8 + new_decls.len());
    output.push(tokens[0]);
    output.push(0);
    let mut inserted = false;
    for instruction in &instructions {
        if let Some(block) = block_at_start.get(&instruction.start) {
            if !inserted {
                output.extend_from_slice(&new_decls);
                inserted = true;
            }
            emit_increment(&mut output, uav_slot, model, base_temp, *block);
        }
        output.extend_from_slice(&tokens[instruction.start..instruction.start + instruction.len]);
    }
    if !inserted {
        output.extend_from_slice(&new_decls);
    }
    let total = u32::try_from(output.len())
        .map_err(|_| Error::DxbcUnsupported("shader program is too large".to_owned()))?;
    output[1] = total;
    let mut bytes = Vec::with_capacity(output.len() * 4);
    for word in &output {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    container.chunks[chunk_index].1 = bytes;
    Ok(Instrumented {
        bytecode: container.assemble(),
        plan,
        uav_slot,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::counts::decode;

    fn dxbc_with_tokens(tokens: &[u32]) -> Vec<u8> {
        let program = tokens
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect::<Vec<_>>();
        let header_size = 32 + 4;
        let mut code = Vec::new();
        code.extend_from_slice(b"DXBC");
        code.extend_from_slice(&[0u8; 24]);
        code.extend_from_slice(&1u32.to_le_bytes());
        code.extend_from_slice(&(header_size as u32).to_le_bytes());
        code.extend_from_slice(b"SHEX");
        code.extend_from_slice(&(program.len() as u32).to_le_bytes());
        code.extend_from_slice(&program);
        code
    }

    fn mov(dest: u32, value: u32) -> Vec<u32> {
        vec![(5u32 << 24) | 54, 0x0010_0012, dest, 0x0000_4001, value]
    }

    #[test]
    fn instruments_dxbc_basic_blocks_and_control_flow_boundaries() {
        let mut instructions = vec![(2u32 << 24) | 104, 2];
        instructions.push((2u32 << 24) | 31);
        instructions.push(0x0010_000a);
        instructions.extend(mov(0, 1));
        instructions.push((1u32 << 24) | 18);
        instructions.extend(mov(1, 2));
        instructions.push((1u32 << 24) | 21);
        instructions.push((2u32 << 24) | 31);
        instructions.push(0x0010_000a);
        instructions.extend(mov(0, 3));
        instructions.push((1u32 << 24) | 21);
        instructions.push((1u32 << 24) | 62);
        let mut tokens = vec![0x0005_0050, 0];
        tokens.extend(instructions);
        let total = tokens.len() as u32;
        tokens[1] = total;
        let code = dxbc_with_tokens(&tokens);
        let result = instrument(&code, 0).expect("instrumented");
        assert_eq!(result.uav_slot, 7);
        assert_eq!(result.plan.blocks.len(), 6);
        assert_eq!(result.plan.instructions.len(), 9);
        assert_eq!(result.plan.instructions[0].text, "if @4");
        assert_eq!(result.plan.instructions[1].text, "mov r0.x");
        assert_eq!(result.plan.instructions[8].text, "ret @26");
        let container = Container::parse(&result.bytecode).expect("container");
        let chunk = container
            .chunks
            .iter()
            .find(|(id, _)| id == b"SHEX")
            .expect("shader chunk");
        let words: Vec<u32> = chunk
            .1
            .as_chunks::<4>()
            .0
            .iter()
            .map(|word| u32::from_le_bytes(*word))
            .collect();
        let instrumented = parse_instructions(&words).expect("instructions parse");
        let counters: Vec<&Instruction> = instrumented
            .iter()
            .filter(|instruction| instruction.opcode == OP_IMM_ATOMIC_IADD)
            .collect();
        assert_eq!(counters.len(), 6);
        assert_eq!(words[counters[0].start + 6], 0);
        assert_eq!(words[counters[0].start + 8], 1);
        let decode_plan = result.plan.clone();
        let mut bytes = vec![0u8; 24];
        bytes[0] = 7;
        bytes[4] = 3;
        let counters = decode(&decode_plan, &bytes).expect("decode");
        assert_eq!(counters.blocks, vec![7, 3, 0, 0, 0, 0]);
        assert_eq!(counters.instructions[0], 7);
        assert_eq!(counters.instructions[1], 3);
    }

    #[test]
    fn rejects_shader_models_without_uav_support() {
        let mut tokens = vec![0x0005_0040, 0, (2u32 << 24) | 104, 1, (1u32 << 24) | 62];
        tokens[1] = tokens.len() as u32;
        let code = dxbc_with_tokens(&tokens);
        assert!(matches!(
            instrument(&code, 0),
            Err(Error::DxbcUnsupported(_))
        ));
    }
}
