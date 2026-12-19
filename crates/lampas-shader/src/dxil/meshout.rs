use std::collections::BTreeMap;

use crate::dxil::text::{
    EntryPoint, IrType, ModuleText, TraceResource, parse_tagged_u32, reference_id, split_top_level,
    tuple_operands,
};
use crate::error::{Error, Result};
use crate::interface::{ScalarKind, ScalarType};
use crate::meshout::LeafKind;
pub use crate::output_mirror::{
    DOMAIN_CURSOR_OFFSET, DOMAIN_HEADER_BYTES, DOMAIN_INNER_SLOTS, DOMAIN_META_COORD_OFFSET,
    DOMAIN_META_INNER_OFFSET, DOMAIN_META_OUTER_OFFSET, DOMAIN_META_PATCH_OFFSET,
    DOMAIN_META_STRIDE, DOMAIN_OUTER_SLOTS, DOMAIN_OVERFLOW_OFFSET, DomainStageInfo,
    GEOMETRY_CURSOR_OFFSET, GEOMETRY_HEADER_BYTES, GEOMETRY_META_CUT_AFTER, GEOMETRY_META_EMITTED,
    GEOMETRY_OVERFLOW_OFFSET, GeometryAddressing, GeometryStageInfo, HullStageInfo, OutputMapping,
    OutputMirror, PatchFactor, SignatureSlot,
};
use crate::trace::TraceStage;

const COMPONENT_TYPE_I16: u32 = 2;
const COMPONENT_TYPE_U16: u32 = 3;
const COMPONENT_TYPE_INT: u32 = 4;
const COMPONENT_TYPE_UINT: u32 = 5;
const COMPONENT_TYPE_FLOAT16: u32 = 8;
const COMPONENT_TYPE_FLOAT: u32 = 9;
const COMPONENT_TYPE_DOUBLE: u32 = 10;
const COMPONENT_TYPE_SNORM: u32 = 13;
const COMPONENT_TYPE_UNORM: u32 = 14;

#[derive(Clone, PartialEq, Debug)]
pub struct InstrumentedOutput {
    pub ir: String,
    pub output: OutputMirror,
}

fn align_up(value: u32, alignment: u32) -> Result<u32> {
    value
        .div_ceil(alignment.max(1))
        .checked_mul(alignment.max(1))
        .ok_or(Error::LayoutOverflow)
}

fn scalar_of(component_type: u32) -> Result<ScalarType> {
    let (kind, width) = match component_type {
        COMPONENT_TYPE_FLOAT => (ScalarKind::Float, 32),
        COMPONENT_TYPE_SNORM | COMPONENT_TYPE_UNORM => (ScalarKind::Float, 32),
        COMPONENT_TYPE_UINT => (ScalarKind::UnsignedInt, 32),
        COMPONENT_TYPE_INT => (ScalarKind::SignedInt, 32),
        COMPONENT_TYPE_FLOAT16 => (ScalarKind::Float, 16),
        COMPONENT_TYPE_DOUBLE => (ScalarKind::Float, 64),
        COMPONENT_TYPE_U16 => (ScalarKind::UnsignedInt, 16),
        COMPONENT_TYPE_I16 => (ScalarKind::SignedInt, 16),
        other => {
            return Err(Error::DxilUnsupported(format!(
                "output signature component type {other}"
            )));
        }
    };
    Ok(ScalarType { kind, width })
}

fn semantic_index_list(
    fields: &[String],
    module: &ModuleText,
    row_count: u32,
    element_id: u32,
) -> Result<Vec<u32>> {
    let mut indices = Vec::new();
    if let Some(token) = fields.get(4)
        && let Some(node) = reference_id(token)
    {
        for operand in tuple_operands(module.node(node)?)? {
            if let Some(value) = crate::dxil::text::parse_tagged_u32(&operand) {
                indices.push(value);
            }
        }
    }
    if indices.len() == row_count.max(1) as usize {
        return Ok(indices);
    }
    let base = if indices.len() == 1 && row_count > 1 {
        indices[0]
    } else {
        element_id
    };
    Ok((0..row_count.max(1)).map(|row| base + row).collect())
}

fn signature_u8(fields: &[String], index: usize) -> Result<u32> {
    let token = fields.get(index).ok_or(Error::DxilMalformed(
        "output signature element field missing",
    ))?;
    let value = token
        .split_whitespace()
        .nth(1)
        .and_then(|part| part.parse::<u32>().ok())
        .ok_or(Error::DxilMalformed("output signature element field value"))?;
    Ok(value)
}

pub(crate) fn signature_element_slots(
    module: &ModuleText,
    element_id: u32,
) -> Result<Vec<SignatureSlot>> {
    let fields = tuple_operands(module.node(element_id)?)?;
    if fields.len() < 10 {
        return Err(Error::DxilMalformed(
            "output signature element is incomplete",
        ));
    }
    let sig_id = signature_u8(&fields, 0)?;
    let name = crate::dxil::text::metadata_string(&fields[1])
        .ok_or(Error::DxilMalformed("output signature element name"))?
        .to_owned();
    let component_type = signature_u8(&fields, 2)?;
    let system_value = signature_u8(&fields, 3)?;
    let row_count = signature_u8(&fields, 6)?;
    let column_mask = signature_u8(&fields, 7)?;
    let row = signature_u8(&fields, 8)?;
    let indices = semantic_index_list(&fields, module, row_count, sig_id)?;
    let scalar = scalar_of(component_type)?;
    if row_count == 0 {
        return Err(Error::DxilUnsupported(format!(
            "output semantic {name} has no register rows"
        )));
    }
    if column_mask == 0 {
        return Err(Error::DxilUnsupported(format!(
            "output semantic {name} has no written columns"
        )));
    }
    let count = column_mask as u8;
    let start_column = signature_u8(&fields, 9)? as u8;
    let mut slots = Vec::new();
    for semantic_index in indices {
        slots.push(SignatureSlot {
            name: name.clone(),
            semantic_index,
            sig_id,
            row,
            row_count: row_count.max(1) as u8,
            start_column,
            column_count: count.max(1),
            scalar,
            system_value,
            offset: 0,
            leaf: LeafKind::Vector {
                scalar,
                count: u32::from(count.max(1)),
            },
        });
    }
    Ok(slots)
}

