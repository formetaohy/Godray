use std::collections::BTreeSet;

use crate::error::{Error, Result};
use crate::interface::{MeshBuiltIn, ScalarKind, ScalarType};
use crate::meshout::{LeafKind, OutputLeaf};
use crate::vsout::{VertexMapping, VertexOutput, VertexSlot, pack_slot_offsets};

use super::trace::{
    Container, EXTRA_TEMPS, Instruction, MAX_UAV_SLOTS, NAME_INSTANCE_ID, NAME_VERTEX_ID,
    OP_DCL_TEMPS, OP_RET, ResourceModel, SignatureInput, append_signature_inputs, dest_temp, emit,
    emit_store_raw, find_sgv, immediate, input_register, output_operand, parse_instructions,
    read_u32, scan_used_uavs, src_temp_component, uav_declaration,
};

const OP_IADD: u16 = 30;
const OP_IMUL: u16 = 38;

#[derive(Clone, Debug, PartialEq)]
pub struct InstrumentedVertex {
    pub bytecode: Vec<u8>,
    pub output: VertexOutput,
    pub uav_slot: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputElement {
    pub name: String,
    pub semantic_index: u32,
    pub system_value_type: u32,
    pub component_type: u32,
    pub register: u32,
    pub mask: u8,
}

pub fn parse_output_signature(data: &[u8]) -> Result<Vec<OutputElement>> {
    if data.len() < 8 {
        return Err(Error::DxbcMalformed("truncated output signature"));
    }
    let count = read_u32(data, 0)? as usize;
    let offset = read_u32(data, 4)? as usize;
    if offset != 8 {
        return Err(Error::DxbcMalformed("unsupported output signature offset"));
    }
    let end = offset
        .checked_add(
            count
                .checked_mul(24)
                .ok_or(Error::DxbcMalformed("output signature size"))?,
        )
        .ok_or(Error::DxbcMalformed("output signature size"))?;
    if end > data.len() {
        return Err(Error::DxbcMalformed("truncated output signature elements"));
    }
    let mut elements = Vec::with_capacity(count);
    for index in 0..count {
        let base = offset + index * 24;
        let name_offset = read_u32(data, base)? as usize;
        let name_bytes = data
            .get(name_offset..)
            .ok_or(Error::DxbcMalformed("output signature name"))?;
        let name_len = name_bytes
            .iter()
            .position(|byte| *byte == 0)
            .ok_or(Error::DxbcMalformed("output signature name"))?;
        let name = std::str::from_utf8(&name_bytes[..name_len])
            .map_err(|_| Error::DxbcMalformed("output signature name encoding"))?
            .to_owned();
        elements.push(OutputElement {
            name,
            semantic_index: read_u32(data, base + 4)?,
            system_value_type: read_u32(data, base + 8)?,
            component_type: read_u32(data, base + 12)?,
            register: read_u32(data, base + 16)?,
            mask: (read_u32(data, base + 20)? & 0xf) as u8,
        });
    }
    Ok(elements)
}

fn element_scalar(element: &OutputElement) -> Result<ScalarType> {
    let kind = match element.component_type {
        1 => ScalarKind::UnsignedInt,
        2 => ScalarKind::SignedInt,
        3 => ScalarKind::Float,
        other => {
            return Err(Error::DxbcUnsupported(format!(
                "vertex output {} uses component type {other}",
                element.name
            )));
        }
    };
    Ok(ScalarType { kind, width: 32 })
}

fn semantic_built_in(element: &OutputElement) -> Option<MeshBuiltIn> {
    match element.system_value_type {
        1 => Some(MeshBuiltIn::Position),
        5 => Some(MeshBuiltIn::ClipDistance),
        6 => Some(MeshBuiltIn::CullDistance),
        _ => {
            let normalized = element
                .name
                .trim_end_matches(|c: char| c.is_ascii_digit())
                .to_ascii_uppercase();
            match normalized.as_str() {
                "SV_POSITION" | "POSITION" => Some(MeshBuiltIn::Position),
                "SV_CLIPDISTANCE" | "CLIPDISTANCE" => Some(MeshBuiltIn::ClipDistance),
                "SV_CULLDISTANCE" | "CULLDISTANCE" => Some(MeshBuiltIn::CullDistance),
                _ => None,
            }
        }
    }
}

pub fn slots_of(elements: &[OutputElement]) -> Result<Vec<VertexSlot>> {
    let mut slots = Vec::with_capacity(elements.len());
    for (index, element) in elements.iter().enumerate() {
        if element.mask == 0 {
            continue;
        }
        let scalar = element_scalar(element)?;
        let count = element.mask.count_ones().max(1);
        slots.push(VertexSlot {
            variable: index as u32,
            name: if element.semantic_index == 0 {
                element.name.clone()
            } else {
                format!("{}{}", element.name, element.semantic_index)
            },
            location: Some(element.register),
            component: Some(element.mask.trailing_zeros()),
            built_in: semantic_built_in(element),
            flat: !matches!(scalar.kind, ScalarKind::Float),
            offset: 0,
            leaf: vec![OutputLeaf {
                path: vec![0],
                offset: 0,
                kind: LeafKind::Vector { scalar, count },
                member_built_in: None,
            }],
        });
    }
    Ok(slots)
}

pub fn instrument(
    code: &[u8],
    mapping: &VertexMapping,
    reserved_uav_slots: u32,
) -> Result<InstrumentedVertex> {
    let mut container = Container::parse(code)?;
    let signature_index = container
        .chunks
        .iter()
        .position(|(id, _)| id == b"OSGN" || id == b"OSG1" || id == b"OSG0")
        .ok_or(Error::DxbcMalformed("missing output signature"))?;
    let elements = parse_output_signature(&container.chunks[signature_index].1)?;
    let mut slots = slots_of(&elements)?;
    if slots.is_empty() {
        return Err(Error::DxbcUnsupported(
            "vertex shader output signature is empty".to_owned(),
        ));
    }
    let stride = pack_slot_offsets(&mut slots)?;
    let chunk_index = container
        .chunks
        .iter()
        .position(|(id, _)| id == b"SHEX" || id == b"SHDR")
        .ok_or(Error::DxbcMalformed("missing shader chunk"))?;
    let data = container.chunks[chunk_index].1.clone();
    if data.len() % 4 != 0 {
        return Err(Error::DxbcMalformed("unaligned shader chunk"));
    }
    let (words, _) = data.as_chunks::<4>();
    let mut tokens: Vec<u32> = words.iter().map(|word| u32::from_le_bytes(*word)).collect();
    if tokens.len() < 2 {
        return Err(Error::DxbcMalformed("empty shader program"));
    }
    let program_type = tokens[0] >> 16;
    if program_type != 1 {
        return Err(Error::DxbcUnsupported(format!(
            "shader program type {program_type} cannot export vertex outputs"
        )));
    }
    let major = ((tokens[0] >> 4) & 0xf) as u8;
    let minor = (tokens[0] & 0xf) as u8;
    let model = ResourceModel::of(major, minor);
    let instructions = parse_instructions(&tokens)?;
    let references: Vec<&Instruction> = instructions.iter().collect();
    let mut base_temp = 0u32;
    let mut temps_declared = false;
    let mut used_inputs = BTreeSet::new();
    for instruction in &references {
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
        if matches!(instruction.opcode, 95..=100) && instruction.len >= 3 {
            let operand = tokens[instruction.start + 1];
            let register_type = (operand >> 12) & 0xff;
            let dimension = (operand >> 20) & 3;
            if register_type == 1 && dimension == 1 {
                used_inputs.insert(tokens[instruction.start + 2]);
            }
        }
    }
    let used_uavs = scan_used_uavs(&tokens, &references, model)?;
    let uav_slot = (0..MAX_UAV_SLOTS)
        .rev()
        .find(|slot| !used_uavs[*slot as usize] && reserved_uav_slots & (1 << slot) == 0)
        .ok_or_else(|| Error::DxbcUnsupported("shader uses every UAV slot".to_owned()))?;
    let mut new_decls = Vec::new();
    if !temps_declared {
        new_decls.extend_from_slice(&[(2u32 << 24) | u32::from(OP_DCL_TEMPS), EXTRA_TEMPS]);
    }
    new_decls.extend_from_slice(&uav_declaration(uav_slot, model));
    let mut signature_inputs = Vec::new();
    let vertex_register = find_sgv(
        NAME_VERTEX_ID,
        &mut tokens,
        &references,
        &mut new_decls,
        &mut used_inputs,
    )?;
    signature_inputs.push(SignatureInput {
        name: "SV_VertexID",
        semantic_index: 0,
        system_value_type: NAME_VERTEX_ID,
        component_type: 1,
        register: vertex_register,
        mask: 1,
        used_mask: 1,
    });
    let instance_register = find_sgv(
        NAME_INSTANCE_ID,
        &mut tokens,
        &references,
        &mut new_decls,
        &mut used_inputs,
    )?;
    signature_inputs.push(SignatureInput {
        name: "SV_InstanceID",
        semantic_index: 0,
        system_value_type: NAME_INSTANCE_ID,
        component_type: 1,
        register: instance_register,
        mask: 1,
        used_mask: 1,
    });
    let temp_rel_vertex = base_temp;
    let temp_rel_instance = base_temp + 1;
    let temp_slot = base_temp + 2;
    let mut epilogue = Vec::new();
    emit(
        &mut epilogue,
        OP_IADD,
        0,
        &[
            dest_temp(temp_rel_vertex, 1),
            input_register(vertex_register, 0),
            immediate(mapping.vertex_base.wrapping_neg()),
        ],
    );
    emit(
        &mut epilogue,
        OP_IADD,
        0,
        &[
            dest_temp(temp_rel_instance, 1),
            input_register(instance_register, 0),
            immediate(mapping.instance_base.wrapping_neg()),
        ],
    );
    emit(
        &mut epilogue,
        OP_IMUL,
        0,
        &[
            dest_temp(temp_slot, 1),
            src_temp_component(temp_rel_instance, 0),
            immediate(mapping.span.max(1)),
        ],
    );
    emit(
        &mut epilogue,
        OP_IADD,
        0,
        &[
            dest_temp(temp_slot, 1),
            src_temp_component(temp_slot, 0),
            src_temp_component(temp_rel_vertex, 0),
        ],
    );
    emit(
        &mut epilogue,
        OP_IMUL,
        0,
        &[
            dest_temp(temp_slot, 1),
            src_temp_component(temp_slot, 0),
            immediate(stride),
        ],
    );
    let stride_span = 1u32;
    let _ = stride_span;
    for element in &elements {
        if element.mask == 0 {
            continue;
        }
        let element_index = elements
            .iter()
            .position(|candidate| candidate.register == element.register)
            .expect("element position");
        let slot = slots
            .iter()
            .find(|slot| slot.variable == element_index as u32)
            .ok_or(Error::DxbcMalformed("output slot mapping"))?;
        for component in 0..4u32 {
            if element.mask & (1 << component) == 0 {
                continue;
            }
            let lane = element.mask.trailing_zeros();
            let byte_offset = slot.offset + (component - lane).min(3) * 4;
            if byte_offset != 0 {
                emit(
                    &mut epilogue,
                    OP_IADD,
                    0,
                    &[
                        dest_temp(temp_rel_vertex, 1),
                        src_temp_component(temp_slot, 0),
                        immediate(byte_offset),
                    ],
                );
                emit_store_raw(
                    &mut epilogue,
                    uav_slot,
                    temp_rel_vertex,
                    output_operand(element.register, component),
                    model,
                );
            } else {
                emit_store_raw(
                    &mut epilogue,
                    uav_slot,
                    temp_slot,
                    output_operand(element.register, component),
                    model,
                );
            }
        }
    }
    let first_exec = references
        .iter()
        .find(|instruction| {
            !super::trace::is_declaration(instruction.opcode)
                && instruction.opcode != super::trace::OP_CUSTOMDATA
        })
        .map(|instruction| instruction.start)
        .unwrap_or(tokens.len());
    let mut output = Vec::with_capacity(tokens.len() + epilogue.len() + 16);
    output.push(tokens[0]);
    output.push(0);
    let mut inserted_decls = false;
    for instruction in &instructions {
        if !inserted_decls && instruction.start >= first_exec {
            output.extend_from_slice(&new_decls);
            inserted_decls = true;
        }
        if instruction.opcode == OP_RET {
            output.extend_from_slice(&epilogue);
        }
        output.extend_from_slice(&tokens[instruction.start..instruction.start + instruction.len]);
    }
    if !inserted_decls {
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
    if !signature_inputs.is_empty() {
        let input_index = container.chunks.iter().position(|(id, _)| id == b"ISGN");
        let existing = input_index.map(|index| container.chunks[index].1.as_slice());
        let payload = append_signature_inputs(existing, &signature_inputs)?;
        match input_index {
            Some(index) => container.chunks[index].1 = payload,
            None => container.chunks.push((*b"ISGN", payload)),
        }
    }
    Ok(InstrumentedVertex {
        bytecode: container.assemble(),
        output: VertexOutput {
            stride,
            slot: slots,
            spec_id: 0,
        },
        uav_slot,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dxbc::checksum::dxbc_checksum;

    fn container(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let header_size = 32 + chunks.len() * 4;
        let mut body = Vec::new();
        let mut offsets = Vec::new();
        for (id, data) in chunks {
            offsets.push(header_size + body.len());
            body.extend_from_slice(id.as_slice());
            body.extend_from_slice(&(data.len() as u32).to_le_bytes());
            body.extend_from_slice(data);
            while body.len() % 4 != 0 {
                body.push(0);
            }
        }
        let total = header_size + body.len();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"DXBC");
        bytes.extend_from_slice(&[0u8; 16]);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&(total as u32).to_le_bytes());
        bytes.extend_from_slice(&(chunks.len() as u32).to_le_bytes());
        for offset in offsets {
            bytes.extend_from_slice(&(offset as u32).to_le_bytes());
        }
        bytes.extend_from_slice(&body);
        let digest = dxbc_checksum(&bytes[20..]);
        bytes[4..20].copy_from_slice(&digest);
        bytes
    }

    fn signature(elements: &[(&str, u32, u32, u32, u32, u8)]) -> Vec<u8> {
        let count = elements.len() as u32;
        let mut out = Vec::new();
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes());
        let strings_base = 8 + elements.len() * 24;
        let mut strings = Vec::new();
        let mut descriptors = Vec::new();
        for (name, semantic_index, system, component_type, register, mask) in elements {
            let offset = strings_base + strings.len();
            descriptors.extend_from_slice(&(offset as u32).to_le_bytes());
            descriptors.extend_from_slice(&semantic_index.to_le_bytes());
            descriptors.extend_from_slice(&system.to_le_bytes());
            descriptors.extend_from_slice(&component_type.to_le_bytes());
            descriptors.extend_from_slice(&register.to_le_bytes());
            descriptors.extend_from_slice(&(u32::from(*mask)).to_le_bytes());
            strings.extend_from_slice(name.as_bytes());
            strings.push(0);
            while !strings.len().is_multiple_of(4) {
                strings.push(0);
            }
        }
        out.extend_from_slice(&descriptors);
        out.extend_from_slice(&strings);
        out
    }

    fn vertex_program() -> Vec<u32> {
        let mut tokens = vec![0x0001_0050, 0];
        tokens.extend_from_slice(&[0x0200_0068, 1]);
        tokens.extend_from_slice(&[0x0100_003e]);
        tokens[1] = tokens.len() as u32;
        tokens
    }

    fn shex(tokens: &[u32]) -> Vec<u8> {
        let mut out = Vec::new();
        for word in tokens {
            out.extend_from_slice(&word.to_le_bytes());
        }
        out
    }

    fn sample_container() -> Vec<u8> {
        container(&[
            (b"SHEX", shex(&vertex_program())),
            (
                b"OSGN",
                signature(&[
                    ("SV_Position", 0, 1, 3, 0, 0xf),
                    ("TEXCOORD", 0, 0, 3, 1, 0x3),
                ]),
            ),
        ])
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
    fn parses_output_signature_elements() {
        let data = signature(&[
            ("SV_Position", 0, 1, 3, 0, 0xf),
            ("TEXCOORD", 2, 0, 1, 1, 0x3),
        ]);
        let elements = parse_output_signature(&data).expect("elements");
        assert_eq!(elements.len(), 2);
        assert_eq!(elements[0].name, "SV_Position");
        assert_eq!(elements[0].component_type, 3);
        assert_eq!(elements[0].mask, 0xf);
        assert_eq!(elements[1].semantic_index, 2);
        assert_eq!(elements[1].register, 1);
    }

    #[test]
    fn builds_slots_with_builtin_position() {
        let data = signature(&[("SV_Position", 0, 1, 3, 0, 0xf)]);
        let elements = parse_output_signature(&data).expect("elements");
        let mut slots = slots_of(&elements).expect("slots");
        let stride = pack_slot_offsets(&mut slots).expect("stride");
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].built_in, Some(MeshBuiltIn::Position));
        assert_eq!(stride, 16);
    }

