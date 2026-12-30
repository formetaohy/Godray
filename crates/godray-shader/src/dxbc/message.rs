use std::collections::BTreeSet;

use crate::error::{Error, Result};
use crate::message::{
    HEADER_BYTES, MAX_CAPACITY, MessageArgument, MessageSite, PREFIX_WORDS, RECORD_WORDS,
};
use crate::printf::{self, ParsedSpecifier};
use crate::reflect::ShaderStage;
use crate::trace::ScalarKind;

use super::operand::{self, Operand};
use super::trace::{
    self, Container, Instruction, ResourceModel, SignatureInput, dest_temp, domain_component, emit,
    emit_store_raw, ensure_special_decl, immediate, input_register, is_declaration,
    parse_instructions, special_component, special_scalar, src_temp_component, uav_declaration,
};

const OP_DCL_TEMPS: u16 = 104;
const OP_DCL_INPUT: u16 = 95;
const OP_DCL_INPUT_SGV: u16 = 96;
const OP_DCL_INPUT_PS_SIV: u16 = 100;
const OP_CUSTOMDATA: u16 = 53;
const OP_MOV: u16 = 54;
const OP_IADD: u16 = 30;
const OP_ISHL: u16 = 41;
const OP_UGE: u16 = 80;
const OP_IF: u16 = 31;
const OP_ENDIF: u16 = 21;
const OP_IMM_ATOMIC_IADD: u16 = 180;

const OPERAND_TYPE_INPUT: u32 = 1;
const OPERAND_TYPE_IMMEDIATE32: u32 = 4;
const OPERAND_TYPE_INPUT_PRIMITIVE_ID: u32 = 11;
const OPERAND_TYPE_INPUT_CONTROL_POINT_ID: u32 = 22;
const OPERAND_TYPE_INPUT_DOMAIN_POINT: u32 = 28;
const OPERAND_TYPE_INPUT_THREAD_ID: u32 = 32;
const OPERAND_TYPE_INPUT_GS_INSTANCE_ID: u32 = 37;

const NAME_POSITION: u32 = 1;
const NAME_VERTEX_ID: u32 = 6;
const NAME_INSTANCE_ID: u32 = 8;

const EXTRA_TEMPS: u32 = 4;
const MAX_UAV_SLOTS: u32 = 8;
const CUSTOMDATA_SHADER_MESSAGE: u32 = 4;

pub struct Instrumented {
    pub bytecode: Vec<u8>,
    pub sites: Vec<MessageSite>,
    pub uav_slot: u32,
    pub capacity: u32,
}

struct RawMessage {
    start: usize,
    site: MessageSite,
    operands: Vec<Operand>,
    operand_words: Vec<u32>,
}

fn program_type(stage: ShaderStage) -> Option<u32> {
    Some(match stage {
        ShaderStage::Fragment => 0,
        ShaderStage::Vertex => 1,
        ShaderStage::Geometry => 2,
        ShaderStage::TessellationControl => 3,
        ShaderStage::TessellationEvaluation => 4,
        ShaderStage::Compute => 5,
        _ => return None,
    })
}

fn parse_format(format: &str) -> Result<Vec<MessageArgument>> {
    const MAX_FIELD: usize = 4096;
    let bytes = format.as_bytes();
    let mut arguments = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] != b'%' {
            index += 1;
            continue;
        }
        index += 1;
        if bytes.get(index) == Some(&b'%') {
            index += 1;
            continue;
        }
        match printf::parse_specifier(bytes, index, MAX_FIELD) {
            ParsedSpecifier::Valid {
                end,
                spec,
                exceeded_limit,
            } => {
                if exceeded_limit {
                    return Err(Error::MessageFormat(
                        "format field is above the supported limit".to_owned(),
                    ));
                }
                if spec.components != 1 {
                    return Err(Error::MessageFormat(
                        "vector format specifiers are not supported for DXBC shader messages"
                            .to_owned(),
                    ));
                }
                if spec.size != 4 {
                    return Err(Error::MessageFormat(format!(
                        "format specifier size {} is not supported for DXBC shader messages",
                        spec.size
                    )));
                }
                let kind = if spec.conversion.is_float() {
                    ScalarKind::Float32
                } else if spec.conversion.is_signed() {
                    ScalarKind::Int32
                } else {
                    ScalarKind::Uint32
                };
                arguments.push(MessageArgument {
                    kind,
                    components: 1,
                });
                index = end;
            }
            ParsedSpecifier::Incomplete { .. } => {
                return Err(Error::MessageFormat(
                    "format string ends inside a specifier".to_owned(),
                ));
            }
            ParsedSpecifier::Unsupported { .. } => {
                return Err(Error::MessageFormat(
                    "unsupported format specifier".to_owned(),
                ));
            }
        }
    }
    Ok(arguments)
}