pub fn output_signature(module: &ModuleText, entry_node: u32) -> Result<Vec<SignatureSlot>> {
    let fields = module.entry_fields(entry_node)?;
    let signature = fields.get(2).and_then(|token| reference_id(token));
    let Some(signature_id) = signature else {
        return Ok(Vec::new());
    };
    let signature_fields = tuple_operands(module.node(signature_id)?)?;
    let output_list = signature_fields
        .get(1)
        .and_then(|token| reference_id(token));
    let Some(list_id) = output_list else {
        return Ok(Vec::new());
    };
    let mut slots = Vec::new();
    for token in tuple_operands(module.node(list_id)?)? {
        let Some(element_id) = reference_id(&token) else {
            continue;
        };
        slots.extend(signature_element_slots(module, element_id)?);
    }
    Ok(slots)
}

fn layout(slots: &mut [SignatureSlot]) -> Result<u32> {
    let mut cursor = 0u32;
    for slot in slots.iter_mut() {
        let width = slot.scalar.size().max(4);
        let component_count =
            u32::from(slot.column_count.max(1)) * u32::from(slot.row_count.max(1));
        let packed = width
            .checked_mul(component_count)
            .ok_or(Error::LayoutOverflow)?;
        let align = width.max(1);
        slot.offset = align_up(cursor, align)?;
        cursor = slot
            .offset
            .checked_add(packed)
            .ok_or(Error::LayoutOverflow)?;
        slot.leaf = LeafKind::Vector {
            scalar: slot.scalar,
            count: component_count,
        };
    }
    align_up(cursor, 16)
}

struct StoreOutput {
    sig_id: u32,
    row: String,
    column: u32,
    ty: IrType,
    value: String,
}

fn parse_store_output(code: &str) -> Option<StoreOutput> {
    let trimmed = code.trim_start();
    let rest = trimmed.strip_prefix("call void @dx.op.storeOutput.")?;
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
    if operands.len() < 5 {
        return None;
    }
    let sig_id = operands[1].split_whitespace().nth(1)?.parse().ok()?;
    let row = operands[2].split_whitespace().nth(1)?.to_owned();
    let column_index: u32 = operands[3].split_whitespace().nth(1)?.parse().ok()?;
    let value_token = operands[4].trim().to_owned();
    let parts: Vec<&str> = value_token.splitn(2, ' ').collect();
    let value = if parts.len() == 2 {
        parts[1].to_owned()
    } else {
        value_token
    };
    Some(StoreOutput {
        sig_id,
        row,
        column: column_index,
        ty: element_ty,
        value,
    })
}

fn words_for(value: &str, ty: &IrType, lines: &mut Vec<String>, tag: &str) -> Result<Vec<String>> {
    let mut words = Vec::new();
    match ty {
        IrType::Float => {
            lines.push(format!("  %mo.b{tag} = bitcast float {value} to i32"));
            words.push(format!("%mo.b{tag}"));
        }
        IrType::Int(32) => {
            words.push(value.to_owned());
        }
        IrType::Int(16) => {
            lines.push(format!("  %mo.z{tag} = zext i16 {value} to i32"));
            words.push(format!("%mo.z{tag}"));
        }
        IrType::Half => {
            lines.push(format!("  %mo.h{tag} = bitcast half {value} to i16"));
            lines.push(format!("  %mo.z{tag} = zext i16 %mo.h{tag} to i32"));
            words.push(format!("%mo.z{tag}"));
        }
        IrType::Double => {
            lines.push(format!("  %mo.d{tag} = bitcast double {value} to i64"));
            lines.push(format!("  %mo.lo{tag} = trunc i64 %mo.d{tag} to i32"));
            lines.push(format!("  %mo.sh{tag} = lshr i64 %mo.d{tag}, 32"));
            lines.push(format!("  %mo.hi{tag} = trunc i64 %mo.sh{tag} to i32"));
            words.push(format!("%mo.lo{tag}"));
            words.push(format!("%mo.hi{tag}"));
        }
        IrType::Int(64) => {
            lines.push(format!("  %mo.lo{tag} = trunc i64 {value} to i32"));
            lines.push(format!("  %mo.sh{tag} = lshr i64 {value}, 32"));
            lines.push(format!("  %mo.hi{tag} = trunc i64 %mo.sh{tag} to i32"));
            words.push(format!("%mo.lo{tag}"));
            words.push(format!("%mo.hi{tag}"));
        }
        other => {
            return Err(Error::DxilUnsupported(format!(
                "storeOutput value type {}",
                other.render()
            )));
        }
    }
    Ok(words)
}

fn component_width(ty: &IrType) -> u32 {
    match ty {
        IrType::Double | IrType::Int(64) => 2,
        _ => 1,
    }
}

pub fn instrument_output(
    ir: &str,
    mapping: OutputMapping,
    reserved_uav_slots: u32,
) -> Result<InstrumentedOutput> {
    instrument_output_export(ir, None, mapping, reserved_uav_slots)
}

pub fn instrument_library_output(
    ir: &str,
    export: &str,
    mapping: OutputMapping,
    reserved_uav_slots: u32,
) -> Result<InstrumentedOutput> {
    instrument_output_export(ir, Some(export), mapping, reserved_uav_slots)
}

