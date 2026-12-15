use std::collections::BTreeSet;

use crate::error::{Error, Result};
use crate::trace::{Invocation, MAX_CAPACITY, ScalarKind, TracePoint};

use super::checksum::dxbc_checksum;
use super::mnemonics::mnemonic;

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
const OP_DCL_TEMPS: u16 = 104;
const OP_DCL_INPUT: u16 = 95;
const OP_DCL_INPUT_SGV: u16 = 96;
const OP_DCL_INPUT_PS_SIV: u16 = 100;
const OP_DCL_UAV_RAW: u16 = 157;
const OP_DCL_UAV_TYPED: u16 = 156;
const OP_DCL_UAV_STRUCTURED: u16 = 158;
const OP_CUSTOMDATA: u16 = 53;
const OP_SYNC: u16 = 190;

const OPERAND_TYPE_TEMP: u32 = 0;
const OPERAND_TYPE_INPUT: u32 = 1;
const OPERAND_TYPE_IMMEDIATE32: u32 = 4;
const OPERAND_TYPE_UNORDERED_ACCESS_VIEW: u32 = 30;
const OPERAND_TYPE_INPUT_THREAD_ID: u32 = 32;

const NAME_POSITION: u32 = 1;
const NAME_VERTEX_ID: u32 = 6;
const NAME_INSTANCE_ID: u32 = 8;

const EXTRA_TEMPS: u32 = 4;
pub const RECORD_BYTES: u32 = 64;
const PAYLOAD_WORD: u32 = 2;
const MAX_UAV_SLOTS: u32 = 8;

pub struct Instrumented {
    pub bytecode: Vec<u8>,
    pub points: Vec<TracePoint>,
    pub uav_slot: u32,
    pub capacity: u32,
}

#[derive(Clone, Copy)]
struct Dest {
    register: u32,
    mask: u8,
}

struct Instruction {
    start: usize,
    len: usize,
    opcode: u16,
    dest: Option<Dest>,
}

struct Container {
    version: [u8; 4],
    chunks: Vec<([u8; 4], Vec<u8>)>,
}

impl Container {
    fn parse(code: &[u8]) -> Result<Self> {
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

    fn assemble(&self) -> Vec<u8> {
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

fn read_u32(data: &[u8], offset: usize) -> Result<u32> {
    let end = offset
        .checked_add(4)
        .ok_or(Error::DxbcMalformed("word offset"))?;
    let bytes = data
        .get(offset..end)
        .ok_or(Error::DxbcMalformed("truncated word"))?;
    Ok(u32::from_le_bytes(bytes.try_into().expect("four bytes")))
}

fn skip_extended(tokens: &[u32], mut position: usize, end: usize) -> Result<usize> {
    while position < end {
        let value = tokens[position];
        position += 1;
        if value & 0x8000_0000 == 0 {
            return Ok(position);
        }
    }
    Err(Error::DxbcMalformed("truncated extended instruction token"))
}

fn is_declaration(opcode: u16) -> bool {
    matches!(opcode, 88..=106 | 113 | 143..=162 | 206)
}

fn has_dest(opcode: u16) -> bool {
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

fn parse_instructions(tokens: &[u32]) -> Result<Vec<Instruction>> {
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
                && register_type == OPERAND_TYPE_TEMP
                && dimension == 1
                && representation == 0
            {
                let mask = ((operand >> 4) & 0xf) as u8;
                if mask != 0 {
                    dest = Some(Dest {
                        register: tokens[position + 1],
                        mask,
                    });
                }
            }
        }
        instructions.push(Instruction {
            start: cursor,
            len: length,
            opcode,
            dest,
        });
        cursor = end;
    }
    Ok(instructions)
}

fn dest_temp(register: u32, mask: u8) -> Vec<u32> {
    vec![2 | (u32::from(mask) << 4) | (1 << 20), register]
}

fn src_temp_component(register: u32, component: u32) -> Vec<u32> {
    vec![2 | (2 << 2) | (component << 4) | (1 << 20), register]
}

fn immediate(value: u32) -> Vec<u32> {
    vec![1 | (OPERAND_TYPE_IMMEDIATE32 << 12), value]
}

fn uav_operand(slot: u32, mask: u8) -> Vec<u32> {
    vec![
        2 | (u32::from(mask) << 4) | (OPERAND_TYPE_UNORDERED_ACCESS_VIEW << 12) | (1 << 20),
        slot,
    ]
}

fn input_register(register: u32, swizzle: u8) -> Vec<u32> {
    vec![
        2 | (1 << 2) | (u32::from(swizzle) << 4) | (OPERAND_TYPE_INPUT << 12) | (1 << 20),
        register,
    ]
}

fn thread_id(component: u32) -> Vec<u32> {
    vec![2 | (2 << 2) | (component << 4) | (OPERAND_TYPE_INPUT_THREAD_ID << 12)]
}

fn emit(out: &mut Vec<u32>, opcode: u16, extra: u32, operands: &[Vec<u32>]) {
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

fn emit_store_raw(out: &mut Vec<u32>, slot: u32, address: u32, source: Vec<u32>) {
    emit(
        out,
        OP_STORE_RAW,
        0,
        &[uav_operand(slot, 1), src_temp_component(address, 0), source],
    );
}

fn build_guard(
    invocation: Invocation,
    tokens: &mut [u32],
    instructions: &[Instruction],
    new_decls: &mut Vec<u32>,
    used_inputs: &mut BTreeSet<u32>,
    base_temp: u32,
) -> Result<Vec<u32>> {
    let mut out = Vec::new();
    let match_temp = base_temp + 1;
    let compare_temp = base_temp + 2;
    let allocate_input = |used: &mut BTreeSet<u32>| -> Result<u32> {
        let register = (0..32u32)
            .find(|candidate| !used.contains(candidate))
            .ok_or_else(|| Error::DxbcUnsupported("no free shader input register".to_owned()))?;
        used.insert(register);
        Ok(register)
    };
    match invocation {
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
                        0x0010_10f2,
                        register,
                        NAME_POSITION,
                    ]);
                    register
                }
            };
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
            let append_compare = |out: &mut Vec<u32>, opcode: u16, component: u32, value: f32| {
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
                new_decls.extend_from_slice(&[(2u32 << 24) | u32::from(OP_DCL_INPUT), 0x0002_0072]);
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
        other => {
            return Err(Error::DxbcUnsupported(format!(
                "stage {} cannot be traced through DXBC",
                other.stage().name()
            )));
        }
    }
    let before = out.len();
    emit(
        &mut out,
        OP_IF,
        1 << 18,
        &[src_temp_component(match_temp, 0)],
    );
    emit(&mut out, OP_RET, 0, &[]);
    emit(&mut out, OP_ENDIF, 0, &[]);
    debug_assert!(out.len() > before);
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
    format!("{} r{}.{}", mnemonic(opcode), dest.register, mask)
}

