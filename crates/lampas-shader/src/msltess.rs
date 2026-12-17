use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::error::{Error, Result};
use crate::interface::{MeshBuiltIn, ScalarKind, ScalarType};
use crate::meshout::{LeafKind, OutputLeaf};
use crate::msl::{
    StructDef, choose_buffer_index, collect_structs, find_function, lex, param_expression,
    param_has,
};
use crate::trace::TraceStage;
use crate::vsout::VertexSlot;

pub const POSTTES_COUNTER_BYTES: u32 = 8;

#[derive(Clone, PartialEq, Debug)]
pub struct TessOutput {
    pub stride: u32,
    pub patch_id_offset: u32,
    pub tesscoord_offset: u32,
    pub tesscoord_components: u32,
    pub slot: Vec<VertexSlot>,
}

impl TessOutput {
    pub fn record_offset(&self, ordinal: u64) -> u64 {
        u64::from(POSTTES_COUNTER_BYTES) + ordinal * u64::from(self.stride)
    }
}

#[derive(Clone, Debug)]
pub struct TessInstrumented {
    pub source: String,
    pub output: TessOutput,
    pub buffer_index: u32,
}

fn scalar_type(name: &str) -> Option<ScalarType> {
    use ScalarKind::{Bool, Float, SignedInt, UnsignedInt};
    let (kind, width) = match name {
        "bool" => (Bool, 32),
        "char" | "int8_t" => (SignedInt, 8),
        "uchar" | "uint8_t" => (UnsignedInt, 8),
        "short" | "int16_t" => (SignedInt, 16),
        "ushort" | "uint16_t" => (UnsignedInt, 16),
        "int" | "int32_t" => (SignedInt, 32),
        "uint" | "uint32_t" => (UnsignedInt, 32),
        "long" | "int64_t" => (SignedInt, 64),
        "ulong" | "uint64_t" => (UnsignedInt, 64),
        "half" => (Float, 16),
        "float" => (Float, 32),
        "double" => (Float, 64),
        _ => return None,
    };
    Some(ScalarType { kind, width })
}

fn builtin_of(name: &str) -> Option<MeshBuiltIn> {
    Some(match name {
        "position" => MeshBuiltIn::Position,
        "point_size" => MeshBuiltIn::PointSize,
        "clip_distance" => MeshBuiltIn::ClipDistance,
        "render_target_array_index" => MeshBuiltIn::Layer,
        "viewport_array_index" => MeshBuiltIn::ViewportIndex,
        _ => return None,
    })
}

fn is_noise(token: &str) -> bool {
    matches!(
        token,
        "metal"
            | "const"
            | "thread"
            | "device"
            | "constant"
            | "threadgroup"
            | "object_data"
            | "volatile"
            | "restrict"
            | "*"
            | "&"
            | "struct"
            | "::"
    )
}

fn clean_tokens(tokens: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        let token = tokens[index].as_str();
        if is_noise(token) {
            index += 1;
            continue;
        }
        if token == "unsigned" {
            let base = tokens.get(index + 1).map(String::as_str);
            let name = match base {
                Some("long") => {
                    index += 1;
                    "ulong"
                }
                Some("short") => {
                    index += 1;
                    "ushort"
                }
                Some("char") => {
                    index += 1;
                    "uchar"
                }
                _ => "uint",
            };
            out.push(name.to_owned());
            index += 1;
            continue;
        }
        if token == "signed" {
            index += 1;
            continue;
        }
        out.push(token.to_owned());
        index += 1;
    }
    out
}

#[derive(Clone, PartialEq, Debug)]
enum TessShape {
    Scalar(ScalarType),
    Vector(ScalarType, u32),
    Array(Box<TessShape>, u32),
    Struct(Vec<(String, TessShape, Option<MeshBuiltIn>)>),
}