    #[test]
    fn instruments_vertex_program_with_epilogue_stores() {
        let code = sample_container();
        let mapping = VertexMapping {
            span: 8,
            vertex_base: 2,
            instance_base: 1,
        };
        let result = instrument(&code, &mapping, 0).expect("instrumented");
        assert_eq!(&result.bytecode[..4], b"DXBC");
        assert_eq!(result.output.slot.len(), 2);
        assert_eq!(result.uav_slot, 7);
        let tokens = shex_tokens(&result.bytecode);
        let stores = tokens
            .iter()
            .filter(|word| **word & 0x7ff == u32::from(super::super::trace::OP_STORE_RAW))
            .count();
        assert_eq!(stores, 6);
        let ret_index = tokens
            .iter()
            .position(|word| *word & 0x7ff == u32::from(OP_RET))
            .expect("ret");
        let store_indices: Vec<usize> = tokens
            .iter()
            .enumerate()
            .filter_map(|(index, word)| {
                (*word & 0x7ff == u32::from(super::super::trace::OP_STORE_RAW)).then_some(index)
            })
            .collect();
        assert!(store_indices.iter().all(|index| *index < ret_index));
        assert!(result.bytecode.windows(4).any(|window| window == b"ISGN"));
        assert!(tokens.contains(&0x0400_0060));
    }

    #[test]
    fn rejects_non_vertex_and_missing_signature() {
        let code = container(&[(b"SHEX", shex(&vertex_program()))]);
        let mapping = VertexMapping {
            span: 1,
            vertex_base: 0,
            instance_base: 0,
        };
        assert!(matches!(
            instrument(&code, &mapping, 0),
            Err(Error::DxbcMalformed(_))
        ));
        let mut tokens = vertex_program();
        tokens[0] = 0x0000_0050;
        let code = container(&[
            (b"SHEX", shex(&tokens)),
            (b"OSGN", signature(&[("SV_Target", 0, 0, 3, 0, 0xf)])),
        ]);
        assert!(matches!(
            instrument(&code, &mapping, 0),
            Err(Error::DxbcUnsupported(_))
        ));
    }
}