fn parse_messages(
    tokens: &[u32],
    instructions: &[Instruction],
    stage: ShaderStage,
    site_base: u32,
    lines: Option<&crate::dxbc::spdb::LineTable>,
) -> Result<Vec<RawMessage>> {
    let mut messages = Vec::new();
    for instruction in instructions {
        if instruction.opcode != OP_CUSTOMDATA {
            continue;
        }
        let class = (tokens[instruction.start] >> 11) & 0x1fff;
        if class != CUSTOMDATA_SHADER_MESSAGE {
            continue;
        }
        let len = instruction.len;
        if len < 7 {
            return Err(Error::DxbcMalformed("truncated shader message custom data"));
        }
        let data_start = instruction.start + 2;
        let format_kind = tokens[data_start + 1];
        if format_kind != 1 {
            return Err(Error::DxbcUnsupported(format!(
                "shader message format kind {format_kind}"
            )));
        }
        let format_len = tokens[data_start + 2] as usize;
        let operand_count = tokens[data_start + 3] as usize;
        let operand_word_count = tokens[data_start + 4] as usize;
        let operand_start = data_start + 5;
        let operand_end = operand_start
            .checked_add(operand_word_count)
            .filter(|end| *end <= instruction.start + len)
            .ok_or(Error::DxbcMalformed(
                "shader message operands exceed custom data",
            ))?;
        let format_start = operand_end;
        let format_end = format_start
            .checked_add(format_len.div_ceil(4))
            .filter(|end| *end <= instruction.start + len)
            .ok_or(Error::DxbcMalformed(
                "shader message format exceeds custom data",
            ))?;
        let format_bytes: Vec<u8> = tokens[format_start..format_end]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .take(format_len)
            .collect();
        let format = std::str::from_utf8(&format_bytes)
            .map_err(|_| Error::DxbcMalformed("shader message format is not UTF-8"))?
            .to_owned();
        let operand_words = tokens[operand_start..operand_end].to_vec();
        let operands = operand::parse_operands(&operand_words)?;
        if operands.len() != operand_count {
            return Err(Error::DxbcMalformed(
                "shader message operand count does not match its header",
            ));
        }
        let arguments = parse_format(&format)?;
        if arguments.len() != operands.len() {
            return Err(Error::MessageFormat(format!(
                "format string declares {} argument(s) but the shader passes {}",
                arguments.len(),
                operands.len()
            )));
        }
        let site = site_base
            .checked_add(messages.len() as u32)
            .ok_or(Error::DxbcMalformed("shader message site overflow"))?;
        let payload = PREFIX_WORDS + arguments.len() as u32;
        if payload > RECORD_WORDS {
            return Err(Error::MessageFormat(format!(
                "shader message has {payload} payload words, above the {RECORD_WORDS} word record limit"
            )));
        }
        messages.push(RawMessage {
            start: instruction.start,
            site: MessageSite {
                site,
                stage,
                format,
                arguments,
                source: lines.and_then(|table| {
                    u32::try_from(instruction.start)
                        .ok()
                        .and_then(|offset| offset.checked_mul(4))
                        .and_then(|offset| table.lookup(offset))
                }),
            },
            operands,
            operand_words,
        });
    }
    Ok(messages)
}

fn argument_source(operand: &Operand, words: &[u32]) -> Result<Vec<u32>> {
    if operand.register_type == OPERAND_TYPE_IMMEDIATE32 {
        let value = if operand.immediate_count > 0 {
            operand.immediates[0]
        } else {
            operand
                .immediate
                .ok_or(Error::DxbcMalformed("empty shader message immediate"))?
        };
        return Ok(immediate(value));
    }
    let header = operand.header;
    let mode = (header >> 2) & 3;
    let component = match mode {
        2 => (header >> 4) & 3,
        1 => (header >> 4) & 3,
        0 => {
            let mask = (header >> 4) & 0xf;
            if mask == 0 {
                if operand.index_dimension == 0 && !operand.relative && operand.len == 1 {
                    0
                } else {
                    return Err(Error::DxbcUnsupported(
                        "shader message operand must select one component".to_owned(),
                    ));
                }
            } else if !mask.is_power_of_two() {
                return Err(Error::DxbcUnsupported(
                    "shader message operand must select one component".to_owned(),
                ));
            } else {
                mask.trailing_zeros()
            }
        }
        _ => {
            return Err(Error::DxbcUnsupported(
                "shader message operand selection mode".to_owned(),
            ));
        }
    };
    let slice = words
        .get(operand.start..operand.start + operand.len)
        .ok_or(Error::DxbcMalformed(
            "shader message operand exceeds custom data",
        ))?;
    let mut source = slice.to_vec();
    source[0] = (header & !0xfff) | 0x00a | ((component & 3) << 4);
    Ok(source)
}

