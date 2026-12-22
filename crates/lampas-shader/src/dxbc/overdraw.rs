use std::collections::BTreeSet;

use crate::error::{Error, Result};

use super::trace::{
    Container, SignatureInput, append_signature_inputs, dest_temp, emit, immediate, input_register,
    is_declaration, parse_instructions, src_temp_component, uav_declaration, uav_pointer_operand,
    used_uav_slots,
};

const OP_UMIN: u16 = 84;
const OP_IMAD: u16 = 35;
const OP_FTOU: u16 = 28;
const OP_ATOMIC_IADD: u16 = 173;
const OP_DCL_TEMPS: u16 = 104;
const OP_DCL_INPUT: u16 = 95;
const OP_DCL_INPUT_PS_SIV: u16 = 100;
const OP_CUSTOMDATA: u16 = 53;

const OPERAND_TYPE_INPUT: u32 = 1;
const NAME_POSITION: u32 = 1;
const EXTRA_TEMPS: u32 = 8;
const MAX_UAV_SLOTS: u32 = 8;

pub struct Instrumented {
    pub bytecode: Vec<u8>,
    pub uav_slot: u32,
    pub buffer_bytes: u64,
}

fn position_input(
    tokens: &mut [u32],
    instructions: &[super::trace::Instruction],
    new_decls: &mut Vec<u32>,
    used_inputs: &BTreeSet<u32>,
) -> Result<u32> {
    for instruction in instructions {
        if instruction.opcode == OP_DCL_INPUT_PS_SIV && instruction.len >= 4 {
            let name = tokens[instruction.start + 3] & 0xffff;
            if name == NAME_POSITION {
                let register = tokens[instruction.start + 2];
                let token = tokens[instruction.start + 1];
                let mask = ((token >> 4) & 0xf) | 3;
                tokens[instruction.start + 1] = (token & !0xf0) | (mask << 4);
                return Ok(register);
            }
        }
    }
    let register = (0..32u32)
        .find(|candidate| !used_inputs.contains(candidate))
        .ok_or_else(|| Error::DxbcUnsupported("no free shader input register".to_owned()))?;
    new_decls.extend_from_slice(&[(4u32 << 24) | 0x2064, 0x0010_1032, register, NAME_POSITION]);
    Ok(register)
}

pub fn instrument(
    code: &[u8],
    width: u32,
    height: u32,
    reserved_uav_slots: u32,
) -> Result<Instrumented> {
    instrument_with_base(code, width, height, reserved_uav_slots, 0)
}

