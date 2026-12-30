use crate::dxbc::signature::{output_signature, stream_output_layout};
use crate::error::{Error, Result};
use crate::interface::ScalarKind;
use crate::meshout::LeafKind;
use crate::output_mirror::{OutputMapping, OutputMirror, SignatureSlot};

use super::trace::{
    Container, Instruction, ResourceModel, SignatureInput, append_signature_inputs, dest_temp,
    emit, emit_store_raw, has_dest, immediate, is_declaration, parse_instructions, skip_extended,
    src_temp_component, uav_declaration,
};

const OP_CUSTOM_DATA: u16 = 53;
const OP_DCL_TEMPS: u16 = 104;
const OP_DCL_INPUT_SGV: u16 = 96;
const OP_MOV: u16 = 54;
const OP_IADD: u16 = 30;
const OP_IMUL: u16 = 38;
const OP_RET: u16 = 62;
const OP_DCL_UAV_TYPED: u16 = 156;
const OP_DCL_UAV_RAW: u16 = 157;
const OP_DCL_UAV_STRUCTURED: u16 = 158;

const OPERAND_TYPE_INPUT: u32 = 1;
const OPERAND_TYPE_OUTPUT: u32 = 2;
const OPERAND_TYPE_TEMP: u32 = 0;

const NAME_VERTEX_ID: u32 = 6;
const NAME_INSTANCE_ID: u32 = 8;
pub(super) const MAX_UAV_SLOTS: u32 = 8;

pub struct InstrumentedVertex {
    pub bytecode: Vec<u8>,
    pub output: OutputMirror,
}

fn dxil_system_value(value: u32) -> u32 {
    match value {
        1 => 3,
        2 => 6,
        3 => 7,
        7 => 10,
        other => other,
    }
}

pub(super) fn dest_output_component(register: u32, component: u32) -> Vec<u32> {
    vec![
        2 | (1 << (4 + component)) | (OPERAND_TYPE_OUTPUT << 12) | (1 << 20),
        register,
    ]
}

fn input_component(register: u32, component: u32) -> Vec<u32> {
    vec![
        2 | (2 << 2) | (component << 4) | (OPERAND_TYPE_INPUT << 12) | (1 << 20),
        register,
    ]
}

pub(super) fn emit_imul(out: &mut Vec<u32>, dest: u32, left: Vec<u32>, right: Vec<u32>) {
    emit(
        out,
        OP_IMUL,
        0,
        &[vec![0xd000], dest_temp(dest, 1), left, right],
    );
}

pub(super) fn register_type(operand: u32) -> u32 {
    (operand >> 12) & 0xff
}

pub(super) fn operand_dimension(operand: u32) -> u32 {
    (operand >> 20) & 3
}

pub(super) fn build_output(code: &[u8]) -> Result<(OutputMirror, Vec<u32>)> {
    let signature = output_signature(code)?;
    let layout = stream_output_layout(&signature)?;
    let mut slots = Vec::with_capacity(layout.entry.len());
    let mut cursor = 0u32;
    for (index, entry) in layout.entry.iter().enumerate() {
        let parameter = signature.parameter.iter().find(|parameter| {
            parameter.register == entry.register
                && parameter.semantic.eq_ignore_ascii_case(&entry.semantic)
                && parameter.index == entry.index
        });
        let (scalar, system_value) = match parameter {
            Some(parameter) => (
                parameter.component.scalar(),
                dxil_system_value(parameter.system_value),
            ),
            None => (
                crate::interface::ScalarType {
                    kind: ScalarKind::Float,
                    width: 32,
                },
                0,
            ),
        };
        let width = scalar.size().max(4);
        let components = u32::from(entry.component_count.max(1));
        let packed = width.checked_mul(components).ok_or(Error::LayoutOverflow)?;
        let offset = crate::align_up(cursor, width)?;
        cursor = offset.checked_add(packed).ok_or(Error::LayoutOverflow)?;
        slots.push(SignatureSlot {
            name: entry.semantic.clone(),
            semantic_index: entry.index,
            sig_id: index as u32,
            row: entry.register,
            row_count: 1,
            start_column: entry.start_component,
            column_count: entry.component_count.max(1),
            scalar,
            system_value,
            offset,
            leaf: LeafKind::Vector {
                scalar,
                count: components,
            },
        });
    }
    let stride = crate::align_up(cursor, 16)?;
    let mut registers: Vec<u32> = slots.iter().map(|slot| slot.row).collect();
    registers.sort_unstable();
    registers.dedup();
    let uav_slot = 0;
    Ok((
        OutputMirror {
            stride,
            slot: slots,
            uav_slot,
            range_id: 0,
        },
        registers,
    ))
}