fn emit_message(
    out: &mut Vec<u32>,
    model: ResourceModel,
    uav_slot: u32,
    capacity: u32,
    base_temp: u32,
    site: u32,
    invocation: &[Vec<u32>; 4],
    operands: &[Operand],
    operand_words: &[u32],
) -> Result<()> {
    let mut sources = Vec::with_capacity(1 + invocation.len() + operands.len());
    sources.push(immediate(site));
    sources.extend(invocation.iter().cloned());
    for operand in operands {
        sources.push(argument_source(operand, operand_words)?);
    }
    if PREFIX_WORDS as usize + operands.len() > RECORD_WORDS as usize {
        return Err(Error::MessageFormat(
            "shader message payload exceeds the record size".to_owned(),
        ));
    }
    let slot_temp = base_temp;
    let cond_temp = base_temp + 1;
    let address_temp = base_temp + 2;
    let value_temp = base_temp + 3;
    emit(
        out,
        OP_IMM_ATOMIC_IADD,
        0,
        &[
            dest_temp(slot_temp, 1),
            super::trace::uav_pointer_operand(uav_slot, model),
            immediate(0),
            immediate(1),
        ],
    );
    emit(
        out,
        OP_UGE,
        0,
        &[
            dest_temp(cond_temp, 1),
            src_temp_component(slot_temp, 0),
            immediate(capacity),
        ],
    );
    emit(out, OP_IF, 0, &[src_temp_component(cond_temp, 0)]);
    emit(
        out,
        OP_ISHL,
        0,
        &[
            dest_temp(address_temp, 1),
            src_temp_component(slot_temp, 0),
            immediate(8),
        ],
    );
    emit(
        out,
        OP_IADD,
        0,
        &[
            dest_temp(address_temp, 1),
            src_temp_component(address_temp, 0),
            immediate(HEADER_BYTES),
        ],
    );
    for (index, source) in sources.iter().enumerate() {
        emit(out, OP_MOV, 0, &[dest_temp(value_temp, 1), source.clone()]);
        emit_store_raw(
            out,
            uav_slot,
            address_temp,
            src_temp_component(value_temp, 0),
            model,
        );
        if index + 1 < sources.len() {
            emit(
                out,
                OP_IADD,
                0,
                &[
                    dest_temp(address_temp, 1),
                    src_temp_component(address_temp, 0),
                    immediate(4),
                ],
            );
        }
    }
    emit(out, OP_ENDIF, 0, &[]);
    Ok(())
}

