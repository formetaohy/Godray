use crate::dxbc::signature::{input_signature, parse_signature, signature_chunk};
use crate::error::{Error, Result};
use crate::output_mirror::{
    DOMAIN_CURSOR_OFFSET, DOMAIN_HEADER_BYTES, DOMAIN_INNER_SLOTS, DOMAIN_META_COORD_OFFSET,
    DOMAIN_META_INNER_OFFSET, DOMAIN_META_OUTER_OFFSET, DOMAIN_META_PATCH_OFFSET,
    DOMAIN_META_STRIDE, DOMAIN_OUTER_SLOTS, DOMAIN_OVERFLOW_OFFSET, GEOMETRY_HEADER_BYTES,
    GEOMETRY_META_CUT_AFTER, GEOMETRY_META_EMITTED, GeometryAddressing, GeometryStageInfo,
    HullStageInfo, OutputMirror,
};

use super::meshout::{
    MAX_UAV_SLOTS, build_output, dest_output_component, emit_imul, operand_dimension,
    register_type, used_uavs,
};
use super::trace::{
    Container, Instruction, ResourceModel, SignatureInput, append_signature_inputs, dest_temp,
    domain_component, emit, emit_store_raw, ensure_special_decl, has_dest, immediate,
    is_declaration, parse_instructions, special_scalar, src_temp_component, uav_declaration,
    uav_operand,
};

const OP_CUSTOM_DATA: u16 = 53;
const OP_DCL_TEMPS: u16 = 104;
const OP_DCL_INPUT: u16 = 95;
const OP_DCL_INPUT_SIV: u16 = 97;
const OP_MOV: u16 = 54;
const OP_IADD: u16 = 30;
const OP_ISHL: u16 = 41;
const OP_UGE: u16 = 80;
const OP_UMAX: u16 = 83;
const OP_UMIN: u16 = 84;
const OP_RET: u16 = 62;
const OP_EMIT: u16 = 19;
const OP_CUT: u16 = 9;
const OP_EMIT_THEN_CUT: u16 = 20;
const OP_EMIT_STREAM: u16 = 117;
const OP_CUT_STREAM: u16 = 118;
const OP_EMIT_THEN_CUT_STREAM: u16 = 119;
const OP_IMM_ATOMIC_IADD: u16 = 180;
const OP_DCL_STREAM: u16 = 143;
const OP_HS_CONTROL_POINT_PHASE: u16 = 114;
const OP_HS_FORK_PHASE: u16 = 115;
const OP_HS_JOIN_PHASE: u16 = 116;
const OP_DCL_INPUT_CONTROL_POINT_COUNT: u16 = 147;

const OPERAND_TYPE_OUTPUT: u32 = 2;
const OPERAND_TYPE_TEMP: u32 = 0;
const OPERAND_TYPE_INPUT_PRIMITIVE_ID: u32 = 11;
const OPERAND_TYPE_INPUT_PATCH_CONSTANT: u32 = 27;
const OPERAND_TYPE_INPUT_DOMAIN_POINT: u32 = 28;
const OPERAND_TYPE_OUTPUT_CONTROL_POINT_ID: u32 = 22;
const OPERAND_TYPE_STREAM: u32 = 16;

struct Program {
    container: Container,
    chunk_index: usize,
    tokens: Vec<u32>,
    instructions: Vec<Instruction>,
    model: ResourceModel,
}

impl Program {
    fn parse(code: &[u8], expected_type: u32, stage_name: &str) -> Result<Self> {
        let container = Container::parse(code)?;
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
        let program_type = tokens[0] >> 16;
        if program_type != expected_type {
            return Err(Error::DxbcUnsupported(format!(
                "shader program type {program_type} is not a {stage_name}"
            )));
        }
        let original_major = ((tokens[0] >> 4) & 0xf) as u8;
        let minor = (tokens[0] & 0xf) as u8;
        if original_major < 5 {
            tokens[0] = (tokens[0] & !0xff) | (5 << 4);
        }
        let model = if original_major > 5 || (original_major == 5 && minor >= 1) {
            ResourceModel::FiveOne
        } else {
            ResourceModel::Legacy
        };
        let instructions = parse_instructions(&tokens)?;
        Ok(Self {
            container,
            chunk_index,
            tokens,
            instructions,
            model,
        })
    }