fn leaf_scalar(name: &str) -> Option<TessShape> {
    let stripped = name.strip_prefix("packed_").unwrap_or(name);
    if let Some(first) = stripped.chars().next_back()
        && matches!(first, '2' | '3' | '4')
    {
        let base = &stripped[..stripped.len() - 1];
        if let Some(scalar) = scalar_type(base) {
            return Some(TessShape::Vector(scalar, first.to_digit(10)?));
        }
    }
    scalar_type(stripped).map(TessShape::Scalar)
}

fn shape_of(
    tokens: &[String],
    array: Option<u32>,
    structs: &BTreeMap<String, StructDef>,
    depth: u32,
) -> Result<TessShape> {
    if depth > 24 {
        return Err(Error::MslUnsupported(
            "tessellation output type nests beyond the layout limit".to_owned(),
        ));
    }
    let cleaned = clean_tokens(tokens);
    if cleaned.len() != 1 {
        return Err(Error::MslUnsupported(format!(
            "tessellation output type {} is not a scalar, vector or struct",
            cleaned.join(" ")
        )));
    }
    let name = cleaned[0].as_str();
    let base = if let Some(shape) = leaf_scalar(name) {
        shape
    } else {
        let Some(definition) = structs.get(name) else {
            return Err(Error::MslUnsupported(format!(
                "tessellation output type {name} is neither a metal scalar type nor a known struct"
            )));
        };
        let mut members = Vec::new();
        for field in &definition.fields {
            if !field.valid {
                return Err(Error::MslUnsupported(format!(
                    "tessellation output member {} has an unmirrorable declaration",
                    field.name
                )));
            }
            let shape = shape_of(&field.type_tokens, field.array, structs, depth + 1)?;
            let built_in = field
                .attributes
                .iter()
                .find_map(|attribute| builtin_of(&attribute.name));
            members.push((field.name.clone(), shape, built_in));
        }
        if members.is_empty() {
            return Err(Error::MslUnsupported(format!(
                "tessellation output struct {name} has no fields to capture"
            )));
        }
        TessShape::Struct(members)
    };
    Ok(match array {
        Some(length) if length > 0 => TessShape::Array(Box::new(base), length),
        _ => base,
    })
}

fn scalar_words(scalar: ScalarType) -> u32 {
    if scalar.width > 32 { 2 } else { 1 }
}

fn align_up(value: u32, alignment: u32) -> Result<u32> {
    value
        .div_ceil(alignment.max(1))
        .checked_mul(alignment.max(1))
        .ok_or(Error::LayoutOverflow)
}

fn collect_leaves(
    shape: &TessShape,
    path: &mut Vec<String>,
    base: u32,
    member_built_in: Option<MeshBuiltIn>,
    leaves: &mut Vec<(Vec<String>, OutputLeaf)>,
) -> Result<()> {
    match shape {
        TessShape::Scalar(scalar) => leaves.push((
            path.clone(),
            OutputLeaf {
                path: Vec::new(),
                offset: base,
                kind: LeafKind::Scalar(*scalar),
                member_built_in,
            },
        )),
        TessShape::Vector(scalar, count) => leaves.push((
            path.clone(),
            OutputLeaf {
                path: Vec::new(),
                offset: base,
                kind: LeafKind::Vector {
                    scalar: *scalar,
                    count: *count,
                },
                member_built_in,
            },
        )),
        TessShape::Array(element, length) => {
            let stride = shape_bytes(element)?;
            for index in 0..*length {
                path.push(format!("[{index}]"));
                collect_leaves(
                    element,
                    path,
                    base.checked_add(index.checked_mul(stride).ok_or(Error::LayoutOverflow)?)
                        .ok_or(Error::LayoutOverflow)?,
                    member_built_in,
                    leaves,
                )?;
                path.pop();
            }
        }
        TessShape::Struct(members) => {
            let mut cursor = base;
            for (name, member, built_in) in members {
                let size = shape_bytes(member)?;
                path.push(format!(".{name}"));
                collect_leaves(member, path, cursor, built_in.or(member_built_in), leaves)?;
                path.pop();
                cursor = cursor.checked_add(size).ok_or(Error::LayoutOverflow)?;
            }
        }
    }
    Ok(())
}

