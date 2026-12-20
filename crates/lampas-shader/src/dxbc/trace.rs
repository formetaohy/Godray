use std::collections::BTreeSet;

use crate::error::{Error, Result};
use crate::trace::{
    BARRIER_TAG, BarrierKind, BarrierSignature, INVOCATION_WORD, Invocation, MAX_CAPACITY,
    PAYLOAD_WORD, ScalarKind, TraceAccess, TraceMemory, TracePoint, TraceRole, TraceScope,
};

use super::checksum::dxbc_checksum;
use super::mnemonics::mnemonic;
use super::operand::{Operand, parse_instruction};
use super::signature::{Signature, StreamOutputLayout, output_signature, stream_output_layout};

const OP_MOV: u16 = 54;
const OP_OR: u16 = 60;
const OP_IADD: u16 = 30;
const OP_INE: u16 = 39;
const OP_ISHL: u16 = 41;
const OP_LT: u16 = 49;
const OP_GE: u16 = 29;
const OP_UMIN: u16 = 84;
const OP_IF: u16 = 31;
const OP_RET: u16 = 62;
const OP_ENDIF: u16 = 21;
const OP_STORE_RAW: u16 = 166;
const OP_IMM_ATOMIC_IADD: u16 = 180;
const OP_DCL_TEMPS: u16 = 104;
const OP_DCL_INPUT: u16 = 95;
const OP_DCL_INPUT_SGV: u16 = 96;
const OP_DCL_INPUT_PS_SIV: u16 = 100;
const OP_DCL_UAV_RAW: u16 = 157;
const OP_DCL_UAV_TYPED: u16 = 156;
const OP_DCL_UAV_STRUCTURED: u16 = 158;
pub(super) const OP_CUSTOMDATA: u16 = 53;
const OP_LD_RAW: u16 = 165;
const OP_STORE_STRUCTURED: u16 = 168;
const OP_LD_STRUCTURED: u16 = 167;
const OP_ATOMIC_MIN: u16 = 169;
const OP_ATOMIC_MAX: u16 = 189;
const OP_SYNC: u16 = 190;
const OP_HS_DECLS: u16 = 113;
const OP_HS_CONTROL_POINT_PHASE: u16 = 114;
const OP_HS_FORK_PHASE: u16 = 115;
const OP_HS_JOIN_PHASE: u16 = 116;

const OPERAND_TYPE_TEMP: u32 = 0;
const OPERAND_TYPE_INPUT: u32 = 1;
const OPERAND_TYPE_OUTPUT: u32 = 2;
const OPERAND_TYPE_IMMEDIATE32: u32 = 4;
const OPERAND_TYPE_INPUT_PRIMITIVE_ID: u32 = 11;
const OPERAND_TYPE_INPUT_CONTROL_POINT_ID: u32 = 22;
const OPERAND_TYPE_INPUT_DOMAIN_POINT: u32 = 28;
const OPERAND_TYPE_UNORDERED_ACCESS_VIEW: u32 = 30;
const OPERAND_TYPE_THREAD_GROUP_SHARED_MEMORY: u32 = 31;
const OPERAND_TYPE_INPUT_THREAD_ID: u32 = 32;
const OPERAND_TYPE_INPUT_THREAD_GROUP_ID: u32 = 33;
const OPERAND_TYPE_INPUT_THREAD_ID_IN_GROUP_FLATTENED: u32 = 36;
const OPERAND_TYPE_INPUT_GS_INSTANCE_ID: u32 = 37;

const SYNC_THREAD_GROUP: u32 = 1 << 11;
const SYNC_GROUP_MEMORY: u32 = 1 << 12;

const NAME_POSITION: u32 = 1;
const NAME_VERTEX_ID: u32 = 6;
const NAME_INSTANCE_ID: u32 = 8;

const EXTRA_TEMPS: u32 = 8;
pub const RECORD_BYTES: u32 = crate::trace::RECORD_BYTES;
const MAX_UAV_SLOTS: u32 = 8;

pub struct Instrumented {
    pub bytecode: Vec<u8>,
    pub points: Vec<TracePoint>,
    pub uav_slot: u32,
    pub capacity: u32,
    pub buffer_bytes: u64,
    pub counter_offset: Option<u64>,
}

#[derive(Clone, Copy)]
pub(super) struct Dest {
    pub(super) register: u32,
    pub(super) register_type: u32,
    pub(super) mask: u8,
}

pub(super) struct SignatureInput {
    pub(super) name: &'static str,
    pub(super) semantic_index: u32,
    pub(super) system_value_type: u32,
    pub(super) component_type: u32,
    pub(super) register: u32,
    pub(super) mask: u8,
    pub(super) used_mask: u8,
}

pub(super) struct Instruction {
    pub(super) start: usize,
    pub(super) len: usize,
    pub(super) operand_start: usize,
    pub(super) opcode: u16,
    pub(super) dest: Option<Dest>,
}

pub(super) struct Container {
    pub(super) version: [u8; 4],
    pub(super) chunks: Vec<([u8; 4], Vec<u8>)>,
}

impl Container {
    pub(super) fn parse(code: &[u8]) -> Result<Self> {
        if code.len() < 32 || &code[..4] != b"DXBC" {
            return Err(Error::DxbcMalformed("missing DXBC header"));
        }
        let count = read_u32(code, 28)? as usize;
        if count == 0 || count > 64 {
            return Err(Error::DxbcMalformed("invalid chunk count"));
        }
        let mut version = [0u8; 4];
        version.copy_from_slice(&code[20..24]);
        let mut chunks = Vec::with_capacity(count);
        for index in 0..count {
            let offset = read_u32(code, 32 + index * 4)? as usize;
            let fourcc = code
                .get(
                    offset
                        ..offset
                            .checked_add(4)
                            .ok_or(Error::DxbcMalformed("chunk offset"))?,
                )
                .ok_or(Error::DxbcMalformed("chunk header"))?;
            let size = read_u32(code, offset + 4)? as usize;
            let start = offset + 8;
            let end = start
                .checked_add(size)
                .ok_or(Error::DxbcMalformed("chunk size"))?;
            let data = code
                .get(start..end)
                .ok_or(Error::DxbcMalformed("chunk data"))?;
            let mut id = [0u8; 4];
            id.copy_from_slice(fourcc);
            chunks.push((id, data.to_vec()));
        }
        Ok(Self { version, chunks })
    }

    pub(super) fn assemble(&self) -> Vec<u8> {
        let header_size = 32 + self.chunks.len() * 4;
        let mut body = Vec::new();
        let mut offsets = Vec::with_capacity(self.chunks.len());
        for (id, data) in &self.chunks {
            offsets.push(header_size + body.len());
            body.extend_from_slice(id);
            body.extend_from_slice(&(data.len() as u32).to_le_bytes());
            body.extend_from_slice(data);
            while body.len() % 4 != 0 {
                body.push(0);
            }
        }
        let total = header_size + body.len();
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(b"DXBC");
        out.extend_from_slice(&[0u8; 16]);
        out.extend_from_slice(&self.version);
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(self.chunks.len() as u32).to_le_bytes());
        for offset in offsets {
            out.extend_from_slice(&(offset as u32).to_le_bytes());
        }
        out.extend_from_slice(&body);
        let digest = dxbc_checksum(&out[20..]);
        out[4..20].copy_from_slice(&digest);
        out
    }
}

pub(super) fn append_signature_inputs(
    existing: Option<&[u8]>,
    additions: &[SignatureInput],
) -> Result<Vec<u8>> {
    let empty = [0u8, 0, 0, 0, 8, 0, 0, 0];
    let data = existing.unwrap_or(&empty);
    if data.len() < 8 {
        return Err(Error::DxbcMalformed("truncated input signature"));
    }
    let count = read_u32(data, 0)? as usize;
    let offset = read_u32(data, 4)? as usize;
    if offset != 8 {
        return Err(Error::DxbcMalformed("unsupported signature offset"));
    }
    let descriptors_end = offset
        .checked_add(
            count
                .checked_mul(24)
                .ok_or(Error::DxbcMalformed("signature size"))?,
        )
        .ok_or(Error::DxbcMalformed("signature size"))?;
    if descriptors_end > data.len() {
        return Err(Error::DxbcMalformed("truncated signature elements"));
    }
    let mut updated = data.to_vec();
    let mut missing = Vec::new();
    for addition in additions {
        let present = (0..count).find(|index| {
            let base = offset + index * 24;
            read_u32(&updated, base + 8).ok() == Some(addition.system_value_type)
                && read_u32(&updated, base + 16).ok() == Some(addition.register)
        });
        match present {
            Some(index) => {
                let base = offset + index * 24 + 20;
                let flags = read_u32(&updated, base)?;
                let merged = flags | (u32::from(addition.used_mask) << 8);
                updated[base..base + 4].copy_from_slice(&merged.to_le_bytes());
            }
            None => missing.push(addition),
        }
    }
    if missing.is_empty() {
        return Ok(updated);
    }
    let old_elements = &updated[offset..descriptors_end];
    let old_strings = &updated[descriptors_end..];
    let new_count = count + missing.len();
    let shift = missing.len() * 24;
    let mut words = Vec::new();
    words.extend_from_slice(&(new_count as u32).to_le_bytes());
    words.extend_from_slice(&8u32.to_le_bytes());
    for index in 0..count {
        let base = index * 24;
        let mut element = [0u8; 24];
        element.copy_from_slice(&old_elements[base..base + 24]);
        let name_offset = u32::from_le_bytes(element[0..4].try_into().expect("name offset"))
            .checked_add(shift as u32)
            .ok_or(Error::DxbcMalformed("signature name offset"))?;
        element[0..4].copy_from_slice(&name_offset.to_le_bytes());
        words.extend_from_slice(&element);
    }
    let mut strings = old_strings.to_vec();
    for addition in missing {
        let name_offset = 8 + new_count * 24 + strings.len();
        words.extend_from_slice(&(name_offset as u32).to_le_bytes());
        words.extend_from_slice(&addition.semantic_index.to_le_bytes());
        words.extend_from_slice(&addition.system_value_type.to_le_bytes());
        words.extend_from_slice(&addition.component_type.to_le_bytes());
        words.extend_from_slice(&addition.register.to_le_bytes());
        let mask = u32::from(addition.mask) | (u32::from(addition.used_mask) << 8);
        words.extend_from_slice(&mask.to_le_bytes());
        strings.extend_from_slice(addition.name.as_bytes());
        strings.push(0);
        while !strings.len().is_multiple_of(4) {
            strings.push(0);
        }
    }
    words.extend_from_slice(&strings);
    Ok(words)
}

fn read_u32(data: &[u8], offset: usize) -> Result<u32> {
    let end = offset
        .checked_add(4)
        .ok_or(Error::DxbcMalformed("word offset"))?;
    let bytes = data
        .get(offset..end)
        .ok_or(Error::DxbcMalformed("truncated word"))?;
    Ok(u32::from_le_bytes(bytes.try_into().expect("four bytes")))
}