    fn finish(self, mut body: Vec<u32>, signature_inputs: &[SignatureInput]) -> Result<Vec<u8>> {
        let total = u32::try_from(body.len())
            .map_err(|_| Error::DxbcUnsupported("shader program is too large".to_owned()))?;
        body[1] = total;
        let mut bytes = Vec::with_capacity(body.len() * 4);
        for word in &body {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        let mut container = self.container;
        container.chunks[self.chunk_index].1 = bytes;
        if !signature_inputs.is_empty() {
            let signature_index = container.chunks.iter().position(|(id, _)| id == b"ISGN");
            let existing = signature_index.map(|index| container.chunks[index].1.as_slice());
            let payload = append_signature_inputs(existing, signature_inputs)?;
            match signature_index {
                Some(index) => container.chunks[index].1 = payload,
                None => container.chunks.push((*b"ISGN", payload)),
            }
        }
        Ok(container.assemble())
    }
}

fn typed_input_component(kind: u32, register: u32, component: u32) -> Vec<u32> {
    vec![
        2 | (2 << 2) | (component << 4) | (kind << 12) | (1 << 20),
        register,
    ]
}

fn emit_binary(out: &mut Vec<u32>, opcode: u16, dest: u32, left: Vec<u32>, right: Vec<u32>) {
    emit(out, opcode, 0, &[dest_temp(dest, 1), left, right]);
}

fn emit_mov(out: &mut Vec<u32>, dest: u32, source: Vec<u32>) {
    emit(out, OP_MOV, 0, &[dest_temp(dest, 1), source]);
}

fn emit_atomic_add(
    out: &mut Vec<u32>,
    dest: u32,
    uav_slot: u32,
    offset: u32,
    value: Vec<u32>,
    model: ResourceModel,
) {
    emit(
        out,
        OP_IMM_ATOMIC_IADD,
        0,
        &[
            dest_temp(dest, 1),
            uav_operand(uav_slot, 0, model),
            immediate(offset),
            value,
        ],
    );
}

fn active_instructions(
    instructions: &[Instruction],
    region_start: usize,
    region_end: usize,
) -> Vec<&Instruction> {
    instructions
        .iter()
        .filter(|instruction| instruction.start >= region_start && instruction.start < region_end)
        .collect()
}

fn first_executable(active: &[&Instruction]) -> Option<usize> {
    active
        .iter()
        .find(|instruction| {
            !is_declaration(instruction.opcode) && instruction.opcode != OP_CUSTOM_DATA
        })
        .map(|instruction| instruction.start)
}

fn grow_temps(tokens: &mut [u32], active: &[&Instruction], extra: u32) -> Result<(u32, bool)> {
    let mut base_temp = 0u32;
    let mut declared = false;
    for instruction in active {
        if instruction.opcode == OP_DCL_TEMPS && instruction.len >= 2 {
            if declared {
                return Err(Error::DxbcMalformed("duplicate temp declaration"));
            }
            declared = true;
            let old = tokens[instruction.start + 1];
            base_temp = old;
            tokens[instruction.start + 1] = old
                .checked_add(extra)
                .ok_or(Error::DxbcMalformed("temp register overflow"))?;
        }
    }
    Ok((base_temp, declared))
}

fn choose_uav_slot(used: [bool; 8], reserved_uav_slots: u32) -> Result<u32> {
    (0..MAX_UAV_SLOTS)
        .rev()
        .find(|slot| !used[*slot as usize] && reserved_uav_slots & (1 << slot) == 0)
        .ok_or_else(|| Error::DxbcUnsupported("shader uses every UAV slot".to_owned()))
}

fn redirect_outputs(
    tokens: &mut [u32],
    instructions: &[Instruction],
    region_start: usize,
    region_end: usize,
    shadow_registers: &[u32],
    shadow_start: u32,
    stage_name: &str,
) -> Result<()> {
    for instruction in instructions {
        if instruction.start < region_start
            || instruction.start >= region_end
            || is_declaration(instruction.opcode)
            || instruction.opcode == OP_CUSTOM_DATA
            || !has_dest(instruction.opcode)
        {
            continue;
        }
        let position = instruction.operand_start;
        let end = instruction.start + instruction.len;
        if position + 1 >= end || position + 1 >= tokens.len() {
            continue;
        }
        let operand = tokens[position];
        if register_type(operand) != OPERAND_TYPE_OUTPUT || operand_dimension(operand) != 1 {
            continue;
        }
        let representation = (operand >> 22) & 7;
        if representation != 0 {
            return Err(Error::DxbcUnsupported(format!(
                "{stage_name} uses dynamic output register indexing"
            )));
        }
        let register = tokens[position + 1];
        let index = shadow_registers
            .iter()
            .position(|candidate| *candidate == register)
            .ok_or_else(|| {
                Error::DxbcUnsupported(format!(
                    "{stage_name} writes undeclared output register o{register}"
                ))
            })?;
        let shadow = shadow_start
            .checked_add(
                u32::try_from(index)
                    .map_err(|_| Error::DxbcMalformed("output register overflow"))?,
            )
            .ok_or(Error::DxbcMalformed("temp register overflow"))?;
        tokens[position] = (operand & !(0xff << 12)) | (OPERAND_TYPE_TEMP << 12);
        tokens[position + 1] = shadow;
    }
    Ok(())
}

fn write_shadow_outputs(
    out: &mut Vec<u32>,
    output: &OutputMirror,
    shadow_registers: &[u32],
    shadow_start: u32,
    base_temp: u32,
    work_temp: u32,
    uav_slot: u32,
    model: ResourceModel,
    copy_outputs: bool,
) -> Result<()> {
    for slot in &output.slot {
        let index = shadow_registers
            .iter()
            .position(|candidate| *candidate == slot.row)
            .ok_or_else(|| {
                Error::DxbcUnsupported(format!("output register o{} is not shadowed", slot.row))
            })?;
        let shadow = shadow_start
            .checked_add(
                u32::try_from(index)
                    .map_err(|_| Error::DxbcMalformed("shadow register overflow"))?,
            )
            .ok_or(Error::DxbcMalformed("temp register overflow"))?;
        let components = u32::from(slot.column_count.max(1));
        for component in 0..components {
            let source_component = u32::from(slot.start_column) + component;
            if source_component >= 4 {
                return Err(Error::DxbcUnsupported(
                    "output component exceeds vector width".to_owned(),
                ));
            }
            let byte_offset = slot
                .offset
                .checked_add(component.saturating_mul(slot.scalar.size().max(4)))
                .ok_or(Error::LayoutOverflow)?;
            emit_binary(
                out,
                OP_IADD,
                work_temp,
                src_temp_component(base_temp, 0),
                immediate(byte_offset),
            );
            emit_store_raw(
                out,
                uav_slot,
                work_temp,
                src_temp_component(shadow, source_component),
                model,
            );
            if copy_outputs {
                emit(
                    out,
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
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn mirror_output_instructions(
    program: &Program,
    output: &OutputMirror,
    shadow_registers: &[u32],
    shadow_start: u32,
    base_temp: u32,
    work_temp: u32,
    uav_slot: u32,
    model: ResourceModel,
    region_start: usize,
    region_end: usize,
    new_decls: Vec<u32>,
    prologue: Vec<u32>,
    stage_name: &str,
) -> Result<Vec<u32>> {
    let first_exec = first_executable(&active_instructions(
        &program.instructions,
        region_start,
        region_end,
    ))
    .ok_or_else(|| {
        Error::DxbcUnsupported(format!("{stage_name} has no executable instructions"))
    })?;
    let mut body = Vec::with_capacity(program.tokens.len() + 512);
    body.push(program.tokens[0]);
    body.push(0);
    let mut inserted = false;
    for instruction in &program.instructions {
        if !inserted && instruction.start >= first_exec {
            body.extend_from_slice(&new_decls);
            body.extend_from_slice(&prologue);
            inserted = true;
        }
        if instruction.start >= region_start
            && instruction.start < region_end
            && instruction.opcode == OP_RET
        {
            write_shadow_outputs(
                &mut body,
                output,
                shadow_registers,
                shadow_start,
                base_temp,
                work_temp,
                uav_slot,
                model,
                true,
            )?;
        }
        body.extend_from_slice(
            &program.tokens[instruction.start..instruction.start + instruction.len],
        );
    }
    if !inserted {
        body.extend_from_slice(&new_decls);
        body.extend_from_slice(&prologue);
    }
    Ok(body)
}

pub fn hull_stage_info(code: &[u8]) -> Result<HullStageInfo> {
    let declarations = super::hull_declarations(code).ok_or(Error::DxbcUnsupported(
        "hull shader has no tessellation declarations".to_owned(),
    ))?;
    Ok(HullStageInfo {
        input_control_points: declarations.input_control_points.unwrap_or(0),
        output_control_points: declarations.output_control_points.unwrap_or(0),
        domain: declarations.domain.unwrap_or(0),
        partitioning: declarations.partitioning.unwrap_or(0),
        output_primitive: declarations.output_primitive.unwrap_or(0),
        max_tess_factor: declarations.max_tess_factor.unwrap_or(64.0),
    })
}

fn stream_mask(code: &[u8]) -> Result<u32> {
    let program = Program::parse(code, 2, "geometry shader")?;
    let mut mask = 0u32;
    for instruction in &program.instructions {
        if instruction.opcode == OP_DCL_STREAM && instruction.len >= 3 {
            let operand = program.tokens[instruction.start + 1];
            if register_type(operand) != OPERAND_TYPE_STREAM {
                return Err(Error::DxbcMalformed("malformed stream declaration"));
            }
            let id = program.tokens[instruction.start + 2];
            if id >= 4 {
                return Err(Error::DxbcUnsupported(format!(
                    "geometry shader declares output stream {id}"
                )));
            }
            mask |= 1 << id;
        }
    }
    if mask == 0 {
        mask = 1;
    }
    Ok(mask)
}

pub fn geometry_stage_info(code: &[u8]) -> Result<GeometryStageInfo> {
    Ok(GeometryStageInfo {
        input_primitive: super::geometry_input_primitive(code).unwrap_or(0),
        max_vertex_count: super::geometry_max_output_vertices(code).unwrap_or(0),
        output_stream_mask: stream_mask(code)?,
        output_topology: super::geometry_output_topology(code).unwrap_or(0),
    })
}

fn scan_declaration_control(
    instructions: &[Instruction],
    tokens: &[u32],
    opcode: u16,
    shift: u32,
    mask: u32,
) -> Option<u32> {
    instructions.iter().find_map(|instruction| {
        if instruction.opcode != opcode {
            return None;
        }
        Some((tokens[instruction.start] >> shift) & mask)
    })
}

#[derive(Clone, Debug, Default)]
pub struct DomainFactor {
    pub index: u32,
    pub register: u32,
    pub system_value: u32,
}

#[derive(Clone, Debug, Default)]
pub struct DomainStageInfo {
    pub domain: u32,
    pub input_control_points: u32,
    pub outer: Vec<DomainFactor>,
    pub inner: Vec<DomainFactor>,
}

fn patch_constant_factors(
    code: &[u8],
    domain: u32,
) -> Result<(Vec<DomainFactor>, Vec<DomainFactor>)> {
    let Some(chunk) = signature_chunk(code, b"PCSG") else {
        return Ok((Vec::new(), Vec::new()));
    };
    let signature = parse_signature(chunk)?;
    let mut outer = Vec::new();
    let mut inner = Vec::new();
    for parameter in signature.parameter {
        let outer_semantic = parameter.semantic.eq_ignore_ascii_case("SV_TessFactor");
        let inner_semantic = parameter
            .semantic
            .eq_ignore_ascii_case("SV_InsideTessFactor");
        if !outer_semantic && !inner_semantic {
            continue;
        }
        if outer_semantic {
            if parameter.index >= DOMAIN_OUTER_SLOTS {
                continue;
            }
            let system_value = match domain {
                1 => 21 + parameter.index,
                2 => 17 + parameter.index,
                3 => 11 + parameter.index,
                _ => continue,
            };
            outer.push(DomainFactor {
                index: parameter.index,
                register: parameter.register,
                system_value,
            });
        } else {
            if parameter.index >= DOMAIN_INNER_SLOTS {
                continue;
            }
            let system_value = match domain {
                2 => 20 + parameter.index,
                3 => 15 + parameter.index,
                _ => continue,
            };
            inner.push(DomainFactor {
                index: parameter.index,
                register: parameter.register,
                system_value,
            });
        }
    }
    outer.sort_by_key(|factor| factor.index);
    inner.sort_by_key(|factor| factor.index);
    Ok((outer, inner))
}

pub fn domain_stage_info(code: &[u8]) -> Result<DomainStageInfo> {
    let program = Program::parse(code, 4, "domain shader")?;
    let domain = super::tessellator_domain(code).ok_or(Error::DxbcUnsupported(
        "domain shader has no tessellator domain declaration".to_owned(),
    ))?;
    let input_control_points = scan_declaration_control(
        &program.instructions,
        &program.tokens,
        OP_DCL_INPUT_CONTROL_POINT_COUNT,
        11,
        0x3f,
    )
    .ok_or(Error::DxbcUnsupported(
        "domain shader has no input control point count".to_owned(),
    ))?;
    let (outer, inner) = patch_constant_factors(code, domain)?;
    Ok(DomainStageInfo {
        domain,
        input_control_points,
        outer,
        inner,
    })
}

fn ensure_domain_declaration(
    tokens: &mut [u32],
    active: &[&Instruction],
    new_decls: &mut Vec<u32>,
    required_mask: u32,
) {
    for instruction in active {
        if instruction.opcode == OP_DCL_INPUT && instruction.len >= 2 {
            let operand = tokens[instruction.start + 1];
            if register_type(operand) == OPERAND_TYPE_INPUT_DOMAIN_POINT {
                let mask = ((operand >> 4) & 0xf) | required_mask;
                tokens[instruction.start + 1] = (operand & !0xf0) | (mask << 4);
                return;
            }
        }
    }
    new_decls.extend_from_slice(&[
        (2u32 << 24) | u32::from(OP_DCL_INPUT),
        2 | (required_mask << 4) | (OPERAND_TYPE_INPUT_DOMAIN_POINT << 12),
    ]);
}

fn ensure_patch_constant_declaration(
    tokens: &mut [u32],
    active: &[&Instruction],
    new_decls: &mut Vec<u32>,
    register: u32,
    system_value: u32,
) {
    for instruction in active {
        if instruction.opcode == OP_DCL_INPUT_SIV && instruction.len >= 4 {
            let operand = tokens[instruction.start + 1];
            if register_type(operand) == OPERAND_TYPE_INPUT_PATCH_CONSTANT
                && operand_dimension(operand) == 1
                && tokens[instruction.start + 2] == register
            {
                let mask = ((operand >> 4) & 0xf) | 1;
                tokens[instruction.start + 1] = (operand & !0xf0) | (mask << 4);
                return;
            }
        }
    }
    new_decls.extend_from_slice(&[
        (4u32 << 24) | u32::from(OP_DCL_INPUT_SIV),
        2 | (1 << 4) | (OPERAND_TYPE_INPUT_PATCH_CONSTANT << 12) | (1 << 20),
        register,
        system_value,
    ]);
}

pub struct InstrumentedControl {
    pub bytecode: Vec<u8>,
    pub output: OutputMirror,
    pub output_control_points: u32,
}

pub fn instrument_control_output(
    code: &[u8],
    output_control_points: u32,
    reserved_uav_slots: u32,
) -> Result<InstrumentedControl> {
    if output_control_points == 0 || output_control_points > 32 {
        return Err(Error::DxbcUnsupported(format!(
            "hull shader output control point count {output_control_points} cannot be captured"
        )));
    }
    let declarations = super::hull_declarations(code).ok_or(Error::DxbcUnsupported(
        "hull shader has no tessellation declarations".to_owned(),
    ))?;
    if declarations.output_control_points.unwrap_or(0) != output_control_points {
        return Err(Error::DxbcUnsupported(format!(
            "hull shader declares {} output control points, expected {output_control_points}",
            declarations.output_control_points.unwrap_or(0)
        )));
    }
    let mut program = Program::parse(code, 3, "hull shader")?;
    let (mut output, shadow_registers) = build_output(code)?;
    let phase = program
        .instructions
        .iter()
        .find(|instruction| instruction.opcode == OP_HS_CONTROL_POINT_PHASE)
        .ok_or_else(|| {
            Error::DxbcUnsupported("hull shader has no control point phase".to_owned())
        })?;
    let region_start = phase.start + phase.len;
    let region_end = program
        .instructions
        .iter()
        .find(|instruction| {
            instruction.start > phase.start
                && matches!(instruction.opcode, OP_HS_FORK_PHASE | OP_HS_JOIN_PHASE)
        })
        .map_or(program.tokens.len(), |instruction| instruction.start);
    let active = active_instructions(&program.instructions, region_start, region_end);
    const FIXED_TEMPS: u32 = 3;
    let total_new_temps = FIXED_TEMPS
        .checked_add(u32::try_from(shadow_registers.len()).unwrap_or(u32::MAX))
        .ok_or(Error::DxbcMalformed("temp register overflow"))?;
    let (base_temp, temps_declared) = grow_temps(&mut program.tokens, &active, total_new_temps)?;
    let shadow_start = base_temp + FIXED_TEMPS;
    redirect_outputs(
        &mut program.tokens,
        &program.instructions,
        region_start,
        region_end,
        &shadow_registers,
        shadow_start,
        "hull shader",
    )?;
    let used = used_uavs(&program.tokens, &program.instructions, program.model);
    let uav_slot = choose_uav_slot(used, reserved_uav_slots)?;
    output.uav_slot = uav_slot;
    let model = program.model;
    let mut new_decls = Vec::new();
    if !temps_declared {
        new_decls.extend_from_slice(&[(2u32 << 24) | u32::from(OP_DCL_TEMPS), total_new_temps]);
    }
    new_decls.extend_from_slice(&uav_declaration(uav_slot, model));
    ensure_special_decl(
        &mut program.tokens,
        &active,
        &mut new_decls,
        OPERAND_TYPE_INPUT_PRIMITIVE_ID,
        &[(2u32 << 24) | u32::from(OP_DCL_INPUT), 0xb000],
        None,
    );
    ensure_special_decl(
        &mut program.tokens,
        &active,
        &mut new_decls,
        OPERAND_TYPE_OUTPUT_CONTROL_POINT_ID,
        &[(2u32 << 24) | u32::from(OP_DCL_INPUT), 0x16000],
        None,
    );
    let base_addr = base_temp;
    let work_temp = base_temp + 1;
    let scratch_temp = base_temp + 2;
    let mut prologue = Vec::new();
    emit_imul(
        &mut prologue,
        scratch_temp,
        special_scalar(OPERAND_TYPE_INPUT_PRIMITIVE_ID),
        immediate(output_control_points),
    );
    emit_binary(
        &mut prologue,
        OP_IADD,
        base_addr,
        src_temp_component(scratch_temp, 0),
        special_scalar(OPERAND_TYPE_OUTPUT_CONTROL_POINT_ID),
    );
    emit_imul(
        &mut prologue,
        base_addr,
        src_temp_component(base_addr, 0),
        immediate(output.stride),
    );
    let body = mirror_output_instructions(
        &program,
        &output,
        &shadow_registers,
        shadow_start,
        base_addr,
        work_temp,
        uav_slot,
        model,
        region_start,
        region_end,
        new_decls,
        prologue,
        "hull shader",
    )?;
    let bytecode = program.finish(body, &[])?;
    Ok(InstrumentedControl {
        bytecode,
        output,
        output_control_points,
    })
}

pub struct InstrumentedDomain {
    pub bytecode: Vec<u8>,
    pub output: OutputMirror,
    pub domain: u32,
    pub input_control_points: u32,
    pub capacity: u32,
    pub data_offset: u32,
    pub meta_offset: u32,
    pub meta_stride: u32,
    pub buffer_bytes: u64,
}

pub fn instrument_domain_output(
    code: &[u8],
    capacity: u32,
    reserved_uav_slots: u32,
) -> Result<InstrumentedDomain> {
    if capacity == 0 {
        return Err(Error::DxbcUnsupported(
            "domain shader mirror capacity must be non-zero".to_owned(),
        ));
    }
    let info = domain_stage_info(code)?;
    let mut program = Program::parse(code, 4, "domain shader")?;
    let (mut output, shadow_registers) = build_output(code)?;
    const FIXED_TEMPS: u32 = 5;
    let total_new_temps = FIXED_TEMPS
        .checked_add(u32::try_from(shadow_registers.len()).unwrap_or(u32::MAX))
        .ok_or(Error::DxbcMalformed("temp register overflow"))?;
    let active = active_instructions(&program.instructions, 0, program.tokens.len());
    let (base_temp, temps_declared) = grow_temps(&mut program.tokens, &active, total_new_temps)?;
    let shadow_start = base_temp + FIXED_TEMPS;
    let token_count = program.tokens.len();
    redirect_outputs(
        &mut program.tokens,
        &program.instructions,
        0,
        token_count,
        &shadow_registers,
        shadow_start,
        "domain shader",
    )?;
    let used = used_uavs(&program.tokens, &program.instructions, program.model);
    let uav_slot = choose_uav_slot(used, reserved_uav_slots)?;
    output.uav_slot = uav_slot;
    let model = program.model;
    let mut new_decls = Vec::new();
    if !temps_declared {
        new_decls.extend_from_slice(&[(2u32 << 24) | u32::from(OP_DCL_TEMPS), total_new_temps]);
    }
    new_decls.extend_from_slice(&uav_declaration(uav_slot, model));
    ensure_special_decl(
        &mut program.tokens,
        &active,
        &mut new_decls,
        OPERAND_TYPE_INPUT_PRIMITIVE_ID,
        &[(2u32 << 24) | u32::from(OP_DCL_INPUT), 0xb000],
        None,
    );
    let domain_components = match info.domain {
        1 => 1,
        2 => 3,
        _ => 2,
    };
    ensure_domain_declaration(
        &mut program.tokens,
        &active,
        &mut new_decls,
        (1 << domain_components) - 1,
    );
    for factor in info.outer.iter().chain(info.inner.iter()) {
        ensure_patch_constant_declaration(
            &mut program.tokens,
            &active,
            &mut new_decls,
            factor.register,
            factor.system_value,
        );
    }
    let data_offset = DOMAIN_HEADER_BYTES;
    let data_bytes = capacity
        .checked_mul(output.stride)
        .ok_or(Error::LayoutOverflow)?;
    let meta_offset = data_offset
        .checked_add(data_bytes)
        .ok_or(Error::LayoutOverflow)?;
    let meta_stride = DOMAIN_META_STRIDE;
    let meta_bytes = capacity
        .checked_mul(meta_stride)
        .ok_or(Error::LayoutOverflow)?;
    let buffer_bytes = u64::from(
        meta_offset
            .checked_add(meta_bytes)
            .ok_or(Error::LayoutOverflow)?,
    );
    let data_base = base_temp;
    let meta_base = base_temp + 1;
    let work_value = base_temp + 2;
    let work_addr = base_temp + 3;
    let scratch = base_temp + 4;
    let mut prologue = Vec::new();
    emit_atomic_add(
        &mut prologue,
        work_value,
        uav_slot,
        DOMAIN_CURSOR_OFFSET,
        immediate(1),
        model,
    );
    emit_binary(
        &mut prologue,
        OP_UGE,
        scratch,
        src_temp_component(work_value, 0),
        immediate(capacity),
    );
    emit_binary(
        &mut prologue,
        OP_UMIN,
        scratch,
        src_temp_component(scratch, 0),
        immediate(1),
    );
    emit_atomic_add(
        &mut prologue,
        work_addr,
        uav_slot,
        DOMAIN_OVERFLOW_OFFSET,
        src_temp_component(scratch, 0),
        model,
    );
    emit_binary(
        &mut prologue,
        OP_UMIN,
        work_value,
        src_temp_component(work_value, 0),
        immediate(capacity),
    );
    emit_imul(
        &mut prologue,
        data_base,
        src_temp_component(work_value, 0),
        immediate(output.stride),
    );
    emit_binary(
        &mut prologue,
        OP_IADD,
        data_base,
        src_temp_component(data_base, 0),
        immediate(data_offset),
    );
    emit_imul(
        &mut prologue,
        meta_base,
        src_temp_component(work_value, 0),
        immediate(meta_stride),
    );
    emit_binary(
        &mut prologue,
        OP_IADD,
        meta_base,
        src_temp_component(meta_base, 0),
        immediate(meta_offset),
    );
    let store_meta = |out: &mut Vec<u32>, offset: u32, value: Vec<u32>| {
        emit_mov(out, work_value, value);
        emit_binary(
            out,
            OP_IADD,
            work_addr,
            src_temp_component(meta_base, 0),
            immediate(offset),
        );
        emit_store_raw(
            out,
            uav_slot,
            work_addr,
            src_temp_component(work_value, 0),
            model,
        );
    };
    store_meta(
        &mut prologue,
        DOMAIN_META_PATCH_OFFSET,
        special_scalar(OPERAND_TYPE_INPUT_PRIMITIVE_ID),
    );
    for component in 0..3u32 {
        let offset = DOMAIN_META_COORD_OFFSET + component * 4;
        if component < domain_components {
            store_meta(&mut prologue, offset, domain_component(component));
        } else {
            store_meta(&mut prologue, offset, immediate(0));
        }
    }
    for slot in 0..DOMAIN_OUTER_SLOTS {
        let value = match info.outer.iter().find(|factor| factor.index == slot) {
            Some(factor) => {
                typed_input_component(OPERAND_TYPE_INPUT_PATCH_CONSTANT, factor.register, 0)
            }
            None => immediate(0),
        };
        store_meta(&mut prologue, DOMAIN_META_OUTER_OFFSET + slot * 4, value);
    }
    for slot in 0..DOMAIN_INNER_SLOTS {
        let value = match info.inner.iter().find(|factor| factor.index == slot) {
            Some(factor) => {
                typed_input_component(OPERAND_TYPE_INPUT_PATCH_CONSTANT, factor.register, 0)
            }
            None => immediate(0),
        };
        store_meta(&mut prologue, DOMAIN_META_INNER_OFFSET + slot * 4, value);
    }
    let region_start = 0;
    let region_end = program.tokens.len();
    let body = mirror_output_instructions(
        &program,
        &output,
        &shadow_registers,
        shadow_start,
        data_base,
        work_addr,
        uav_slot,
        model,
        region_start,
        region_end,
        new_decls,
        prologue,
        "domain shader",
    )?;
    let bytecode = program.finish(body, &[])?;
    Ok(InstrumentedDomain {
        bytecode,
        output,
        domain: info.domain,
        input_control_points: info.input_control_points,
        capacity,
        data_offset,
        meta_offset,
        meta_stride,
        buffer_bytes,
    })
}

pub fn specialize_instance_id(code: &[u8], instance: u32) -> Result<Option<Vec<u8>>> {
    let mut program = Program::parse(code, 1, "vertex shader")?;
    let signature = input_signature(code)?;
    let Some(parameter) = signature.parameter.iter().find(|parameter| {
        parameter.system_value == 8 || parameter.semantic.eq_ignore_ascii_case("SV_InstanceID")
    }) else {
        return Ok(None);
    };
    let register = parameter.register;
    let mut reads = Vec::new();
    for instruction in &program.instructions {
        if is_declaration(instruction.opcode) || instruction.opcode == OP_CUSTOM_DATA {
            continue;
        }
        let operands = super::operand::parse_instruction(
            &program.tokens,
            instruction.start,
            instruction.len,
            instruction.operand_start,
        )?;
        for operand in operands {
            if operand.register_type == 1
                && operand.index_dimension == 1
                && !operand.relative
                && operand.index.first().copied().flatten() == Some(register)
            {
                reads.push(operand);
            }
        }
    }
    if reads.is_empty() {
        return Ok(None);
    }
    let active = active_instructions(&program.instructions, 0, program.tokens.len());
    let (base_temp, temps_declared) = grow_temps(&mut program.tokens, &active, 1)?;
    let instance_temp = base_temp;
    for operand in reads {
        let index_position = operand.start + operand.len - 1;
        if operand.index_dimension != 1 || index_position == operand.start {
            return Err(Error::DxbcUnsupported(
                "vertex shader instance input has an unusual encoding".to_owned(),
            ));
        }
        let header = program.tokens[operand.start];
        program.tokens[operand.start] = header & !(0xff << 12);
        program.tokens[index_position] = instance_temp;
    }
    let mut prologue = Vec::new();
    emit_mov(&mut prologue, instance_temp, immediate(instance));
    let mut new_decls = Vec::new();
    if !temps_declared {
        new_decls.extend_from_slice(&[(2u32 << 24) | u32::from(OP_DCL_TEMPS), 1]);
    }
    let first_exec = first_executable(&active).ok_or_else(|| {
        Error::DxbcUnsupported("vertex shader has no executable instructions".to_owned())
    })?;
    let mut body = Vec::with_capacity(program.tokens.len() + 16);
    body.push(program.tokens[0]);
    body.push(0);
    let mut inserted = false;
    for instruction in &program.instructions {
        if !inserted && instruction.start >= first_exec {
            body.extend_from_slice(&new_decls);
            body.extend_from_slice(&prologue);
            inserted = true;
        }
        body.extend_from_slice(
            &program.tokens[instruction.start..instruction.start + instruction.len],
        );
    }
    if !inserted {
        body.extend_from_slice(&new_decls);
        body.extend_from_slice(&prologue);
    }
    let bytecode = program.finish(body, &[])?;
    Ok(Some(bytecode))
}

pub struct InstrumentedGeometry {
    pub bytecode: Vec<u8>,
    pub output: OutputMirror,
    pub max_vertices: u32,
    pub ticketed: bool,
    pub capacity: u32,
    pub slot_count: u32,
    pub data_offset: u32,
    pub metadata_offset: u32,
    pub metadata_bytes: u32,
    pub input_primitive: u32,
    pub output_topology: u32,
}

pub fn instrument_geometry_output(
    code: &[u8],
    addressing: GeometryAddressing,
    reserved_uav_slots: u32,
) -> Result<InstrumentedGeometry> {
    let info = geometry_stage_info(code)?;
    if info.max_vertex_count == 0 {
        return Err(Error::DxbcUnsupported(
            "geometry shader declares no output vertex capacity".to_owned(),
        ));
    }
    if info.output_stream_mask & !1 != 0 {
        return Err(Error::DxbcUnsupported(
            "geometry shader with multiple output streams cannot be mirrored".to_owned(),
        ));
    }
    if info.output_topology == 0 {
        return Err(Error::DxbcUnsupported(
            "geometry shader declares no output topology".to_owned(),
        ));
    }
    let mut program = Program::parse(code, 2, "geometry shader")?;
    let (mut output, shadow_registers) = build_output(code)?;
    const FIXED_TEMPS: u32 = 8;
    let total_new_temps = FIXED_TEMPS
        .checked_add(u32::try_from(shadow_registers.len()).unwrap_or(u32::MAX))
        .ok_or(Error::DxbcMalformed("temp register overflow"))?;
    let active = active_instructions(&program.instructions, 0, program.tokens.len());
    let (base_temp, temps_declared) = grow_temps(&mut program.tokens, &active, total_new_temps)?;
    let shadow_start = base_temp + FIXED_TEMPS;
    let token_count = program.tokens.len();
    redirect_outputs(
        &mut program.tokens,
        &program.instructions,
        0,
        token_count,
        &shadow_registers,
        shadow_start,
        "geometry shader",
    )?;
    let used = used_uavs(&program.tokens, &program.instructions, program.model);
    let uav_slot = choose_uav_slot(used, reserved_uav_slots)?;
    output.uav_slot = uav_slot;
    let model = program.model;
    let mut new_decls = Vec::new();
    if !temps_declared {
        new_decls.extend_from_slice(&[(2u32 << 24) | u32::from(OP_DCL_TEMPS), total_new_temps]);
    }
    new_decls.extend_from_slice(&uav_declaration(uav_slot, model));
    let (ticketed, capacity, data_offset) = match addressing {
        GeometryAddressing::Primitive { input_primitives } => {
            if input_primitives == 0 {
                return Err(Error::DxbcUnsupported(
                    "geometry shader capture requires at least one input primitive".to_owned(),
                ));
            }
            ensure_special_decl(
                &mut program.tokens,
                &active,
                &mut new_decls,
                OPERAND_TYPE_INPUT_PRIMITIVE_ID,
                &[(2u32 << 24) | u32::from(OP_DCL_INPUT), 0xb000],
                None,
            );
            (false, input_primitives, 0u32)
        }
        GeometryAddressing::Ticket { capacity } => {
            if capacity == 0 {
                return Err(Error::DxbcUnsupported(
                    "geometry shader ticket capacity must be non-zero".to_owned(),
                ));
            }
            (true, capacity, GEOMETRY_HEADER_BYTES)
        }
    };
    let invocation_slots = if ticketed {
        capacity.checked_add(1).ok_or(Error::LayoutOverflow)?
    } else {
        capacity
    };
    let slot_count = invocation_slots
        .checked_mul(info.max_vertex_count)
        .ok_or(Error::LayoutOverflow)?;
    let data_bytes = slot_count
        .checked_mul(output.stride)
        .ok_or(Error::LayoutOverflow)?;
    let metadata_offset = data_offset
        .checked_add(data_bytes)
        .ok_or(Error::LayoutOverflow)?;
    let metadata_bytes = slot_count
        .checked_mul(4)
        .and_then(|bytes| bytes.checked_add(4))
        .ok_or(Error::LayoutOverflow)?;
    let data_base = base_temp;
    let meta_base = base_temp + 1;
    let slot_base = base_temp + 2;
    let emit_count = base_temp + 3;
    let work0 = base_temp + 4;
    let work1 = base_temp + 5;
    let work2 = base_temp + 6;
    let emit_base = base_temp + 7;
    let mut prologue = Vec::new();
    if ticketed {
        emit_atomic_add(&mut prologue, work0, uav_slot, 0, immediate(1), model);
        emit_binary(
            &mut prologue,
            OP_UGE,
            work1,
            src_temp_component(work0, 0),
            immediate(capacity),
        );
        emit_binary(
            &mut prologue,
            OP_UMIN,
            work1,
            src_temp_component(work1, 0),
            immediate(1),
        );
        emit_atomic_add(
            &mut prologue,
            work2,
            uav_slot,
            4,
            src_temp_component(work1, 0),
            model,
        );
        emit_binary(
            &mut prologue,
            OP_UMIN,
            work0,
            src_temp_component(work0, 0),
            immediate(capacity),
        );
    } else {
        emit_mov(
            &mut prologue,
            work0,
            special_scalar(OPERAND_TYPE_INPUT_PRIMITIVE_ID),
        );
    }
    emit_imul(
        &mut prologue,
        slot_base,
        src_temp_component(work0, 0),
        immediate(info.max_vertex_count),
    );
    emit_imul(
        &mut prologue,
        data_base,
        src_temp_component(slot_base, 0),
        immediate(output.stride),
    );
    if data_offset != 0 {
        emit_binary(
            &mut prologue,
            OP_IADD,
            data_base,
            src_temp_component(data_base, 0),
            immediate(data_offset),
        );
    }
    emit_binary(
        &mut prologue,
        OP_ISHL,
        meta_base,
        src_temp_component(slot_base, 0),
        immediate(2),
    );
    if metadata_offset != 0 {
        emit_binary(
            &mut prologue,
            OP_IADD,
            meta_base,
            src_temp_component(meta_base, 0),
            immediate(metadata_offset),
        );
    }
    emit_mov(&mut prologue, emit_count, immediate(0));
    let mut emit_body = Vec::new();
    emit_imul(
        &mut emit_body,
        emit_base,
        src_temp_component(emit_count, 0),
        immediate(output.stride),
    );
    emit_binary(
        &mut emit_body,
        OP_IADD,
        emit_base,
        src_temp_component(data_base, 0),
        src_temp_component(emit_base, 0),
    );
    write_shadow_outputs(
        &mut emit_body,
        &output,
        &shadow_registers,
        shadow_start,
        emit_base,
        work0,
        uav_slot,
        model,
        true,
    )?;
    emit_binary(
        &mut emit_body,
        OP_ISHL,
        work0,
        src_temp_component(emit_count, 0),
        immediate(2),
    );
    emit_binary(
        &mut emit_body,
        OP_IADD,
        work0,
        src_temp_component(meta_base, 0),
        src_temp_component(work0, 0),
    );
    emit_mov(&mut emit_body, work1, immediate(GEOMETRY_META_EMITTED));
    emit_store_raw(
        &mut emit_body,
        uav_slot,
        work0,
        src_temp_component(work1, 0),
        model,
    );
    emit_binary(
        &mut emit_body,
        OP_IADD,
        emit_count,
        src_temp_component(emit_count, 0),
        immediate(1),
    );
    let mut cut_body = Vec::new();
    emit_binary(
        &mut cut_body,
        OP_UMAX,
        work0,
        src_temp_component(emit_count, 0),
        immediate(1),
    );
    emit_binary(
        &mut cut_body,
        OP_IADD,
        work0,
        src_temp_component(work0, 0),
        immediate(u32::MAX),
    );
    emit_binary(
        &mut cut_body,
        OP_ISHL,
        work0,
        src_temp_component(work0, 0),
        immediate(2),
    );
    emit_binary(
        &mut cut_body,
        OP_IADD,
        work0,
        src_temp_component(meta_base, 0),
        src_temp_component(work0, 0),
    );
    emit_mov(
        &mut cut_body,
        work1,
        immediate(GEOMETRY_META_EMITTED | GEOMETRY_META_CUT_AFTER),
    );
    emit_store_raw(
        &mut cut_body,
        uav_slot,
        work0,
        src_temp_component(work1, 0),
        model,
    );
    let mut body = Vec::with_capacity(program.tokens.len() + 1024);
    body.push(program.tokens[0]);
    body.push(0);
    let first_exec = first_executable(&active).ok_or_else(|| {
        Error::DxbcUnsupported("geometry shader has no executable instructions".to_owned())
    })?;
    let mut inserted = false;
    for instruction in &program.instructions {
        if !inserted && instruction.start >= first_exec {
            body.extend_from_slice(&new_decls);
            body.extend_from_slice(&prologue);
            inserted = true;
        }
        let start = instruction.start;
        let end = start + instruction.len;
        let opcode = instruction.opcode;
        if !is_declaration(opcode) && opcode != OP_CUSTOM_DATA {
            match opcode {
                OP_EMIT => {
                    body.extend_from_slice(&emit_body);
                    body.extend_from_slice(&program.tokens[start..end]);
                    continue;
                }
                OP_CUT => {
                    body.extend_from_slice(&cut_body);
                    body.extend_from_slice(&program.tokens[start..end]);
                    continue;
                }
                OP_EMIT_THEN_CUT => {
                    body.extend_from_slice(&emit_body);
                    body.extend_from_slice(&cut_body);
                    body.extend_from_slice(&program.tokens[start..end]);
                    continue;
                }
                OP_EMIT_STREAM | OP_CUT_STREAM | OP_EMIT_THEN_CUT_STREAM => {
                    validate_stream_operand(&program.tokens, instruction)?;
                    if matches!(opcode, OP_EMIT_STREAM | OP_EMIT_THEN_CUT_STREAM) {
                        body.extend_from_slice(&emit_body);
                    }
                    if matches!(opcode, OP_CUT_STREAM | OP_EMIT_THEN_CUT_STREAM) {
                        body.extend_from_slice(&cut_body);
                    }
                    body.extend_from_slice(&program.tokens[start..end]);
                    continue;
                }
                _ => {}
            }
        }
        body.extend_from_slice(&program.tokens[start..end]);
    }
    if !inserted {
        body.extend_from_slice(&new_decls);
        body.extend_from_slice(&prologue);
    }
    let bytecode = program.finish(body, &[])?;
    Ok(InstrumentedGeometry {
        bytecode,
        output,
        max_vertices: info.max_vertex_count,
        ticketed,
        capacity,
        slot_count,
        data_offset,
        metadata_offset,
        metadata_bytes,
        input_primitive: info.input_primitive,
        output_topology: info.output_topology,
    })
}

fn validate_stream_operand(tokens: &[u32], instruction: &Instruction) -> Result<()> {
    let operand = instruction.start + 1;
    if operand >= instruction.start + instruction.len {
        return Err(Error::DxbcMalformed("stream instruction has no operand"));
    }
    let header = tokens[operand];
    if register_type(header) != OPERAND_TYPE_STREAM {
        return Err(Error::DxbcMalformed(
            "stream instruction operand is not a stream",
        ));
    }
    let stream = *tokens.get(operand + 1).ok_or(Error::DxbcMalformed(
        "stream instruction operand is truncated",
    ))?;
    if stream != 0 {
        return Err(Error::DxbcUnsupported(format!(
            "geometry shader emits to non-zero output stream {stream}"
        )));
    }
    Ok(())
}