fn instrument_output_export(
    ir: &str,
    export: Option<&str>,
    mapping: OutputMapping,
    reserved_uav_slots: u32,
) -> Result<InstrumentedOutput> {
    let mut module = open_module(ir)?;
    let library = module.is_library();
    let (node, entry) = if library {
        let export = export.ok_or(Error::DxilUnsupported(
            "DXIL library output capture requires an export name".to_owned(),
        ))?;
        let entry = module.library_entry(export, TraceStage::Vertex)?;
        (entry.node, entry)
    } else {
        let (node, entry) = single_entry(&module)?;
        let profile = module.profile_name().unwrap_or_default();
        if !matches!(profile.as_str(), "vs" | "ds") {
            return Err(Error::DxilUnsupported(format!(
                "mesh output capture does not support the {profile} shader profile"
            )));
        }
        (node, entry)
    };
    let stage = module.entry_stage(&entry)?.ok_or_else(|| {
        Error::DxilUnsupported("mesh output capture requires a vertex or domain shader".to_owned())
    })?;
    if !matches!(
        stage,
        TraceStage::Vertex | TraceStage::TessellationEvaluation
    ) {
        return Err(Error::DxilUnsupported(format!(
            "mesh output capture does not support the {} shader stage",
            stage.name()
        )));
    }
    let mut slots = output_signature(&module, node)?;
    if slots.is_empty() {
        return Err(Error::DxilUnsupported(
            "vertex shader has no output signature to capture".to_owned(),
        ));
    }
    let stride = layout(&mut slots)?;
    let resource = module.add_trace_uav(node, reserved_uav_slots, library)?;
    let (major, minor) = module.shader_model();
    let binding = major > 6 || (major == 6 && minor >= 6);
    let handle = module.handle_access(&resource, binding, library)?;
    module.ensure_type("%dx.types.Handle = type { i8* }");
    module.ensure_type("%struct.RWByteAddressBuffer = type { i32 }");
    module.ensure_stage_flags(node, stage)?;
    module.ensure_declaration(
        "declare i32 @dx.op.loadInput.i32(i32, i32, i32, i8, i32)",
        "nounwind readnone",
    );
    let vertex_sig = module.ensure_signature_element(
        node,
        "SV_VertexID",
        &[
            "i32 {id}",
            "!\"SV_VertexID\"",
            "i8 5",
            "i8 1",
            "!{shared}",
            "i8 0",
            "i32 1",
            "i8 1",
            "i8 {row}",
            "i8 0",
            "!{usage}",
        ],
        1,
    )?;
    let instance_sig = module.ensure_signature_element(
        node,
        "SV_InstanceID",
        &[
            "i32 {id}",
            "!\"SV_InstanceID\"",
            "i8 5",
            "i8 2",
            "!{shared}",
            "i8 0",
            "i32 1",
            "i8 1",
            "i8 {row}",
            "i8 0",
            "!{usage}",
        ],
        1,
    )?;
    module.ensure_declaration(
        "declare void @dx.op.bufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8)",
        "nounwind",
    );

    let mut prefix = handle;
    prefix.push(format!(
        "  %mo.vid = call i32 @dx.op.loadInput.i32(i32 4, i32 {vertex_sig}, i32 0, i8 0, i32 undef)"
    ));
    prefix.push(format!(
        "  %mo.iid = call i32 @dx.op.loadInput.i32(i32 4, i32 {instance_sig}, i32 0, i8 0, i32 undef)"
    ));
    prefix.push(format!(
        "  %mo.vrel = sub i32 %mo.vid, {}",
        mapping.vertex_base
    ));
    prefix.push(format!(
        "  %mo.irel = sub i32 %mo.iid, {}",
        mapping.instance_base
    ));
    prefix.push(format!(
        "  %mo.span = mul i32 %mo.irel, {}",
        mapping.span.max(1)
    ));
    prefix.push("  %mo.slot = add i32 %mo.span, %mo.vrel".to_owned());
    prefix.push(format!("  %mo.base = mul i32 %mo.slot, {stride}"));

    let start_line = module
        .body
        .iter()
        .position(|line| {
            line.starts_with("define ")
                && crate::dxil::text::function_definition_symbol(line)
                    .is_some_and(|name| name == entry.symbol)
        })
        .ok_or_else(|| {
            Error::DxilUnsupported(format!(
                "entry function @{} has no definition",
                entry.symbol
            ))
        })?;
    let end_line = module.body[start_line + 1..]
        .iter()
        .position(|line| line.trim() == "}")
        .map(|offset| start_line + 1 + offset)
        .ok_or(Error::DxilMalformed("unterminated function definition"))?;
    let original: Vec<String> = module.body[start_line + 1..end_line].to_vec();
    let sig_lookup = signature_lookup(&slots);
    let mut output = Vec::new();
    let mut store_index = 0u32;
    let mut allocas_done = false;
    for line in original {
        output.push(line.clone());
        let trimmed = line.trim_start();
        if !allocas_done {
            let is_alloca = is_alloca_line(trimmed);
            let is_metadata_header = trimmed.is_empty() || trimmed.starts_with(';');
            if !is_alloca && !is_metadata_header {
                output.extend(prefix.iter().cloned());
                allocas_done = true;
            }
            continue;
        }
        mirror_store_line(
            trimmed,
            &sig_lookup,
            &mut store_index,
            &mut output,
            |_, _| "%mo.base".to_owned(),
        )?;
    }
    if !allocas_done {
        output.extend(prefix.iter().cloned());
    }
    if store_index == 0 {
        return Err(Error::DxilUnsupported(
            "vertex shader never stores to its output signature".to_owned(),
        ));
    }
    module.body.splice(start_line + 1..end_line, output);
    let ir = module.finish();
    Ok(InstrumentedOutput {
        ir,
        output: OutputMirror {
            stride,
            slot: slots,
            uav_slot: resource.slot,
            range_id: resource.range_id,
        },
    })
}

const PATCH_SYSTEM_TESS_FACTOR: u32 = 25;
const PATCH_SYSTEM_INSIDE_TESS_FACTOR: u32 = 26;

#[derive(Clone, Debug)]
pub struct InstrumentedGeometry {
    pub ir: String,
    pub output: OutputMirror,
    pub max_vertices: u32,
    pub ticketed: bool,
    pub capacity: u32,
    pub slot_count: u32,
    pub data_offset: u32,
    pub metadata_offset: u32,
    pub metadata_bytes: u32,
}

#[derive(Clone, Debug)]
pub struct InstrumentedDomain {
    pub ir: String,
    pub output: OutputMirror,
    pub capacity: u32,
    pub data_offset: u32,
    pub meta_offset: u32,
    pub meta_stride: u32,
    pub buffer_bytes: u64,
}

fn push_meta_word(prefix: &mut Vec<String>, m: &mut u32, offset: u32, value: &str) {
    let n = *m;
    *m += 1;
    prefix.push(format!("  %mo.mx{n} = add i32 %mo.moff, {offset}"));
    prefix.push(format!(
        "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %mo.mx{n}, i32 undef, i32 {value}, i32 undef, i32 undef, i32 undef, i8 1)"
    ));
}

fn open_module(ir: &str) -> Result<ModuleText> {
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
    ModuleText::parse(&lines[start..])
}

