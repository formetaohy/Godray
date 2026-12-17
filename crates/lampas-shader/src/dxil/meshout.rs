use std::collections::BTreeMap;

use crate::dxil::text::{IrType, ModuleText, reference_id, split_top_level, tuple_operands};
use crate::error::{Error, Result};
use crate::interface::{MeshBuiltIn, ScalarKind, ScalarType};
use crate::meshout::LeafKind;

const COMPONENT_TYPE_I16: u32 = 2;
const COMPONENT_TYPE_U16: u32 = 3;
const COMPONENT_TYPE_INT: u32 = 4;
const COMPONENT_TYPE_UINT: u32 = 5;
const COMPONENT_TYPE_FLOAT16: u32 = 8;
const COMPONENT_TYPE_FLOAT: u32 = 9;
const COMPONENT_TYPE_DOUBLE: u32 = 10;
const COMPONENT_TYPE_SNORM: u32 = 13;
const COMPONENT_TYPE_UNORM: u32 = 14;

const SYSTEM_VALUE_POSITION: u32 = 3;
const SYSTEM_VALUE_RENDER_TARGET_ARRAY_INDEX: u32 = 4;
const SYSTEM_VALUE_VIEWPORT_ARRAY_INDEX: u32 = 5;
const SYSTEM_VALUE_CLIP_DISTANCE: u32 = 6;
const SYSTEM_VALUE_CULL_DISTANCE: u32 = 7;
const SYSTEM_VALUE_PRIMITIVE_ID: u32 = 10;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OutputMapping {
    pub span: u32,
    pub vertex_base: u32,
    pub instance_base: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct SignatureSlot {
    pub name: String,
    pub semantic_index: u32,
    pub sig_id: u32,
    pub row: u32,
    pub row_count: u8,
    pub start_column: u8,
    pub column_count: u8,
    pub scalar: ScalarType,
    pub system_value: u32,
    pub offset: u32,
    pub leaf: LeafKind,
}

impl SignatureSlot {
    pub fn built_in(&self) -> Option<MeshBuiltIn> {
        match self.system_value {
            SYSTEM_VALUE_POSITION => Some(MeshBuiltIn::Position),
            SYSTEM_VALUE_CLIP_DISTANCE => Some(MeshBuiltIn::ClipDistance),
            SYSTEM_VALUE_CULL_DISTANCE => Some(MeshBuiltIn::CullDistance),
            SYSTEM_VALUE_PRIMITIVE_ID => Some(MeshBuiltIn::PrimitiveId),
            SYSTEM_VALUE_RENDER_TARGET_ARRAY_INDEX => Some(MeshBuiltIn::Layer),
            SYSTEM_VALUE_VIEWPORT_ARRAY_INDEX => Some(MeshBuiltIn::ViewportIndex),
            other if other != 0 => Some(MeshBuiltIn::Other(other)),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct OutputMirror {
    pub stride: u32,
    pub slot: Vec<SignatureSlot>,
    pub uav_slot: u32,
    pub range_id: u32,
}

impl OutputMirror {
    pub fn vertex_offset(&self, slot_index: u64) -> u64 {
        slot_index * u64::from(self.stride)
    }
}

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
            "mesh output capture requires a vertex or domain shader entry point".to_owned(),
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
    if !matches!(profile.as_str(), "vs" | "ds") {
        return Err(Error::DxilUnsupported(format!(
            "mesh output capture does not support the {profile} shader profile"
        )));
    }
    let mut slots = output_signature(&module, node)?;
    if slots.is_empty() {
        return Err(Error::DxilUnsupported(
            "vertex shader has no output signature to capture".to_owned(),
        ));
    }
    let stride = layout(&mut slots)?;
    let resource = module.add_trace_uav(node, reserved_uav_slots, false)?;
    let (major, minor) = module.shader_model();
    let binding = major > 6 || (major == 6 && minor >= 6);
    let handle = module.handle_access(&resource, binding, false)?;
    module.ensure_type("%dx.types.Handle = type { i8* }");
    module.ensure_type("%struct.RWByteAddressBuffer = type { i32 }");
    module.ensure_entry_flags(
        node,
        (1 << 4)
            | (1 << 16)
            | if major > 6 || (major == 6 && minor >= 7) {
                1 << 33
            } else {
                0
            },
    )?;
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
    let mut sig_lookup: BTreeMap<u32, &SignatureSlot> = BTreeMap::new();
    for slot in &slots {
        sig_lookup.insert(slot.sig_id, slot);
    }
    let mut output = Vec::new();
    let mut mirrored = 0u32;
    let mut store_index = 0u32;
    let mut allocas_done = false;
    for line in original {
        output.push(line.clone());
        let trimmed = line.trim_start();
        if !allocas_done {
            let is_alloca = trimmed.starts_with('%')
                && trimmed
                    .split_once(" = ")
                    .is_some_and(|(_, rest)| rest.starts_with("alloca "));
            let is_metadata_header = trimmed.is_empty() || trimmed.starts_with(';');
            if !is_alloca && !is_metadata_header {
                output.extend(prefix.iter().cloned());
                allocas_done = true;
            }
            continue;
        }
        let code = trimmed.split(';').next().unwrap_or(trimmed).trim_end();
        if !code.starts_with("call void @dx.op.storeOutput.") {
            continue;
        }
        let Some(store) = parse_store_output(code) else {
            continue;
        };
        let row_within: u32 = store.row.parse().map_err(|_| {
            Error::DxilUnsupported(
                "storeOutput row index is not constant; dynamic output indexing is unsupported"
                    .to_owned(),
            )
        })?;
        let Some(slot) = sig_lookup.get(&store.sig_id).copied() else {
            continue;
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
        store_index += 1;
        let words = words_for(&store.value, &store.ty, &mut mirror, &tag)?;
        debug_assert_eq!(words.len() as u32, ir_width);
        mirror.push(format!("  %mo.a{tag} = add i32 %mo.base, {address_offset}"));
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
        mirrored += 1;
    }
    if !allocas_done {
        output.extend(prefix.iter().cloned());
    }
    if mirrored == 0 {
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
