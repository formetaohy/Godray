use std::collections::BTreeSet;

use crate::error::{Error, Result};

use super::trace::{
    Container, SignatureInput, append_signature_inputs, choose_uav_slot, dest_temp, emit,
    emit_store_raw, immediate, input_register, is_declaration, parse_instructions,
    src_temp_component, uav_declaration, uav_pointer_operand, uav_source_operand, used_uav_slots,
};

const OP_UMIN: u16 = 84;
const OP_IMAD: u16 = 35;
const OP_FTOU: u16 = 28;
const OP_IMM_ATOMIC_IADD: u16 = 180;
const OP_UGE: u16 = 80;
const OP_ISHL: u16 = 41;
const OP_IADD: u16 = 30;
const OP_IF: u16 = 31;
const OP_LD_RAW: u16 = 165;
const OP_ENDIF: u16 = 21;
const OP_DCL_TEMPS: u16 = 104;
const OP_DCL_INPUT: u16 = 95;
const OP_DCL_INPUT_PS_SIV: u16 = 100;
const OP_CUSTOMDATA: u16 = 53;

const EMPTY_PIXEL_SHADER: &[u8] = &[
    0x44, 0x58, 0x42, 0x43, 0x81, 0xec, 0xb8, 0xd4, 0x1c, 0x93, 0x65, 0x7d, 0x56, 0xe2, 0xa9, 0x38,
    0x99, 0xab, 0xa9, 0xd9, 0x01, 0x00, 0x00, 0x00, 0x74, 0x01, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00,
    0x34, 0x00, 0x00, 0x00, 0xa0, 0x00, 0x00, 0x00, 0xb0, 0x00, 0x00, 0x00, 0xc0, 0x00, 0x00, 0x00,
    0xd8, 0x00, 0x00, 0x00, 0x52, 0x44, 0x45, 0x46, 0x64, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x3c, 0x00, 0x00, 0x00, 0x00, 0x05, 0xff, 0xff,
    0x00, 0x01, 0x00, 0x00, 0x3c, 0x00, 0x00, 0x00, 0x52, 0x44, 0x31, 0x31, 0x3c, 0x00, 0x00, 0x00,
    0x18, 0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x28, 0x00, 0x00, 0x00, 0x24, 0x00, 0x00, 0x00,
    0x0c, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x4d, 0x69, 0x63, 0x72, 0x6f, 0x73, 0x6f, 0x66,
    0x74, 0x20, 0x28, 0x52, 0x29, 0x20, 0x48, 0x4c, 0x53, 0x4c, 0x20, 0x53, 0x68, 0x61, 0x64, 0x65,
    0x72, 0x20, 0x43, 0x6f, 0x6d, 0x70, 0x69, 0x6c, 0x65, 0x72, 0x20, 0x31, 0x30, 0x2e, 0x31, 0x00,
    0x49, 0x53, 0x47, 0x4e, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00,
    0x4f, 0x53, 0x47, 0x4e, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00,
    0x53, 0x48, 0x45, 0x58, 0x10, 0x00, 0x00, 0x00, 0x50, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00,
    0x6a, 0x08, 0x00, 0x01, 0x3e, 0x00, 0x00, 0x01, 0x53, 0x54, 0x41, 0x54, 0x94, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

const OPERAND_TYPE_INPUT: u32 = 1;
const NAME_POSITION: u32 = 1;
const EXTRA_TEMPS: u32 = 8;

pub struct Instrumented {
    pub bytecode: Vec<u8>,
    pub uav_slot: u32,
    pub buffer_bytes: u64,
}

#[derive(Clone, Copy)]
enum TagSource {
    Immediate(u32),
    Header,
}

fn position_input(
    tokens: &mut [u32],
    instructions: &[super::trace::Instruction],
    new_decls: &mut Vec<u32>,
    used_inputs: &BTreeSet<u32>,
    signature_register: Option<u32>,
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
    let register = match signature_register {
        Some(register) => register,
        None => (0..32u32)
            .find(|candidate| !used_inputs.contains(candidate))
            .ok_or_else(|| Error::DxbcUnsupported("no free shader input register".to_owned()))?,
    };
    new_decls.extend_from_slice(&[(4u32 << 24) | 0x2064, 0x0010_1032, register, NAME_POSITION]);
    Ok(register)
}

fn emit_coordinates(
    out: &mut Vec<u32>,
    register: u32,
    width: u32,
    height: u32,
    x: u32,
    y: u32,
    index: u32,
) {
    let coordinate = |component: u32| -> u8 { (component as u8) * 0x55 };
    emit(
        out,
        OP_FTOU,
        0,
        &[dest_temp(x, 1), input_register(register, coordinate(0))],
    );
    emit(
        out,
        OP_FTOU,
        0,
        &[dest_temp(y, 1), input_register(register, coordinate(1))],
    );
    emit(
        out,
        OP_UMIN,
        0,
        &[
            dest_temp(x, 1),
            src_temp_component(x, 0),
            immediate(width - 1),
        ],
    );
    emit(
        out,
        OP_UMIN,
        0,
        &[
            dest_temp(y, 1),
            src_temp_component(y, 0),
            immediate(height - 1),
        ],
    );
    emit(
        out,
        OP_IMAD,
        0,
        &[
            dest_temp(index, 1),
            src_temp_component(y, 0),
            immediate(width),
            src_temp_component(x, 0),
        ],
    );
}

pub fn instrument_log(
    code: &[u8],
    width: u32,
    height: u32,
    reserved_uav_slots: u64,
    capacity: u32,
    tag: u32,
) -> Result<Instrumented> {
    instrument_log_source(
        code,
        width,
        height,
        reserved_uav_slots,
        capacity,
        TagSource::Immediate(tag),
    )
}

pub fn instrument_log_dynamic(
    code: &[u8],
    width: u32,
    height: u32,
    reserved_uav_slots: u64,
    capacity: u32,
) -> Result<Instrumented> {
    instrument_log_source(
        code,
        width,
        height,
        reserved_uav_slots,
        capacity,
        TagSource::Header,
    )
}

pub fn instrument_log_empty(
    width: u32,
    height: u32,
    reserved_uav_slots: u64,
    capacity: u32,
    tag: u32,
) -> Result<Instrumented> {
    instrument_log_source(
        EMPTY_PIXEL_SHADER,
        width,
        height,
        reserved_uav_slots,
        capacity,
        TagSource::Immediate(tag),
    )
}

fn instrument_log_source(
    code: &[u8],
    width: u32,
    height: u32,
    reserved_uav_slots: u64,
    capacity: u32,
    tag: TagSource,
) -> Result<Instrumented> {
    crate::overdraw::buffer_bytes(width, height)?;
    let buffer_bytes = crate::overdraw::log_buffer_bytes(capacity)?;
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
    if let Ok(signature) = super::signature::input_signature(code) {
        for parameter in signature.parameter {
            used_inputs.insert(parameter.register);
        }
    }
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
    let uav_slot = choose_uav_slot(&used_uavs, reserved_uav_slots)?;
    new_decls.extend_from_slice(&uav_declaration(uav_slot, model));
    let register = position_input(
        &mut tokens,
        &instructions,
        &mut new_decls,
        &used_inputs,
        super::trace::signature_input_register(code, NAME_POSITION),
    )?;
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
    let mut prologue = Vec::new();
    emit_coordinates(&mut prologue, register, width, height, x, y, index);
    let slot = base_temp + 3;
    let condition = base_temp + 4;
    let address = base_temp + 5;
    emit(
        &mut prologue,
        OP_IMM_ATOMIC_IADD,
        0,
        &[
            dest_temp(slot, 1),
            uav_pointer_operand(uav_slot, model),
            immediate(0),
            immediate(1),
        ],
    );
    emit(
        &mut prologue,
        OP_UGE,
        0,
        &[
            dest_temp(condition, 1),
            src_temp_component(slot, 0),
            immediate(capacity),
        ],
    );
    emit(&mut prologue, OP_IF, 0, &[src_temp_component(condition, 0)]);
    emit(
        &mut prologue,
        OP_ISHL,
        0,
        &[
            dest_temp(address, 1),
            src_temp_component(slot, 0),
            immediate(3),
        ],
    );
    emit(
        &mut prologue,
        OP_IADD,
        0,
        &[
            dest_temp(address, 1),
            src_temp_component(address, 0),
            immediate(crate::overdraw::LOG_HEADER_BYTES as u32),
        ],
    );
    emit_store_raw(
        &mut prologue,
        uav_slot,
        address,
        src_temp_component(index, 0),
        model,
    );
    emit(
        &mut prologue,
        OP_IADD,
        0,
        &[
            dest_temp(address, 1),
            src_temp_component(address, 0),
            immediate(4),
        ],
    );
    let tag_source = match tag {
        TagSource::Immediate(tag) => immediate(tag),
        TagSource::Header => {
            let tag_temp = base_temp + 6;
            emit(
                &mut prologue,
                OP_LD_RAW,
                0,
                &[
                    dest_temp(tag_temp, 1),
                    immediate(4),
                    uav_source_operand(uav_slot, model),
                ],
            );
            src_temp_component(tag_temp, 0)
        }
    };
    emit_store_raw(&mut prologue, uav_slot, address, tag_source, model);
    emit(&mut prologue, OP_ENDIF, 0, &[]);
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