pub(super) fn used_uavs(
    tokens: &[u32],
    instructions: &[Instruction],
    model: ResourceModel,
) -> [bool; 8] {
    let mut used = [false; 8];
    for instruction in instructions {
        if instruction.opcode != OP_DCL_UAV_TYPED
            && instruction.opcode != OP_DCL_UAV_RAW
            && instruction.opcode != OP_DCL_UAV_STRUCTURED
        {
            continue;
        }
        let end = instruction.start + instruction.len;
        let mut position = instruction.start + 1;
        if tokens[instruction.start] & 0x8000_0000 != 0 {
            position = skip_extended(tokens, position, end).unwrap_or(end);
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
            if register_type(operand) == 30 && operand_dimension(operand) == 1 {
                let slot = tokens[position + 1];
                if slot < MAX_UAV_SLOTS {
                    used[slot as usize] = true;
                }
            }
        }
    }
    used
}

fn input_registers(
    code: &[u8],
    tokens: &[u32],
    instructions: &[Instruction],
) -> std::collections::BTreeSet<u32> {
    let mut used = std::collections::BTreeSet::new();
    if let Ok(signature) = super::signature::input_signature(code) {
        for parameter in signature.parameter {
            used.insert(parameter.register);
        }
    }
    for instruction in instructions {
        if matches!(instruction.opcode, 95..=100) && instruction.len >= 3 {
            let operand = tokens[instruction.start + 1];
            if register_type(operand) == OPERAND_TYPE_INPUT {
                used.insert(tokens[instruction.start + 2]);
            }
        }
    }
    used
}

fn find_sgv(
    code: &[u8],
    tokens: &mut [u32],
    instructions: &[Instruction],
    new_decls: &mut Vec<u32>,
    used_inputs: &mut std::collections::BTreeSet<u32>,
    semantic: u32,
) -> Result<u32> {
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
    let register = match super::trace::signature_input_register(code, semantic) {
        Some(register) => {
            used_inputs.insert(register);
            register
        }
        None => (0..32u32)
            .find(|candidate| !used_inputs.contains(candidate))
            .ok_or_else(|| {
                Error::DxbcUnsupported("no free vertex shader input register".to_owned())
            })?,
    };
    used_inputs.insert(register);
    new_decls.extend_from_slice(&[
        (4u32 << 24) | u32::from(OP_DCL_INPUT_SGV),
        0x0010_1012,
        register,
        semantic,
    ]);
    Ok(register)
}