pub fn instrument_with_base(
    code: &[u8],
    width: u32,
    height: u32,
    reserved_uav_slots: u32,
    base_offset: u32,
) -> Result<Instrumented> {
    if !base_offset.is_multiple_of(4) {
        return Err(Error::DxbcUnsupported(
            "overdraw buffer base offset must be four-byte aligned".to_owned(),
        ));
    }
    let buffer_bytes = crate::overdraw::buffer_bytes(width, height)?;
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
    let mut tokens: Vec<u32> = data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .collect();
    if tokens.len() < 2 {
        return Err(Error::DxbcMalformed("empty shader program"));
    }
    let program_type = (tokens[0] >> 16) & 0xffff;
    if program_type != 0 {
        return Err(Error::DxbcUnsupported(
            "overdraw instrumentation requires a pixel shader".to_owned(),
        ));
    }
    let model = super::trace::upgrade_to_shader_model_5(&mut tokens)?;
    container.chunks[chunk_index].0 = *b"SHEX";
    let instructions = parse_instructions(&tokens)?;
    let first_exec = instructions
        .iter()
        .find(|instruction| {
            !is_declaration(instruction.opcode) && instruction.opcode != OP_CUSTOMDATA
        })
        .map(|instruction| instruction.start)
        .ok_or_else(|| {
            Error::DxbcUnsupported("shader has no executable instructions".to_owned())
        })?;
    let mut base_temp = 0u32;
    let mut temps_declared = false;
    let mut used_inputs = BTreeSet::new();
    for instruction in &instructions {
        if instruction.opcode == OP_DCL_TEMPS && instruction.len >= 2 {
            if temps_declared {
                return Err(Error::DxbcMalformed("duplicate temp declaration"));
            }
            temps_declared = true;
            let old = tokens[instruction.start + 1];
            base_temp = old;
            tokens[instruction.start + 1] = old
                .checked_add(EXTRA_TEMPS)
                .ok_or(Error::DxbcMalformed("temp register overflow"))?;
        }
        if matches!(instruction.opcode, OP_DCL_INPUT..=OP_DCL_INPUT_PS_SIV) && instruction.len >= 3
        {
            let operand = tokens[instruction.start + 1];
            let register_type = (operand >> 12) & 0xff;
            let dimension = (operand >> 20) & 3;
            if register_type == OPERAND_TYPE_INPUT && dimension == 1 {
                used_inputs.insert(tokens[instruction.start + 2]);
            }
        }
    }
    let mut new_decls = Vec::new();
    if !temps_declared {
        new_decls.extend_from_slice(&[(2u32 << 24) | u32::from(OP_DCL_TEMPS), EXTRA_TEMPS]);
    }
    let used_uavs = used_uav_slots(&tokens, &instructions, model)?;
    let uav_slot = (0..MAX_UAV_SLOTS)
        .rev()
        .find(|slot| !used_uavs[*slot as usize] && reserved_uav_slots & (1 << slot) == 0)
        .ok_or_else(|| Error::DxbcUnsupported("shader uses every UAV slot".to_owned()))?;
    new_decls.extend_from_slice(&uav_declaration(uav_slot, model));
    let register = position_input(&mut tokens, &instructions, &mut new_decls, &used_inputs)?;
    let signature_inputs = vec![SignatureInput {
        name: "SV_Position",
        semantic_index: 0,
        system_value_type: NAME_POSITION,
        component_type: 3,
        register,
        mask: 0xf,
        used_mask: 0x3,
    }];
    let x = base_temp;
    let y = base_temp + 1;
    let index = base_temp + 2;
    let offset = base_temp + 3;
    let coordinate = |component: u32| -> u8 { (component as u8) * 0x55 };
    let mut prologue = Vec::new();
    emit(
        &mut prologue,
        OP_FTOU,
        0,
        &[dest_temp(x, 1), input_register(register, coordinate(0))],
    );
    emit(
        &mut prologue,
        OP_FTOU,
        0,
        &[dest_temp(y, 1), input_register(register, coordinate(1))],
    );
    emit(
        &mut prologue,
        OP_UMIN,
        0,
        &[
            dest_temp(x, 1),
            src_temp_component(x, 0),
            immediate(width - 1),
        ],
    );
    emit(
        &mut prologue,
        OP_UMIN,
        0,
        &[
            dest_temp(y, 1),
            src_temp_component(y, 0),
            immediate(height - 1),
        ],
    );
    emit(
        &mut prologue,
        OP_IMAD,
        0,
        &[
            dest_temp(index, 1),
            src_temp_component(y, 0),
            immediate(width),
            src_temp_component(x, 0),
        ],
    );
    emit(
        &mut prologue,
        OP_IMAD,
        0,
        &[
            dest_temp(offset, 1),
            src_temp_component(index, 0),
            immediate(4),
            immediate(base_offset),
        ],
    );
    emit(
        &mut prologue,
        OP_ATOMIC_IADD,
        0,
        &[
            uav_pointer_operand(uav_slot, model),
            src_temp_component(offset, 0),
            immediate(1),
        ],
    );
    let mut output = Vec::with_capacity(tokens.len() + prologue.len() + new_decls.len());
    output.push(tokens[0]);
    output.push(0);
    let mut inserted = false;
    for instruction in &instructions {
        if !inserted && instruction.start >= first_exec {
            output.extend_from_slice(&new_decls);
            output.extend_from_slice(&prologue);
            inserted = true;
        }
        output.extend_from_slice(&tokens[instruction.start..instruction.start + instruction.len]);
    }
    let total = u32::try_from(output.len())
        .map_err(|_| Error::DxbcUnsupported("shader program is too large".to_owned()))?;
    output[1] = total;
    let mut bytes = Vec::with_capacity(output.len() * 4);
    for word in &output {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    container.chunks[chunk_index].1 = bytes;
    let signature_index = container.chunks.iter().position(|(id, _)| id == b"ISGN");
    let existing = signature_index.map(|index| container.chunks[index].1.as_slice());
    let payload = append_signature_inputs(existing, &signature_inputs)?;
    match signature_index {
        Some(index) => container.chunks[index].1 = payload,
        None => container.chunks.push((*b"ISGN", payload)),
    }
    Ok(Instrumented {
        bytecode: container.assemble(),
        uav_slot,
        buffer_bytes,
    })
}
