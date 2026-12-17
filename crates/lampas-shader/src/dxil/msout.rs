use std::collections::BTreeMap;

use crate::dxil::meshout::SignatureSlot;
use crate::dxil::text::{
    IrType, ModuleText, parse_tagged_u32, reference_id, split_top_level, tuple_operands,
};
use crate::error::{Error, Result};

pub const MESH_COUNTS_OFFSET: u32 = 0;
pub const MESH_HEADER_BYTES: u32 = 32;
pub const TICKET_BYTES: u32 = 16;
pub const TASK_SLOT_STRIDE: u32 = 16;

const TAG_MS_STATE: u32 = 9;
const TAG_AS_STATE: u32 = 10;
const LINE_TOPOLOGY: u32 = 1;
const TRIANGLE_TOPOLOGY: u32 = 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MeshAddressing {
    Linear { dims: [u32; 3] },
    Ticket,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MeshTopology {
    Line,
    Triangle,
    Unknown(u32),
}

impl MeshTopology {
    pub fn indices_per_primitive(self) -> u32 {
        match self {
            MeshTopology::Line => 2,
            MeshTopology::Triangle => 3,
            MeshTopology::Unknown(_) => 3,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MeshState {
    pub num_threads: [u32; 3],
    pub max_vertices: u32,
    pub max_primitives: u32,
    pub topology: MeshTopology,
    pub payload_bytes: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct MeshMirrorLayout {
    pub header_bytes: u32,
    pub meshlet_stride: u32,
    pub counts_offset: u32,
    pub indices_offset: u32,
    pub indices_bytes: u32,
    pub indices_per_primitive: u32,
    pub vertex_data_offset: u32,
    pub vertex_stride: u32,
    pub primitive_data_offset: u32,
    pub primitive_stride: u32,
    pub max_vertices: u32,
    pub max_primitives: u32,
    pub vertex_slot: Vec<SignatureSlot>,
    pub primitive_slot: Vec<SignatureSlot>,
}

impl MeshMirrorLayout {
    pub fn meshlet_offset(&self, meshlet: u64) -> u64 {
        u64::from(TICKET_BYTES) + meshlet * u64::from(self.meshlet_stride)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct InstrumentedMesh {
    pub ir: String,
    pub layout: MeshMirrorLayout,
    pub uav_slot: u32,
    pub range_id: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct InstrumentedTask {
    pub ir: String,
    pub slot_stride: u32,
    pub uav_slot: u32,
    pub range_id: u32,
}

fn align_up(value: u32, alignment: u32) -> Result<u32> {
    value
        .div_ceil(alignment.max(1))
        .checked_mul(alignment.max(1))
        .ok_or(Error::LayoutOverflow)
}

fn parse_ms_state(module: &ModuleText, entry_node: u32) -> Result<MeshState> {
    let fields = module.entry_fields(entry_node)?;
    let properties =
        fields
            .get(4)
            .and_then(|token| reference_id(token))
            .ok_or(Error::DxilMalformed(
                "mesh entry point has no property metadata",
            ))?;
    let operands = tuple_operands(module.node(properties)?)?;
    let mut index = 0;
    while index + 1 < operands.len() {
        let tag = parse_tagged_u32(&operands[index]).unwrap_or(u32::MAX);
        if tag != TAG_MS_STATE {
            index += 2;
            continue;
        }
        let state_id = reference_id(&operands[index + 1])
            .ok_or(Error::DxilMalformed("mesh state metadata is not a node"))?;
        let state = tuple_operands(module.node(state_id)?)?;
        if state.len() < 4 {
            return Err(Error::DxilMalformed("mesh state metadata is incomplete"));
        }
        let threads_id =
            reference_id(&state[0]).ok_or(Error::DxilMalformed("mesh state thread dimensions"))?;
        let threads = tuple_operands(module.node(threads_id)?)?;
        if threads.len() < 3 {
            return Err(Error::DxilMalformed("mesh state thread dimension count"));
        }
        let dim = |index: usize| -> Result<u32> {
            parse_tagged_u32(&threads[index]).ok_or(Error::DxilMalformed("mesh thread dimension"))
        };
        let max_vertices = parse_tagged_u32(&state[1])
            .ok_or(Error::DxilMalformed("mesh state max vertex count"))?;
        let max_primitives = parse_tagged_u32(&state[2])
            .ok_or(Error::DxilMalformed("mesh state max primitive count"))?;
        let topology_raw =
            parse_tagged_u32(&state[3]).ok_or(Error::DxilMalformed("mesh state topology"))?;
        let payload_bytes = state
            .get(4)
            .and_then(|token| parse_tagged_u32(token))
            .unwrap_or(0);
        if max_vertices == 0 || max_primitives == 0 {
            return Err(Error::DxilUnsupported(
                "mesh shader declares zero output capacity".to_owned(),
            ));
        }
        let topology = match topology_raw {
            LINE_TOPOLOGY => MeshTopology::Line,
            TRIANGLE_TOPOLOGY => MeshTopology::Triangle,
            other => MeshTopology::Unknown(other),
        };
        return Ok(MeshState {
            num_threads: [dim(0)?, dim(1)?, dim(2)?],
            max_vertices,
            max_primitives,
            topology,
            payload_bytes,
        });
    }
    Err(Error::DxilMalformed(
        "mesh entry point has no mesh state metadata",
    ))
}

fn parse_task_threads(module: &ModuleText, entry_node: u32) -> Result<u32> {
    let fields = module.entry_fields(entry_node)?;
    let properties =
        fields
            .get(4)
            .and_then(|token| reference_id(token))
            .ok_or(Error::DxilMalformed(
                "amplification entry point has no property metadata",
            ))?;
    let operands = tuple_operands(module.node(properties)?)?;
    let mut index = 0;
    while index + 1 < operands.len() {
        let tag = parse_tagged_u32(&operands[index]).unwrap_or(u32::MAX);
        if tag != TAG_AS_STATE {
            index += 2;
            continue;
        }
        let state_id = reference_id(&operands[index + 1]).ok_or(Error::DxilMalformed(
            "amplification state metadata is not a node",
        ))?;
        let state = tuple_operands(module.node(state_id)?)?;
        if state.is_empty() {
            return Err(Error::DxilMalformed(
                "amplification state metadata is incomplete",
            ));
        }
        let threads_id = reference_id(&state[0]).ok_or(Error::DxilMalformed(
            "amplification state thread dimensions",
        ))?;
        let threads = tuple_operands(module.node(threads_id)?)?;
        if threads.len() < 3 {
            return Err(Error::DxilMalformed(
                "amplification state thread dimension count",
            ));
        }
        let dim = |index: usize| -> Result<u32> {
            parse_tagged_u32(&threads[index])
                .ok_or(Error::DxilMalformed("amplification thread dimension"))
        };
        return Ok(dim(0)?
            .saturating_mul(dim(1)?)
            .saturating_mul(dim(2)?)
            .max(1));
    }
    Err(Error::DxilMalformed(
        "amplification entry point has no thread metadata",
    ))
}

fn signature_slots(
    module: &ModuleText,
    entry_node: u32,
    field: usize,
) -> Result<Vec<SignatureSlot>> {
    let fields = module.entry_fields(entry_node)?;
    let signature = fields.get(2).and_then(|token| reference_id(token));
    let Some(signature_id) = signature else {
        return Ok(Vec::new());
    };
    let signature_fields = tuple_operands(module.node(signature_id)?)?;
    let list = signature_fields
        .get(field)
        .and_then(|token| reference_id(token));
    let Some(list_id) = list else {
        return Ok(Vec::new());
    };
    let mut slots = Vec::new();
    for token in tuple_operands(module.node(list_id)?)? {
        let Some(element_id) = reference_id(&token) else {
            continue;
        };
        slots.extend(crate::dxil::meshout::signature_element_slots(
            module, element_id,
        )?);
    }
    Ok(slots)
}

fn layout_slots(slots: &mut [SignatureSlot]) -> Result<u32> {
    let mut cursor = 0u32;
    for slot in slots.iter_mut() {
        let width = slot.scalar.size().max(4);
        let component_count =
            u32::from(slot.column_count.max(1)) * u32::from(slot.row_count.max(1));
        let packed = width
            .checked_mul(component_count)
            .ok_or(Error::LayoutOverflow)?;
        slot.offset = align_up(cursor, width.max(1))?;
        cursor = slot
            .offset
            .checked_add(packed)
            .ok_or(Error::LayoutOverflow)?;
        slot.leaf = crate::meshout::LeafKind::Vector {
            scalar: slot.scalar,
            count: component_count,
        };
    }
    align_up(cursor, 16)
}

struct IndexedStore {
    sig_id: u32,
    row: String,
    column: u32,
    ty: IrType,
    value: String,
    index: String,
}

fn parse_indexed_store(code: &str, op: &str) -> Option<IndexedStore> {
    let trimmed = code.trim_start();
    let rest = trimmed.strip_prefix(op)?;
    let (suffix, remainder) = rest.split_once('(')?;
    let element_ty = match suffix {
        "f32" => IrType::Float,
        "i32" => IrType::Int(32),
        "i16" => IrType::Int(16),
        "f16" => IrType::Half,
        "f64" => IrType::Double,
        "i64" => IrType::Int(64),
        _ => return None,
    };
    let inner = remainder.strip_suffix(')').unwrap_or(remainder);
    let operands = split_top_level(inner);
    if operands.len() < 6 {
        return None;
    }
    let sig_id = operands[1].split_whitespace().nth(1)?.parse().ok()?;
    let row = operands[2].split_whitespace().nth(1)?.to_owned();
    let column: u32 = operands[3].split_whitespace().nth(1)?.parse().ok()?;
    let value_token = operands[4].trim().to_owned();
    let parts: Vec<&str> = value_token.splitn(2, ' ').collect();
    let value = if parts.len() == 2 {
        parts[1].to_owned()
    } else {
        value_token
    };
    let index = operands[5].split_whitespace().nth(1)?.to_owned();
    Some(IndexedStore {
        sig_id,
        row,
        column,
        ty: element_ty,
        value,
        index,
    })
}

struct EmitIndices {
    primitive: String,
    corner: [String; 3],
}

fn parse_emit_indices(code: &str) -> Option<EmitIndices> {
    let trimmed = code.trim_start();
    let rest = trimmed.strip_prefix("call void @dx.op.emitIndices(")?;
    let inner = rest.strip_suffix(')').unwrap_or(rest);
    let operands = split_top_level(inner);
    if operands.len() < 5 {
        return None;
    }
    let operand = |index: usize| -> Option<String> {
        operands[index].split_whitespace().nth(1).map(str::to_owned)
    };
    Some(EmitIndices {
        primitive: operand(1)?,
        corner: [operand(2)?, operand(3)?, operand(4)?],
    })
}

struct MeshCounts {
    vertex_count: String,
    primitive_count: String,
}

fn parse_mesh_counts(code: &str) -> Option<MeshCounts> {
    let trimmed = code.trim_start();
    let rest = trimmed.strip_prefix("call void @dx.op.setMeshOutputCounts(")?;
    let inner = rest.strip_suffix(')').unwrap_or(rest);
    let operands = split_top_level(inner);
    if operands.len() < 3 {
        return None;
    }
    Some(MeshCounts {
        vertex_count: operands[1].split_whitespace().nth(1)?.to_owned(),
        primitive_count: operands[2].split_whitespace().nth(1)?.to_owned(),
    })
}

fn words_for(value: &str, ty: &IrType, lines: &mut Vec<String>, tag: &str) -> Result<Vec<String>> {
    let mut words = Vec::new();
    match ty {
        IrType::Float => {
            lines.push(format!("  %ms.b{tag} = bitcast float {value} to i32"));
            words.push(format!("%ms.b{tag}"));
        }
        IrType::Int(32) => {
            words.push(value.to_owned());
        }
        IrType::Int(16) => {
            lines.push(format!("  %ms.z{tag} = zext i16 {value} to i32"));
            words.push(format!("%ms.z{tag}"));
        }
        IrType::Half => {
            lines.push(format!("  %ms.h{tag} = bitcast half {value} to i16"));
            lines.push(format!("  %ms.z{tag} = zext i16 %ms.h{tag} to i32"));
            words.push(format!("%ms.z{tag}"));
        }
        IrType::Double => {
            lines.push(format!("  %ms.d{tag} = bitcast double {value} to i64"));
            lines.push(format!("  %ms.lo{tag} = trunc i64 %ms.d{tag} to i32"));
            lines.push(format!("  %ms.sh{tag} = lshr i64 %ms.d{tag}, 32"));
            lines.push(format!("  %ms.hi{tag} = trunc i64 %ms.sh{tag} to i32"));
            words.push(format!("%ms.lo{tag}"));
            words.push(format!("%ms.hi{tag}"));
        }
        IrType::Int(64) => {
            lines.push(format!("  %ms.lo{tag} = trunc i64 {value} to i32"));
            lines.push(format!("  %ms.sh{tag} = lshr i64 {value}, 32"));
            lines.push(format!("  %ms.hi{tag} = trunc i64 %ms.sh{tag} to i32"));
            words.push(format!("%ms.lo{tag}"));
            words.push(format!("%ms.hi{tag}"));
        }
        other => {
            return Err(Error::DxilUnsupported(format!(
                "mesh output store type {}",
                other.render()
            )));
        }
    }
    Ok(words)
}

fn store_lines(handle: &str, address: &str, words: &[String], tag: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for (word_index, word) in words.iter().enumerate() {
        if word_index == 0 {
            lines.push(format!(
                "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle {handle}, i32 {address}, i32 undef, i32 {word}, i32 undef, i32 undef, i32 undef, i8 1)"
            ));
        } else {
            let offset = word_index as u32 * 4;
            lines.push(format!(
                "  %ms.w{tag}.{word_index} = add i32 {address}, {offset}"
            ));
            lines.push(format!(
                "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle {handle}, i32 %ms.w{tag}.{word_index}, i32 undef, i32 {word}, i32 undef, i32 undef, i32 undef, i8 1)"
            ));
        }
    }
    lines
}

fn locate_entry(module: &ModuleText, symbol: &str) -> Result<(usize, usize)> {
    let start_line = module
        .body
        .iter()
        .position(|line| {
            line.starts_with("define ")
                && crate::dxil::text::function_definition_symbol(line)
                    .is_some_and(|name| name == symbol)
        })
        .ok_or_else(|| {
            Error::DxilUnsupported(format!("entry function @{symbol} has no definition"))
        })?;
    let end_line = module.body[start_line + 1..]
        .iter()
        .position(|line| line.trim() == "}")
        .map(|offset| start_line + 1 + offset)
        .ok_or(Error::DxilMalformed("unterminated function definition"))?;
    Ok((start_line, end_line))
}

fn mesh_base_lines(
    addressing: MeshAddressing,
    meshlet_stride: u32,
    thread_count: u32,
) -> Vec<String> {
    let mut lines = Vec::new();
    match addressing {
        MeshAddressing::Linear { dims } => {
            lines.push("  %ms.gx = call i32 @dx.op.groupId.i32(i32 94, i32 0)".to_owned());
            lines.push("  %ms.gy = call i32 @dx.op.groupId.i32(i32 94, i32 1)".to_owned());
            lines.push("  %ms.gz = call i32 @dx.op.groupId.i32(i32 94, i32 2)".to_owned());
            lines.push(format!("  %ms.gyx = mul i32 %ms.gy, {}", dims[0].max(1)));
            lines.push("  %ms.gxy = add i32 %ms.gx, %ms.gyx".to_owned());
            lines.push(format!(
                "  %ms.gzx = mul i32 %ms.gz, {}",
                dims[0].max(1).saturating_mul(dims[1].max(1))
            ));
            lines.push("  %ms.mid = add i32 %ms.gxy, %ms.gzx".to_owned());
        }
        MeshAddressing::Ticket => {
            lines.push("  %ms.tid = call i32 @dx.op.threadIdInGroup.i32(i32 95, i32 0)".to_owned());
            lines.push("  %ms.lane0 = icmp eq i32 %ms.tid, 0".to_owned());
            lines.push("  %ms.inc = zext i1 %ms.lane0 to i32".to_owned());
            lines.push(
                "  %ms.old = call i32 @dx.op.atomicBinOp.i32(i32 78, %dx.types.Handle %tr.h, i32 0, i32 0, i32 undef, i32 undef, i32 %ms.inc)"
                    .to_owned(),
            );
            lines.push(format!(
                "  %ms.slot = getelementptr [{thread_count} x i32], [{thread_count} x i32] addrspace(3)* @lampas.mesh.ticket, i32 0, i32 %ms.tid"
            ));
            lines.push("  store i32 %ms.old, i32 addrspace(3)* %ms.slot, align 4".to_owned());
            lines.push("  call void @dx.op.barrier(i32 80, i32 9)".to_owned());
            lines.push(format!(
                "  %ms.head = getelementptr [{thread_count} x i32], [{thread_count} x i32] addrspace(3)* @lampas.mesh.ticket, i32 0, i32 0"
            ));
            lines.push("  %ms.mid = load i32, i32 addrspace(3)* %ms.head, align 4".to_owned());
        }
    }
    lines.push(format!("  %ms.span = mul i32 %ms.mid, {meshlet_stride}"));
    lines.push(format!("  %ms.base = add i32 %ms.span, {TICKET_BYTES}"));
    lines
}

pub fn instrument_mesh(
    ir: &str,
    addressing: MeshAddressing,
    reserved_uav_slots: u32,
) -> Result<InstrumentedMesh> {
    let lines: Vec<&str> = ir.lines().collect();
    let start = lines
        .iter()
        .position(|line| line.starts_with("target datalayout"))
        .or_else(|| {
            lines
                .iter()
                .position(|line| line.starts_with("target triple"))
        })
        .ok_or(Error::DxilMalformed("missing LLVM IR target section"))?;
    let mut module = ModuleText::parse(&lines[start..])?;
    if module.is_library() {
        return Err(Error::DxilUnsupported(
            "mesh output capture requires a mesh shader entry point".to_owned(),
        ));
    }
    let node = module
        .entry_node_ids()?
        .into_iter()
        .next()
        .ok_or(Error::DxilMalformed("missing entry point metadata"))?;
    let entry = module
        .entry_point_from_node(node)?
        .ok_or(Error::DxilMalformed("missing entry point function"))?;
    let profile = module.profile_name().unwrap_or_default();
    if profile != "ms" {
        return Err(Error::DxilUnsupported(format!(
            "mesh output capture does not support the {profile} shader profile"
        )));
    }
    let state = parse_ms_state(&module, node)?;
    let mut vertex_slot = signature_slots(&module, node, 1)?;
    if vertex_slot.is_empty() {
        return Err(Error::DxilUnsupported(
            "mesh shader has no vertex output signature to capture".to_owned(),
        ));
    }
    let mut primitive_slot = signature_slots(&module, node, 2)?;
    let vertex_stride = layout_slots(&mut vertex_slot)?;
    let primitive_stride = if primitive_slot.is_empty() {
        0
    } else {
        layout_slots(&mut primitive_slot)?
    };
    let indices_per_primitive = state.topology.indices_per_primitive();
    let indices_bytes = align_up(
        state
            .max_primitives
            .checked_mul(indices_per_primitive)
            .and_then(|count| count.checked_mul(4))
            .ok_or(Error::LayoutOverflow)?,
        16,
    )?;
    let indices_offset = MESH_HEADER_BYTES;
    let vertex_data_offset = align_up(
        MESH_HEADER_BYTES
            .checked_add(indices_bytes)
            .ok_or(Error::LayoutOverflow)?,
        16,
    )?;
    let vertex_bytes = vertex_stride
        .checked_mul(state.max_vertices)
        .ok_or(Error::LayoutOverflow)?;
    let primitive_data_offset = align_up(
        vertex_data_offset
            .checked_add(vertex_bytes)
            .ok_or(Error::LayoutOverflow)?,
        16,
    )?;
    let primitive_bytes = primitive_stride
        .checked_mul(state.max_primitives)
        .ok_or(Error::LayoutOverflow)?;
    let meshlet_stride = align_up(
        primitive_data_offset
            .checked_add(primitive_bytes)
            .ok_or(Error::LayoutOverflow)?,
        16,
    )?;
    let layout = MeshMirrorLayout {
        header_bytes: MESH_HEADER_BYTES,
        meshlet_stride,
        counts_offset: MESH_COUNTS_OFFSET,
        indices_offset,
        indices_bytes,
        indices_per_primitive,
        vertex_data_offset,
        vertex_stride,
        primitive_data_offset,
        primitive_stride,
        max_vertices: state.max_vertices,
        max_primitives: state.max_primitives,
        vertex_slot,
        primitive_slot,
    };
    let resource = module.add_trace_uav(node, reserved_uav_slots, false)?;
    let (major, minor) = module.shader_model();
    let binding = major > 6 || (major == 6 && minor >= 6);
    let handle = module.handle_access(&resource, binding, false)?;
    module.ensure_type("%dx.types.Handle = type { i8* }");
    module.ensure_type("%struct.RWByteAddressBuffer = type { i32 }");
    module.ensure_entry_flags(node, 1 << 4)?;
    module.ensure_declaration(
        "declare void @dx.op.bufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8)",
        "nounwind",
    );
    match addressing {
        MeshAddressing::Linear { .. } => {
            module.ensure_declaration(
                "declare i32 @dx.op.groupId.i32(i32, i32)",
                "nounwind readnone",
            );
        }
        MeshAddressing::Ticket => {
            module.ensure_declaration(
                "declare i32 @dx.op.threadIdInGroup.i32(i32, i32)",
                "nounwind readnone",
            );
            module.ensure_declaration(
                "declare i32 @dx.op.atomicBinOp.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32)",
                "nounwind",
            );
            module.ensure_declaration("declare void @dx.op.barrier(i32, i32)", "nounwind");
            module.add_global(&format!(
                "@lampas.mesh.ticket = external addrspace(3) global [{} x i32], align 4",
                state
                    .num_threads
                    .iter()
                    .copied()
                    .fold(1u32, u32::saturating_mul)
                    .max(1)
            ));
        }
    }
    let thread_count = state
        .num_threads
        .iter()
        .copied()
        .fold(1u32, u32::saturating_mul)
        .max(1);
    let mut prefix = handle;
    prefix.extend(mesh_base_lines(addressing, meshlet_stride, thread_count));

    let (start_line, end_line) = locate_entry(&module, &entry.symbol)?;
    let original: Vec<String> = module.body[start_line + 1..end_line].to_vec();
    let mut vertex_lookup: BTreeMap<u32, SignatureSlot> = BTreeMap::new();
    for slot in &layout.vertex_slot {
        vertex_lookup
            .entry(slot.sig_id)
            .or_insert_with(|| slot.clone());
    }
    let mut primitive_lookup: BTreeMap<u32, SignatureSlot> = BTreeMap::new();
    for slot in &layout.primitive_slot {
        primitive_lookup
            .entry(slot.sig_id)
            .or_insert_with(|| slot.clone());
    }
    let mut output = Vec::new();
    let mut mirrored = 0u32;
    let mut store_index = 0u32;
    let mut allocas_done = false;
    for line in original {
        if !allocas_done {
            let trimmed = line.trim_start();
            let is_alloca = trimmed.starts_with('%')
                && trimmed
                    .split_once(" = ")
                    .is_some_and(|(_, rest)| rest.starts_with("alloca "));
            let is_metadata_header = trimmed.is_empty() || trimmed.starts_with(';');
            if !is_alloca && !is_metadata_header {
                output.extend(prefix.iter().cloned());
                allocas_done = true;
            }
            output.push(line.clone());
            continue;
        }
        output.push(line.clone());
        let trimmed = line.trim_start();
        let code = trimmed.split(';').next().unwrap_or(trimmed).trim_end();
        if let Some(counts) = parse_mesh_counts(code) {
            let tag = format!("c{store_index}");
            store_index += 1;
            let mut mirror = Vec::new();
            mirror.push(format!(
                "  %ms.h{tag} = add i32 %ms.base, {}",
                layout.counts_offset
            ));
            mirror.extend(store_lines(
                "%tr.h",
                &format!("%ms.h{tag}"),
                std::slice::from_ref(&counts.vertex_count),
                &format!("{tag}a"),
            ));
            mirror.push(format!("  %ms.h{tag}p = add i32 %ms.h{tag}, 4"));
            mirror.extend(store_lines(
                "%tr.h",
                &format!("%ms.h{tag}p"),
                std::slice::from_ref(&counts.primitive_count),
                &format!("{tag}b"),
            ));
            output.extend(mirror);
            mirrored += 1;
            continue;
        }
        if let Some(emit) = parse_emit_indices(code) {
            let tag = format!("e{store_index}");
            store_index += 1;
            let mut mirror = Vec::new();
            mirror.push(format!(
                "  %ms.p{tag} = mul i32 {}, {}",
                emit.primitive,
                layout.indices_per_primitive * 4
            ));
            mirror.push(format!(
                "  %ms.q{tag} = add i32 %ms.p{tag}, {}",
                layout.indices_offset
            ));
            mirror.push(format!("  %ms.r{tag} = add i32 %ms.base, %ms.q{tag}"));
            for (corner, value) in emit.corner.iter().enumerate() {
                let address = if corner == 0 {
                    format!("%ms.r{tag}")
                } else {
                    mirror.push(format!(
                        "  %ms.r{tag}x{corner} = add i32 %ms.r{tag}, {}",
                        corner * 4
                    ));
                    format!("%ms.r{tag}x{corner}")
                };
                mirror.extend(store_lines(
                    "%tr.h",
                    &address,
                    std::slice::from_ref(value),
                    &format!("{tag}k{corner}"),
                ));
            }
            output.extend(mirror);
            mirrored += 1;
            continue;
        }
        let vertex = parse_indexed_store(code, "call void @dx.op.storeVertexOutput.");
        let primitive = if vertex.is_none() {
            parse_indexed_store(code, "call void @dx.op.storePrimitiveOutput.")
        } else {
            None
        };
        let (store, per_primitive) = match (vertex, primitive) {
            (Some(store), None) => (store, false),
            (None, Some(store)) => (store, true),
            _ => continue,
        };
        let lookup = if per_primitive {
            &primitive_lookup
        } else {
            &vertex_lookup
        };
        let row_within: u32 = store.row.parse().map_err(|_| {
            Error::DxilUnsupported(
                "mesh output row index is not constant; dynamic output indexing is unsupported"
                    .to_owned(),
            )
        })?;
        let Some(slot) = lookup.get(&store.sig_id) else {
            continue;
        };
        if row_within >= u32::from(slot.row_count.max(1)) {
            return Err(Error::DxilUnsupported(format!(
                "mesh output row {row_within} escapes {} rows {}",
                slot.name, slot.row_count
            )));
        }
        if store.column >= u32::from(slot.column_count) {
            return Err(Error::DxilUnsupported(format!(
                "mesh output column {} escapes {} semantic width {}",
                store.column, slot.name, slot.column_count
            )));
        }
        let component = row_within * u32::from(slot.column_count.max(1)) + store.column;
        let byte_width = match store.ty {
            IrType::Double | IrType::Int(64) => 8u32,
            _ => 4u32,
        };
        let component_offset = slot
            .offset
            .checked_add(component * byte_width)
            .ok_or(Error::LayoutOverflow)?;
        let (element_stride, region_offset) = if per_primitive {
            (layout.primitive_stride, layout.primitive_data_offset)
        } else {
            (layout.vertex_stride, layout.vertex_data_offset)
        };
        let tag = format!("s{store_index}");
        store_index += 1;
        let mut mirror = Vec::new();
        let words = words_for(&store.value, &store.ty, &mut mirror, &tag)?;
        mirror.push(format!(
            "  %ms.i{tag} = mul i32 {}, {element_stride}",
            store.index
        ));
        mirror.push(format!(
            "  %ms.j{tag} = add i32 %ms.i{tag}, {}",
            region_offset
                .checked_add(component_offset)
                .ok_or(Error::LayoutOverflow)?
        ));
        mirror.push(format!("  %ms.a{tag} = add i32 %ms.base, %ms.j{tag}"));
        mirror.extend(store_lines("%tr.h", &format!("%ms.a{tag}"), &words, &tag));
        output.extend(mirror);
        mirrored += 1;
    }
    if !allocas_done {
        output.extend(prefix.iter().cloned());
    }
    if mirrored == 0 {
        return Err(Error::DxilUnsupported(
            "mesh shader never stores to its output signature".to_owned(),
        ));
    }
    module.body.splice(start_line + 1..end_line, output);
    let ir = module.finish();
    Ok(InstrumentedMesh {
        ir,
        layout,
        uav_slot: resource.slot,
        range_id: resource.range_id,
    })
}

pub fn instrument_task(
    ir: &str,
    addressing: MeshAddressing,
    reserved_uav_slots: u32,
) -> Result<InstrumentedTask> {
    let lines: Vec<&str> = ir.lines().collect();
    let start = lines
        .iter()
        .position(|line| line.starts_with("target datalayout"))
        .or_else(|| {
            lines
                .iter()
                .position(|line| line.starts_with("target triple"))
        })
        .ok_or(Error::DxilMalformed("missing LLVM IR target section"))?;
    let mut module = ModuleText::parse(&lines[start..])?;
    if module.is_library() {
        return Err(Error::DxilUnsupported(
            "mesh task capture requires an amplification shader entry point".to_owned(),
        ));
    }
    let node = module
        .entry_node_ids()?
        .into_iter()
        .next()
        .ok_or(Error::DxilMalformed("missing entry point metadata"))?;
    let entry = module
        .entry_point_from_node(node)?
        .ok_or(Error::DxilMalformed("missing entry point function"))?;
    let profile = module.profile_name().unwrap_or_default();
    if profile != "as" {
        return Err(Error::DxilUnsupported(format!(
            "mesh task capture does not support the {profile} shader profile"
        )));
    }
    let resource = module.add_trace_uav(node, reserved_uav_slots, false)?;
    let (major, minor) = module.shader_model();
    let binding = major > 6 || (major == 6 && minor >= 6);
    let handle = module.handle_access(&resource, binding, false)?;
    module.ensure_type("%dx.types.Handle = type { i8* }");
    module.ensure_type("%struct.RWByteAddressBuffer = type { i32 }");
    module.ensure_entry_flags(node, 1 << 4)?;
    module.ensure_declaration(
        "declare void @dx.op.bufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8)",
        "nounwind",
    );
    module.ensure_declaration(
        "declare i32 @dx.op.groupId.i32(i32, i32)",
        "nounwind readnone",
    );
    let mut prefix = handle;
    match addressing {
        MeshAddressing::Linear { dims } => {
            prefix.push("  %ts.gx = call i32 @dx.op.groupId.i32(i32 94, i32 0)".to_owned());
            prefix.push("  %ts.gy = call i32 @dx.op.groupId.i32(i32 94, i32 1)".to_owned());
            prefix.push("  %ts.gz = call i32 @dx.op.groupId.i32(i32 94, i32 2)".to_owned());
            prefix.push(format!("  %ts.gyx = mul i32 %ts.gy, {}", dims[0].max(1)));
            prefix.push("  %ts.gxy = add i32 %ts.gx, %ts.gyx".to_owned());
            prefix.push(format!(
                "  %ts.gzx = mul i32 %ts.gz, {}",
                dims[0].max(1).saturating_mul(dims[1].max(1))
            ));
            prefix.push("  %ts.sid = add i32 %ts.gxy, %ts.gzx".to_owned());
        }
        MeshAddressing::Ticket => {
            let thread_count = parse_task_threads(&module, node)?;
            module.ensure_declaration(
                "declare i32 @dx.op.threadIdInGroup.i32(i32, i32)",
                "nounwind readnone",
            );
            module.ensure_declaration(
                "declare i32 @dx.op.atomicBinOp.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32)",
                "nounwind",
            );
            module.ensure_declaration("declare void @dx.op.barrier(i32, i32)", "nounwind");
            module.add_global(&format!(
                "@lampas.task.ticket = external addrspace(3) global [{thread_count} x i32], align 4"
            ));
            prefix
                .push("  %ts.tid = call i32 @dx.op.threadIdInGroup.i32(i32 95, i32 0)".to_owned());
            prefix.push("  %ts.lane0 = icmp eq i32 %ts.tid, 0".to_owned());
            prefix.push("  %ts.inc = zext i1 %ts.lane0 to i32".to_owned());
            prefix.push(
                "  %ts.old = call i32 @dx.op.atomicBinOp.i32(i32 78, %dx.types.Handle %tr.h, i32 0, i32 0, i32 undef, i32 undef, i32 %ts.inc)"
                    .to_owned(),
            );
            prefix.push(format!(
                "  %ts.slot = getelementptr [{thread_count} x i32], [{thread_count} x i32] addrspace(3)* @lampas.task.ticket, i32 0, i32 %ts.tid"
            ));
            prefix.push("  store i32 %ts.old, i32 addrspace(3)* %ts.slot, align 4".to_owned());
            prefix.push("  call void @dx.op.barrier(i32 80, i32 9)".to_owned());
            prefix.push(format!(
                "  %ts.head = getelementptr [{thread_count} x i32], [{thread_count} x i32] addrspace(3)* @lampas.task.ticket, i32 0, i32 0"
            ));
            prefix.push("  %ts.sid = load i32, i32 addrspace(3)* %ts.head, align 4".to_owned());
        }
    }
    prefix.push(format!("  %ts.base = mul i32 %ts.sid, {TASK_SLOT_STRIDE}"));
    prefix.push(format!("  %ts.off = add i32 %ts.base, {TICKET_BYTES}"));

    let (start_line, end_line) = locate_entry(&module, &entry.symbol)?;
    let original: Vec<String> = module.body[start_line + 1..end_line].to_vec();
    let mut output = Vec::new();
    let mut mirrored = 0u32;
    let mut allocas_done = false;
    for line in original {
        if !allocas_done {
            let trimmed = line.trim_start();
            let is_alloca = trimmed.starts_with('%')
                && trimmed
                    .split_once(" = ")
                    .is_some_and(|(_, rest)| rest.starts_with("alloca "));
            let is_metadata_header = trimmed.is_empty() || trimmed.starts_with(';');
            if !is_alloca && !is_metadata_header {
                output.extend(prefix.iter().cloned());
                allocas_done = true;
            }
            output.push(line.clone());
            continue;
        }
        output.push(line.clone());
        let trimmed = line.trim_start();
        let code = trimmed.split(';').next().unwrap_or(trimmed).trim_end();
        let dispatch = code
            .strip_prefix("call void @dx.op.dispatchMesh.")
            .and_then(|rest| rest.split_once('(').map(|(_, args)| args));
        let Some(rest) = dispatch else {
            continue;
        };
        let inner = rest.strip_suffix(')').unwrap_or(rest);
        let operands = split_top_level(inner);
        if operands.len() < 4 {
            continue;
        }
        let mut counts = Vec::new();
        for operand in &operands[1..4] {
            let Some(value) = operand.split_whitespace().nth(1) else {
                counts.clear();
                break;
            };
            counts.push(value.to_owned());
        }
        if counts.len() != 3 {
            return Err(Error::DxilUnsupported(
                "amplification dispatchMesh operand is malformed".to_owned(),
            ));
        }
        if mirrored > 0 {
            return Err(Error::DxilUnsupported(
                "amplification shader dispatches mesh workgroups more than once".to_owned(),
            ));
        }
        let mut mirror = Vec::new();
        for (index, value) in counts.iter().enumerate() {
            let offset = index as u32 * 4;
            if index == 0 {
                mirror.push(format!(
                    "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %ts.off, i32 undef, i32 {value}, i32 undef, i32 undef, i32 undef, i8 1)"
                ));
            } else {
                mirror.push(format!("  %ts.o{index} = add i32 %ts.off, {offset}"));
                mirror.push(format!(
                    "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %ts.o{index}, i32 undef, i32 {value}, i32 undef, i32 undef, i32 undef, i8 1)"
                ));
            }
        }
        output.extend(mirror);
        mirrored += 1;
    }
    if !allocas_done {
        output.extend(prefix.iter().cloned());
    }
    if mirrored == 0 {
        return Err(Error::DxilUnsupported(
            "amplification shader never dispatches mesh workgroups".to_owned(),
        ));
    }
    module.body.splice(start_line + 1..end_line, output);
    let ir = module.finish();
    Ok(InstrumentedTask {
        ir,
        slot_stride: TASK_SLOT_STRIDE,
        uav_slot: resource.slot,
        range_id: resource.range_id,
    })
}