fn shape_bytes(shape: &TessShape) -> Result<u32> {
    match shape {
        TessShape::Scalar(scalar) => Ok(scalar_words(*scalar) * 4),
        TessShape::Vector(scalar, count) => scalar_words(*scalar)
            .checked_mul(4)
            .and_then(|bytes| bytes.checked_mul(*count))
            .ok_or(Error::LayoutOverflow),
        TessShape::Array(element, length) => shape_bytes(element)?
            .checked_mul(*length)
            .ok_or(Error::LayoutOverflow),
        TessShape::Struct(members) => {
            let mut total = 0u32;
            for (_, member, _) in members {
                total = total
                    .checked_add(shape_bytes(member)?)
                    .ok_or(Error::LayoutOverflow)?;
            }
            Ok(total)
        }
    }
}

fn word_expressions(value: &str, scalar: ScalarType) -> Result<Vec<String>> {
    use ScalarKind::{Bool, Float, SignedInt, UnsignedInt};
    let words = match (scalar.kind, scalar.width) {
        (Float, 32) => vec![format!("as_type<metal::uint>({value})")],
        (Float, 64) => vec![
            format!("as_type<metal::uint2>({value}).x"),
            format!("as_type<metal::uint2>({value}).y"),
        ],
        (Float, 16) => vec![format!("metal::uint(as_type<metal::ushort>({value}))")],
        (Bool, _) => vec![format!("metal::uint(({value}) ? 1u : 0u)")],
        (SignedInt | UnsignedInt, 32) => vec![format!("metal::uint({value})")],
        (SignedInt | UnsignedInt, 16) => vec![format!("metal::uint(metal::ushort({value}))")],
        (SignedInt | UnsignedInt, 8) => vec![format!("metal::uint(metal::uchar({value}))")],
        (SignedInt | UnsignedInt, 64) => vec![
            format!("metal::uint(metal::ulong({value}))"),
            format!("metal::uint(metal::ulong({value}) >> 32ul)"),
        ],
        (kind, width) => {
            return Err(Error::MslUnsupported(format!(
                "tessellation output scalar {kind:?}/{width} cannot be widened to words"
            )));
        }
    };
    Ok(words)
}

fn component_expressions(base: &str, count: u32) -> Vec<String> {
    if count == 1 {
        return vec![base.to_owned()];
    }
    (0..count)
        .map(|component| format!("{base}.{}", ["x", "y", "z", "w"][component as usize]))
        .collect()
}

