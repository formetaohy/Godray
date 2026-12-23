use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::error::{Error, Result};
use crate::interface::{MeshBuiltIn, ScalarKind, ScalarType, Topology};
use crate::layout::LayoutType;
use crate::meshout::{
    LeafKind, MESH_COUNTS_OFFSET, MESH_HEADER_BYTES, MeshOutput, OutputLeaf, OutputSlot,
    TASK_COUNTS_OFFSET, TASK_PAYLOAD_OFFSET, TaskOutput,
};
use crate::trace::TraceStage;

use super::{
    TokenKind, choose_buffer_index, collect_structs, find_function, find_matching, lex,
    msl_type_layout, param_has,
};

#[derive(Clone, Debug)]
pub struct MeshTemplate {
    pub vertex_type: String,
    pub primitive_type: String,
    pub max_vertices: u32,
    pub max_primitives: u32,
    pub topology: Topology,
}

#[derive(Clone, Debug)]
pub struct InstrumentedMeshOutput {
    pub source: String,
    pub output: MeshOutput,
    pub buffer_index: u32,
}

#[derive(Clone, Debug)]
pub struct InstrumentedObjectOutput {
    pub source: String,
    pub output: TaskOutput,
    pub buffer_index: u32,
}

fn align16(value: u32) -> Result<u32> {
    value
        .div_ceil(16)
        .checked_mul(16)
        .ok_or(Error::LayoutOverflow)
}

fn statement_semicolon(
    source: &str,
    tokens: &[super::Token],
    start: usize,
    end: usize,
) -> Option<usize> {
    let mut angle = 0i32;
    let mut index = start;
    while index < end {
        match tokens[index].text(source) {
            "<" => angle += 1,
            ">" => angle -= 1,
            ";" if angle <= 0 => return Some(index),
            "{" | "}" if angle <= 0 => return None,
            _ => {}
        }
        index += 1;
    }
    None
}