fn invocation_sources(
    stage: ShaderStage,
    code: &[u8],
    tokens: &mut [u32],
    instructions: &[&Instruction],
    new_decls: &mut Vec<u32>,
    used_inputs: &mut BTreeSet<u32>,
    signature_inputs: &mut Vec<SignatureInput>,
) -> Result<[Vec<u32>; 4]> {
    let allocate_input = |used: &mut BTreeSet<u32>| -> Result<u32> {
        let register = (0..32u32)
            .find(|candidate| !used.contains(candidate))
            .ok_or_else(|| Error::DxbcUnsupported("no free shader input register".to_owned()))?;
        used.insert(register);
        Ok(register)
    };
    let mut sources = [immediate(0), immediate(0), immediate(0), immediate(0)];
    match stage {
        ShaderStage::Vertex => {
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
                let register = match super::trace::signature_input_register(code, semantic) {
                    Some(register) => {
                        used.insert(register);
                        register
                    }
                    None => allocate_input(used)?,
                };
                new_decls.extend_from_slice(&[
                    (4u32 << 24) | u32::from(OP_DCL_INPUT_SGV),
                    0x0010_1012,
                    register,
                    semantic,
                ]);
                Ok(register)
            };
            let vertex = find_sgv(NAME_VERTEX_ID, tokens, new_decls, used_inputs)?;
            signature_inputs.push(SignatureInput {
                name: "SV_VertexID",
                semantic_index: 0,
                system_value_type: NAME_VERTEX_ID,
                component_type: 1,
                register: vertex,
                mask: 1,
                used_mask: 1,
            });
            let instance = find_sgv(NAME_INSTANCE_ID, tokens, new_decls, used_inputs)?;
            signature_inputs.push(SignatureInput {
                name: "SV_InstanceID",
                semantic_index: 0,
                system_value_type: NAME_INSTANCE_ID,
                component_type: 1,
                register: instance,
                mask: 1,
                used_mask: 1,
            });
            sources[0] = input_register(vertex, 0);
            sources[1] = input_register(instance, 0);
        }
        ShaderStage::Fragment => {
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
                    let register = match super::trace::signature_input_register(code, NAME_POSITION)
                    {
                        Some(register) => register,
                        None => allocate_input(used_inputs)?,
                    };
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
            sources[0] = input_register(register, 0);
            sources[1] = input_register(register, 0x55);
        }
        ShaderStage::Compute => {
            ensure_special_decl(
                tokens,
                instructions,
                new_decls,
                OPERAND_TYPE_INPUT_THREAD_ID,
                &[(2u32 << 24) | u32::from(OP_DCL_INPUT), 0x0002_0072],
                None,
            );
            sources[0] = special_component(OPERAND_TYPE_INPUT_THREAD_ID, 0);
            sources[1] = special_component(OPERAND_TYPE_INPUT_THREAD_ID, 1);
            sources[2] = special_component(OPERAND_TYPE_INPUT_THREAD_ID, 2);
        }
        ShaderStage::Geometry => {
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
            sources[0] = special_scalar(OPERAND_TYPE_INPUT_PRIMITIVE_ID);
            sources[1] = special_component(OPERAND_TYPE_INPUT_GS_INSTANCE_ID, 0);
        }
        ShaderStage::TessellationControl => {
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
            sources[0] = special_scalar(OPERAND_TYPE_INPUT_PRIMITIVE_ID);
            sources[1] = special_scalar(OPERAND_TYPE_INPUT_CONTROL_POINT_ID);
        }
        ShaderStage::TessellationEvaluation => {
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
            sources[0] = special_scalar(OPERAND_TYPE_INPUT_PRIMITIVE_ID);
            sources[1] = domain_component(0);
            sources[2] = domain_component(1);
            sources[3] = domain_component(2);
        }
        _ => {
            return Err(Error::DxbcUnsupported(format!(
                "stage {} cannot carry DXBC shader messages",
                stage.name()
            )));
        }
    }
    Ok(sources)
}