fn single_entry(module: &ModuleText) -> Result<(u32, EntryPoint)> {
    if module.is_library() {
        return Err(Error::DxilUnsupported(
            "mesh output capture requires a non-library shader entry point".to_owned(),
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
    Ok((node, entry))
}

fn entry_for(
    module: &ModuleText,
    export: Option<&str>,
    stage: TraceStage,
) -> Result<(u32, EntryPoint)> {
    if module.is_library() {
        let export = export.ok_or(Error::DxilUnsupported(format!(
            "DXIL library {} capture requires an export name",
            stage.name()
        )))?;
        let entry = module.library_entry(export, stage)?;
        let node = entry.node;
        return Ok((node, entry));
    }
    let (node, entry) = single_entry(module)?;
    let actual = module.entry_stage(&entry)?;
    if actual != Some(stage) {
        return Err(Error::DxilUnsupported(format!(
            "shader is a {} shader, not {}",
            actual.map_or("unknown", |value| value.name()),
            stage.name()
        )));
    }
    if let Some(export) = export
        && entry.export_name != export
    {
        return Err(Error::DxilUnsupported(format!(
            "shader entry point is {} rather than {export}",
            entry.export_name
        )));
    }
    Ok((node, entry))
}

fn property_node(module: &ModuleText, entry_node: u32, tag: u32) -> Result<Option<u32>> {
    let fields = module.entry_fields(entry_node)?;
    let Some(properties) = fields.get(4).and_then(|token| reference_id(token)) else {
        return Ok(None);
    };
    let operands = tuple_operands(module.node(properties)?)?;
    let mut index = 0;
    while index + 1 < operands.len() {
        if let Some(value) = parse_tagged_u32(&operands[index])
            && value == tag
        {
            return Ok(reference_id(&operands[index + 1]));
        }
        index += 2;
    }
    Ok(None)
}

fn metadata_ints(node: u32, module: &ModuleText) -> Result<Vec<u32>> {
    tuple_operands(module.node(node)?)?
        .iter()
        .map(|token| {
            parse_tagged_u32(token)
                .ok_or(Error::DxilMalformed("property operand is not an integer"))
        })
        .collect()
}

fn signature_side(
    module: &ModuleText,
    entry_node: u32,
    side: usize,
) -> Result<Vec<crate::dxil::text::SignatureElement>> {
    Ok(module.signature_side_elements(entry_node, side)?.1)
}

fn element_system_value(fields: &[String]) -> Option<u32> {
    fields.get(3).and_then(|token| parse_tagged_u32(token))
}

fn element_indices(module: &ModuleText, fields: &[String]) -> Result<Vec<u32>> {
    let Some(node) = fields.get(4).and_then(|token| reference_id(token)) else {
        return Ok(Vec::new());
    };
    let mut values = Vec::new();
    for token in tuple_operands(module.node(node)?)? {
        if let Some(value) = parse_tagged_u32(&token) {
            values.push(value);
        }
    }
    Ok(values)
}

fn patch_factors(
    module: &ModuleText,
    entry_node: u32,
) -> Result<(Vec<PatchFactor>, Vec<PatchFactor>)> {
    let elements = signature_side(module, entry_node, 2)?;
    let mut outer = Vec::new();
    let mut inner = Vec::new();
    for element in elements {
        let Some(system) = element_system_value(&element.fields) else {
            continue;
        };
        let indices = element_indices(module, &element.fields)?;
        let rows = element
            .fields
            .get(6)
            .and_then(|token| parse_tagged_u32(token))
            .unwrap_or(0);
        let ordered: Vec<u32> = if indices.is_empty() {
            (0..rows.max(1)).collect()
        } else {
            indices
        };
        for index in ordered {
            let factor = PatchFactor {
                sig_id: element.sig_id,
                row: index,
                index,
            };
            match system {
                PATCH_SYSTEM_TESS_FACTOR => outer.push(factor),
                PATCH_SYSTEM_INSIDE_TESS_FACTOR => inner.push(factor),
                _ => {}
            }
        }
    }
    Ok((outer, inner))
}

pub fn geometry_stage_info(ir: &str) -> Result<GeometryStageInfo> {
    geometry_stage_info_for(ir, None)
}

pub fn library_geometry_stage_info(ir: &str, export: &str) -> Result<GeometryStageInfo> {
    geometry_stage_info_for(ir, Some(export))
}

fn geometry_stage_info_for(ir: &str, export: Option<&str>) -> Result<GeometryStageInfo> {
    let module = open_module(ir)?;
    let (node, _) = entry_for(&module, export, TraceStage::Geometry)?;
    let node = property_node(&module, node, 1)?.ok_or(Error::DxilMalformed(
        "geometry shader has no geometry properties",
    ))?;
    let values = metadata_ints(node, &module)?;
    if values.len() < 4 {
        return Err(Error::DxilMalformed(
            "geometry shader properties are incomplete",
        ));
    }
    Ok(GeometryStageInfo {
        input_primitive: values[0],
        max_vertex_count: values[1],
        output_stream_mask: values[2],
        output_topology: values[3],
    })
}

pub fn hull_stage_info(ir: &str) -> Result<HullStageInfo> {
    hull_stage_info_for(ir, None)
}

pub fn library_hull_stage_info(ir: &str, export: &str) -> Result<HullStageInfo> {
    hull_stage_info_for(ir, Some(export))
}

fn hull_stage_info_for(ir: &str, export: Option<&str>) -> Result<HullStageInfo> {
    let module = open_module(ir)?;
    let (node, _) = entry_for(&module, export, TraceStage::TessellationControl)?;
    let node = property_node(&module, node, 3)?
        .ok_or(Error::DxilMalformed("hull shader has no hull properties"))?;
    let operands = tuple_operands(module.node(node)?)?;
    if operands.len() < 7 {
        return Err(Error::DxilMalformed(
            "hull shader properties are incomplete",
        ));
    }
    let int = |index: usize| -> Result<u32> {
        parse_tagged_u32(&operands[index]).ok_or(Error::DxilMalformed(
            "hull property value is not an integer",
        ))
    };
    let max_tess_factor = operands[6]
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse::<f32>().ok())
        .ok_or(Error::DxilMalformed(
            "hull shader max tessellation factor is malformed",
        ))?;
    Ok(HullStageInfo {
        input_control_points: int(1)?,
        output_control_points: int(2)?,
        domain: int(3)?,
        partitioning: int(4)?,
        output_primitive: int(5)?,
        max_tess_factor,
    })
}

pub fn domain_stage_info(ir: &str) -> Result<DomainStageInfo> {
    domain_stage_info_for(ir, None)
}

pub fn library_domain_stage_info(ir: &str, export: &str) -> Result<DomainStageInfo> {
    domain_stage_info_for(ir, Some(export))
}

fn domain_stage_info_for(ir: &str, export: Option<&str>) -> Result<DomainStageInfo> {
    let module = open_module(ir)?;
    let (node, _) = entry_for(&module, export, TraceStage::TessellationEvaluation)?;
    let property = property_node(&module, node, 2)?.ok_or(Error::DxilMalformed(
        "domain shader has no domain properties",
    ))?;
    let values = metadata_ints(property, &module)?;
    if values.len() < 2 {
        return Err(Error::DxilMalformed(
            "domain shader properties are incomplete",
        ));
    }
    let (outer, inner) = patch_factors(&module, node)?;
    Ok(DomainStageInfo {
        domain: values[0],
        input_control_points: values[1],
        outer,
        inner,
    })
}

fn signature_lookup(slots: &[SignatureSlot]) -> BTreeMap<u32, &SignatureSlot> {
    let mut lookup = BTreeMap::new();
    for slot in slots {
        lookup.insert(slot.sig_id, slot);
    }
    lookup
}

fn is_alloca_line(trimmed: &str) -> bool {
    trimmed.starts_with('%')
        && trimmed
            .split_once(" = ")
            .is_some_and(|(_, rest)| rest.starts_with("alloca "))
}

fn entry_region(module: &ModuleText, symbol: &str) -> Result<(usize, usize)> {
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

fn mirror_store_line<F>(
    trimmed: &str,
    lookup: &BTreeMap<u32, &SignatureSlot>,
    store_index: &mut u32,
    output: &mut Vec<String>,
    mut base: F,
) -> Result<bool>
where
    F: FnMut(&mut Vec<String>, u32) -> String,
{
    let code = trimmed.split(';').next().unwrap_or(trimmed).trim_end();
    if !code.starts_with("call void @dx.op.storeOutput.") {
        return Ok(false);
    }
    let Some(store) = parse_store_output(code) else {
        return Ok(false);
    };
    let row_within: u32 = store.row.parse().map_err(|_| {
        Error::DxilUnsupported(
            "storeOutput row index is not constant; dynamic output indexing is unsupported"
                .to_owned(),
        )
    })?;
    let Some(slot) = lookup.get(&store.sig_id).copied() else {
        return Ok(false);
    };
    if row_within >= u32::from(slot.row_count.max(1)) {
        return Err(Error::DxilUnsupported(format!(
            "storeOutput row {row_within} escapes {} rows {}",
            slot.name, slot.row_count
        )));
    }
    if store.column >= u32::from(slot.column_count) {
        return Err(Error::DxilUnsupported(format!(
            "storeOutput column {} escapes {} semantic width {}",
            store.column, slot.name, slot.column_count
        )));
    }
    let ir_width = component_width(&store.ty);
    let component = row_within * u32::from(slot.column_count.max(1)) + store.column;
    let byte_width = match store.ty {
        IrType::Double | IrType::Int(64) => 8u32,
        _ => 4u32,
    };
    let address_offset = slot
        .offset
        .checked_add(component * byte_width)
        .ok_or(Error::LayoutOverflow)?;
    let mut mirror = Vec::new();
    let tag = format!("{store_index}");
    *store_index += 1;
    let words = words_for(&store.value, &store.ty, &mut mirror, &tag)?;
    debug_assert_eq!(words.len() as u32, ir_width);
    let base = base(&mut mirror, *store_index - 1);
    mirror.push(format!("  %mo.a{tag} = add i32 {base}, {address_offset}"));
    for (word_index, word) in words.iter().enumerate() {
        let word_offset = word_index as u32 * 4;
        if word_index == 0 {
            mirror.push(format!(
                "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %mo.a{tag}, i32 undef, i32 {word}, i32 undef, i32 undef, i32 undef, i8 1)"
            ));
        } else {
            mirror.push(format!(
                "  %mo.a{tag}w{word_index} = add i32 %mo.a{tag}, {word_offset}"
            ));
            mirror.push(format!(
                "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %mo.a{tag}w{word_index}, i32 undef, i32 {word}, i32 undef, i32 undef, i32 undef, i8 1)"
            ));
        }
    }
    output.extend(mirror);
    Ok(true)
}

fn begin_output_mirror(
    module: &mut ModuleText,
    node: u32,
    stage: TraceStage,
    reserved_uav_slots: u32,
    capability: &str,
) -> Result<(TraceResource, Vec<String>, Vec<SignatureSlot>, u32)> {
    let mut slots = output_signature(module, node)?;
    if slots.is_empty() {
        return Err(Error::DxilUnsupported(format!(
            "{capability} has no output signature to capture"
        )));
    }
    let stride = layout(&mut slots)?;
    let library = module.is_library();
    let resource = module.add_trace_uav(node, reserved_uav_slots, library)?;
    let (major, minor) = module.shader_model();
    let binding = major > 6 || (major == 6 && minor >= 6);
    let handle = module.handle_access(&resource, binding, library)?;
    module.ensure_type("%dx.types.Handle = type { i8* }");
    module.ensure_type("%struct.RWByteAddressBuffer = type { i32 }");
    module.ensure_stage_flags(node, stage)?;
    module.ensure_declaration(
        "declare void @dx.op.bufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8)",
        "nounwind",
    );
    Ok((resource, handle, slots, stride))
}

pub fn specialize_instance_id_ir(ir: &str, instance: u32) -> Result<Option<String>> {
    specialize_instance_id_for(ir, None, instance)
}

pub fn specialize_instance_id_library(
    ir: &str,
    export: &str,
    instance: u32,
) -> Result<Option<String>> {
    specialize_instance_id_for(ir, Some(export), instance)
}

fn specialize_instance_id_for(
    ir: &str,
    export: Option<&str>,
    instance: u32,
) -> Result<Option<String>> {
    let mut module = open_module(ir)?;
    let node = if module.is_library() {
        let export = export.ok_or(Error::DxilUnsupported(
            "DXIL library instance specialization requires an export name".to_owned(),
        ))?;
        module.library_entry(export, TraceStage::Vertex)?.node
    } else {
        let (node, entry) = single_entry(&module)?;
        if module.entry_stage(&entry)? != Some(TraceStage::Vertex) {
            return Ok(None);
        }
        node
    };
    let (_, elements) = module.signature_elements(node)?;
    let Some(element) = elements
        .iter()
        .find(|element| element.name.eq_ignore_ascii_case("SV_InstanceID"))
    else {
        return Ok(None);
    };
    let needle = format!(
        "@dx.op.loadInput.i32(i32 4, i32 {}, i32 0, i8 0,",
        element.sig_id
    );
    let mut changed = false;
    for line in &mut module.body {
        if !line.contains(&needle) {
            continue;
        }
        let trimmed = line.trim_start();
        let Some((lhs, _)) = trimmed.split_once(" = call ") else {
            continue;
        };
        let replacement = format!("  {lhs} = add i32 0, {instance}");
        *line = replacement;
        changed = true;
    }
    if !changed {
        return Ok(None);
    }
    Ok(Some(module.finish()))
}

pub fn instrument_control_output(
    ir: &str,
    output_control_points: u32,
    reserved_uav_slots: u32,
) -> Result<InstrumentedOutput> {
    instrument_control_output_for(ir, None, output_control_points, reserved_uav_slots)
}

pub fn instrument_library_control_output(
    ir: &str,
    export: &str,
    output_control_points: u32,
    reserved_uav_slots: u32,
) -> Result<InstrumentedOutput> {
    instrument_control_output_for(ir, Some(export), output_control_points, reserved_uav_slots)
}

fn instrument_control_output_for(
    ir: &str,
    export: Option<&str>,
    output_control_points: u32,
    reserved_uav_slots: u32,
) -> Result<InstrumentedOutput> {
    if output_control_points == 0 {
        return Err(Error::DxilUnsupported(
            "control cage instrumentation requires at least one output control point".to_owned(),
        ));
    }
    let mut module = open_module(ir)?;
    let (node, entry) = entry_for(&module, export, TraceStage::TessellationControl)?;
    let (resource, handle, slots, stride) = begin_output_mirror(
        &mut module,
        node,
        TraceStage::TessellationControl,
        reserved_uav_slots,
        "hull shader",
    )?;
    module.ensure_declaration(
        "declare i32 @dx.op.primitiveID.i32(i32)",
        "nounwind readnone",
    );
    module.ensure_declaration(
        "declare i32 @dx.op.outputControlPointID.i32(i32)",
        "nounwind readnone",
    );
    let mut prefix = handle;
    prefix.push("  %mo.pid = call i32 @dx.op.primitiveID.i32(i32 108)".to_owned());
    prefix.push("  %mo.cpid = call i32 @dx.op.outputControlPointID.i32(i32 107)".to_owned());
    prefix.push(format!(
        "  %mo.pbase = mul i32 %mo.pid, {output_control_points}"
    ));
    prefix.push("  %mo.slot = add i32 %mo.pbase, %mo.cpid".to_owned());
    prefix.push(format!("  %mo.base = mul i32 %mo.slot, {stride}"));
    let (start_line, end_line) = entry_region(&module, &entry.symbol)?;
    let original: Vec<String> = module.body[start_line + 1..end_line].to_vec();
    let lookup = signature_lookup(&slots);
    let mut output = Vec::new();
    let mut store_index = 0u32;
    let mut allocas_done = false;
    for line in original {
        let trimmed = line.trim_start();
        if !allocas_done {
            if is_alloca_line(trimmed) || trimmed.is_empty() || trimmed.starts_with(';') {
                output.push(line);
                continue;
            }
            output.extend(prefix.iter().cloned());
            allocas_done = true;
        }
        output.push(line.clone());
        mirror_store_line(trimmed, &lookup, &mut store_index, &mut output, |_, _| {
            "%mo.base".to_owned()
        })?;
    }
    if !allocas_done {
        output.extend(prefix.iter().cloned());
    }
    if store_index == 0 {
        return Err(Error::DxilUnsupported(
            "hull shader never stores control point outputs".to_owned(),
        ));
    }
    module.body.splice(start_line + 1..end_line, output);
    Ok(InstrumentedOutput {
        ir: module.finish(),
        output: OutputMirror {
            stride,
            slot: slots,
            uav_slot: resource.slot,
            range_id: resource.range_id,
        },
    })
}

pub fn instrument_geometry_output(
    ir: &str,
    addressing: GeometryAddressing,
    reserved_uav_slots: u32,
) -> Result<InstrumentedGeometry> {
    instrument_geometry_output_for(ir, None, addressing, reserved_uav_slots)
}

pub fn instrument_library_geometry_output(
    ir: &str,
    export: &str,
    addressing: GeometryAddressing,
    reserved_uav_slots: u32,
) -> Result<InstrumentedGeometry> {
    instrument_geometry_output_for(ir, Some(export), addressing, reserved_uav_slots)
}

fn instrument_geometry_output_for(
    ir: &str,
    export: Option<&str>,
    addressing: GeometryAddressing,
    reserved_uav_slots: u32,
) -> Result<InstrumentedGeometry> {
    let info = geometry_stage_info_for(ir, export)?;
    if info.max_vertex_count == 0 {
        return Err(Error::DxilUnsupported(
            "geometry shader declares no output vertex capacity".to_owned(),
        ));
    }
    if info.output_stream_mask & !1 != 0 {
        return Err(Error::DxilUnsupported(
            "geometry shader with multiple output streams cannot be mirrored".to_owned(),
        ));
    }
    let mut module = open_module(ir)?;
    let (node, entry) = entry_for(&module, export, TraceStage::Geometry)?;
    let (resource, handle, slots, stride) = begin_output_mirror(
        &mut module,
        node,
        TraceStage::Geometry,
        reserved_uav_slots,
        "geometry shader",
    )?;
    let (ticketed, capacity, data_offset) = match addressing {
        GeometryAddressing::Primitive { input_primitives } => {
            if input_primitives == 0 {
                return Err(Error::DxilUnsupported(
                    "geometry shader capture requires at least one input primitive".to_owned(),
                ));
            }
            module.ensure_declaration(
                "declare i32 @dx.op.primitiveID.i32(i32)",
                "nounwind readnone",
            );
            (false, input_primitives, 0u32)
        }
        GeometryAddressing::Ticket { capacity } => {
            if capacity == 0 {
                return Err(Error::DxilUnsupported(
                    "geometry shader ticket capacity must be non-zero".to_owned(),
                ));
            }
            module.ensure_declaration(
                "declare i32 @dx.op.atomicBinOp.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32)",
                "nounwind",
            );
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
        .checked_mul(stride)
        .ok_or(Error::LayoutOverflow)?;
    let metadata_offset = data_offset
        .checked_add(data_bytes)
        .ok_or(Error::LayoutOverflow)?;
    let metadata_bytes = slot_count
        .checked_mul(4)
        .and_then(|bytes| bytes.checked_add(4))
        .ok_or(Error::LayoutOverflow)?;
    let dummy_metadata = metadata_offset
        .checked_add(slot_count.checked_mul(4).ok_or(Error::LayoutOverflow)?)
        .ok_or(Error::LayoutOverflow)?;
    let mut allocas = vec!["  %mo.emit = alloca i32, align 4".to_owned()];
    let mut prefix = handle;
    if ticketed {
        prefix.push(
            "  %mo.old = call i32 @dx.op.atomicBinOp.i32(i32 78, %dx.types.Handle %tr.h, i32 0, i32 0, i32 undef, i32 undef, i32 1)".to_owned(),
        );
        prefix.push(format!("  %mo.over = icmp uge i32 %mo.old, {capacity}"));
        prefix.push(format!(
            "  %mo.inv = select i1 %mo.over, i32 {capacity}, i32 %mo.old"
        ));
        prefix.push("  %mo.inc = zext i1 %mo.over to i32".to_owned());
        prefix.push(format!(
            "  %mo.ov = call i32 @dx.op.atomicBinOp.i32(i32 78, %dx.types.Handle %tr.h, i32 0, i32 {GEOMETRY_OVERFLOW_OFFSET}, i32 undef, i32 undef, i32 %mo.inc)"
        ));
    } else {
        prefix.push("  %mo.pid = call i32 @dx.op.primitiveID.i32(i32 108)".to_owned());
        prefix.push("  %mo.inv = add i32 %mo.pid, 0".to_owned());
    }
    prefix.push(format!(
        "  %mo.pbase = mul i32 %mo.inv, {}",
        info.max_vertex_count
    ));
    prefix.push("  store i32 0, i32* %mo.emit, align 4".to_owned());
    let (start_line, end_line) = entry_region(&module, &entry.symbol)?;
    let original: Vec<String> = module.body[start_line + 1..end_line].to_vec();
    let lookup = signature_lookup(&slots);
    let mut output = Vec::new();
    let mut store_index = 0u32;
    let mut emit_index = 0u32;
    let mut cut_index = 0u32;
    let mut allocas_done = false;
    for line in original {
        let trimmed = line.trim_start();
        if !allocas_done {
            if is_alloca_line(trimmed) || trimmed.is_empty() || trimmed.starts_with(';') {
                output.push(line);
                continue;
            }
            output.append(&mut allocas);
            output.extend(prefix.iter().cloned());
            allocas_done = true;
        }
        output.push(line.clone());
        let code = trimmed.split(';').next().unwrap_or(trimmed).trim_end();
        if code.starts_with("call void @dx.op.storeOutput.") {
            mirror_store_line(
                trimmed,
                &lookup,
                &mut store_index,
                &mut output,
                |lines, tag| {
                    lines.push(format!("  %mo.gv{tag} = load i32, i32* %mo.emit, align 4"));
                    lines.push(format!("  %mo.gs{tag} = add i32 %mo.pbase, %mo.gv{tag}"));
                    lines.push(format!("  %mo.gb{tag} = mul i32 %mo.gs{tag}, {stride}"));
                    lines.push(format!(
                        "  %mo.gd{tag} = add i32 %mo.gb{tag}, {data_offset}"
                    ));
                    format!("%mo.gd{tag}")
                },
            )?;
        } else if code.starts_with("call void @dx.op.emitStream(") {
            if !code.ends_with("i8 0)") {
                return Err(Error::DxilUnsupported(
                    "geometry shader emits to a non-zero output stream".to_owned(),
                ));
            }
            let n = emit_index;
            emit_index += 1;
            output.push(format!("  %mo.ev{n} = load i32, i32* %mo.emit, align 4"));
            output.push(format!("  %mo.es{n} = add i32 %mo.pbase, %mo.ev{n}"));
            output.push(format!("  %mo.ea{n} = mul i32 %mo.es{n}, 4"));
            output.push(format!(
                "  %mo.eb{n} = add i32 %mo.ea{n}, {metadata_offset}"
            ));
            output.push(format!(
                "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %mo.eb{n}, i32 undef, i32 {GEOMETRY_META_EMITTED}, i32 undef, i32 undef, i32 undef, i8 1)"
            ));
            output.push(format!("  %mo.en{n} = add i32 %mo.ev{n}, 1"));
            output.push(format!("  store i32 %mo.en{n}, i32* %mo.emit, align 4"));
        } else if code.starts_with("call void @dx.op.cutStream(") {
            if !code.ends_with("i8 0)") {
                return Err(Error::DxilUnsupported(
                    "geometry shader cuts a non-zero output stream".to_owned(),
                ));
            }
            let n = cut_index;
            cut_index += 1;
            output.push(format!("  %mo.cv{n} = load i32, i32* %mo.emit, align 4"));
            output.push(format!("  %mo.cc{n} = icmp ugt i32 %mo.cv{n}, 0"));
            output.push(format!("  %mo.cp{n} = sub i32 %mo.cv{n}, 1"));
            output.push(format!("  %mo.cs{n} = add i32 %mo.pbase, %mo.cp{n}"));
            output.push(format!("  %mo.ca{n} = mul i32 %mo.cs{n}, 4"));
            output.push(format!(
                "  %mo.cf{n} = add i32 %mo.ca{n}, {metadata_offset}"
            ));
            output.push(format!(
                "  %mo.cd{n} = select i1 %mo.cc{n}, i32 %mo.cf{n}, i32 {dummy_metadata}"
            ));
            output.push(format!(
                "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %mo.cd{n}, i32 undef, i32 {}, i32 undef, i32 undef, i32 undef, i8 1)",
                GEOMETRY_META_EMITTED | GEOMETRY_META_CUT_AFTER
            ));
        }
    }
    if !allocas_done {
        output.extend(allocas);
        output.extend(prefix.iter().cloned());
    }
    if store_index == 0 {
        return Err(Error::DxilUnsupported(
            "geometry shader never stores to its output signature".to_owned(),
        ));
    }
    module.body.splice(start_line + 1..end_line, output);
    Ok(InstrumentedGeometry {
        ir: module.finish(),
        output: OutputMirror {
            stride,
            slot: slots,
            uav_slot: resource.slot,
            range_id: resource.range_id,
        },
        max_vertices: info.max_vertex_count,
        ticketed,
        capacity,
        slot_count,
        data_offset,
        metadata_offset,
        metadata_bytes: metadata_bytes.max(4),
    })
}

pub fn instrument_domain_output(
    ir: &str,
    capacity: u32,
    reserved_uav_slots: u32,
) -> Result<InstrumentedDomain> {
    instrument_domain_output_for(ir, None, capacity, reserved_uav_slots)
}

pub fn instrument_library_domain_output(
    ir: &str,
    export: &str,
    capacity: u32,
    reserved_uav_slots: u32,
) -> Result<InstrumentedDomain> {
    instrument_domain_output_for(ir, Some(export), capacity, reserved_uav_slots)
}

fn instrument_domain_output_for(
    ir: &str,
    export: Option<&str>,
    capacity: u32,
    reserved_uav_slots: u32,
) -> Result<InstrumentedDomain> {
    if capacity == 0 {
        return Err(Error::DxilUnsupported(
            "domain shader mirror capacity must be non-zero".to_owned(),
        ));
    }
    let info = domain_stage_info_for(ir, export)?;
    let mut module = open_module(ir)?;
    let (node, entry) = entry_for(&module, export, TraceStage::TessellationEvaluation)?;
    let (resource, handle, slots, stride) = begin_output_mirror(
        &mut module,
        node,
        TraceStage::TessellationEvaluation,
        reserved_uav_slots,
        "domain shader",
    )?;
    module.ensure_declaration(
        "declare i32 @dx.op.atomicBinOp.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32)",
        "nounwind",
    );
    module.ensure_declaration(
        "declare i32 @dx.op.primitiveID.i32(i32)",
        "nounwind readnone",
    );
    module.ensure_declaration(
        "declare float @dx.op.domainLocation.f32(i32, i8)",
        "nounwind readnone",
    );
    if !info.outer.is_empty() || !info.inner.is_empty() {
        module.ensure_declaration(
            "declare float @dx.op.loadPatchConstant.f32(i32, i32, i32, i8)",
            "nounwind readnone",
        );
    }
    let data_offset = DOMAIN_HEADER_BYTES;
    let data_bytes = capacity.checked_mul(stride).ok_or(Error::LayoutOverflow)?;
    let meta_offset = data_offset
        .checked_add(data_bytes)
        .ok_or(Error::LayoutOverflow)?;
    let meta_bytes = capacity
        .checked_mul(DOMAIN_META_STRIDE)
        .ok_or(Error::LayoutOverflow)?;
    let buffer_bytes = u64::from(
        meta_offset
            .checked_add(meta_bytes)
            .ok_or(Error::LayoutOverflow)?,
    );
    let mut prefix = handle;
    prefix.push(
        "  %mo.old = call i32 @dx.op.atomicBinOp.i32(i32 78, %dx.types.Handle %tr.h, i32 0, i32 0, i32 undef, i32 undef, i32 1)".to_owned(),
    );
    prefix.push(format!("  %mo.over = icmp uge i32 %mo.old, {capacity}"));
    prefix.push(format!(
        "  %mo.slot0 = select i1 %mo.over, i32 {capacity}, i32 %mo.old"
    ));
    prefix.push("  %mo.inc = zext i1 %mo.over to i32".to_owned());
    prefix.push(format!(
        "  %mo.ov = call i32 @dx.op.atomicBinOp.i32(i32 78, %dx.types.Handle %tr.h, i32 0, i32 {DOMAIN_OVERFLOW_OFFSET}, i32 undef, i32 undef, i32 %mo.inc)"
    ));
    prefix.push("  %mo.slot = add i32 %mo.slot0, 0".to_owned());
    prefix.push(format!("  %mo.base = mul i32 %mo.slot, {stride}"));
    prefix.push(format!("  %mo.dbase = add i32 %mo.base, {data_offset}"));
    prefix.push(format!(
        "  %mo.mbase = mul i32 %mo.slot, {DOMAIN_META_STRIDE}"
    ));
    prefix.push(format!("  %mo.moff = add i32 %mo.mbase, {meta_offset}"));
    let mut m = 0u32;
    prefix.push("  %mo.pid = call i32 @dx.op.primitiveID.i32(i32 108)".to_owned());
    push_meta_word(&mut prefix, &mut m, DOMAIN_META_PATCH_OFFSET, "%mo.pid");
    let domain_components = match info.domain {
        1 => 1,
        2 => 3,
        _ => 2,
    };
    for component in 0..3u32 {
        let offset = DOMAIN_META_COORD_OFFSET + component * 4;
        if component < domain_components {
            let n = m;
            m += 1;
            prefix.push(format!(
                "  %mo.dc{n} = call float @dx.op.domainLocation.f32(i32 105, i8 {component})"
            ));
            prefix.push(format!("  %mo.di{n} = bitcast float %mo.dc{n} to i32"));
            prefix.push(format!("  %mo.mx{n} = add i32 %mo.moff, {offset}"));
            prefix.push(format!(
                "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %mo.mx{n}, i32 undef, i32 %mo.di{n}, i32 undef, i32 undef, i32 undef, i8 1)"
            ));
        } else {
            push_meta_word(&mut prefix, &mut m, offset, "0");
        }
    }
    let emit_factor = |prefix: &mut Vec<String>,
                       m: &mut u32,
                       word_offset: u32,
                       factor: Option<&PatchFactor>|
     -> Result<()> {
        if let Some(factor) = factor {
            let n = *m;
            *m += 1;
            prefix.push(format!(
                "  %mo.tf{n} = call float @dx.op.loadPatchConstant.f32(i32 104, i32 {}, i32 {}, i8 0)",
                factor.sig_id, factor.row
            ));
            prefix.push(format!("  %mo.ti{n} = bitcast float %mo.tf{n} to i32"));
            prefix.push(format!("  %mo.mx{n} = add i32 %mo.moff, {word_offset}"));
            prefix.push(format!(
                "  call void @dx.op.bufferStore.i32(i32 69, %dx.types.Handle %tr.h, i32 %mo.mx{n}, i32 undef, i32 %mo.ti{n}, i32 undef, i32 undef, i32 undef, i8 1)"
            ));
        } else {
            push_meta_word(prefix, m, word_offset, "0");
        }
        Ok(())
    };
    for slot in 0..DOMAIN_OUTER_SLOTS {
        let factor = info.outer.iter().find(|factor| factor.index == slot);
        emit_factor(
            &mut prefix,
            &mut m,
            DOMAIN_META_OUTER_OFFSET + slot * 4,
            factor,
        )?;
    }
    for slot in 0..DOMAIN_INNER_SLOTS {
        let factor = info.inner.iter().find(|factor| factor.index == slot);
        emit_factor(
            &mut prefix,
            &mut m,
            DOMAIN_META_INNER_OFFSET + slot * 4,
            factor,
        )?;
    }
    let lookup = signature_lookup(&slots);
    let (start_line, end_line) = entry_region(&module, &entry.symbol)?;
    let original: Vec<String> = module.body[start_line + 1..end_line].to_vec();
    let mut output = Vec::new();
    let mut store_index = 0u32;
    let mut allocas_done = false;
    for line in original {
        let trimmed = line.trim_start();
        if !allocas_done {
            if is_alloca_line(trimmed) || trimmed.is_empty() || trimmed.starts_with(';') {
                output.push(line);
                continue;
            }
            output.extend(prefix.iter().cloned());
            allocas_done = true;
        }
        output.push(line.clone());
        mirror_store_line(trimmed, &lookup, &mut store_index, &mut output, |_, _| {
            "%mo.dbase".to_owned()
        })?;
    }
    if !allocas_done {
        output.extend(prefix.iter().cloned());
    }
    if store_index == 0 {
        return Err(Error::DxilUnsupported(
            "domain shader never stores to its output signature".to_owned(),
        ));
    }
    module.body.splice(start_line + 1..end_line, output);
    Ok(InstrumentedDomain {
        ir: module.finish(),
        output: OutputMirror {
            stride,
            slot: slots,
            uav_slot: resource.slot,
            range_id: resource.range_id,
        },
        capacity,
        data_offset,
        meta_offset,
        meta_stride: DOMAIN_META_STRIDE,
        buffer_bytes,
    })
}