pub fn instrument_tess_output(
    source: &str,
    function: &str,
    reserved_buffers: &[u32],
) -> Result<TessInstrumented> {
    if source.contains("__lampas_tess_") {
        return Err(Error::MslUnsupported(
            "shader source already uses the lampas tessellation mirror prefix".to_owned(),
        ));
    }
    let tokens = lex(source)?;
    let structs = collect_structs(source, &tokens)?;
    let found = find_function(source, &tokens, function, TraceStage::Vertex)?;
    if found.has_void_only {
        return Err(Error::MslUnsupported(
            "post-tessellation vertex function has a void parameter list".to_owned(),
        ));
    }
    let patch_param = found
        .params
        .iter()
        .find(|param| param_has(param, "patch_id").is_some())
        .ok_or_else(|| {
            Error::MslUnsupported(
                "vertex function has no [[patch_id]] parameter; it is not post-tessellation"
                    .to_owned(),
            )
        })?;
    let patch_expr = param_expression(patch_param);
    let position_param = found
        .params
        .iter()
        .find(|param| param_has(param, "position_in_patch").is_some())
        .ok_or_else(|| {
            Error::MslUnsupported(
                "post-tessellation vertex function has no [[position_in_patch]] parameter"
                    .to_owned(),
            )
        })?;
    let position_expr = param_expression(position_param);
    let tesscoord_components = {
        let texts: Vec<String> = position_param
            .type_indices
            .iter()
            .map(|index| tokens[*index].text(source).to_owned())
            .collect();
        if texts.iter().any(|text| text == "float3") {
            3u32
        } else if texts.iter().any(|text| text == "float2") {
            2u32
        } else {
            return Err(Error::MslUnsupported(
                "position_in_patch must be float2 for quad patches or float3 for triangle patches"
                    .to_owned(),
            ));
        }
    };

    let return_tokens: Vec<String> = found
        .return_indices
        .iter()
        .map(|index| tokens[*index].text(source).to_owned())
        .collect();
    if clean_tokens(&return_tokens)
        .iter()
        .any(|text| text == "void")
    {
        return Err(Error::MslUnsupported(
            "post-tessellation vertex function returns void".to_owned(),
        ));
    }
    let return_shape = shape_of(&return_tokens, None, &structs, 0)?;
    let fields: Vec<(String, TessShape, Option<MeshBuiltIn>)> = match &return_shape {
        TessShape::Struct(members) => members.clone(),
        other => vec![("output".to_owned(), other.clone(), None)],
    };

    let patch_id_offset = 0u32;
    let tesscoord_offset = 8u32;
    let mut cursor = tesscoord_offset + tesscoord_components * 4;
    let mut slots = Vec::new();
    let mut field_writes: Vec<(String, Vec<(u32, String)>)> = Vec::new();
    for (name, shape, built_in) in &fields {
        let mut leaves = Vec::new();
        collect_leaves(shape, &mut Vec::new(), 0, *built_in, &mut leaves)?;
        if leaves.is_empty() {
            return Err(Error::MslUnsupported(format!(
                "post-tessellation output member {name} has no scalar leaves"
            )));
        }
        let align = leaves
            .iter()
            .map(|(_, leaf)| leaf.kind.align().max(4))
            .max()
            .unwrap_or(4);
        cursor = align_up(cursor, align)?;
        let slot_offset = cursor;
        let mut leaf_cursor = 0u32;
        let mut slot_leaves = Vec::new();
        let mut writes = Vec::new();
        for (path, leaf) in &leaves {
            let scalar = leaf.kind.scalar();
            let count = match leaf.kind {
                LeafKind::Scalar(_) => 1,
                LeafKind::Vector { count, .. } => count,
            };
            let mut expression = "__lampas_tess_value".to_owned();
            if matches!(return_shape, TessShape::Struct(_)) {
                expression.push_str(&format!(".{name}"));
            }
            for suffix in path {
                expression.push_str(suffix);
            }
            let words_per = scalar_words(scalar);
            let offset = leaf_cursor;
            leaf_cursor += count * words_per * 4;
            let accesses = component_expressions(&expression, count);
            for (component, access) in accesses.iter().enumerate() {
                let expressions = word_expressions(access, scalar)?;
                for (word, word_expression) in expressions.iter().enumerate() {
                    writes.push((
                        offset + component as u32 * words_per * 4 + word as u32 * 4,
                        word_expression.clone(),
                    ));
                }
            }
            slot_leaves.push(OutputLeaf {
                path: Vec::new(),
                offset,
                kind: leaf.kind,
                member_built_in: leaf.member_built_in,
            });
        }
        cursor = slot_offset + leaf_cursor;
        slots.push(VertexSlot {
            variable: slots.len() as u32,
            name: name.clone(),
            location: None,
            component: None,
            built_in: *built_in,
            flat: false,
            offset: slot_offset,
            leaf: slot_leaves,
        });
        field_writes.push((name.clone(), writes));
    }
    let stride = align_up(cursor, 16)?.max(16);

    let mut used = BTreeSet::new();
    for param in &found.params {
        for attribute in &param.attributes {
            if attribute.name == "buffer"
                && let Some(value) = attribute.numbers.first()
            {
                used.insert(*value);
            }
        }
    }
    used.extend(reserved_buffers.iter().copied());
    let buffer_index = choose_buffer_index(&used)?;
    let added = format!(", device metal::uint* __lampas_tess_buf [[buffer({buffer_index})]]");

    let body_open_byte = tokens[found.body_open].start;
    let body_close_byte = tokens[found.body_close].start;
    let body = &source[body_open_byte + 1..body_close_byte];
    let body_tokens = lex(body)?;
    let mut returns = Vec::new();
    let mut index = 0usize;
    while index < body_tokens.len() {
        let token = body_tokens[index];
        if token.kind == crate::msl::TokenKind::Ident && token.text(body) == "return" {
            let mut cursor = index + 1;
            let mut paren = 0i32;
            let mut bracket = 0i32;
            let mut brace = 0i32;
            let mut end = None;
            while cursor < body_tokens.len() {
                let text = body_tokens[cursor].text(body);
                match text {
                    "(" => paren += 1,
                    ")" => paren -= 1,
                    "[" => bracket += 1,
                    "]" => bracket -= 1,
                    "{" => brace += 1,
                    "}" => brace -= 1,
                    ";" if paren == 0 && bracket == 0 && brace == 0 => {
                        end = Some(cursor);
                        break;
                    }
                    _ => {}
                }
                cursor += 1;
            }
            let Some(end) = end else {
                return Err(Error::MslMalformed("unterminated return statement"));
            };
            returns.push((token.end, body_tokens[end].start));
            index = end + 1;
        } else {
            index += 1;
        }
    }
    if returns.is_empty() {
        return Err(Error::MslUnsupported(
            "post-tessellation vertex function never returns".to_owned(),
        ));
    }

    let mut insertions: Vec<(usize, String)> = Vec::new();
    for (start, end) in &returns {
        let expression = body[*start..*end].trim();
        if expression.is_empty() {
            return Err(Error::MslUnsupported(
                "post-tessellation vertex function returns nothing".to_owned(),
            ));
        }
        let mut text = String::new();
        let _ = writeln!(text, "{{");
        let _ = writeln!(text, "auto __lampas_tess_value = {expression};");
        let _ = writeln!(
            text,
            "metal::uint __lampas_tess_slot = metal::atomic_fetch_add_explicit(reinterpret_cast<device metal::atomic_uint*>(__lampas_tess_buf), 1u, metal::memory_order_relaxed);"
        );
        let _ = writeln!(
            text,
            "device metal::uint* __lampas_tess_record = __lampas_tess_buf + {}ul + metal::ulong(__lampas_tess_slot) * {}ul;",
            u64::from(POSTTES_COUNTER_BYTES) / 4,
            u64::from(stride) / 4
        );
        let _ = writeln!(
            text,
            "__lampas_tess_record[{}u] = metal::uint({patch_expr});",
            patch_id_offset / 4
        );
        for component in 0..tesscoord_components {
            let letter = ["x", "y", "z"][component as usize];
            let _ = writeln!(
                text,
                "__lampas_tess_record[{}u] = as_type<metal::uint>(({position_expr}).{letter});",
                tesscoord_offset / 4 + component
            );
        }
        for (slot_index, (_, writes)) in field_writes.iter().enumerate() {
            let slot = &slots[slot_index];
            for (offset, word) in writes {
                let _ = writeln!(
                    text,
                    "__lampas_tess_record[{}u] = {word};",
                    (slot.offset + offset) / 4
                );
            }
        }
        let _ = writeln!(text, "}}");
        insertions.push((*start - 6, text));
    }

    let mut result = String::with_capacity(source.len() + 4096);
    let param_close_byte = tokens[found.param_close].start;
    result.push_str(&source[..param_close_byte]);
    result.push_str(&added);
    result.push_str(&source[param_close_byte..=body_open_byte]);
    let mut cursor = 0usize;
    for (start, text) in &insertions {
        result.push_str(&body[cursor..*start]);
        result.push_str(text);
        cursor = *start;
    }
    result.push_str(&body[cursor..]);
    result.push_str(&source[body_close_byte..]);
    Ok(TessInstrumented {
        source: result,
        output: TessOutput {
            stride,
            patch_id_offset,
            tesscoord_offset,
            tesscoord_components,
            slot: slots,
        },
        buffer_index,
    })
}