fn emit_point(
    out: &mut Vec<u32>,
    slot: u32,
    capacity: u32,
    point: u32,
    base_temp: u32,
    dest: Dest,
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
    emit_store_raw(out, slot, address_temp, src_temp_component(tag_temp, 0));
    let mut remaining = dest.mask.count_ones();
    for component in 0..4u32 {
        if dest.mask & (1 << component) == 0 {
            continue;
        }
        emit_store_raw(
            out,
            slot,
            address_two_temp,
            src_temp_component(dest.register, component),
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

pub fn instrument(code: &[u8], invocation: Invocation, capacity: u32) -> Result<Instrumented> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(Error::TraceCapacity {
            capacity,
            max: MAX_CAPACITY,
        });
    }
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
    let instructions = parse_instructions(&tokens)?;
    if instructions
        .iter()
        .any(|instruction| instruction.opcode == OP_SYNC)
    {
        return Err(Error::DxbcUnsupported(
            "compute shaders using thread group synchronization".to_owned(),
        ));
    }
    let first_exec = instructions
        .iter()
        .find(|instruction| {
            !is_declaration(instruction.opcode) && instruction.opcode != OP_CUSTOMDATA
        })
        .map(|instruction| instruction.start)
        .unwrap_or(tokens.len());
    let mut base_temp = 0u32;
    let mut temps_declared = false;
    let mut used_uavs = [false; MAX_UAV_SLOTS as usize];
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
        if matches!(
            instruction.opcode,
            OP_DCL_UAV_RAW | OP_DCL_UAV_TYPED | OP_DCL_UAV_STRUCTURED
        ) {
            let end = instruction.start + instruction.len;
            let mut position = instruction.start + 1;
            if tokens[instruction.start] & 0x8000_0000 != 0 {
                position = skip_extended(&tokens, position, end)?;
            }
            if position + 1 < end {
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
    let mut new_decls = Vec::new();
    if !temps_declared {
        new_decls.extend_from_slice(&[(2u32 << 24) | u32::from(OP_DCL_TEMPS), EXTRA_TEMPS]);
    }
    let uav_slot = (0..MAX_UAV_SLOTS)
        .rev()
        .find(|slot| !used_uavs[*slot as usize])
        .ok_or_else(|| Error::DxbcUnsupported("shader uses every UAV slot".to_owned()))?;
    new_decls.extend_from_slice(&[
        (3u32 << 24) | u32::from(OP_DCL_UAV_RAW),
        0x0011_e000,
        uav_slot,
    ]);
    let mut prologue = build_guard(
        invocation,
        &mut tokens,
        &instructions,
        &mut new_decls,
        &mut used_inputs,
        base_temp,
    )?;
    let mut output = Vec::with_capacity(tokens.len() + 1024);
    output.push(tokens[0]);
    output.push(0);
    let mut points = Vec::new();
    let mut inserted = false;
    for instruction in &instructions {
        if !inserted && instruction.start >= first_exec {
            output.extend_from_slice(&new_decls);
            output.append(&mut prologue);
            inserted = true;
        }
        output.extend_from_slice(&tokens[instruction.start..instruction.start + instruction.len]);
        if is_declaration(instruction.opcode) || instruction.opcode == OP_CUSTOMDATA {
            continue;
        }
        let Some(dest) = instruction.dest else {
            continue;
        };
        let Some(kind) = instruction_kind(instruction.opcode) else {
            continue;
        };
        let components = dest.mask.count_ones();
        if components == 0 || components * kind.words() > RECORD_BYTES / 4 - PAYLOAD_WORD {
            continue;
        }
        let point = points.len() as u32;
        points.push(TracePoint {
            result_id: point,
            instruction: point_text(instruction.opcode, dest),
            kind,
            components,
        });
        emit_point(&mut output, uav_slot, capacity, point, base_temp, dest);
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
    Ok(Instrumented {
        bytecode: container.assemble(),
        points,
        uav_slot,
        capacity,
    })
}

#[cfg(test)]
mod tests {
    use super::{RECORD_BYTES, instrument};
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
}