pub(super) fn skip_extended(tokens: &[u32], mut position: usize, end: usize) -> Result<usize> {
    while position < end {
        let value = tokens[position];
        position += 1;
        if value & 0x8000_0000 == 0 {
            return Ok(position);
        }
    }
    Err(Error::DxbcMalformed("truncated extended instruction token"))
}

pub(super) fn is_declaration(opcode: u16) -> bool {
    matches!(
        opcode,
        88..=106 | OP_HS_DECLS..=OP_HS_JOIN_PHASE | 143..=162 | 206
    )
}

pub(super) fn has_dest(opcode: u16) -> bool {
    matches!(
        opcode,
        0 | 1 | 11 | 12 | 14..=17 | 24..=30 | 32..=43 | 45..=47 | 49..=52 | 54..=57
            | 59..=61 | 64..=75 | 77..=87 | 108..=111 | 121..=142 | 163 | 165 | 167 | 169..=189
            | 191..=205 | 210..=217 | 219..=234
    )
}

fn instruction_kind(opcode: u16) -> Option<ScalarKind> {
    if matches!(opcode, 191..=202 | 210..=217) {
        return None;
    }
    if matches!(
        opcode,
        1 | 24 | 28 | 29 | 32 | 33 | 34 | 39 | 49 | 57 | 60 | 79 | 80 | 81 | 82 | 83 | 84
            | 85 | 87 | 78 | 111 | 121 | 130 | 132..=138 | 140..=142 | 165 | 167 | 169..=189
    ) {
        return Some(ScalarKind::Uint32);
    }
    if matches!(opcode, 27 | 30 | 35 | 36 | 37 | 38 | 40 | 41 | 42 | 139) {
        return Some(ScalarKind::Int32);
    }
    Some(ScalarKind::Float32)
}

pub(super) fn parse_instructions(tokens: &[u32]) -> Result<Vec<Instruction>> {
    if tokens.len() < 2 {
        return Err(Error::DxbcMalformed("program has no header"));
    }
    let declared_words = tokens[1] as usize;
    if declared_words != tokens.len() {
        return Err(Error::DxbcMalformed("program word count mismatch"));
    }
    let mut instructions = Vec::new();
    let mut cursor = 2usize;
    while cursor < tokens.len() {
        let token = tokens[cursor];
        let opcode = (token & 0x7ff) as u16;
        if opcode == OP_CUSTOMDATA {
            let length = *tokens
                .get(cursor + 1)
                .ok_or(Error::DxbcMalformed("truncated custom data"))?
                as usize;
            if length < 2 || cursor + length > tokens.len() {
                return Err(Error::DxbcMalformed("invalid custom data length"));
            }
            instructions.push(Instruction {
                start: cursor,
                len: length,
                operand_start: cursor + length,
                opcode,
                dest: None,
            });
            cursor += length;
            continue;
        }
        let length = ((token >> 24) & 0x7f) as usize;
        if length == 0 || cursor + length > tokens.len() {
            return Err(Error::DxbcMalformed("invalid instruction length"));
        }
        let end = cursor + length;
        let mut position = cursor + 1;
        if token & 0x8000_0000 != 0 {
            position = skip_extended(tokens, position, end)?;
        }
        let operand_start = position;
        let mut dest = None;
        if has_dest(opcode) && position + 1 < end {
            let operand = tokens[position];
            let components = operand & 3;
            let selection = (operand >> 2) & 3;
            let register_type = (operand >> 12) & 0xff;
            let dimension = (operand >> 20) & 3;
            let representation = (operand >> 22) & 7;
            if components == 2
                && selection == 0
                && matches!(register_type, OPERAND_TYPE_TEMP | OPERAND_TYPE_OUTPUT)
                && dimension == 1
                && representation == 0
            {
                let mask = ((operand >> 4) & 0xf) as u8;
                if mask != 0 {
                    dest = Some(Dest {
                        register: tokens[position + 1],
                        register_type,
                        mask,
                    });
                }
            }
        }
        instructions.push(Instruction {
            start: cursor,
            len: length,
            operand_start,
            opcode,
            dest,
        });
        cursor = end;
    }
    Ok(instructions)
}

pub(super) fn dest_temp(register: u32, mask: u8) -> Vec<u32> {
    vec![2 | (u32::from(mask) << 4) | (1 << 20), register]
}

pub(super) fn src_temp_component(register: u32, component: u32) -> Vec<u32> {
    src_register_component(OPERAND_TYPE_TEMP, register, component)
}

fn src_register_component(register_type: u32, register: u32, component: u32) -> Vec<u32> {
    vec![
        2 | (2 << 2) | (component << 4) | (register_type << 12) | (1 << 20),
        register,
    ]
}