pub fn decode_tess_records(output: &TessOutput, bytes: &[u8]) -> Vec<TessRecord> {
    if bytes.len() < POSTTES_COUNTER_BYTES as usize {
        return Vec::new();
    }
    let count = u32::from_le_bytes(bytes[0..4].try_into().expect("four bytes")) as usize;
    let mut records = Vec::new();
    for ordinal in 0..count {
        let base = output.record_offset(ordinal as u64) as usize;
        let end = base + output.stride as usize;
        if end > bytes.len() {
            break;
        }
        let record = &bytes[base..end];
        let patch = u32::from_le_bytes(
            record[output.patch_id_offset as usize..output.patch_id_offset as usize + 4]
                .try_into()
                .expect("four bytes"),
        );
        let mut tesscoord = [0f32; 3];
        for component in 0..output.tesscoord_components {
            let start = output.tesscoord_offset as usize + component as usize * 4;
            tesscoord[component as usize] =
                f32::from_le_bytes(record[start..start + 4].try_into().expect("four bytes"));
        }
        let mut slots = Vec::new();
        for slot in &output.slot {
            let mut values = [0f64; 4];
            if let Some(leaf) = slot.leaf.first() {
                let scalar = leaf.kind.scalar();
                let count = match leaf.kind {
                    LeafKind::Scalar(_) => 1,
                    LeafKind::Vector { count, .. } => count,
                };
                for component in 0..count.min(4) {
                    let start = slot.offset as usize
                        + leaf.offset as usize
                        + component as usize * scalar.size() as usize;
                    values[component as usize] =
                        read_scalar(record, start, scalar.kind, scalar.width);
                }
            }
            slots.push(values);
        }
        records.push(TessRecord {
            ordinal: ordinal as u32,
            patch,
            tesscoord,
            values: slots,
        });
    }
    records
}