pub fn instrument_vertex_output(
    code: &[u8],
    mapping: OutputMapping,
    reserved_uav_slots: u32,
) -> Result<InstrumentedVertex> {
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
    if program_type != 1 {
        return Err(Error::DxbcUnsupported(format!(
            "shader program type {program_type} is not a vertex shader"
        )));
    }
    let original_major = ((tokens[0] >> 4) & 0xf) as u8;
    let minor = (tokens[0] & 0xf) as u8;
    if original_major < 5 {
        tokens[0] = (tokens[0] & !0xff) | (5 << 4);
    }
    let major = ((tokens[0] >> 4) & 0xf) as u8;
    let model = if major == 5 && minor >= 1 {
        ResourceModel::FiveOne
    } else {
        ResourceModel::Legacy
    };
    let instructions = parse_instructions(&tokens)?;
    let (mut output_mirror, shadow_registers) = build_output(code)?;
    let used = used_uavs(&tokens, &instructions, model);
    let uav_slot = (0..MAX_UAV_SLOTS)
        .rev()
        .find(|slot| !used[*slot as usize] && reserved_uav_slots & (1 << slot) == 0)
        .ok_or_else(|| Error::DxbcUnsupported("shader uses every UAV slot".to_owned()))?;
    output_mirror.uav_slot = uav_slot;

    const FIXED_TEMPS: u32 = 3;
    let total_new_temps = FIXED_TEMPS
        .checked_add(u32::try_from(shadow_registers.len()).unwrap_or(u32::MAX))
        .ok_or(Error::DxbcMalformed("temp register overflow"))?;
    let mut base_temp = 0u32;
    let mut temps_declared = false;
    for instruction in &instructions {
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
    let shadow_start = base_temp + FIXED_TEMPS;
    let shadow_of = |register: u32| -> Result<u32> {
        let index = shadow_registers
            .iter()
            .position(|candidate| *candidate == register)
            .ok_or_else(|| {
                Error::DxbcUnsupported(format!(
                    "vertex shader writes undeclared output register o{register}"
                ))
            })?;
        Ok(shadow_start + u32::try_from(index).expect("shadow index fits u32"))
    };
    for instruction in &instructions {
        if is_declaration(instruction.opcode)
            || instruction.opcode == OP_CUSTOM_DATA
            || !has_dest(instruction.opcode)
        {
            continue;
        }
        let position = instruction.operand_start;
        if position + 1 >= tokens.len() {
            continue;
        }
        let operand = tokens[position];
        if register_type(operand) != OPERAND_TYPE_OUTPUT || operand_dimension(operand) != 1 {
            continue;
        }
        if operand & (1 << 23) != 0 {
            return Err(Error::DxbcUnsupported(
                "vertex shader uses dynamic output register indexing".to_owned(),
            ));
        }
        let register = tokens[position + 1];
        let shadow = shadow_of(register)?;
        tokens[position] = (operand & !(0xff << 12)) | (OPERAND_TYPE_TEMP << 12);
        tokens[position + 1] = shadow;
    }
    let mut new_decls = Vec::new();
    if !temps_declared {
        new_decls.extend_from_slice(&[(2u32 << 24) | u32::from(OP_DCL_TEMPS), total_new_temps]);
    }
    new_decls.extend_from_slice(&uav_declaration(uav_slot, model));
    let mut used_inputs = input_registers(code, &tokens, &instructions);
    let vertex_register = find_sgv(
        code,
        &mut tokens,
        &instructions,
        &mut new_decls,
        &mut used_inputs,
        NAME_VERTEX_ID,
    )?;
    let instance_register = find_sgv(
        code,
        &mut tokens,
        &instructions,
        &mut new_decls,
        &mut used_inputs,
        NAME_INSTANCE_ID,
    )?;
    let mut signature_inputs = vec![
        SignatureInput {
            name: "SV_VertexID",
            semantic_index: 0,
            system_value_type: NAME_VERTEX_ID,
            component_type: 1,
            register: vertex_register,
            mask: 1,
            used_mask: 1,
        },
        SignatureInput {
            name: "SV_InstanceID",
            semantic_index: 0,
            system_value_type: NAME_INSTANCE_ID,
            component_type: 1,
            register: instance_register,
            mask: 1,
            used_mask: 1,
        },
    ];
    signature_inputs.sort_by_key(|input| input.register);
    let first_exec = instructions
        .iter()
        .find(|instruction| {
            !is_declaration(instruction.opcode) && instruction.opcode != OP_CUSTOM_DATA
        })
        .map(|instruction| instruction.start)
        .unwrap_or(tokens.len());
    let base_addr_temp = base_temp;
    let work_temp = base_temp + 1;
    let scratch_temp = base_temp + 2;
    let mut prologue = Vec::new();
    emit_imul(
        &mut prologue,
        base_addr_temp,
        input_component(instance_register, 0),
        immediate(mapping.span),
    );
    emit(
        &mut prologue,
        OP_IADD,
        0,
        &[
            dest_temp(scratch_temp, 1),
            input_component(vertex_register, 0),
            immediate(mapping.vertex_base.wrapping_neg()),
        ],
    );
    emit(
        &mut prologue,
        OP_IADD,
        0,
        &[
            dest_temp(base_addr_temp, 1),
            src_temp_component(base_addr_temp, 0),
            src_temp_component(scratch_temp, 0),
        ],
    );
    emit_imul(
        &mut prologue,
        base_addr_temp,
        src_temp_component(base_addr_temp, 0),
        immediate(output_mirror.stride),
    );
    let mut body = Vec::with_capacity(tokens.len() + 1024);
    body.push(tokens[0]);
    body.push(0);
    let mut inserted = false;
    for instruction in &instructions {
        if !inserted && instruction.start >= first_exec {
            body.extend_from_slice(&new_decls);
            body.append(&mut prologue);
            inserted = true;
        }
        if instruction.opcode == OP_RET {
            for slot in &output_mirror.slot {
                let shadow = shadow_of(slot.row)?;
                for component in 0..u32::from(slot.column_count.max(1)) {
                    let source_component = u32::from(slot.start_column) + component;
                    let byte_offset = slot
                        .offset
                        .checked_add(component.saturating_mul(slot.scalar.size().max(4)))
                        .ok_or(Error::LayoutOverflow)?;
                    emit(
                        &mut body,
                        OP_IADD,
                        0,
                        &[
                            dest_temp(work_temp, 1),
                            src_temp_component(base_addr_temp, 0),
                            immediate(byte_offset),
                        ],
                    );
                    emit_store_raw(
                        &mut body,
                        uav_slot,
                        work_temp,
                        src_temp_component(shadow, source_component),
                        model,
                    );
                    emit(
                        &mut body,
                        OP_MOV,
                        0,
                        &[
                            dest_output_component(slot.row, source_component),
                            src_temp_component(shadow, source_component),
                        ],
                    );
                }
            }
        }
        body.extend_from_slice(&tokens[instruction.start..instruction.start + instruction.len]);
    }
    if !inserted {
        body.extend_from_slice(&new_decls);
        body.append(&mut prologue);
    }
    let total = u32::try_from(body.len())
        .map_err(|_| Error::DxbcUnsupported("shader program is too large".to_owned()))?;
    body[1] = total;
    let mut bytes = Vec::with_capacity(body.len() * 4);
    for word in &body {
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
    Ok(InstrumentedVertex {
        bytecode: container.assemble(),
        output: output_mirror,
    })
}