fn parse_mesh_template(
    source: &str,
    tokens: &[super::Token],
    start: usize,
    end: usize,
) -> Result<Option<MeshTemplate>> {
    let mut open = None;
    for index in start..end {
        let text = tokens[index].text(source);
        if tokens[index].kind == TokenKind::Ident
            && text == "mesh"
            && tokens
                .get(index + 1)
                .is_some_and(|token| token.text(source) == "<")
        {
            open = Some(index + 1);
            break;
        }
        if matches!(text, ";" | "(" | ")") {
            return Ok(None);
        }
    }
    let Some(open) = open else {
        return Ok(None);
    };
    let close = find_matching(source, tokens, open, "<", ">")
        .ok_or(Error::MslMalformed("unterminated mesh template arguments"))?;
    if close >= end {
        return Ok(None);
    }
    let mut arguments: Vec<Vec<usize>> = Vec::new();
    let mut current = Vec::new();
    let mut depth = 0i32;
    let mut paren = 0i32;
    for (offset, token) in tokens[open + 1..close].iter().enumerate() {
        let index = open + 1 + offset;
        match token.text(source) {
            "<" => depth += 1,
            ">" => depth -= 1,
            "(" => paren += 1,
            ")" => paren -= 1,
            "," if depth == 0 && paren == 0 => {
                arguments.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(index);
    }
    arguments.push(current);
    if arguments.len() != 5 {
        return Err(Error::MslUnsupported(
            "metal::mesh template must carry vertex type, primitive type, counts and topology"
                .to_owned(),
        ));
    }
    let text_of = |group: &[usize]| -> String {
        group
            .iter()
            .map(|index| tokens[*index].text(source))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let vertex_type = normalize_type_name(&text_of(&arguments[0]));
    let primitive_type = normalize_type_name(&text_of(&arguments[1]));
    let parse_count = |text: String, what: &str| -> Result<u32> {
        let cleaned = text.trim().trim_end_matches(['u', 'U']).replace('_', "");
        cleaned.parse::<u32>().map_err(|_| {
            Error::MslUnsupported(format!(
                "mesh template {what} count {text} is not a literal"
            ))
        })
    };
    let max_vertices = parse_count(text_of(&arguments[2]), "vertex")?;
    let max_primitives = parse_count(text_of(&arguments[3]), "primitive")?;
    if max_vertices == 0 || max_primitives == 0 || max_vertices > 1024 || max_primitives > 1024 {
        return Err(Error::MslUnsupported(format!(
            "mesh template counts {max_vertices}/{max_primitives} exceed supported bounds"
        )));
    }
    let topology_text = text_of(&arguments[4]);
    let topology = if topology_text.ends_with("triangle") {
        Topology::Triangle
    } else if topology_text.ends_with("line") {
        Topology::Line
    } else if topology_text.ends_with("point") {
        Topology::Point
    } else {
        return Err(Error::MslUnsupported(format!(
            "mesh template topology {topology_text} is not point, line or triangle"
        )));
    };
    Ok(Some(MeshTemplate {
        vertex_type,
        primitive_type,
        max_vertices,
        max_primitives,
        topology,
    }))
}

fn normalize_type_name(text: &str) -> String {
    text.split_whitespace()
        .filter(|token| {
            !matches!(
                *token,
                "const" | "metal" | "::" | "struct" | "object_data" | "volatile" | "&" | "*"
            )
        })
        .collect()
}

pub(crate) fn collect_mesh_aliases(
    source: &str,
    tokens: &[super::Token],
) -> Result<BTreeMap<String, MeshTemplate>> {
    let mut aliases = BTreeMap::new();
    let mut index = 0usize;
    while index < tokens.len() {
        let text = tokens[index].text(source);
        if tokens[index].kind == TokenKind::Ident && matches!(text, "using" | "typedef") {
            let Some(semicolon) = statement_semicolon(source, tokens, index, tokens.len()) else {
                index += 1;
                continue;
            };
            let name = if text == "using" {
                let has_equal = (index + 1..semicolon).any(|at| tokens[at].text(source) == "=");
                if !has_equal {
                    index = semicolon + 1;
                    continue;
                }
                tokens
                    .get(index + 1)
                    .filter(|token| token.kind == TokenKind::Ident)
                    .map(|token| token.text(source).to_owned())
            } else {
                tokens
                    .get(semicolon - 1)
                    .filter(|token| token.kind == TokenKind::Ident)
                    .map(|token| token.text(source).to_owned())
            };
            if let Some(name) = name
                && let Some(template) = parse_mesh_template(source, tokens, index + 1, semicolon)?
            {
                aliases.insert(name, template);
            }
            index = semicolon + 1;
            continue;
        }
        index += 1;
    }
    Ok(aliases)
}

fn mesh_template_of_param(
    source: &str,
    tokens: &[super::Token],
    type_indices: &[usize],
    aliases: &BTreeMap<String, MeshTemplate>,
) -> Result<Option<MeshTemplate>> {
    for index in type_indices {
        let text = tokens[*index].text(source);
        if tokens[*index].kind == TokenKind::Ident {
            if let Some(template) = aliases.get(text) {
                return Ok(Some(template.clone()));
            }
            if text == "mesh"
                && tokens
                    .get(*index + 1)
                    .is_some_and(|token| token.text(source) == "<")
            {
                let end = type_indices.last().copied().unwrap_or(*index) + 1;
                return parse_mesh_template(source, tokens, *index, end);
            }
        }
    }
    Ok(None)
}

fn built_in_of_member(attribute: &str) -> Option<MeshBuiltIn> {
    Some(match attribute {
        "position" => MeshBuiltIn::Position,
        "point_size" => MeshBuiltIn::PointSize,
        "clip_distance" => MeshBuiltIn::ClipDistance,
        "render_target_array_index" => MeshBuiltIn::Layer,
        "viewport_array_index" => MeshBuiltIn::ViewportIndex,
        "primitive_id" => MeshBuiltIn::PrimitiveId,
        "primitive_culled" => MeshBuiltIn::CullPrimitive,
        "shading_rate" => MeshBuiltIn::PrimitiveShadingRate,
        _ => return None,
    })
}

#[derive(Clone, Debug)]
struct Piece {
    scalar: ScalarType,
    count: u32,
    access: Vec<String>,
}

fn flatten_pieces(ty: &LayoutType, access: &str, out: &mut Vec<Piece>) -> Result<()> {
    let letters = ["x", "y", "z", "w"];
    match ty {
        LayoutType::Scalar(scalar) => out.push(Piece {
            scalar: *scalar,
            count: 1,
            access: vec![access.to_owned()],
        }),
        LayoutType::Vector { scalar, count } => out.push(Piece {
            scalar: *scalar,
            count: *count,
            access: (0..*count)
                .map(|component| match letters.get(component as usize) {
                    Some(letter) => format!("{access}.{letter}"),
                    None => format!("{access}[{component}]"),
                })
                .collect(),
        }),
        LayoutType::Matrix {
            scalar,
            rows,
            columns,
            ..
        } => {
            for column in 0..*columns {
                out.push(Piece {
                    scalar: *scalar,
                    count: *rows,
                    access: (0..*rows)
                        .map(|row| format!("{access}[{column}][{row}]"))
                        .collect(),
                });
            }
        }
        LayoutType::Array {
            element, length, ..
        } => {
            let length = length.ok_or(Error::MslUnsupported(
                "mesh output array has no constant length".to_owned(),
            ))?;
            for index in 0..length {
                flatten_pieces(element, &format!("{access}[{index}]"), out)?;
            }
        }
        LayoutType::Struct { members, .. } => {
            for member in members {
                flatten_pieces(&member.ty, &format!("{access}.{}", member.name), out)?;
            }
        }
        LayoutType::Padded { inner, .. } => flatten_pieces(inner, access, out)?,
        LayoutType::BlockScaled { .. } => {
            return Err(Error::MslUnsupported(
                "mesh output field type is block scaled and cannot be mirrored".to_owned(),
            ));
        }
        LayoutType::Opaque { name, .. } => {
            return Err(Error::MslUnsupported(format!(
                "mesh output field type {name} is opaque and cannot be mirrored"
            )));
        }
    }
    Ok(())
}

fn emit_scalar_write(
    out: &mut String,
    buffer: &str,
    byte_expression: &str,
    scalar: ScalarType,
    access: &str,
    tag: &mut usize,
) -> Result<()> {
    let wide_tag = *tag;
    *tag += 1;
    let bytes = scalar.size().max(1);
    let bits_expression = match (scalar.kind, scalar.width) {
        (ScalarKind::Bool, _) => format!("metal::uint(({access}) ? 1u : 0u)"),
        (ScalarKind::Float, 16) => {
            format!("metal::uint(as_type<metal::ushort>((half)({access})))")
        }
        (ScalarKind::BFloat16, _) => {
            format!("metal::uint(as_type<metal::ushort>((bfloat)({access})))")
        }
        (ScalarKind::Float, 32) => format!("as_type<metal::uint>((float)({access}))"),
        (ScalarKind::Float, 64) => format!("as_type<metal::ulong>((double)({access}))"),
        (ScalarKind::SignedInt, 64) | (ScalarKind::UnsignedInt, 64) => {
            format!("(metal::ulong)({access})")
        }
        (ScalarKind::SignedInt, 8 | 16 | 32) => format!("(metal::uint)((int)({access}))"),
        (ScalarKind::UnsignedInt, 8 | 16 | 32) => format!("(metal::uint)({access})"),
        (kind, width) => {
            return Err(Error::MslUnsupported(format!(
                "mesh output scalar {kind:?} width {width} cannot be mirrored"
            )));
        }
    };
    let width = if scalar.kind == ScalarKind::Bool {
        32
    } else {
        scalar.width
    };
    let _ = writeln!(
        out,
        "    metal::ulong __godray_bits{wide_tag} = (metal::ulong)({bits_expression});"
    );
    let total_bytes = width.div_ceil(8).max(1);
    let emit_bytes = bytes.min(total_bytes.max(bytes));
    for byte in 0..emit_bytes {
        let _ = writeln!(
            out,
            "    {buffer}[{byte_expression} + {byte}u] = metal::uchar((__godray_bits{wide_tag} >> {}u) & 0xffu);",
            byte * 8
        );
    }
    Ok(())
}

struct FieldSlot {
    name: String,
    built_in: Option<MeshBuiltIn>,
    pieces: Vec<Piece>,
}

fn struct_slots(
    type_name: &str,
    access_prefix: &str,
    structs: &BTreeMap<String, Vec<super::StructField>>,
) -> Result<Vec<FieldSlot>> {
    let fields = structs.get(type_name).ok_or_else(|| {
        Error::MslUnsupported(format!(
            "mesh output struct {type_name} is not defined in the shader source"
        ))
    })?;
    let mut slots = Vec::new();
    for field in fields {
        if !field.valid {
            return Err(Error::MslUnsupported(format!(
                "mesh output field {} of {type_name} has an unsupported declaration",
                field.name
            )));
        }
        let mut visiting = BTreeSet::new();
        let mut layout = msl_type_layout(&field.type_tokens, structs, &mut visiting, 0)
            .ok_or_else(|| {
                Error::MslUnsupported(format!(
                    "mesh output field {} of {type_name} has no static layout",
                    field.name
                ))
            })?;
        if let Some(length) = field.array {
            let stride = layout
                .size()
                .div_ceil(layout.align().max(1))
                .checked_mul(layout.align().max(1))
                .ok_or(Error::LayoutOverflow)?;
            layout = LayoutType::Array {
                element: Box::new(layout),
                length: Some(length),
                stride,
            };
        }
        let access = format!("{access_prefix}.{}", field.name);
        let mut pieces = Vec::new();
        flatten_pieces(&layout, &access, &mut pieces)?;
        if pieces.is_empty() {
            continue;
        }
        let built_in = field
            .attributes
            .iter()
            .find_map(|attribute| built_in_of_member(&attribute.name));
        slots.push(FieldSlot {
            name: field.name.clone(),
            built_in,
            pieces,
        });
    }
    Ok(slots)
}

fn assign_slots(
    fields: &[FieldSlot],
    cursor: &mut u32,
    array_length: u32,
    start_variable: u32,
) -> Result<Vec<OutputSlot>> {
    let mut slots = Vec::new();
    for (slot_index, field) in fields.iter().enumerate() {
        let mut inner = 0u32;
        let mut leaf = Vec::new();
        for piece in &field.pieces {
            let scalar_size = piece.scalar.size().max(1);
            inner = inner
                .div_ceil(scalar_size)
                .checked_mul(scalar_size)
                .ok_or(Error::LayoutOverflow)?;
            let leaf_offset = inner;
            let kind = if piece.count == 1 {
                LeafKind::Scalar(piece.scalar)
            } else {
                LeafKind::Vector {
                    scalar: piece.scalar,
                    count: piece.count,
                }
            };
            leaf.push(OutputLeaf {
                path: Vec::new(),
                offset: leaf_offset,
                kind,
                member_built_in: None,
            });
            inner = inner
                .checked_add(
                    scalar_size
                        .checked_mul(piece.count)
                        .ok_or(Error::LayoutOverflow)?,
                )
                .ok_or(Error::LayoutOverflow)?;
        }
        let stride = align16(inner)?.max(16);
        let offset = align16(*cursor)?;
        *cursor = offset
            .checked_add(
                stride
                    .checked_mul(array_length)
                    .ok_or(Error::LayoutOverflow)?,
            )
            .ok_or(Error::LayoutOverflow)?;
        slots.push(OutputSlot {
            variable: start_variable + slot_index as u32,
            name: field.name.clone(),
            location: None,
            component: None,
            built_in: field.built_in,
            flat: false,
            offset,
            stride,
            array_length,
            leaf,
        });
    }
    Ok(slots)
}

fn split_call_arguments(
    source: &str,
    tokens: &[super::Token],
    open: usize,
    close: usize,
) -> Result<Vec<String>> {
    let mut arguments: Vec<Vec<usize>> = Vec::new();
    let mut current = Vec::new();
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut brace = 0i32;
    for (offset, token) in tokens[open + 1..close].iter().enumerate() {
        let index = open + 1 + offset;
        match token.text(source) {
            "(" => paren += 1,
            ")" => paren -= 1,
            "[" => bracket += 1,
            "]" => bracket -= 1,
            "{" => brace += 1,
            "}" => brace -= 1,
            "," if paren == 0 && bracket == 0 && brace == 0 => {
                arguments.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(index);
    }
    arguments.push(current);
    let mut result = Vec::new();
    for group in arguments {
        if group.is_empty() {
            continue;
        }
        let start = tokens[group[0]].start;
        let end = tokens[*group.last().expect("non empty")].end;
        result.push(source[start..end].trim().to_owned());
    }
    Ok(result)
}

fn statement_end(source: &str, tokens: &[super::Token], start: usize, end: usize) -> Result<usize> {
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut brace = 0i32;
    let mut index = start;
    while index < end {
        match tokens[index].text(source) {
            "(" => paren += 1,
            ")" => paren -= 1,
            "[" => bracket += 1,
            "]" => bracket -= 1,
            "{" => brace += 1,
            "}" => {
                if brace == 0 && paren == 0 && bracket == 0 {
                    break;
                }
                brace -= 1;
            }
            ";" if paren == 0 && bracket == 0 && brace == 0 => return Ok(index),
            _ => {}
        }
        index += 1;
    }
    Err(Error::MslMalformed("statement misses a semicolon"))
}

fn choose_reserved_buffer(found: &super::FoundFunction, reserved_buffers: &[u32]) -> Result<u32> {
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
    choose_buffer_index(&used)
}

fn apply_edits(
    source: &str,
    mut edits: Vec<(usize, usize, String)>,
    malformed: &'static str,
) -> Result<String> {
    edits.sort_by_key(|(offset, length, _)| (*offset, *length));
    let mut deduped: Vec<(usize, usize, String)> = Vec::new();
    for event in edits {
        if let Some((last_offset, last_length, _)) = deduped.last()
            && event.0 == *last_offset
            && event.1 == *last_length
        {
            let (_, _, last_text) = deduped.last_mut().expect("checked");
            last_text.push_str(&event.2);
            continue;
        }
        deduped.push(event);
    }
    let mut output = String::with_capacity(source.len() + 8192);
    let mut cursor = 0usize;
    for (offset, length, text) in deduped {
        if offset < cursor {
            return Err(Error::MslMalformed(malformed));
        }
        output.push_str(&source[cursor..offset]);
        output.push_str(&text);
        cursor = offset + length;
    }
    output.push_str(&source[cursor..]);
    Ok(output)
}

fn param_insertion(found: &super::FoundFunction, tokens: &[super::Token]) -> usize {
    tokens[found.param_close].start
}

pub fn instrument_mesh_output(
    source: &str,
    function: &str,
    reserved_buffers: &[u32],
    options: &super::CompileOptions,
) -> Result<InstrumentedMeshOutput> {
    let processed = super::preprocess::preprocess(source, options)?;
    let source = processed.as_ref();
    let tokens = lex(source)?;
    let aliases = collect_mesh_aliases(source, &tokens)?;
    let structs = collect_structs(source, &tokens)?;
    let reflection_structs: BTreeMap<String, Vec<super::StructField>> = structs
        .iter()
        .map(|(name, def)| (name.clone(), def.fields.clone()))
        .collect();
    let found = find_function(source, &tokens, function, TraceStage::Mesh)?;
    let mut mesh_param = None;
    for param in &found.params {
        if param
            .attributes
            .iter()
            .any(|attribute| attribute.name == "payload")
        {
            continue;
        }
        if let Some(template) =
            mesh_template_of_param(source, &tokens, &param.type_indices, &aliases)?
        {
            if mesh_param.is_some() {
                return Err(Error::MslUnsupported(format!(
                    "mesh function {function} carries multiple mesh output parameters"
                )));
            }
            mesh_param = Some((param.name.clone(), template));
        }
    }
    let Some((mesh_name, template)) = mesh_param else {
        return Err(Error::MslUnsupported(format!(
            "mesh function {function} has no metal::mesh output parameter"
        )));
    };
    let vertex_fields = struct_slots(
        &template.vertex_type,
        "__godray_vertex_value",
        &reflection_structs,
    )?;
    if vertex_fields.is_empty() {
        return Err(Error::MslUnsupported(format!(
            "mesh vertex type {} has no mirrorable fields",
            template.vertex_type
        )));
    }
    let primitive_fields = struct_slots(
        &template.primitive_type,
        "__godray_primitive_value",
        &reflection_structs,
    )?;
    let indices_per_primitive = template.topology.indices_per_primitive();
    let total_indices = template
        .max_primitives
        .checked_mul(indices_per_primitive)
        .ok_or(Error::LayoutOverflow)?;
    let indices_bytes = align16(total_indices.checked_mul(4).ok_or(Error::LayoutOverflow)?)?;
    let mut cursor = MESH_HEADER_BYTES
        .checked_add(indices_bytes)
        .ok_or(Error::LayoutOverflow)?;
    let vertex_data_offset = cursor;
    let vertex_slot = assign_slots(&vertex_fields, &mut cursor, template.max_vertices, 0)?;
    let primitive_data_offset = cursor;
    let primitive_slot = assign_slots(
        &primitive_fields,
        &mut cursor,
        template.max_primitives,
        vertex_slot.len() as u32,
    )?;
    let meshlet_stride = align16(cursor)?;
    let index_stride = align16(
        indices_per_primitive
            .checked_mul(4)
            .ok_or(Error::LayoutOverflow)?,
    )?;
    let index_leaf = vec![OutputLeaf {
        path: Vec::new(),
        offset: 0,
        kind: LeafKind::Vector {
            scalar: ScalarType {
                kind: ScalarKind::UnsignedInt,
                width: 32,
            },
            count: indices_per_primitive,
        },
        member_built_in: None,
    }];
    let index_built_in = match template.topology {
        Topology::Point => MeshBuiltIn::PrimitivePointIndices,
        Topology::Line => MeshBuiltIn::PrimitiveLineIndices,
        Topology::Triangle => MeshBuiltIn::PrimitiveTriangleIndices,
    };
    let index_slot = Some(OutputSlot {
        variable: (vertex_slot.len() + primitive_slot.len()) as u32,
        name: "indices".to_owned(),
        location: None,
        component: None,
        built_in: Some(index_built_in),
        flat: true,
        offset: MESH_HEADER_BYTES,
        stride: index_stride,
        array_length: template.max_primitives,
        leaf: index_leaf,
    });
    let output = MeshOutput {
        meshlet_stride,
        counts_offset: MESH_COUNTS_OFFSET,
        indices_offset: MESH_HEADER_BYTES,
        indices_bytes,
        vertex_data_offset,
        primitive_data_offset,
        indices_per_primitive,
        max_vertices: template.max_vertices,
        max_primitives: template.max_primitives,
        vertex_slot: vertex_slot.clone(),
        primitive_slot: primitive_slot.clone(),
        index_slot,
        spec_id: 0,
    };
    let buffer_index = choose_reserved_buffer(&found, reserved_buffers)?;
    let mut added_params = vec![format!(
        "device metal::uchar* __godray_mesh_buffer [[buffer({buffer_index})]]"
    )];
    let origin_expr = match found
        .params
        .iter()
        .find(|param| param_has(param, "threadgroup_position_in_grid").is_some())
    {
        Some(param) => param.name.clone(),
        None => {
            let name = "__godray_mesh_grid_pos".to_owned();
            added_params.push(format!(
                "metal::uint3 {name} [[threadgroup_position_in_grid]]"
            ));
            name
        }
    };
    let dim_expr = match found
        .params
        .iter()
        .find(|param| param_has(param, "threadgroups_per_grid").is_some())
    {
        Some(param) => param.name.clone(),
        None => {
            let name = "__godray_mesh_grid_dim".to_owned();
            added_params.push(format!("metal::uint3 {name} [[threadgroups_per_grid]]"));
            name
        }
    };
    let bytes_per_meshlet = meshlet_stride;
    let prelude = format!(
        "\nmetal::uint __godray_meshlet = ({origin_expr}.z * {dim_expr}.y + {origin_expr}.y) * {dim_expr}.x + {origin_expr}.x;\nmetal::uint __godray_base = __godray_meshlet * {bytes_per_meshlet}u;\n"
    );
    let mut edits: Vec<(usize, usize, String)> = vec![
        (0, 0, "#include <metal_stdlib>\n".to_owned()),
        (
            param_insertion(&found, &tokens),
            0,
            format!(", {}", added_params.join(", ")),
        ),
        (tokens[found.body_open].end, 0, prelude),
    ];
    let mut tag = 0usize;
    let mut mirror_writes = 0usize;
    let mut index = found.body_open + 1;
    while index < found.body_close {
        if tokens[index].kind != TokenKind::Ident || tokens[index].text(source) != mesh_name {
            index += 1;
            continue;
        }
        let next = tokens.get(index + 1).map(|token| token.text(source));
        if next != Some(".") {
            return Err(Error::MslUnsupported(format!(
                "mesh object {mesh_name} escapes into uninstrumentable dataflow"
            )));
        }
        let method_index = index + 2;
        let Some(method) = tokens
            .get(method_index)
            .filter(|token| token.kind == TokenKind::Ident)
            .map(|token| token.text(source).to_owned())
        else {
            return Err(Error::MslUnsupported(format!(
                "mesh object {mesh_name} member access cannot be mirrored"
            )));
        };
        let open = method_index + 1;
        if matches!(
            method.as_str(),
            "vertex_count" | "primitive_count" | "vertex" | "primitive" | "index"
        ) && tokens
            .get(open)
            .is_none_or(|token| token.text(source) != "(")
        {
            return Err(Error::MslUnsupported(format!(
                "mesh object method {method} reads are fine but member syntax is unsupported"
            )));
        }
        if !tokens
            .get(open)
            .is_some_and(|token| token.text(source) == "(")
        {
            return Err(Error::MslUnsupported(format!(
                "mesh object {mesh_name}.{method} is not a mirrored method call"
            )));
        }
        let close = find_matching(source, &tokens, open, "(", ")")
            .ok_or(Error::MslMalformed("unterminated mesh method call"))?;
        let arguments = split_call_arguments(source, &tokens, open, close)?;
        let semicolon = statement_end(source, &tokens, index, found.body_close)?;
        match method.as_str() {
            "set_vertex" => {
                if arguments.len() != 2 {
                    return Err(Error::MslUnsupported(
                        "mesh set_vertex expects an index and a value".to_owned(),
                    ));
                }
                let mut mirror = String::new();
                let index_expr = format!("metal::uint({})", arguments[0]);
                emit_struct_writes(
                    &mut mirror,
                    &vertex_fields,
                    &vertex_slot,
                    &index_expr,
                    &arguments[1],
                    "__godray_vertex_value",
                    &mut tag,
                )?;
                edits.push((tokens[semicolon].end, 0, mirror));
                mirror_writes += 1;
            }
            "set_primitive" => {
                if arguments.len() != 2 {
                    return Err(Error::MslUnsupported(
                        "mesh set_primitive expects an index and a value".to_owned(),
                    ));
                }
                if primitive_fields.is_empty() {
                    index = close + 1;
                    continue;
                }
                let mut mirror = String::new();
                let index_expr = format!("metal::uint({})", arguments[0]);
                emit_struct_writes(
                    &mut mirror,
                    &primitive_fields,
                    &primitive_slot,
                    &index_expr,
                    &arguments[1],
                    "__godray_primitive_value",
                    &mut tag,
                )?;
                edits.push((tokens[semicolon].end, 0, mirror));
                mirror_writes += 1;
            }
            "set_index" => {
                if arguments.len() != 2 {
                    return Err(Error::MslUnsupported(
                        "mesh set_index expects an index and a value".to_owned(),
                    ));
                }
                let mut mirror = String::new();
                let idx = format!("metal::uint({})", arguments[0]);
                let primitive_stride_bytes = index_stride;
                let base_byte = format!(
                    "__godray_base + {}u + (({idx}) / {}u) * {}u + (({idx}) % {}u) * 4u",
                    MESH_HEADER_BYTES,
                    indices_per_primitive,
                    primitive_stride_bytes,
                    indices_per_primitive,
                );
                let bits_tag = tag;
                tag += 1;
                let _ = writeln!(
                    mirror,
                    "    metal::uint __godray_bits{bits_tag} = (metal::uint)({});",
                    arguments[1]
                );
                for byte in 0..4u32 {
                    let _ = writeln!(
                        mirror,
                        "    __godray_mesh_buffer[{base_byte} + {byte}u] = metal::uchar((__godray_bits{bits_tag} >> {}u) & 0xffu);",
                        byte * 8
                    );
                }
                edits.push((tokens[semicolon].end, 0, mirror));
                mirror_writes += 1;
            }
            "set_vertex_count" => {
                if arguments.len() != 1 {
                    return Err(Error::MslUnsupported(
                        "mesh set_vertex_count expects a count".to_owned(),
                    ));
                }
                let mut mirror = String::new();
                emit_count_write(&mut mirror, MESH_COUNTS_OFFSET, &arguments[0], &mut tag)?;
                edits.push((tokens[semicolon].end, 0, mirror));
                mirror_writes += 1;
            }
            "set_primitive_count" => {
                if arguments.len() != 1 {
                    return Err(Error::MslUnsupported(
                        "mesh set_primitive_count expects a count".to_owned(),
                    ));
                }
                let mut mirror = String::new();
                emit_count_write(&mut mirror, MESH_COUNTS_OFFSET + 4, &arguments[0], &mut tag)?;
                edits.push((tokens[semicolon].end, 0, mirror));
                mirror_writes += 1;
            }
            "vertex_count" | "primitive_count" => {}
            other => {
                return Err(Error::MslUnsupported(format!(
                    "mesh object method {other} cannot be mirrored"
                )));
            }
        }
        index = close + 1;
    }
    if mirror_writes == 0 {
        return Err(Error::MslUnsupported(format!(
            "mesh function {function} never writes its mesh output"
        )));
    }
    let output_source = apply_edits(source, edits, "overlapping mesh output edits")?;
    Ok(InstrumentedMeshOutput {
        source: output_source,
        output,
        buffer_index,
    })
}

fn emit_struct_writes(
    mirror: &mut String,
    fields: &[FieldSlot],
    slots: &[OutputSlot],
    index_expr: &str,
    value: &str,
    access_prefix: &str,
    tag: &mut usize,
) -> Result<()> {
    let temp_tag = *tag;
    *tag += 1;
    let temp = format!("__godray_value{temp_tag}");
    let _ = writeln!(mirror, "    {{ auto {temp} = ({value});");
    for (slot_position, field) in fields.iter().enumerate() {
        let slot = &slots[slot_position];
        let base = format!(
            "__godray_base + {}u + ({index_expr}) * {}u",
            slot.offset, slot.stride
        );
        for (leaf_index, piece) in field.pieces.iter().enumerate() {
            let leaf = &slot.leaf[leaf_index];
            for (component, component_access) in piece.access.iter().enumerate() {
                let byte = format!(
                    "{base} + {}u",
                    leaf.offset + component as u32 * piece.scalar.size().max(1)
                );
                let access = component_access.replacen(access_prefix, &temp, 1);
                emit_scalar_write(
                    mirror,
                    "__godray_mesh_buffer",
                    &byte,
                    piece.scalar,
                    &access,
                    tag,
                )?;
            }
        }
    }
    let _ = writeln!(mirror, "    }}");
    Ok(())
}

fn piece_member_path(accesses: &[String]) -> String {
    let Some(first) = accesses.first() else {
        return String::new();
    };
    let mut prefix = first.clone();
    for access in &accesses[1..] {
        let mut length = 0usize;
        for (a, b) in prefix.bytes().zip(access.bytes()) {
            if a != b {
                break;
            }
            length += 1;
        }
        prefix.truncate(length);
    }
    while prefix.ends_with('.') {
        prefix.pop();
    }
    prefix
}

fn emit_count_write(mirror: &mut String, offset: u32, value: &str, tag: &mut usize) -> Result<()> {
    let bits_tag = *tag;
    *tag += 1;
    let _ = writeln!(
        mirror,
        "    metal::uint __godray_bits{bits_tag} = (metal::uint)({value});"
    );
    for byte in 0..4u32 {
        let _ = writeln!(
            mirror,
            "    __godray_mesh_buffer[__godray_base + {}u] = metal::uchar((__godray_bits{bits_tag} >> {}u) & 0xffu);",
            offset + byte,
            byte * 8
        );
    }
    Ok(())
}

pub fn instrument_object_output(
    source: &str,
    function: &str,
    reserved_buffers: &[u32],
    options: &super::CompileOptions,
) -> Result<InstrumentedObjectOutput> {
    let processed = super::preprocess::preprocess(source, options)?;
    let source = processed.as_ref();
    let tokens = lex(source)?;
    let structs = collect_structs(source, &tokens)?;
    let reflection_structs: BTreeMap<String, Vec<super::StructField>> = structs
        .iter()
        .map(|(name, def)| (name.clone(), def.fields.clone()))
        .collect();
    let found = find_function(source, &tokens, function, TraceStage::Object)?;
    let grid_param = found
        .params
        .iter()
        .find(|param| {
            param
                .type_indices
                .iter()
                .any(|index| tokens[*index].text(source) == "mesh_grid_properties")
        })
        .ok_or_else(|| {
            Error::MslUnsupported(format!(
                "object function {function} has no mesh_grid_properties parameter"
            ))
        })?;
    let payload_param = found
        .params
        .iter()
        .find(|param| param_has(param, "payload").is_some());
    let mut payload_pieces: Vec<(OutputLeaf, Vec<String>, ScalarType)> = Vec::new();
    let mut payload_bytes = 0u32;
    if let Some(param) = payload_param {
        let type_tokens: Vec<String> = param
            .type_indices
            .iter()
            .map(|index| tokens[*index].text(source).to_owned())
            .collect();
        let normalized = normalize_type_name(&type_tokens.join(" "));
        if !reflection_structs.contains_key(&normalized) {
            return Err(Error::MslUnsupported(format!(
                "object payload type {normalized} is not a struct defined in the shader source"
            )));
        }
        let mut visiting = BTreeSet::new();
        let layout = msl_type_layout(&type_tokens, &reflection_structs, &mut visiting, 0)
            .ok_or_else(|| {
                Error::MslUnsupported(format!(
                    "object payload type {normalized} has no static layout"
                ))
            })?;
        let mut pieces = Vec::new();
        flatten_pieces(&layout, &param.name, &mut pieces)?;
        let mut inner = 0u32;
        for piece in pieces {
            let scalar_size = piece.scalar.size().max(1);
            inner = inner
                .div_ceil(scalar_size)
                .checked_mul(scalar_size)
                .ok_or(Error::LayoutOverflow)?;
            let kind = if piece.count == 1 {
                LeafKind::Scalar(piece.scalar)
            } else {
                LeafKind::Vector {
                    scalar: piece.scalar,
                    count: piece.count,
                }
            };
            let leaf = OutputLeaf {
                path: Vec::new(),
                offset: inner,
                kind,
                member_built_in: None,
            };
            inner = inner
                .checked_add(
                    scalar_size
                        .checked_mul(piece.count)
                        .ok_or(Error::LayoutOverflow)?,
                )
                .ok_or(Error::LayoutOverflow)?;
            payload_pieces.push((leaf, piece.access, piece.scalar));
        }
        payload_bytes = align16(inner.max(1))?;
        if payload_bytes > 16384 {
            return Err(Error::MslUnsupported(format!(
                "object payload of {payload_bytes} bytes exceeds the 16 KiB platform limit"
            )));
        }
    }
    let payload_leaf: Vec<OutputLeaf> = payload_pieces
        .iter()
        .map(|(leaf, _, _)| leaf.clone())
        .collect();
    let slot_stride = align16(
        TASK_PAYLOAD_OFFSET
            .checked_add(payload_bytes.max(16))
            .ok_or(Error::LayoutOverflow)?,
    )?;
    let output = TaskOutput {
        slot_stride,
        counts_offset: TASK_COUNTS_OFFSET,
        payload_offset: TASK_PAYLOAD_OFFSET,
        payload_bytes,
        payload_leaf,
        spec_id: 0,
    };
    let buffer_index = choose_reserved_buffer(&found, reserved_buffers)?;
    let mut added_params = vec![format!(
        "device metal::uchar* __godray_mesh_buffer [[buffer({buffer_index})]]"
    )];
    let origin_expr = match found
        .params
        .iter()
        .find(|param| param_has(param, "threadgroup_position_in_grid").is_some())
    {
        Some(param) => param.name.clone(),
        None => {
            let name = "__godray_object_grid_pos".to_owned();
            added_params.push(format!(
                "metal::uint3 {name} [[threadgroup_position_in_grid]]"
            ));
            name
        }
    };
    let dim_expr = match found
        .params
        .iter()
        .find(|param| param_has(param, "threadgroups_per_grid").is_some())
    {
        Some(param) => param.name.clone(),
        None => {
            let name = "__godray_object_grid_dim".to_owned();
            added_params.push(format!("metal::uint3 {name} [[threadgroups_per_grid]]"));
            name
        }
    };
    let words_per_slot = slot_stride;
    let prelude = format!(
        "\nmetal::uint __godray_object_slot = ({origin_expr}.z * {dim_expr}.y + {origin_expr}.y) * {dim_expr}.x + {origin_expr}.x;\nmetal::uint __godray_base = __godray_object_slot * {words_per_slot}u;\n"
    );
    let mut edits: Vec<(usize, usize, String)> = vec![
        (0, 0, "#include <metal_stdlib>\n".to_owned()),
        (
            param_insertion(&found, &tokens),
            0,
            format!(", {}", added_params.join(", ")),
        ),
        (tokens[found.body_open].end, 0, prelude),
    ];
    let mut tag = 0usize;
    let mut index = found.body_open + 1;
    let grid_name = grid_param.name.clone();
    let payload_name = payload_param.map(|param| param.name.clone());
    let mut grid_writes = 0usize;
    while index < found.body_close {
        if tokens[index].kind != TokenKind::Ident {
            index += 1;
            continue;
        }
        let text = tokens[index].text(source).to_owned();
        if text == grid_name {
            let next = tokens.get(index + 1).map(|token| token.text(source));
            if next != Some(".") {
                return Err(Error::MslUnsupported(format!(
                    "mesh grid properties {grid_name} escapes into uninstrumentable dataflow"
                )));
            }
            let method_index = index + 2;
            let Some(method) = tokens
                .get(method_index)
                .filter(|token| token.kind == TokenKind::Ident)
                .map(|token| token.text(source).to_owned())
            else {
                return Err(Error::MslUnsupported(format!(
                    "mesh grid properties {grid_name} member access cannot be mirrored"
                )));
            };
            let open = method_index + 1;
            if !tokens
                .get(open)
                .is_some_and(|token| token.text(source) == "(")
            {
                index = method_index + 1;
                continue;
            }
            let close = find_matching(source, &tokens, open, "(", ")")
                .ok_or(Error::MslMalformed("unterminated grid properties call"))?;
            if method == "set_threadgroups_per_grid" {
                let arguments = split_call_arguments(source, &tokens, open, close)?;
                if arguments.len() != 1 {
                    return Err(Error::MslUnsupported(
                        "set_threadgroups_per_grid expects a uint3".to_owned(),
                    ));
                }
                let semicolon = statement_end(source, &tokens, index, found.body_close)?;
                let mut mirror = String::new();
                let temp_tag = tag;
                tag += 1;
                let temp = format!("__godray_grid{temp_tag}");
                let _ = writeln!(
                    mirror,
                    "    {{ metal::uint3 {temp} = (metal::uint3)({});",
                    arguments[0]
                );
                for axis in 0..3u32 {
                    let component = ["x", "y", "z"][axis as usize];
                    let bits_tag = tag;
                    tag += 1;
                    let _ = writeln!(
                        mirror,
                        "    metal::uint __godray_bits{bits_tag} = (metal::uint)({temp}.{component});"
                    );
                    for byte in 0..4u32 {
                        let _ = writeln!(
                            mirror,
                            "    __godray_mesh_buffer[__godray_base + {}u] = metal::uchar((__godray_bits{bits_tag} >> {}u) & 0xffu);",
                            TASK_COUNTS_OFFSET + axis * 4 + byte,
                            byte * 8
                        );
                    }
                }
                let _ = writeln!(mirror, "    }}");
                edits.push((tokens[semicolon].end, 0, mirror));
                grid_writes += 1;
            }
            index = close + 1;
            continue;
        }
        if let Some(payload) = &payload_name
            && text == *payload
        {
            let next = tokens.get(index + 1).map(|token| token.text(source));
            match next {
                Some("=") => {
                    let semicolon = statement_end(source, &tokens, index, found.body_close)?;
                    let value_start = tokens[index + 2].start;
                    let value_end = tokens[semicolon].start;
                    let value = source[value_start..value_end].trim().to_owned();
                    let mut mirror = String::new();
                    let temp_tag = tag;
                    tag += 1;
                    let temp = format!("__godray_payload{temp_tag}");
                    let _ = writeln!(mirror, "    {{ auto {temp} = ({value});");
                    for (leaf, accesses, scalar) in &payload_pieces {
                        for (component, access) in accesses.iter().enumerate() {
                            let byte = format!(
                                "__godray_base + {}u",
                                TASK_PAYLOAD_OFFSET
                                    + leaf.offset
                                    + component as u32 * scalar.size().max(1)
                            );
                            let access = access.replacen(payload.as_str(), &temp, 1);
                            emit_scalar_write(
                                &mut mirror,
                                "__godray_mesh_buffer",
                                &byte,
                                *scalar,
                                &access,
                                &mut tag,
                            )?;
                        }
                    }
                    let _ = writeln!(mirror, "    }}");
                    edits.push((tokens[semicolon].end, 0, mirror));
                    index = semicolon + 1;
                    continue;
                }
                Some(".") => {
                    let mut depth = 0i32;
                    let mut scan = index;
                    let mut assign = None;
                    let mut terminal = None;
                    while scan < found.body_close {
                        let token_text = tokens[scan].text(source);
                        match token_text {
                            "(" | "[" | "{" => depth += 1,
                            ")" | "]" | "}" => depth -= 1,
                            "=" if depth == 0 => {
                                assign = Some(scan);
                                break;
                            }
                            ";" if depth == 0 => {
                                terminal = Some(scan);
                                break;
                            }
                            _ => {}
                        }
                        scan += 1;
                    }
                    let Some(assign_index) = assign else {
                        if terminal.is_some() {
                            index += 1;
                            continue;
                        }
                        index += 1;
                        continue;
                    };
                    let semicolon = statement_end(source, &tokens, index, found.body_close)?;
                    let target_start = tokens[index].start;
                    let target_end = tokens[assign_index].start;
                    let target = source[target_start..target_end].trim().to_owned();
                    let member_path = target
                        .strip_prefix(payload.as_str())
                        .and_then(|rest| rest.strip_prefix('.'))
                        .ok_or(Error::MslMalformed("payload member target malformed"))?
                        .to_owned();
                    let value_start = tokens[assign_index + 1].start;
                    let value_end = tokens[semicolon].start;
                    let value = source[value_start..value_end].trim().to_owned();
                    let mut mirror = String::new();
                    let mut matched = false;
                    let temp_tag = tag;
                    tag += 1;
                    let temp = format!("__godray_member{temp_tag}");
                    let mut opened = false;
                    for (leaf, accesses, scalar) in &payload_pieces {
                        let piece_path = piece_member_path(accesses);
                        let leaf_member = piece_path
                            .strip_prefix(&format!("{payload}."))
                            .unwrap_or(piece_path.as_str())
                            .to_owned();
                        let exact = leaf_member == member_path;
                        let nested = leaf_member
                            .strip_prefix(&member_path)
                            .is_some_and(|rest| rest.starts_with('.') || rest.starts_with('['));
                        if !exact && !nested {
                            continue;
                        }
                        matched = true;
                        if !opened {
                            opened = true;
                            let _ = writeln!(mirror, "    {{ auto {temp} = ({value});");
                        }
                        for (component, access) in accesses.iter().enumerate() {
                            let _ = component;
                            let relative = access[piece_path.len()..].to_owned();
                            let prefix = if exact {
                                String::new()
                            } else {
                                leaf_member[member_path.len()..].to_owned()
                            };
                            let byte = format!(
                                "__godray_base + {}u",
                                TASK_PAYLOAD_OFFSET
                                    + leaf.offset
                                    + component as u32 * scalar.size().max(1)
                            );
                            emit_scalar_write(
                                &mut mirror,
                                "__godray_mesh_buffer",
                                &byte,
                                *scalar,
                                &format!("{temp}{prefix}{relative}"),
                                &mut tag,
                            )?;
                        }
                    }
                    if opened {
                        let _ = writeln!(mirror, "    }}");
                    }
                    if !matched {
                        return Err(Error::MslUnsupported(format!(
                            "object payload member {member_path} is composite; assign leaf fields or the whole payload"
                        )));
                    }
                    edits.push((tokens[semicolon].end, 0, mirror));
                    index = semicolon + 1;
                    continue;
                }
                Some("[") => {
                    return Err(Error::MslUnsupported(
                        "object payload indexed writes cannot be mirrored; assign named members"
                            .to_owned(),
                    ));
                }
                _ => {
                    index += 1;
                    continue;
                }
            }
        }
        index += 1;
    }
    if grid_writes == 0 {
        return Err(Error::MslUnsupported(format!(
            "object function {function} never calls set_threadgroups_per_grid"
        )));
    }
    let output_source = apply_edits(source, edits, "overlapping object output edits")?;
    Ok(InstrumentedObjectOutput {
        source: output_source,
        output,
        buffer_index,
    })
}