pub fn sanitize(code: &[u8]) -> Result<Vec<u8>> {
    if code.len() < 4 || &code[..4] != b"DXBC" {
        return Ok(code.to_vec());
    }
    let mut container = Container::parse(code)?;
    let Some(chunk_index) = container
        .chunks
        .iter()
        .position(|(id, _)| id == b"SHEX" || id == b"SHDR")
    else {
        return Ok(code.to_vec());
    };
    let data = &container.chunks[chunk_index].1;
    if !data.len().is_multiple_of(4) {
        return Err(Error::DxbcMalformed("unaligned shader chunk"));
    }
    let (words, remainder) = data.as_chunks::<4>();
    if !remainder.is_empty() {
        return Err(Error::DxbcMalformed("unaligned shader chunk"));
    }
    let tokens: Vec<u32> = words.iter().map(|word| u32::from_le_bytes(*word)).collect();
    if tokens.len() < 2 {
        return Err(Error::DxbcMalformed("empty shader program"));
    }
    let instructions = parse_instructions(&tokens)?;
    let has_messages = instructions.iter().any(|instruction| {
        instruction.opcode == OP_CUSTOMDATA
            && (tokens[instruction.start] >> 11) & 0x1fff == CUSTOMDATA_SHADER_MESSAGE
    });
    if !has_messages {
        return Ok(code.to_vec());
    }
    let mut output = Vec::with_capacity(tokens.len());
    output.push(tokens[0]);
    output.push(0);
    for instruction in &instructions {
        if instruction.opcode == OP_CUSTOMDATA
            && (tokens[instruction.start] >> 11) & 0x1fff == CUSTOMDATA_SHADER_MESSAGE
        {
            continue;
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
    Ok(container.assemble())
}

pub fn instrument(code: &[u8], stage: ShaderStage, capacity: u32) -> Result<Option<Instrumented>> {
    instrument_reserved_with_lines(code, stage, 0, capacity, 0, None)
}

pub fn instrument_with_lines(
    code: &[u8],
    stage: ShaderStage,
    capacity: u32,
    lines: Option<&crate::dxbc::spdb::LineTable>,
) -> Result<Option<Instrumented>> {
    instrument_reserved_with_lines(code, stage, 0, capacity, 0, lines)
}

pub fn instrument_reserved(
    code: &[u8],
    stage: ShaderStage,
    site_base: u32,
    capacity: u32,
    reserved_uav_slots: u32,
) -> Result<Option<Instrumented>> {
    instrument_reserved_with_lines(code, stage, site_base, capacity, reserved_uav_slots, None)
}

pub fn instrument_reserved_with_lines(
    code: &[u8],
    stage: ShaderStage,
    site_base: u32,
    capacity: u32,
    reserved_uav_slots: u32,
    lines: Option<&crate::dxbc::spdb::LineTable>,
) -> Result<Option<Instrumented>> {
    if capacity == 0 || capacity > MAX_CAPACITY {
        return Err(Error::MessageCapacity {
            capacity,
            max: MAX_CAPACITY,
        });
    }
    let expected_type = program_type(stage).ok_or_else(|| {
        Error::DxbcUnsupported(format!(
            "stage {} cannot carry DXBC shader messages",
            stage.name()
        ))
    })?;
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
    if tokens[0] >> 16 != expected_type {
        return Err(Error::DxbcUnsupported(format!(
            "shader program type {} cannot carry {} shader messages",
            tokens[0] >> 16,
            stage.name()
        )));
    }
    let model = super::trace::upgrade_to_shader_model_5(&mut tokens)?;
    container.chunks[chunk_index].0 = *b"SHEX";
    let instructions = parse_instructions(&tokens)?;
    let raw_messages = parse_messages(&tokens, &instructions, stage, site_base, lines)?;
    if raw_messages.is_empty() {
        return Ok(None);
    }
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
        if matches!(instruction.opcode, 95..=100) && instruction.len >= 3 {
            let operand = tokens[instruction.start + 1];
            let register_type = (operand >> 12) & 0xff;
            let dimension = (operand >> 20) & 3;
            if register_type == OPERAND_TYPE_INPUT && dimension == 1 {
                used_inputs.insert(tokens[instruction.start + 2]);
            }
        }
    }
    let used_uavs = super::meshout::used_uavs(&tokens, &instructions, model);
    let uav_slot = (0..MAX_UAV_SLOTS)
        .rev()
        .find(|slot| !used_uavs[*slot as usize] && reserved_uav_slots & (1 << slot) == 0)
        .ok_or_else(|| Error::DxbcUnsupported("shader uses every UAV slot".to_owned()))?;
    let mut new_decls = Vec::new();
    if !temps_declared {
        new_decls.extend_from_slice(&[(2u32 << 24) | u32::from(OP_DCL_TEMPS), EXTRA_TEMPS]);
    }
    new_decls.extend_from_slice(&uav_declaration(uav_slot, model));
    let instruction_refs: Vec<&Instruction> = instructions.iter().collect();
    let mut signature_inputs = Vec::new();
    let invocation = invocation_sources(
        stage,
        code,
        &mut tokens,
        &instruction_refs,
        &mut new_decls,
        &mut used_inputs,
        &mut signature_inputs,
    )?;
    let first_exec = instructions
        .iter()
        .find(|instruction| !is_declaration(instruction.opcode))
        .map(|instruction| instruction.start)
        .unwrap_or(tokens.len());
    let mut output = Vec::with_capacity(tokens.len() + raw_messages.len() * 128);
    output.push(tokens[0]);
    output.push(0);
    let mut inserted = false;
    let mut raw_index = 0usize;
    for instruction in &instructions {
        if !inserted && instruction.start >= first_exec {
            output.extend_from_slice(&new_decls);
            inserted = true;
        }
        if raw_index < raw_messages.len() && raw_messages[raw_index].start == instruction.start {
            let raw = &raw_messages[raw_index];
            emit_message(
                &mut output,
                model,
                uav_slot,
                capacity,
                base_temp,
                raw.site.site,
                &invocation,
                &raw.operands,
                &raw.operand_words,
            )?;
            raw_index += 1;
            continue;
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
    if !signature_inputs.is_empty() {
        let signature_index = container.chunks.iter().position(|(id, _)| id == b"ISGN");
        let existing = signature_index.map(|index| container.chunks[index].1.as_slice());
        let payload = trace::append_signature_inputs(existing, &signature_inputs)?;
        match signature_index {
            Some(index) => container.chunks[index].1 = payload,
            None => container.chunks.push((*b"ISGN", payload)),
        }
    }
    let sites = raw_messages.into_iter().map(|raw| raw.site).collect();
    Ok(Some(Instrumented {
        bytecode: container.assemble(),
        sites,
        uav_slot,
        capacity,
    }))
}