#[derive(Clone, Debug)]
pub struct TessRecord {
    pub ordinal: u32,
    pub patch: u32,
    pub tesscoord: [f32; 3],
    pub values: Vec<[f64; 4]>,
}

fn read_scalar(data: &[u8], offset: usize, kind: ScalarKind, width: u32) -> f64 {
    use ScalarKind::{Bool, Float, SignedInt, UnsignedInt};
    let size = (width / 8).max(1) as usize;
    let Some(bytes) = data.get(offset..offset + size) else {
        return 0.0;
    };
    match (kind, width) {
        (Float, 32) => f64::from(f32::from_le_bytes(
            bytes[..4].try_into().expect("four bytes"),
        )),
        (Float, 64) => f64::from_le_bytes(bytes[..8].try_into().expect("eight bytes")),
        (Float, 16) => {
            let bits = u16::from_le_bytes(bytes[..2].try_into().expect("two bytes"));
            let sign = f32::from((bits >> 15) & 1) * -2.0 + 1.0;
            let exponent = (bits >> 10) & 0x1f;
            let mantissa = bits & 0x3ff;
            let value = match exponent {
                0 => sign * (mantissa as f32) * 2f32.powi(-24),
                0x1f if mantissa == 0 => sign * f32::INFINITY,
                0x1f => f32::NAN,
                exponent => {
                    sign * (1.0 + mantissa as f32 / 1024.0) * 2f32.powi(exponent as i32 - 15)
                }
            };
            f64::from(value)
        }
        (SignedInt, 8) => f64::from(bytes[0] as i8),
        (SignedInt, 16) => f64::from(i16::from_le_bytes(
            bytes[..2].try_into().expect("two bytes"),
        )),
        (SignedInt, 32) => f64::from(i32::from_le_bytes(
            bytes[..4].try_into().expect("four bytes"),
        )),
        (SignedInt, 64) => i64::from_le_bytes(bytes[..8].try_into().expect("eight bytes")) as f64,
        (UnsignedInt, 8) => f64::from(bytes[0]),
        (UnsignedInt, 16) => f64::from(u16::from_le_bytes(
            bytes[..2].try_into().expect("two bytes"),
        )),
        (UnsignedInt, 32) => f64::from(u32::from_le_bytes(
            bytes[..4].try_into().expect("four bytes"),
        )),
        (UnsignedInt, 64) => u64::from_le_bytes(bytes[..8].try_into().expect("eight bytes")) as f64,
        (Bool, _) => f64::from(u32::from_le_bytes(
            data.get(offset..offset + 4)
                .unwrap_or(&[0, 0, 0, 0])
                .try_into()
                .expect("four bytes"),
        )),
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TESS_SOURCE: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct ControlPoint {
    float4 position [[position]];
};

struct TessVertex {
    float4 position [[position]];
    float2 uv;
};

[[patch(triangle, 3)]]
vertex TessVertex tess_main(patch_control_point<ControlPoint> patch [[patch_control_point]],
                            float3 position_in_patch [[position_in_patch]],
                            uint patch_id [[patch_id]]) {
    TessVertex out;
    float u = position_in_patch.x;
    float v = position_in_patch.y;
    float w = position_in_patch.z;
    out.position = w * patch[0].position + u * patch[1].position + v * patch[2].position;
    out.uv = float2(u, v);
    return out;
}
"#;

    #[test]
    fn instruments_post_tessellation_output() {
        let instrumented =
            instrument_tess_output(TESS_SOURCE, "tess_main", &[]).expect("instrumented");
        let output = &instrumented.output;
        assert_eq!(output.tesscoord_components, 3);
        assert_eq!(output.patch_id_offset, 0);
        assert_eq!(output.tesscoord_offset, 8);
        let position = output
            .slot
            .iter()
            .find(|slot| slot.name == "position")
            .expect("position slot");
        assert_eq!(
            position.built_in,
            Some(crate::interface::MeshBuiltIn::Position)
        );
        assert!(output.stride >= 32);
        let source = &instrumented.source;
        assert!(source.contains("[[patch_id]]"));
        assert!(source.contains("atomic_fetch_add_explicit"));
        assert!(source.contains("__lampas_tess_value.position"));
        assert!(source.contains("return out;"));
        assert!(source.contains("as_type<metal::uint>((position_in_patch).x)"));
    }

    #[test]
    fn decodes_tessellation_records() {
        let instrumented =
            instrument_tess_output(TESS_SOURCE, "tess_main", &[]).expect("instrumented");
        let output = &instrumented.output;
        let stride = output.stride as usize;
        let mut bytes = vec![0u8; POSTTES_COUNTER_BYTES as usize + stride * 2];
        bytes[0..4].copy_from_slice(&2u32.to_le_bytes());
        for ordinal in 0..2usize {
            let base = POSTTES_COUNTER_BYTES as usize + ordinal * stride;
            bytes[base..base + 4].copy_from_slice(&(ordinal as u32 * 3).to_le_bytes());
            for component in 0..3usize {
                let start = base + output.tesscoord_offset as usize + component * 4;
                let value = [0.5f32, 0.25, 0.25][component];
                bytes[start..start + 4].copy_from_slice(&value.to_le_bytes());
            }
            let position = output
                .slot
                .iter()
                .find(|slot| slot.name == "position")
                .expect("position slot");
            let start = base + position.offset as usize;
            for (component, value) in [ordinal as f32, 1.0, 0.0, 1.0].iter().enumerate() {
                bytes[start + component * 4..start + component * 4 + 4]
                    .copy_from_slice(&value.to_le_bytes());
            }
        }
        let records = decode_tess_records(output, &bytes);
        assert_eq!(records.len(), 2);
        assert_eq!(records[1].patch, 3);
        assert_eq!(records[0].tesscoord[0], 0.5);
        let position_index = output
            .slot
            .iter()
            .position(|slot| slot.name == "position")
            .expect("position slot");
        assert_eq!(records[1].values[position_index][0], 1.0);
    }
}