pub(super) fn immediate(value: u32) -> Vec<u32> {
    vec![1 | (OPERAND_TYPE_IMMEDIATE32 << 12), value]
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ResourceModel {
    Legacy,
    FiveOne,
}

pub(super) fn uav_operand(slot: u32, mask: u8, model: ResourceModel) -> Vec<u32> {
    let descriptor = 2 | (u32::from(mask) << 4) | (OPERAND_TYPE_UNORDERED_ACCESS_VIEW << 12);
    match model {
        ResourceModel::Legacy => vec![descriptor | (1 << 20), slot],
        ResourceModel::FiveOne => vec![descriptor | (1 << 21), 0, slot],
    }
}

pub(super) fn uav_pointer_operand(slot: u32, model: ResourceModel) -> Vec<u32> {
    match model {
        ResourceModel::Legacy => vec![0x0011_e000, slot],
        ResourceModel::FiveOne => vec![0x0021_e000, 0, slot],
    }
}

pub(super) fn used_uav_slots(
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

pub(super) fn uav_declaration(slot: u32, model: ResourceModel) -> Vec<u32> {
    match model {
        ResourceModel::Legacy => vec![(3u32 << 24) | u32::from(OP_DCL_UAV_RAW), 0x0011_e000, slot],
        ResourceModel::FiveOne => vec![
            (6u32 << 24) | u32::from(OP_DCL_UAV_RAW),
            0x0031_ee46,
            0,
            slot,
            slot,
            0,
        ],
    }
}

pub(super) fn input_register(register: u32, swizzle: u8) -> Vec<u32> {
    vec![
        2 | (1 << 2) | (u32::from(swizzle) << 4) | (OPERAND_TYPE_INPUT << 12) | (1 << 20),
        register,
    ]
}

fn builtin_component(register_type: u32, component: u32) -> Vec<u32> {
    vec![2 | (2 << 2) | (component << 4) | (register_type << 12)]
}

fn thread_id(component: u32) -> Vec<u32> {
    builtin_component(OPERAND_TYPE_INPUT_THREAD_ID, component)
}

pub(super) fn special_scalar(register_type: u32) -> Vec<u32> {
    vec![1 | (register_type << 12)]
}

pub(super) fn special_component(register_type: u32, component: u32) -> Vec<u32> {
    vec![2 | (2 << 2) | (component << 4) | (register_type << 12)]
}

pub(super) fn domain_component(component: u32) -> Vec<u32> {
    let swizzle = component * 0x55;
    vec![2 | (1 << 2) | (swizzle << 4) | (OPERAND_TYPE_INPUT_DOMAIN_POINT << 12)]
}

pub(super) fn emit(out: &mut Vec<u32>, opcode: u16, extra: u32, operands: &[Vec<u32>]) {
    let length = 1 + operands.iter().map(Vec::len).sum::<usize>();
    debug_assert!(length < 128);
    out.push(((length as u32) << 24) | extra | u32::from(opcode));
    for operand in operands {
        out.extend_from_slice(operand);
    }
}

fn emit_or(out: &mut Vec<u32>, dest: u32, left: u32, right: u32) {
    emit(
        out,
        OP_OR,
        0,
        &[
            dest_temp(dest, 1),
            src_temp_component(left, 0),
            src_temp_component(right, 0),
        ],
    );
}

pub(super) fn emit_store_raw(
    out: &mut Vec<u32>,
    slot: u32,
    address: u32,
    source: Vec<u32>,
    model: ResourceModel,
) {
    emit(
        out,
        OP_STORE_RAW,
        0,
        &[
            uav_operand(slot, 1, model),
            src_temp_component(address, 0),
            source,
        ],
    );
}

pub(super) fn ensure_special_decl(
    tokens: &mut [u32],
    instructions: &[&Instruction],
    new_decls: &mut Vec<u32>,
    register_type: u32,
    declaration: &[u32],
    required_mask: Option<u8>,
) {
    for instruction in instructions {
        if instruction.opcode == OP_DCL_INPUT && instruction.len >= 2 {
            let operand = tokens[instruction.start + 1];
            if (operand >> 12) & 0xff == register_type {
                if let Some(mask) = required_mask {
                    tokens[instruction.start + 1] = (operand & !0xf0) | (u32::from(mask) << 4);
                }
                return;
            }
        }
    }
    new_decls.extend_from_slice(declaration);
}

fn build_guard(
    scope: TraceScope,
    tokens: &mut [u32],
    instructions: &[&Instruction],
    new_decls: &mut Vec<u32>,
    used_inputs: &mut BTreeSet<u32>,
    base_temp: u32,
    signature_inputs: &mut Vec<SignatureInput>,
) -> Result<Vec<u32>> {
    let mut out = Vec::new();
    let match_temp = base_temp + 5;
    let compare_temp = base_temp + 2;
    let allocate_input = |used: &mut BTreeSet<u32>| -> Result<u32> {
        let register = (0..32u32)
            .find(|candidate| !used.contains(candidate))
            .ok_or_else(|| Error::DxbcUnsupported("no free shader input register".to_owned()))?;
        used.insert(register);
        Ok(register)
    };
    match scope {
        TraceScope::Workgroup { workgroup } => {
            ensure_special_decl(
                tokens,
                instructions,
                new_decls,
                OPERAND_TYPE_INPUT_THREAD_GROUP_ID,
                &[(2u32 << 24) | u32::from(OP_DCL_INPUT), 0x0002_1072],
                Some(7),
            );
            ensure_special_decl(
                tokens,
                instructions,
                new_decls,
                OPERAND_TYPE_INPUT_THREAD_ID_IN_GROUP_FLATTENED,
                &[(2u32 << 24) | u32::from(OP_DCL_INPUT), 0x0002_4012],
                Some(1),
            );
            for (component, target) in workgroup.into_iter().enumerate() {
                let destination = if component == 0 {
                    match_temp
                } else {
                    compare_temp
                };
                emit(
                    &mut out,
                    OP_INE,
                    0,
                    &[
                        dest_temp(destination, 1),
                        builtin_component(OPERAND_TYPE_INPUT_THREAD_GROUP_ID, component as u32),
                        immediate(target),
                    ],
                );
                if component > 0 {
                    emit_or(&mut out, match_temp, match_temp, compare_temp);
                }
            }
            let invocation = base_temp + 6;
            emit(
                &mut out,
                OP_MOV,
                0,
                &[
                    dest_temp(invocation, 1),
                    builtin_component(OPERAND_TYPE_INPUT_THREAD_ID_IN_GROUP_FLATTENED, 0),
                ],
            );
            emit(
                &mut out,
                OP_IADD,
                0,
                &[
                    dest_temp(invocation, 1),
                    src_temp_component(invocation, 0),
                    immediate(1),
                ],
            );
        }
        TraceScope::Invocation(invocation) => match invocation {
            Invocation::Vertex { vertex, instance } => {
                let find_sgv = |semantic: u32,
                                tokens: &mut [u32],
                                new_decls: &mut Vec<u32>,
                                used: &mut BTreeSet<u32>|
                 -> Result<u32> {
                    for instruction in instructions {
                        if instruction.opcode == OP_DCL_INPUT_SGV && instruction.len >= 4 {
                            let name = tokens[instruction.start + 3] & 0xffff;
                            if name == semantic {
                                let register = tokens[instruction.start + 2];
                                let token = tokens[instruction.start + 1];
                                let mask = ((token >> 4) & 0xf) | 1;
                                tokens[instruction.start + 1] = (token & !0xf0) | (mask << 4);
                                return Ok(register);
                            }
                        }
                    }
                    let register = allocate_input(used)?;
                    new_decls.extend_from_slice(&[
                        (4u32 << 24) | u32::from(OP_DCL_INPUT_SGV),
                        0x0010_1012,
                        register,
                        semantic,
                    ]);
                    Ok(register)
                };
                let vertex_register = find_sgv(NAME_VERTEX_ID, tokens, new_decls, used_inputs)?;
                signature_inputs.push(SignatureInput {
                    name: "SV_VertexID",
                    semantic_index: 0,
                    system_value_type: NAME_VERTEX_ID,
                    component_type: 1,
                    register: vertex_register,
                    mask: 1,
                    used_mask: 1,
                });
                emit(
                    &mut out,
                    OP_INE,
                    0,
                    &[
                        dest_temp(match_temp, 1),
                        input_register(vertex_register, 0),
                        immediate(vertex),
                    ],
                );
                let instance_register = find_sgv(NAME_INSTANCE_ID, tokens, new_decls, used_inputs)?;
                signature_inputs.push(SignatureInput {
                    name: "SV_InstanceID",
                    semantic_index: 0,
                    system_value_type: NAME_INSTANCE_ID,
                    component_type: 1,
                    register: instance_register,
                    mask: 1,
                    used_mask: 1,
                });
                emit(
                    &mut out,
                    OP_INE,
                    0,
                    &[
                        dest_temp(compare_temp, 1),
                        input_register(instance_register, 0),
                        immediate(instance),
                    ],
                );
                emit_or(&mut out, match_temp, match_temp, compare_temp);
            }
            Invocation::Fragment { x, y } => {
                let mut existing = None;
                for instruction in instructions {
                    if instruction.opcode == OP_DCL_INPUT_PS_SIV && instruction.len >= 4 {
                        let name = tokens[instruction.start + 3] & 0xffff;
                        if name == NAME_POSITION {
                            let register = tokens[instruction.start + 2];
                            let token = tokens[instruction.start + 1];
                            let mask = ((token >> 4) & 0xf) | 3;
                            tokens[instruction.start + 1] = (token & !0xf0) | (mask << 4);
                            existing = Some(register);
                            break;
                        }
                    }
                }
                let register = match existing {
                    Some(register) => register,
                    None => {
                        let register = allocate_input(used_inputs)?;
                        new_decls.extend_from_slice(&[
                            (4u32 << 24) | 0x2064,
                            0x0010_1032,
                            register,
                            NAME_POSITION,
                        ]);
                        register
                    }
                };
                signature_inputs.push(SignatureInput {
                    name: "SV_Position",
                    semantic_index: 0,
                    system_value_type: NAME_POSITION,
                    component_type: 3,
                    register,
                    mask: 0xf,
                    used_mask: 0x3,
                });
                let coordinate = |component: u32| -> u8 { (component as u8) * 0x55 };
                emit(
                    &mut out,
                    OP_LT,
                    0,
                    &[
                        dest_temp(match_temp, 1),
                        input_register(register, coordinate(0)),
                        immediate((x as f32).to_bits()),
                    ],
                );
                let append_compare =
                    |out: &mut Vec<u32>, opcode: u16, component: u32, value: f32| {
                        emit(
                            out,
                            opcode,
                            0,
                            &[
                                dest_temp(compare_temp, 1),
                                input_register(register, coordinate(component)),
                                immediate(value.to_bits()),
                            ],
                        );
                        emit_or(out, match_temp, match_temp, compare_temp);
                    };
                append_compare(&mut out, OP_GE, 0, (x as f32) + 1.0);
                append_compare(&mut out, OP_LT, 1, y as f32);
                append_compare(&mut out, OP_GE, 1, (y as f32) + 1.0);
            }
            Invocation::Object { .. } | Invocation::Tile { .. } => {
                return Err(Error::DxbcUnsupported(format!(
                    "stage {} cannot be traced through DXBC",
                    invocation.stage().name()
                )));
            }
            Invocation::Compute { x, y, z } => {
                let mut found = None;
                for instruction in instructions {
                    if instruction.opcode == OP_DCL_INPUT && instruction.len >= 2 {
                        let operand = tokens[instruction.start + 1];
                        if (operand >> 12) & 0xff == OPERAND_TYPE_INPUT_THREAD_ID {
                            tokens[instruction.start + 1] = (operand & !0xf0) | (7 << 4);
                            found = Some(());
                            break;
                        }
                    }
                }
                if found.is_none() {
                    new_decls
                        .extend_from_slice(&[(2u32 << 24) | u32::from(OP_DCL_INPUT), 0x0002_0072]);
                }
                let targets = [x, y, z];
                for (component, target) in targets.into_iter().enumerate() {
                    let destination = if component == 0 {
                        match_temp
                    } else {
                        compare_temp
                    };
                    emit(
                        &mut out,
                        OP_INE,
                        0,
                        &[
                            dest_temp(destination, 1),
                            thread_id(component as u32),
                            immediate(target),
                        ],
                    );
                    if component > 0 {
                        emit_or(&mut out, match_temp, match_temp, compare_temp);
                    }
                }
            }
            Invocation::Geometry {
                primitive,
                invocation,
            } => {
                ensure_special_decl(
                    tokens,
                    instructions,
                    new_decls,
                    OPERAND_TYPE_INPUT_PRIMITIVE_ID,
                    &[(2u32 << 24) | u32::from(OP_DCL_INPUT), 0xb000],
                    None,
                );
                ensure_special_decl(
                    tokens,
                    instructions,
                    new_decls,
                    OPERAND_TYPE_INPUT_GS_INSTANCE_ID,
                    &[(2u32 << 24) | u32::from(OP_DCL_INPUT), 0x25000],
                    None,
                );
                emit(
                    &mut out,
                    OP_INE,
                    0,
                    &[
                        dest_temp(match_temp, 1),
                        special_scalar(OPERAND_TYPE_INPUT_PRIMITIVE_ID),
                        immediate(primitive),
                    ],
                );
                emit(
                    &mut out,
                    OP_INE,
                    0,
                    &[
                        dest_temp(compare_temp, 1),
                        special_component(OPERAND_TYPE_INPUT_GS_INSTANCE_ID, 0),
                        immediate(invocation),
                    ],
                );
                emit_or(&mut out, match_temp, match_temp, compare_temp);
            }
            Invocation::TessellationControl { patch, vertex } => {
                ensure_special_decl(
                    tokens,
                    instructions,
                    new_decls,
                    OPERAND_TYPE_INPUT_PRIMITIVE_ID,
                    &[(2u32 << 24) | u32::from(OP_DCL_INPUT), 0xb000],
                    None,
                );
                ensure_special_decl(
                    tokens,
                    instructions,
                    new_decls,
                    OPERAND_TYPE_INPUT_CONTROL_POINT_ID,
                    &[(2u32 << 24) | u32::from(OP_DCL_INPUT), 0x16000],
                    None,
                );
                emit(
                    &mut out,
                    OP_INE,
                    0,
                    &[
                        dest_temp(match_temp, 1),
                        special_scalar(OPERAND_TYPE_INPUT_PRIMITIVE_ID),
                        immediate(patch),
                    ],
                );
                emit(
                    &mut out,
                    OP_INE,
                    0,
                    &[
                        dest_temp(compare_temp, 1),
                        special_scalar(OPERAND_TYPE_INPUT_CONTROL_POINT_ID),
                        immediate(vertex),
                    ],
                );
                emit_or(&mut out, match_temp, match_temp, compare_temp);
            }
            Invocation::TessellationEvaluation { patch, coord } => {
                ensure_special_decl(
                    tokens,
                    instructions,
                    new_decls,
                    OPERAND_TYPE_INPUT_PRIMITIVE_ID,
                    &[(2u32 << 24) | u32::from(OP_DCL_INPUT), 0xb000],
                    None,
                );
                ensure_special_decl(
                    tokens,
                    instructions,
                    new_decls,
                    OPERAND_TYPE_INPUT_DOMAIN_POINT,
                    &[(2u32 << 24) | u32::from(OP_DCL_INPUT), 0x1c072],
                    Some(7),
                );
                emit(
                    &mut out,
                    OP_INE,
                    0,
                    &[
                        dest_temp(match_temp, 1),
                        special_scalar(OPERAND_TYPE_INPUT_PRIMITIVE_ID),
                        immediate(patch),
                    ],
                );
                const EPSILON: f32 = 1e-6;
                for (component, target) in coord.into_iter().enumerate() {
                    let lower = (target - EPSILON).to_bits();
                    let upper = (target + EPSILON).to_bits();
                    emit(
                        &mut out,
                        OP_LT,
                        0,
                        &[
                            dest_temp(compare_temp, 1),
                            domain_component(component as u32),
                            immediate(lower),
                        ],
                    );
                    emit_or(&mut out, match_temp, match_temp, compare_temp);
                    emit(
                        &mut out,
                        OP_LT,
                        0,
                        &[
                            dest_temp(compare_temp, 1),
                            immediate(upper),
                            domain_component(component as u32),
                        ],
                    );
                    emit_or(&mut out, match_temp, match_temp, compare_temp);
                }
            }
            other => {
                return Err(Error::DxbcUnsupported(format!(
                    "stage {} cannot be traced through DXBC",
                    other.stage().name()
                )));
            }
        },
    }
    emit(
        &mut out,
        OP_MOV,
        0,
        &[dest_temp(base_temp, 1), immediate(0)],
    );
    Ok(out)
}

fn point_text(opcode: u16, dest: Dest) -> String {
    let letters = ['x', 'y', 'z', 'w'];
    let mask = (0..4)
        .filter(|component| dest.mask & (1 << component) != 0)
        .map(|component| letters[component])
        .collect::<String>();
    let prefix = if dest.register_type == OPERAND_TYPE_OUTPUT {
        'o'
    } else {
        'r'
    };
    format!("{} {prefix}{}.{}", mnemonic(opcode), dest.register, mask)
}

fn emit_point(
    out: &mut Vec<u32>,
    slot: u32,
    capacity: u32,
    point: u32,
    base_temp: u32,
    dest: Dest,
    model: ResourceModel,
) {
    let slot_temp = base_temp;
    let address_two_temp = base_temp + 1;
    let address_temp = base_temp + 2;
    let tag_temp = base_temp + 3;
    emit(
        out,
        OP_UMIN,
        0,
        &[
            dest_temp(address_temp, 1),
            src_temp_component(slot_temp, 0),
            immediate(capacity),
        ],
    );
    emit(
        out,
        OP_ISHL,
        0,
        &[
            dest_temp(address_temp, 1),
            src_temp_component(address_temp, 0),
            immediate(6),
        ],
    );
    emit(
        out,
        OP_IADD,
        0,
        &[
            dest_temp(address_two_temp, 1),
            src_temp_component(address_temp, 0),
            immediate(PAYLOAD_WORD * 4),
        ],
    );
    emit(out, OP_MOV, 0, &[dest_temp(tag_temp, 1), immediate(point)]);
    emit_store_raw(
        out,
        slot,
        address_temp,
        src_temp_component(tag_temp, 0),
        model,
    );
    let mut remaining = dest.mask.count_ones();
    for component in 0..4u32 {
        if dest.mask & (1 << component) == 0 {
            continue;
        }
        emit_store_raw(
            out,
            slot,
            address_two_temp,
            src_register_component(dest.register_type, dest.register, component),
            model,
        );
        remaining -= 1;
        if remaining > 0 {
            emit(
                out,
                OP_IADD,
                0,
                &[
                    dest_temp(address_two_temp, 1),
                    src_temp_component(address_two_temp, 0),
                    immediate(4),
                ],
            );
        }
    }
    emit(
        out,
        OP_IADD,
        0,
        &[
            dest_temp(slot_temp, 1),
            src_temp_component(slot_temp, 0),
            immediate(1),
        ],
    );
}

fn instruction_word_flags(tokens: &[u32], start: usize) -> u32 {
    tokens.get(start).copied().unwrap_or(0)
}

fn operand_kind(
    operand: &Operand,
    temp_kinds: &std::collections::BTreeMap<u32, ScalarKind>,
) -> ScalarKind {
    if operand.register_type == OPERAND_TYPE_TEMP
        && operand.index_dimension == 1
        && let Some(Some(register)) = operand.index.first()
        && let Some(kind) = temp_kinds.get(register)
    {
        return *kind;
    }
    ScalarKind::Uint32
}

fn source_component_operand(operand: &Operand, component: u32) -> Option<Vec<u32>> {
    if operand.relative {
        return None;
    }
    if operand.register_type == OPERAND_TYPE_IMMEDIATE32 {
        let count = usize::from(operand.immediate_count);
        if count == 0 {
            return None;
        }
        let index = (component as usize).min(count - 1);
        return Some(immediate(operand.immediates[index]));
    }
    if operand.index_dimension > 1 {
        return None;
    }
    let mut header = 2 | (2 << 2) | ((component & 3) << 4) | (operand.register_type << 12);
    if operand.index_dimension == 1 {
        let register = operand.index.first().copied().flatten()?;
        header |= 1 << 20;
        Some(vec![header, register])
    } else {
        Some(vec![header])
    }
}

fn emit_workgroup_allocate(
    out: &mut Vec<u32>,
    slot: u32,
    capacity: u32,
    counter_offset: u64,
    base_temp: u32,
    model: ResourceModel,
) -> u32 {
    let offset = u32::try_from(counter_offset).expect("trace counter offset fits u32");
    emit(
        out,
        OP_IMM_ATOMIC_IADD,
        0,
        &[
            dest_temp(base_temp + 7, 1),
            uav_pointer_operand(slot, model),
            immediate(offset),
            immediate(1),
        ],
    );
    emit(
        out,
        OP_UMIN,
        0,
        &[
            dest_temp(base_temp, 1),
            src_temp_component(base_temp + 7, 0),
            immediate(capacity),
        ],
    );
    emit(
        out,
        OP_ISHL,
        0,
        &[
            dest_temp(base_temp + 2, 1),
            src_temp_component(base_temp, 0),
            immediate(6),
        ],
    );
    base_temp + 2
}

fn emit_workgroup_header(
    out: &mut Vec<u32>,
    slot: u32,
    address_temp: u32,
    base_temp: u32,
    tag: u32,
    model: ResourceModel,
) {
    emit(
        out,
        OP_MOV,
        0,
        &[dest_temp(base_temp + 3, 1), immediate(tag)],
    );
    emit_store_raw(
        out,
        slot,
        address_temp,
        src_temp_component(base_temp + 3, 0),
        model,
    );
    emit(
        out,
        OP_IADD,
        0,
        &[
            dest_temp(base_temp + 1, 1),
            src_temp_component(address_temp, 0),
            immediate(INVOCATION_WORD * 4),
        ],
    );
    emit_store_raw(
        out,
        slot,
        base_temp + 1,
        src_temp_component(base_temp + 6, 0),
        model,
    );
    emit(
        out,
        OP_IADD,
        0,
        &[
            dest_temp(base_temp + 1, 1),
            src_temp_component(address_temp, 0),
            immediate(PAYLOAD_WORD * 4),
        ],
    );
}

fn emit_workgroup_word(
    out: &mut Vec<u32>,
    slot: u32,
    base_temp: u32,
    model: ResourceModel,
    value: u32,
    advance: bool,
) {
    emit(
        out,
        OP_MOV,
        0,
        &[dest_temp(base_temp + 3, 1), immediate(value)],
    );
    emit_store_raw(
        out,
        slot,
        base_temp + 1,
        src_temp_component(base_temp + 3, 0),
        model,
    );
    if advance {
        emit(
            out,
            OP_IADD,
            0,
            &[
                dest_temp(base_temp + 1, 1),
                src_temp_component(base_temp + 1, 0),
                immediate(4),
            ],
        );
    }
}

fn advance_workgroup_payload(out: &mut Vec<u32>, base_temp: u32) {
    emit(
        out,
        OP_IADD,
        0,
        &[
            dest_temp(base_temp + 1, 1),
            src_temp_component(base_temp + 1, 0),
            immediate(4),
        ],
    );
}

fn emit_workgroup_point(
    out: &mut Vec<u32>,
    slot: u32,
    capacity: u32,
    counter_offset: u64,
    point: u32,
    base_temp: u32,
    dest: Dest,
    model: ResourceModel,
) {
    let address = emit_workgroup_allocate(out, slot, capacity, counter_offset, base_temp, model);
    emit_workgroup_header(out, slot, address, base_temp, point, model);
    let mut remaining = dest.mask.count_ones();
    for component in 0..4u32 {
        if dest.mask & (1 << component) == 0 {
            continue;
        }
        emit_store_raw(
            out,
            slot,
            base_temp + 1,
            src_register_component(dest.register_type, dest.register, component),
            model,
        );
        remaining -= 1;
        if remaining > 0 {
            advance_workgroup_payload(out, base_temp);
        }
    }
}

fn emit_workgroup_inline_point(
    out: &mut Vec<u32>,
    slot: u32,
    capacity: u32,
    counter_offset: u64,
    base_temp: u32,
    point: u32,
    components: &[u32],
    value: &Operand,
    model: ResourceModel,
) {
    let address = emit_workgroup_allocate(out, slot, capacity, counter_offset, base_temp, model);
    emit_workgroup_header(out, slot, address, base_temp, point, model);
    let mut remaining = components.len();
    for &component in components {
        if let Some(source) = source_component_operand(value, component) {
            emit(out, OP_MOV, 0, &[dest_temp(base_temp + 3, 1), source]);
            emit_store_raw(
                out,
                slot,
                base_temp + 1,
                src_temp_component(base_temp + 3, 0),
                model,
            );
        } else {
            emit_workgroup_word(out, slot, base_temp, model, 0, false);
        }
        remaining = remaining.saturating_sub(1);
        if remaining > 0 {
            advance_workgroup_payload(out, base_temp);
        }
    }
}

fn emit_workgroup_barrier(
    out: &mut Vec<u32>,
    slot: u32,
    capacity: u32,
    counter_offset: u64,
    base_temp: u32,
    kind: BarrierKind,
    signature: BarrierSignature,
    model: ResourceModel,
) {
    let address = emit_workgroup_allocate(out, slot, capacity, counter_offset, base_temp, model);
    emit_workgroup_header(out, slot, address, base_temp, BARRIER_TAG, model);
    let execution = signature
        .execution_scope
        .map_or(0, |scope| scope.wrapping_add(1));
    let memory = signature
        .memory_scope
        .map_or(0, |scope| scope.wrapping_add(1));
    let words = [kind.wire(), execution, memory, signature.semantics];
    for (index, word) in words.into_iter().enumerate() {
        emit_workgroup_word(out, slot, base_temp, model, word, index + 1 < words.len());
    }
}

fn invocation_program_type(stage: crate::trace::TraceStage) -> Result<u32> {
    use crate::trace::TraceStage;
    match stage {
        TraceStage::Fragment => Ok(0),
        TraceStage::Vertex => Ok(1),
        TraceStage::Geometry => Ok(2),
        TraceStage::TessellationControl => Ok(3),
        TraceStage::TessellationEvaluation => Ok(4),
        TraceStage::Compute => Ok(5),
        other => Err(Error::DxbcUnsupported(format!(
            "stage {} cannot be traced through DXBC",
            other.name()
        ))),
    }
}

pub fn instrument(code: &[u8], invocation: Invocation, capacity: u32) -> Result<Instrumented> {
    instrument_scope(code, TraceScope::Invocation(invocation), capacity)
}

pub fn instrument_with_lines(
    code: &[u8],
    invocation: Invocation,
    capacity: u32,
    lines: Option<&crate::dxbc::spdb::LineTable>,
) -> Result<Instrumented> {
    instrument_scope_with_lines(code, TraceScope::Invocation(invocation), capacity, lines)
}

pub fn instrument_reserved(
    code: &[u8],
    invocation: Invocation,
    capacity: u32,
    reserved_uav_slots: u32,
) -> Result<Instrumented> {
    instrument_reserved_scope_with_lines(
        code,
        TraceScope::Invocation(invocation),
        capacity,
        reserved_uav_slots,
        None,
    )
}

pub fn instrument_reserved_with_lines(
    code: &[u8],
    invocation: Invocation,
    capacity: u32,
    reserved_uav_slots: u32,
    lines: Option<&crate::dxbc::spdb::LineTable>,
) -> Result<Instrumented> {
    instrument_reserved_scope_with_lines(
        code,
        TraceScope::Invocation(invocation),
        capacity,
        reserved_uav_slots,
        lines,
    )
}

pub fn instrument_scope(code: &[u8], scope: TraceScope, capacity: u32) -> Result<Instrumented> {
    instrument_scope_with_lines(code, scope, capacity, None)
}

pub fn instrument_scope_with_lines(
    code: &[u8],
    scope: TraceScope,
    capacity: u32,
    lines: Option<&crate::dxbc::spdb::LineTable>,
) -> Result<Instrumented> {
    instrument_reserved_scope_with_lines(code, scope, capacity, 0, lines)
}

pub fn instrument_reserved_scope_with_lines(
    code: &[u8],
    scope: TraceScope,
    capacity: u32,
    reserved_uav_slots: u32,
    lines: Option<&crate::dxbc::spdb::LineTable>,
) -> Result<Instrumented> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(Error::TraceCapacity {
            capacity,
            max: MAX_CAPACITY,
        });
    }
    let workgroup_scope = matches!(scope, TraceScope::Workgroup { .. });
    let mut container = Container::parse(code)?;
    let chunk_index = container
        .chunks
        .iter()
        .position(|(id, _)| id == b"SHEX" || id == b"SHDR")
        .ok_or(Error::DxbcMalformed("missing shader chunk"))?;
    let data = container.chunks[chunk_index].1.clone();
    if data.len() % 4 != 0 {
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
    let expected_type = invocation_program_type(scope.stage())?;
    let program_type = tokens[0] >> 16;
    if program_type != expected_type {
        return Err(Error::DxbcUnsupported(format!(
            "shader program type {program_type} cannot run a {} invocation",
            scope.stage().name()
        )));
    }
    let major = ((tokens[0] >> 4) & 0xf) as u8;
    let minor = (tokens[0] & 0xf) as u8;
    let model = if major == 5 && minor >= 1 {
        ResourceModel::FiveOne
    } else {
        ResourceModel::Legacy
    };
    let instructions = parse_instructions(&tokens)?;
    let hull = scope.stage() == crate::trace::TraceStage::TessellationControl;
    let (region_start, region_end) = if hull {
        let phase = instructions
            .iter()
            .find(|instruction| instruction.opcode == OP_HS_CONTROL_POINT_PHASE)
            .ok_or_else(|| {
                Error::DxbcUnsupported("hull shader has no control point phase".to_owned())
            })?;
        let end = instructions
            .iter()
            .find(|instruction| {
                instruction.start > phase.start
                    && matches!(instruction.opcode, OP_HS_FORK_PHASE | OP_HS_JOIN_PHASE)
            })
            .map_or(tokens.len(), |instruction| instruction.start);
        (phase.start + phase.len, end)
    } else {
        (0, tokens.len())
    };
    let traceable: Vec<&Instruction> = instructions
        .iter()
        .filter(|instruction| instruction.start >= region_start && instruction.start < region_end)
        .collect();
    if !workgroup_scope
        && traceable
            .iter()
            .any(|instruction| instruction.opcode == OP_SYNC)
    {
        return Err(Error::DxbcUnsupported(
            "compute shaders using thread group synchronization".to_owned(),
        ));
    }
    let first_exec = traceable
        .iter()
        .find(|instruction| {
            !is_declaration(instruction.opcode) && instruction.opcode != OP_CUSTOMDATA
        })
        .map(|instruction| instruction.start);
    if hull && first_exec.is_none() {
        return Err(Error::DxbcUnsupported(
            "hull shader control point phase has no executable instructions".to_owned(),
        ));
    }
    let first_exec = first_exec.unwrap_or(tokens.len());
    let mut base_temp = 0u32;
    let mut temps_declared = false;
    let mut used_uavs = [false; MAX_UAV_SLOTS as usize];
    let mut used_inputs = BTreeSet::new();
    for instruction in &traceable {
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
                let register = tokens[instruction.start + 2];
                used_inputs.insert(register);
            }
        }
    }
    for instruction in &instructions {
        if matches!(
            instruction.opcode,
            OP_DCL_UAV_RAW | OP_DCL_UAV_TYPED | OP_DCL_UAV_STRUCTURED
        ) {
            let end = instruction.start + instruction.len;
            let mut position = instruction.start + 1;
            if tokens[instruction.start] & 0x8000_0000 != 0 {
                position = skip_extended(&tokens, position, end)?;
            }
            if model == ResourceModel::FiveOne {
                if position + 3 < end {
                    let lower = tokens[position + 2];
                    let upper = tokens[position + 3];
                    if lower <= upper && lower < MAX_UAV_SLOTS {
                        for slot in lower..=upper.min(MAX_UAV_SLOTS - 1) {
                            used_uavs[slot as usize] = true;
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
                        used_uavs[slot as usize] = true;
                    }
                }
            }
        }
    }
    let mut new_decls = Vec::new();
    if !temps_declared {
        new_decls.extend_from_slice(&[(2u32 << 24) | u32::from(OP_DCL_TEMPS), EXTRA_TEMPS]);
    }
    let uav_slot = (0..MAX_UAV_SLOTS)
        .rev()
        .find(|slot| !used_uavs[*slot as usize] && reserved_uav_slots & (1 << slot) == 0)
        .ok_or_else(|| Error::DxbcUnsupported("shader uses every UAV slot".to_owned()))?;
    new_decls.extend_from_slice(&uav_declaration(uav_slot, model));
    let mut signature_inputs = Vec::new();
    let mut prologue = build_guard(
        scope,
        &mut tokens,
        &traceable,
        &mut new_decls,
        &mut used_inputs,
        base_temp,
        &mut signature_inputs,
    )?;
    let mut output = Vec::with_capacity(tokens.len() + 1024);
    output.push(tokens[0]);
    output.push(0);
    let scratch_temp = base_temp + 4;
    let match_temp = base_temp + 5;
    let counter_offset = workgroup_scope.then(|| u64::from(capacity + 1) * u64::from(RECORD_BYTES));
    let mut temp_kinds: std::collections::BTreeMap<u32, ScalarKind> =
        std::collections::BTreeMap::new();
    let operand_lists: Vec<Option<Vec<Operand>>> = instructions
        .iter()
        .map(|instruction| {
            parse_instruction(
                &tokens,
                instruction.start,
                instruction.len,
                instruction.operand_start,
            )
            .ok()
        })
        .collect();
    let mut points = Vec::new();
    let mut inserted = false;
    for (instruction_index, instruction) in instructions.iter().enumerate() {
        if !inserted && instruction.start >= first_exec {
            output.extend_from_slice(&new_decls);
            output.append(&mut prologue);
            inserted = true;
        }
        let mut words = tokens[instruction.start..instruction.start + instruction.len].to_vec();
        if is_declaration(instruction.opcode) || instruction.opcode == OP_CUSTOMDATA {
            output.extend_from_slice(&words);
            continue;
        }
        if instruction.start < region_start || instruction.start >= region_end {
            output.extend_from_slice(&words);
            if let Some(dest) = instruction.dest
                && dest.register_type == OPERAND_TYPE_TEMP
                && let Some(kind) = instruction_kind(instruction.opcode)
            {
                temp_kinds.insert(dest.register, kind);
            }
            continue;
        }
        let operands = operand_lists[instruction_index].as_deref().unwrap_or(&[]);
        let tgsm = operands
            .iter()
            .find(|operand| operand.register_type == OPERAND_TYPE_THREAD_GROUP_SHARED_MEMORY);
        let tgsm_access = match instruction.opcode {
            OP_LD_RAW | OP_LD_STRUCTURED => Some(TraceAccess::Read),
            OP_STORE_RAW | OP_STORE_STRUCTURED => Some(TraceAccess::Write),
            OP_ATOMIC_MIN..=OP_ATOMIC_MAX => Some(TraceAccess::Atomic),
            _ => None,
        };
        let workgroup_memory = workgroup_scope && tgsm.is_some() && tgsm_access.is_some();
        if instruction.opcode == OP_SYNC && workgroup_scope {
            output.extend_from_slice(&words);
            let flags = instruction_word_flags(&tokens, instruction.start);
            let threads = flags & SYNC_THREAD_GROUP != 0;
            let group_memory = flags & SYNC_GROUP_MEMORY != 0;
            let kind = if threads {
                BarrierKind::Control
            } else {
                BarrierKind::Memory
            };
            let signature = BarrierSignature {
                execution_scope: None,
                memory_scope: None,
                semantics: u32::from(threads) | (u32::from(group_memory) << 1),
            };
            emit(&mut output, OP_IF, 0, &[src_temp_component(match_temp, 0)]);
            emit_workgroup_barrier(
                &mut output,
                uav_slot,
                capacity,
                counter_offset.expect("workgroup trace has a counter"),
                base_temp,
                kind,
                signature,
                model,
            );
            emit(&mut output, OP_ENDIF, 0, &[]);
            continue;
        }
        if workgroup_memory && instruction.dest.is_none() {
            output.extend_from_slice(&words);
            let access = tgsm_access.expect("shared memory instruction has an access");
            let shared = tgsm.expect("shared memory instruction references TGSM");
            let Some(value) = operands.last() else {
                continue;
            };
            let mask = shared.component_mask();
            let components: Vec<u32> = if mask == 0 {
                vec![0]
            } else {
                (0..4).filter(|c| mask & (1 << c) != 0).collect()
            };
            let kind = operand_kind(value, &temp_kinds);
            let point = points.len() as u32;
            points.push(TracePoint {
                result_id: point,
                instruction: format!(
                    "{} g{}",
                    mnemonic(instruction.opcode),
                    shared.index.first().and_then(|index| *index).unwrap_or(0)
                ),
                kind,
                components: components.len() as u32,
                memory: TraceMemory::Workgroup,
                access,
                role: TraceRole::Value,
                subgroup: None,
                source: lines.and_then(|table| {
                    u32::try_from(instruction.start)
                        .ok()
                        .and_then(|offset| offset.checked_mul(4))
                        .and_then(|offset| table.lookup(offset))
                }),
            });
            emit(&mut output, OP_IF, 0, &[src_temp_component(match_temp, 0)]);
            emit_workgroup_inline_point(
                &mut output,
                uav_slot,
                capacity,
                counter_offset.expect("workgroup trace has a counter"),
                base_temp,
                point,
                &components,
                value,
                model,
            );
            emit(&mut output, OP_ENDIF, 0, &[]);
            continue;
        }
        let Some(dest) = instruction.dest else {
            output.extend_from_slice(&words);
            continue;
        };
        let Some(kind) = instruction_kind(instruction.opcode) else {
            output.extend_from_slice(&words);
            continue;
        };
        if dest.register_type == OPERAND_TYPE_TEMP {
            temp_kinds.insert(dest.register, kind);
        }
        let components = dest.mask.count_ones();
        if components == 0 || components * kind.words() > RECORD_BYTES / 4 - PAYLOAD_WORD {
            output.extend_from_slice(&words);
            continue;
        }
        let mut trace_dest = dest;
        if dest.register_type == OPERAND_TYPE_OUTPUT {
            let relative = instruction.operand_start - instruction.start;
            let Some(destination) = words.get_mut(relative) else {
                output.extend_from_slice(&words);
                continue;
            };
            *destination = (*destination & !(0xff << 12)) | (OPERAND_TYPE_TEMP << 12);
            let Some(register) = words.get_mut(relative + 1) else {
                output.extend_from_slice(&words);
                continue;
            };
            *register = scratch_temp;
            trace_dest = Dest {
                register: scratch_temp,
                register_type: OPERAND_TYPE_TEMP,
                mask: dest.mask,
            };
        }
        output.extend_from_slice(&words);
        if dest.register_type == OPERAND_TYPE_OUTPUT {
            for component in 0..4u32 {
                if dest.mask & (1 << component) == 0 {
                    continue;
                }
                emit(
                    &mut output,
                    OP_MOV,
                    0,
                    &[
                        dest_output_component(dest.register, component),
                        src_temp_component(scratch_temp, component),
                    ],
                );
            }
        }
        let memory = if dest.register_type == OPERAND_TYPE_OUTPUT {
            TraceMemory::Output
        } else if workgroup_memory {
            TraceMemory::Workgroup
        } else {
            TraceMemory::Register
        };
        let access = match memory {
            TraceMemory::Output => TraceAccess::Write,
            TraceMemory::Workgroup => tgsm_access.unwrap_or(TraceAccess::Value),
            TraceMemory::Register => TraceAccess::Value,
        };
        let point = points.len() as u32;
        points.push(TracePoint {
            result_id: point,
            instruction: point_text(instruction.opcode, dest),
            kind,
            components,
            memory,
            access,
            role: TraceRole::Value,
            subgroup: None,
            source: lines.and_then(|table| {
                u32::try_from(instruction.start)
                    .ok()
                    .and_then(|offset| offset.checked_mul(4))
                    .and_then(|offset| table.lookup(offset))
            }),
        });
        emit(&mut output, OP_IF, 0, &[src_temp_component(match_temp, 0)]);
        if workgroup_scope {
            emit_workgroup_point(
                &mut output,
                uav_slot,
                capacity,
                counter_offset.expect("workgroup trace has a counter"),
                point,
                base_temp,
                trace_dest,
                model,
            );
        } else {
            emit_point(
                &mut output,
                uav_slot,
                capacity,
                point,
                base_temp,
                trace_dest,
                model,
            );
        }
        emit(&mut output, OP_ENDIF, 0, &[]);
    }
    if !inserted {
        output.extend_from_slice(&new_decls);
        output.append(&mut prologue);
    }
    let total = u32::try_from(output.len())
        .map_err(|_| Error::DxbcUnsupported("shader program is too large".to_owned()))?;
    output[1] = total;
    let mut bytes = Vec::with_capacity(output.len() * 4);
    for word in &output {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    container.chunks[chunk_index].1 = bytes;
    if !signature_inputs.is_empty() {
        let signature_index = container.chunks.iter().position(|(id, _)| id == b"ISGN");
        let existing = signature_index.map(|index| container.chunks[index].1.as_slice());
        let payload = append_signature_inputs(existing, &signature_inputs)?;
        match signature_index {
            Some(index) => container.chunks[index].1 = payload,
            None => container.chunks.push((*b"ISGN", payload)),
        }
    }
    let buffer_bytes = if workgroup_scope {
        u64::from(capacity + 2) * u64::from(RECORD_BYTES)
    } else {
        u64::from(capacity + 1) * u64::from(RECORD_BYTES)
    };
    Ok(Instrumented {
        bytecode: container.assemble(),
        points,
        uav_slot,
        capacity,
        buffer_bytes,
        counter_offset,
    })
}

pub struct HullMirror {
    pub bytecode: Vec<u8>,
    pub signature: Signature,
    pub layout: StreamOutputLayout,
    pub uav_slot: u32,
    pub output_control_points: u32,
}

fn dest_output_component(register: u32, component: u32) -> Vec<u32> {
    vec![2 | (1 << (4 + component)) | (2 << 12) | (1 << 20), register]
}

pub fn instrument_hull_output(code: &[u8], reserved_uav_slots: u32) -> Result<HullMirror> {
    let declarations = super::hull_declarations(code).ok_or(Error::DxbcUnsupported(
        "hull shader has no tessellation declarations".to_owned(),
    ))?;
    let output_control_points = declarations.output_control_points.unwrap_or(0);
    if output_control_points == 0 || output_control_points > 32 {
        return Err(Error::DxbcUnsupported(format!(
            "hull shader output control point count {output_control_points} cannot be captured"
        )));
    }
    let signature = output_signature(code)?;
    let layout = stream_output_layout(&signature)?;
    let mut container = Container::parse(code)?;
    let chunk_index = container
        .chunks
        .iter()
        .position(|(id, _)| id == b"SHEX" || id == b"SHDR")
        .ok_or(Error::DxbcMalformed("missing shader chunk"))?;
    let data = container.chunks[chunk_index].1.clone();
    if data.len() % 4 != 0 {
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
    let program_type = tokens[0] >> 16;
    if program_type != 3 {
        return Err(Error::DxbcUnsupported(format!(
            "shader program type {program_type} is not a hull shader"
        )));
    }
    let major = ((tokens[0] >> 4) & 0xf) as u8;
    let minor = (tokens[0] & 0xf) as u8;
    let model = if major == 5 && minor >= 1 {
        ResourceModel::FiveOne
    } else {
        ResourceModel::Legacy
    };
    let instructions = parse_instructions(&tokens)?;
    let phase = instructions
        .iter()
        .find(|instruction| instruction.opcode == OP_HS_CONTROL_POINT_PHASE)
        .ok_or_else(|| {
            Error::DxbcUnsupported("hull shader has no control point phase".to_owned())
        })?;
    let region_start = phase.start + phase.len;
    let region_end = instructions
        .iter()
        .find(|instruction| {
            instruction.start > phase.start
                && matches!(instruction.opcode, OP_HS_FORK_PHASE | OP_HS_JOIN_PHASE)
        })
        .map_or(tokens.len(), |instruction| instruction.start);
    let traceable: Vec<&Instruction> = instructions
        .iter()
        .filter(|instruction| instruction.start >= region_start && instruction.start < region_end)
        .collect();
    let first_exec = traceable
        .iter()
        .find(|instruction| {
            !is_declaration(instruction.opcode) && instruction.opcode != OP_CUSTOMDATA
        })
        .map(|instruction| instruction.start)
        .ok_or_else(|| {
            Error::DxbcUnsupported("hull shader control point phase has no instructions".to_owned())
        })?;
    const HULL_TEMPS: u32 = 5;
    let mut shadow_registers: Vec<u32> = layout.entry.iter().map(|entry| entry.register).collect();
    shadow_registers.sort_unstable();
    shadow_registers.dedup();
    let total_new_temps = HULL_TEMPS
        .checked_add(u32::try_from(shadow_registers.len()).unwrap_or(u32::MAX))
        .ok_or(Error::DxbcMalformed("temp register overflow"))?;
    let mut base_temp = 0u32;
    let mut temps_declared = false;
    for instruction in &traceable {
        if instruction.opcode == OP_DCL_TEMPS && instruction.len >= 2 {
            if temps_declared {
                return Err(Error::DxbcMalformed("duplicate temp declaration"));
            }
            temps_declared = true;
            let old = tokens[instruction.start + 1];
            base_temp = old;
            tokens[instruction.start + 1] = old
                .checked_add(total_new_temps)
                .ok_or(Error::DxbcMalformed("temp register overflow"))?;
        }
    }
    let shadow_start = base_temp + HULL_TEMPS;
    let shadow_of = |register: u32| -> Result<u32> {
        let index = shadow_registers
            .iter()
            .position(|candidate| *candidate == register)
            .ok_or_else(|| {
                Error::DxbcUnsupported(format!(
                    "hull shader writes undeclared output register o{register}"
                ))
            })?;
        Ok(shadow_start + u32::try_from(index).expect("output register index fits u32"))
    };
    for instruction in &instructions {
        if instruction.start < region_start
            || instruction.start >= region_end
            || is_declaration(instruction.opcode)
            || instruction.opcode == OP_CUSTOMDATA
            || !has_dest(instruction.opcode)
        {
            continue;
        }
        let position = instruction.operand_start;
        if position + 1 >= tokens.len() {
            continue;
        }
        let operand = tokens[position];
        let register_type = (operand >> 12) & 0xff;
        if register_type != 2 {
            continue;
        }
        if operand & (1 << 23) != 0 {
            return Err(Error::DxbcUnsupported(
                "hull shader control point phase uses dynamic output register indexing".to_owned(),
            ));
        }
        let register = tokens[position + 1];
        let shadow = shadow_of(register)?;
        tokens[position] = operand & !(0xff << 12);
        tokens[position + 1] = shadow;
    }
    let mut used_uavs = [false; MAX_UAV_SLOTS as usize];
    for instruction in &instructions {
        if matches!(
            instruction.opcode,
            OP_DCL_UAV_RAW | OP_DCL_UAV_TYPED | OP_DCL_UAV_STRUCTURED
        ) {
            let end = instruction.start + instruction.len;
            let mut position = instruction.start + 1;
            if tokens[instruction.start] & 0x8000_0000 != 0 {
                position = skip_extended(&tokens, position, end)?;
            }
            if model == ResourceModel::FiveOne {
                if position + 3 < end {
                    let lower = tokens[position + 2];
                    let upper = tokens[position + 3];
                    if lower <= upper && lower < MAX_UAV_SLOTS {
                        for slot in lower..=upper.min(MAX_UAV_SLOTS - 1) {
                            used_uavs[slot as usize] = true;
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
                        used_uavs[slot as usize] = true;
                    }
                }
            }
        }
    }
    let uav_slot = (0..MAX_UAV_SLOTS)
        .rev()
        .find(|slot| !used_uavs[*slot as usize] && reserved_uav_slots & (1 << slot) == 0)
        .ok_or_else(|| Error::DxbcUnsupported("shader uses every UAV slot".to_owned()))?;
    let mut new_decls = Vec::new();
    if !temps_declared {
        new_decls.extend_from_slice(&[(2u32 << 24) | u32::from(OP_DCL_TEMPS), total_new_temps]);
    }
    new_decls.extend_from_slice(&uav_declaration(uav_slot, model));
    ensure_special_decl(
        &mut tokens,
        &traceable,
        &mut new_decls,
        OPERAND_TYPE_INPUT_PRIMITIVE_ID,
        &[(2u32 << 24) | u32::from(OP_DCL_INPUT), 0xb000],
        None,
    );
    ensure_special_decl(
        &mut tokens,
        &traceable,
        &mut new_decls,
        OPERAND_TYPE_INPUT_CONTROL_POINT_ID,
        &[(2u32 << 24) | u32::from(OP_DCL_INPUT), 0x16000],
        None,
    );
    let slot_temp = base_temp;
    let shift_temp = base_temp + 1;
    let acc_temp = base_temp + 2;
    let base_addr = base_temp + 3;
    let addr_temp = base_temp + 4;
    let mut prologue = Vec::new();
    emit(
        &mut prologue,
        OP_MOV,
        0,
        &[dest_temp(acc_temp, 1), immediate(0)],
    );
    for bit in 0..6u32 {
        if output_control_points & (1 << bit) == 0 {
            continue;
        }
        if bit == 0 {
            emit(
                &mut prologue,
                OP_MOV,
                0,
                &[
                    dest_temp(shift_temp, 1),
                    special_scalar(OPERAND_TYPE_INPUT_PRIMITIVE_ID),
                ],
            );
        } else {
            emit(
                &mut prologue,
                OP_ISHL,
                0,
                &[
                    dest_temp(shift_temp, 1),
                    special_scalar(OPERAND_TYPE_INPUT_PRIMITIVE_ID),
                    immediate(bit),
                ],
            );
        }
        emit(
            &mut prologue,
            OP_IADD,
            0,
            &[
                dest_temp(acc_temp, 1),
                src_temp_component(acc_temp, 0),
                src_temp_component(shift_temp, 0),
            ],
        );
    }
    emit(
        &mut prologue,
        OP_MOV,
        0,
        &[
            dest_temp(shift_temp, 1),
            special_scalar(OPERAND_TYPE_INPUT_CONTROL_POINT_ID),
        ],
    );
    emit(
        &mut prologue,
        OP_IADD,
        0,
        &[
            dest_temp(slot_temp, 1),
            src_temp_component(acc_temp, 0),
            src_temp_component(shift_temp, 0),
        ],
    );
    emit(
        &mut prologue,
        OP_MOV,
        0,
        &[dest_temp(base_addr, 1), immediate(0)],
    );
    let stride_words = layout.stride / 4;
    for bit in 0..8u32 {
        if stride_words & (1 << bit) == 0 {
            continue;
        }
        emit(
            &mut prologue,
            OP_ISHL,
            0,
            &[
                dest_temp(shift_temp, 1),
                src_temp_component(slot_temp, 0),
                immediate(bit + 2),
            ],
        );
        emit(
            &mut prologue,
            OP_IADD,
            0,
            &[
                dest_temp(base_addr, 1),
                src_temp_component(base_addr, 0),
                src_temp_component(shift_temp, 0),
            ],
        );
    }
    let mut output = Vec::with_capacity(tokens.len() + 512);
    output.push(tokens[0]);
    output.push(0);
    let mut inserted = false;
    for instruction in &instructions {
        if !inserted && instruction.start >= first_exec {
            output.extend_from_slice(&new_decls);
            output.append(&mut prologue);
            inserted = true;
        }
        if instruction.start >= region_start
            && instruction.start < region_end
            && instruction.opcode == OP_RET
        {
            emit(
                &mut output,
                OP_MOV,
                0,
                &[dest_temp(addr_temp, 1), src_temp_component(base_addr, 0)],
            );
            for entry in &layout.entry {
                let shadow = shadow_of(entry.register)?;
                for component in 0..u32::from(entry.component_count) {
                    let target = u32::from(entry.start_component) + component;
                    emit(
                        &mut output,
                        OP_MOV,
                        0,
                        &[
                            dest_output_component(entry.register, target),
                            src_temp_component(shadow, target),
                        ],
                    );
                    emit_store_raw(
                        &mut output,
                        uav_slot,
                        addr_temp,
                        src_temp_component(shadow, target),
                        model,
                    );
                    emit(
                        &mut output,
                        OP_IADD,
                        0,
                        &[
                            dest_temp(addr_temp, 1),
                            src_temp_component(addr_temp, 0),
                            immediate(4),
                        ],
                    );
                }
            }
        }
        output.extend_from_slice(&tokens[instruction.start..instruction.start + instruction.len]);
    }
    if !inserted {
        output.extend_from_slice(&new_decls);
        output.append(&mut prologue);
    }
    let total = u32::try_from(output.len())
        .map_err(|_| Error::DxbcUnsupported("shader program is too large".to_owned()))?;
    output[1] = total;
    let mut bytes = Vec::with_capacity(output.len() * 4);
    for word in &output {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    container.chunks[chunk_index].1 = bytes;
    Ok(HullMirror {
        bytecode: container.assemble(),
        signature,
        layout,
        uav_slot,
        output_control_points,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        NAME_POSITION, OP_IF, OP_RET, RECORD_BYTES, SignatureInput, instrument,
        instrument_reserved, instrument_scope,
    };
    use crate::dxbc::checksum::dxbc_checksum;
    use crate::error::Error;
    use crate::trace::{Invocation, ScalarKind};

    fn container(tokens: &[u32]) -> Vec<u8> {
        let mut program = Vec::with_capacity(tokens.len() * 4);
        for word in tokens {
            program.extend_from_slice(&word.to_le_bytes());
        }
        let header_size = 32 + 4;
        let chunk_offset = header_size;
        let total = chunk_offset + 8 + program.len();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"DXBC");
        bytes.extend_from_slice(&[0u8; 16]);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&(total as u32).to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&(chunk_offset as u32).to_le_bytes());
        bytes.extend_from_slice(b"SHEX");
        bytes.extend_from_slice(&(program.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&program);
        let digest = dxbc_checksum(&bytes[20..]);
        bytes[4..20].copy_from_slice(&digest);
        bytes
    }

    fn compute_program() -> Vec<u32> {
        vec![
            0x0005_0050,
            0,
            0x0100_086a,
            0x0200_005f,
            0x0002_0032,
            0x0200_0068,
            0x0000_0001,
            0x0700_0023,
            0x0010_0012,
            0x0000_0000,
            0x0002_000a,
            0x0000_4001,
            0x0000_0003,
            0x0002_001a,
            0x0100_003e,
        ]
    }

    fn rebuild_length(tokens: &mut [u32]) {
        tokens[1] = tokens.len() as u32;
    }

    fn mov_literal(register: u32, value: u32) -> Vec<u32> {
        vec![
            0x0500_0036,
            2 | (1 << 4) | (1 << 20),
            register,
            0x4001,
            value,
        ]
    }

    fn mov_output_literal(register: u32, mask: u8, value: u32) -> Vec<u32> {
        vec![
            0x0500_0036,
            2 | (u32::from(mask) << 4) | (2 << 12) | (1 << 20),
            register,
            0x4001,
            value,
        ]
    }

    fn stage_program(version: u32, body: &[Vec<u32>]) -> Vec<u32> {
        let mut tokens = vec![version, 0];
        tokens.extend_from_slice(&[0x0200_0068, 1]);
        for instruction in body {
            tokens.extend_from_slice(instruction);
        }
        tokens.extend_from_slice(&[0x0100_003e]);
        rebuild_length(&mut tokens);
        tokens
    }

    fn shex_tokens(bytecode: &[u8]) -> Vec<u32> {
        let offset = bytecode
            .windows(4)
            .position(|window| window == b"SHEX")
            .expect("shader chunk");
        let size = u32::from_le_bytes(
            bytecode[offset + 4..offset + 8]
                .try_into()
                .expect("chunk size"),
        ) as usize;
        bytecode[offset + 8..offset + 8 + size]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|word| u32::from_le_bytes(*word))
            .collect()
    }

    #[test]
    fn instruments_compute_instruction_values() {
        let mut tokens = compute_program();
        rebuild_length(&mut tokens);
        let code = container(&tokens);
        let result =
            instrument(&code, Invocation::Compute { x: 1, y: 2, z: 0 }, 16).expect("instrumented");
        assert_eq!(result.uav_slot, 7);
        assert_eq!(result.capacity, 16);
        assert_eq!(result.points.len(), 1);
        assert_eq!(result.points[0].instruction, "imad r0.x");
        assert_eq!(result.points[0].kind, ScalarKind::Int32);
        assert_eq!(result.points[0].components, 1);
        assert_eq!(&result.bytecode[..4], b"DXBC");
        let shex = result
            .bytecode
            .windows(4)
            .position(|window| window == b"SHEX")
            .expect("shader chunk");
        let size = u32::from_le_bytes(
            result.bytecode[shex + 4..shex + 8]
                .try_into()
                .expect("chunk size"),
        ) as usize;
        let words = (size / 4) as usize;
        let mut start = None;
        for index in 0..words {
            let offset = shex + 8 + index * 4;
            let word = u32::from_le_bytes(
                result.bytecode[offset..offset + 4]
                    .try_into()
                    .expect("word"),
            );
            if word & 0x7ff == 157 {
                start = Some(index);
                break;
            }
        }
        assert!(start.is_some());
        assert!(result.bytecode.len() > code.len());
        assert_eq!(RECORD_BYTES, 64);
    }

    #[test]
    fn guard_gates_trace_writes_without_skipping_shader_returns() {
        let program = stage_program(0x0000_0050, &[mov_literal(0, 1)]);
        let result = instrument(&container(&program), Invocation::Fragment { x: 0, y: 0 }, 8)
            .expect("fragment instrumentation");
        assert_eq!(result.points.len(), 1);
        let tokens = shex_tokens(&result.bytecode);
        let mut cursor = 2usize;
        let mut returns = 0;
        let mut if_zero = 0;
        let mut if_nonzero = 0;
        while cursor < tokens.len() {
            let token = tokens[cursor];
            let length = (token >> 24) as usize;
            assert!(length > 0);
            match token & 0x7ff {
                value if value == u32::from(OP_RET) => returns += 1,
                value if value == u32::from(OP_IF) => {
                    if token & (1 << 18) == 0 {
                        if_zero += 1;
                    } else {
                        if_nonzero += 1;
                    }
                }
                _ => {}
            }
            cursor += length;
        }
        assert_eq!(returns, 1);
        assert_eq!(if_zero, 1);
        assert_eq!(if_nonzero, 0);
    }

    #[test]
    fn instruments_output_register_writes_into_trace_points() {
        let vertex = stage_program(0x0001_0050, &[mov_output_literal(0, 0xf, 0x3f80_0000)]);
        let result = instrument(
            &container(&vertex),
            Invocation::Vertex {
                vertex: 0,
                instance: 0,
            },
            8,
        )
        .expect("vertex output instrumentation");
        assert_eq!(result.points.len(), 1);
        assert_eq!(result.points[0].instruction, "mov o0.xyzw");
        assert_eq!(result.points[0].kind, ScalarKind::Float32);
        assert_eq!(result.points[0].components, 4);
        assert!(result.bytecode.len() > container(&vertex).len());
    }

    #[test]
    fn rejects_unsupported_trace_inputs() {
        let mut tokens = compute_program();
        rebuild_length(&mut tokens);
        let code = container(&tokens);
        assert!(matches!(
            instrument(&code, Invocation::Compute { x: 0, y: 0, z: 0 }, 0),
            Err(Error::TraceCapacity { .. })
        ));
        assert!(matches!(
            instrument(
                &code,
                Invocation::Geometry {
                    primitive: 0,
                    invocation: 0
                },
                8
            ),
            Err(Error::DxbcUnsupported(_))
        ));
        let mut syncing = tokens.clone();
        syncing.insert(7, 0x0100_00be);
        rebuild_length(&mut syncing);
        let code = container(&syncing);
        assert!(matches!(
            instrument(&code, Invocation::Compute { x: 0, y: 0, z: 0 }, 8),
            Err(Error::DxbcUnsupported(_))
        ));
        let mut mutated = code;
        mutated[0] = b'X';
        assert!(matches!(
            instrument(&mutated, Invocation::Compute { x: 0, y: 0, z: 0 }, 8),
            Err(Error::DxbcMalformed(_))
        ));
    }

    #[test]
    fn instruments_geometry_hull_domain_and_vertex_guards() {
        let geometry = stage_program(0x0002_0050, &[mov_literal(0, 1)]);
        let result = instrument(
            &container(&geometry),
            Invocation::Geometry {
                primitive: 2,
                invocation: 1,
            },
            8,
        )
        .expect("geometry instrumentation");
        assert_eq!(result.points.len(), 1);
        let tokens = shex_tokens(&result.bytecode);
        assert!(tokens.windows(2).any(|pair| pair == [0x200_005f, 0xb000]));
        assert!(tokens.windows(2).any(|pair| pair == [0x200_005f, 0x25000]));

        let hull = stage_program(
            0x0003_0050,
            &[
                vec![0x0100_0071],
                vec![0x0100_0072],
                mov_literal(0, 1),
                vec![0x0100_0073],
                vec![0x0200_0068, 1],
                mov_literal(0, 2),
            ],
        );
        let result = instrument(
            &container(&hull),
            Invocation::TessellationControl {
                patch: 4,
                vertex: 2,
            },
            8,
        )
        .expect("hull instrumentation");
        assert_eq!(result.points.len(), 1);
        assert_eq!(result.points[0].instruction, "mov r0.x");
        let tokens = shex_tokens(&result.bytecode);
        assert!(tokens.windows(2).any(|pair| pair == [0x200_005f, 0xb000]));
        assert!(tokens.windows(2).any(|pair| pair == [0x200_005f, 0x16000]));

        let domain = stage_program(0x0004_0050, &[mov_literal(0, 3)]);
        let result = instrument(
            &container(&domain),
            Invocation::TessellationEvaluation {
                patch: 5,
                coord: [0.25, 0.5, 0.25],
            },
            8,
        )
        .expect("domain instrumentation");
        assert_eq!(result.points.len(), 1);
        let tokens = shex_tokens(&result.bytecode);
        assert!(tokens.windows(2).any(|pair| pair == [0x200_005f, 0x1c072]));

        let vertex = stage_program(0x0001_0050, &[mov_literal(0, 4)]);
        let result = instrument(
            &container(&vertex),
            Invocation::Vertex {
                vertex: 3,
                instance: 1,
            },
            8,
        )
        .expect("vertex instrumentation");
        assert_eq!(result.points.len(), 1);
        let tokens = shex_tokens(&result.bytecode);
        assert!(tokens.iter().any(|token| token == &0x0400_0060));
        let offset = result
            .bytecode
            .windows(4)
            .position(|window| window == b"ISGN")
            .expect("vertex input signature");
        let size = u32::from_le_bytes(
            result.bytecode[offset + 4..offset + 8]
                .try_into()
                .expect("signature size"),
        ) as usize;
        let payload = &result.bytecode[offset + 8..offset + 8 + size];
        let count = u32::from_le_bytes(payload[0..4].try_into().expect("count")) as usize;
        assert_eq!(count, 2);
        for (index, system_value) in [6u32, 8].into_iter().enumerate() {
            let base = 8 + index * 24;
            let system =
                u32::from_le_bytes(payload[base + 8..base + 12].try_into().expect("system"));
            let mask = u32::from_le_bytes(payload[base + 20..base + 24].try_into().expect("mask"));
            assert_eq!(system, system_value);
            assert_eq!(mask, 0x101);
        }
    }

    #[test]
    fn fragment_instrumentation_adds_position_to_input_signature() {
        let program = stage_program(0x0000_0050, &[mov_literal(0, 1)]);
        let result = instrument(&container(&program), Invocation::Fragment { x: 1, y: 2 }, 8)
            .expect("fragment instrumentation");
        assert_eq!(result.points.len(), 1);
        let tokens = shex_tokens(&result.bytecode);
        assert!(tokens.iter().any(|token| token == &0x0400_2064));
        let offset = result
            .bytecode
            .windows(4)
            .position(|window| window == b"ISGN")
            .expect("input signature chunk");
        let size = u32::from_le_bytes(
            result.bytecode[offset + 4..offset + 8]
                .try_into()
                .expect("signature size"),
        ) as usize;
        let payload = &result.bytecode[offset + 8..offset + 8 + size];
        assert_eq!(payload.len(), 44);
        assert_eq!(
            u32::from_le_bytes(payload[0..4].try_into().expect("count")),
            1
        );
        assert_eq!(
            u32::from_le_bytes(payload[8 + 8..8 + 12].try_into().expect("system value")),
            NAME_POSITION
        );
        assert_eq!(&payload[32..43], b"SV_Position");
    }

    #[test]
    fn signature_append_preserves_existing_elements_and_offsets() {
        let mut existing = Vec::new();
        existing.extend_from_slice(&1u32.to_le_bytes());
        existing.extend_from_slice(&8u32.to_le_bytes());
        existing.extend_from_slice(&32u32.to_le_bytes());
        existing.extend_from_slice(&0u32.to_le_bytes());
        existing.extend_from_slice(&0u32.to_le_bytes());
        existing.extend_from_slice(&3u32.to_le_bytes());
        existing.extend_from_slice(&0u32.to_le_bytes());
        existing.extend_from_slice(&0x0fu32.to_le_bytes());
        existing.extend_from_slice(b"FOO\0");
        let updated = super::append_signature_inputs(
            Some(&existing),
            &[SignatureInput {
                name: "SV_Position",
                semantic_index: 0,
                system_value_type: NAME_POSITION,
                component_type: 3,
                register: 0,
                mask: 0xf,
                used_mask: 0x3,
            }],
        )
        .expect("appended signature");
        assert_eq!(updated.len(), 72);
        assert_eq!(u32::from_le_bytes(updated[0..4].try_into().unwrap()), 2);
        assert_eq!(u32::from_le_bytes(updated[8..12].try_into().unwrap()), 56);
        assert_eq!(u32::from_le_bytes(updated[32..36].try_into().unwrap()), 60);
        assert_eq!(&updated[56..60], b"FOO\0");
        assert_eq!(&updated[60..71], b"SV_Position");
    }

    #[test]
    fn workgroup_scope_instruments_tgsm_atomics_barriers_and_invocation_ids() {
        let code = include_bytes!("../../../../tests/fixtures/workgroup_trace_cs50.dxbc");
        let result = instrument_scope(
            code,
            crate::trace::TraceScope::Workgroup {
                workgroup: [0, 0, 0],
            },
            8,
        )
        .expect("instrumented compute workgroup");
        assert_eq!(result.buffer_bytes, (8 + 2) * u64::from(RECORD_BYTES));
        assert_eq!(result.counter_offset, Some(9 * u64::from(RECORD_BYTES)));
        let shared: Vec<_> = result
            .points
            .iter()
            .filter(|point| point.memory == crate::trace::TraceMemory::Workgroup)
            .collect();
        assert_eq!(shared.len(), 4, "{shared:?}");
        assert_eq!(shared[0].access, crate::trace::TraceAccess::Write);
        assert_eq!(shared[1].access, crate::trace::TraceAccess::Read);
        assert_eq!(shared[2].access, crate::trace::TraceAccess::Atomic);
        assert_eq!(shared[3].access, crate::trace::TraceAccess::Read);
        assert!(
            shared[0].instruction.contains("store_structured"),
            "{}",
            shared[0].instruction
        );
        assert!(
            shared[2].instruction.contains("atomic_iadd"),
            "{}",
            shared[2].instruction
        );
        let tokens = shex_tokens(&result.bytecode);
        assert!(
            tokens
                .windows(2)
                .any(|pair| pair == [0x0200_005f, 0x0002_1072]),
            "group id input declaration"
        );
        assert!(
            tokens.windows(2).any(|pair| {
                pair[0] == 0x0200_005f && (pair[1] >> 12) & 0xff == 36 && (pair[1] & 0xf0) != 0
            }),
            "flattened thread input declaration"
        );
        let counter = tokens
            .iter()
            .position(|token| token & 0x7ff == 180 && (token >> 24) & 0x7f >= 4)
            .expect("atomic slot allocation instruction");
        let length = ((tokens[counter] >> 24) & 0x7f) as usize;
        assert!(
            tokens[counter..counter + length].contains(&576),
            "atomic slot allocation at the trace counter"
        );
        assert!(
            tokens.contains(&crate::trace::BARRIER_TAG),
            "barrier tag must be emitted"
        );
        assert!(
            result
                .points
                .iter()
                .any(|point| point.memory == crate::trace::TraceMemory::Register),
            "register points stay traceable"
        );
    }

    #[test]
    fn reserved_uav_slots_are_skipped() {
        let mut tokens = compute_program();
        rebuild_length(&mut tokens);
        let result = instrument_reserved(
            &container(&tokens),
            Invocation::Compute { x: 1, y: 2, z: 0 },
            8,
            1 << 7,
        )
        .expect("instrumented");
        assert_eq!(result.uav_slot, 6);
    }

    #[test]
    fn instruments_class_linkage_shader_with_function_tables() {
        let mut tokens = vec![
            0x0000_0050,
            0,
            0x0100_086a,
            0x0200_0090,
            0,
            0x0200_0090,
            1,
            0x0400_0091,
            0,
            1,
            0,
            0x0400_0091,
            1,
            1,
            1,
            0x0600_0092,
            0,
            1,
            0x0001_0002,
            0,
            1,
            0x0300_0065,
            0x1020f2,
            0,
            0x0200_0068,
            1,
            0x0500_0078,
            0,
            0x0021_3000,
            0,
            0,
        ];
        tokens.extend(mov_literal(0, 1));
        tokens.extend_from_slice(&[0x0100_003e, 0x0300_002c, 0x0011_1000, 0]);
        tokens.extend(mov_literal(0, 2));
        tokens.push(0x0100_003e);
        tokens.extend_from_slice(&[0x0300_002c, 0x0011_1000, 1]);
        tokens.extend(mov_literal(0, 3));
        tokens.push(0x0100_003e);
        rebuild_length(&mut tokens);
        let result = instrument(&container(&tokens), Invocation::Fragment { x: 1, y: 2 }, 8)
            .expect("class linkage instrumentation");
        assert_eq!(result.points.len(), 3);
        let rewritten = shex_tokens(&result.bytecode);
        assert!(rewritten.contains(&0x0500_0078));
        assert!(rewritten.contains(&0x0400_0091));
        assert!(rewritten.contains(&0x0600_0092));
    }

    #[test]
    fn emits_shader_model_5_1_uav_declarations_and_stores() {
        let tokens = stage_program(0x0005_0051, &[mov_literal(0, 7)]);
        let result = instrument(
            &container(&tokens),
            Invocation::Compute { x: 1, y: 2, z: 0 },
            8,
        )
        .expect("shader model 5.1 instrumentation");
        let tokens = shex_tokens(&result.bytecode);
        assert!(tokens.windows(6).any(|window| {
            window[0] & 0x7ff == 157
                && window[1] == 0x0031_ee46
                && window[2] == 0
                && window[3] == 7
                && window[4] == 7
                && window[5] == 0
        }));
        assert!(
            tokens
                .windows(3)
                .any(|window| { window[0] == 0x21e012 && window[1] == 0 && window[2] == 7 })
        );
    }
}
