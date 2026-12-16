use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::error::{Error, Result};
use crate::interface::{MeshBuiltIn, ScalarKind, ScalarType};
use crate::layout::LayoutType;
use crate::meshout::{LeafKind, OutputLeaf};
use crate::trace::TraceStage;
use crate::vsout::{VertexMapping, VertexOutput, VertexSlot};

use super::{
    TokenKind, choose_buffer_index, collect_structs, find_function, is_qualifier, lex,
    msl_type_layout, param_has,
};

#[derive(Clone, Debug)]
pub struct InstrumentedVertexOutput {
    pub source: String,
    pub output: VertexOutput,
    pub buffer_index: u32,
}

fn align_up(value: u32, alignment: u32) -> Result<u32> {
    value
        .div_ceil(alignment.max(1))
        .checked_mul(alignment.max(1))
        .ok_or(Error::LayoutOverflow)
}

#[derive(Clone, Debug)]
struct Piece {
    scalar: ScalarType,
    access: String,
}

fn flatten_layout(ty: &LayoutType, access: &str, out: &mut Vec<Piece>) -> Result<()> {
    let letters = ["x", "y", "z", "w"];
    match ty {
        LayoutType::Scalar(scalar) => out.push(Piece {
            scalar: *scalar,
            access: access.to_owned(),
        }),
        LayoutType::Vector { scalar, count } => {
            for component in 0..*count {
                out.push(Piece {
                    scalar: *scalar,
                    access: format!("{access}.{}", letters[component as usize]),
                });
            }
        }
        LayoutType::Matrix {
            scalar,
            rows,
            columns,
            ..
        } => {
            for column in 0..*columns {
                for row in 0..*rows {
                    out.push(Piece {
                        scalar: *scalar,
                        access: format!("{access}[{column}][{row}]"),
                    });
                }
            }
        }
        LayoutType::Array {
            element, length, ..
        } => {
            let length = length.ok_or(Error::MslUnsupported(
                "vertex output array has no constant length".to_owned(),
            ))?;
            for index in 0..length {
                flatten_layout(element, &format!("{access}[{index}]"), out)?;
            }
        }
        LayoutType::Struct { members, .. } => {
            for member in members {
                flatten_layout(&member.ty, &format!("{access}.{}", member.name), out)?;
            }
        }
        LayoutType::Padded { inner, .. } => flatten_layout(inner, access, out)?,
        LayoutType::Opaque { name, .. } => {
            return Err(Error::MslUnsupported(format!(
                "vertex output field type {name} is opaque and cannot be mirrored"
            )));
        }
    }
    Ok(())
}

fn built_in_of(attribute: &str) -> Option<MeshBuiltIn> {
    Some(match attribute {
        "position" => MeshBuiltIn::Position,
        "point_size" => MeshBuiltIn::PointSize,
        "clip_distance" => MeshBuiltIn::ClipDistance,
        "render_target_array_index" => MeshBuiltIn::Layer,
        "viewport_array_index" => MeshBuiltIn::ViewportIndex,
        _ => return None,
    })
}

fn emit_piece_writes(
    out: &mut String,
    word: u32,
    scalar: ScalarType,
    access: &str,
    tag: usize,
) -> Result<()> {
    macro_rules! store {
        ($index:expr, $expression:expr) => {{
            let _ = writeln!(
                out,
                "    __lampas_mesh_buffer[__lampas_mesh_base + {}u] = {};",
                $index, $expression
            );
        }};
    }
    match (scalar.kind, scalar.width) {
        (ScalarKind::Bool, _) => {
            store!(word, format!("(({access}) ? 1u : 0u)"));
        }
        (ScalarKind::Float, 16) => {
            store!(
                word,
                format!("metal::uint(as_type<metal::ushort>((half)({access})))")
            );
        }
        (ScalarKind::Float, 32) => {
            store!(word, format!("as_type<metal::uint>((float)({access}))"));
        }
        (ScalarKind::Float, 64) => {
            let _ = writeln!(
                out,
                "    metal::ulong __lampas_mesh_wide{tag} = as_type<metal::ulong>((double)({access}));"
            );
            store!(word, format!("metal::uint(__lampas_mesh_wide{tag})"));
            store!(
                word + 1,
                format!("metal::uint(__lampas_mesh_wide{tag} >> 32u)")
            );
        }
        (ScalarKind::SignedInt, 64) => {
            let _ = writeln!(
                out,
                "    metal::ulong __lampas_mesh_wide{tag} = (metal::ulong)((long)({access}));"
            );
            store!(word, format!("metal::uint(__lampas_mesh_wide{tag})"));
            store!(
                word + 1,
                format!("metal::uint(__lampas_mesh_wide{tag} >> 32u)")
            );
        }
        (ScalarKind::UnsignedInt, 64) => {
            let _ = writeln!(
                out,
                "    metal::ulong __lampas_mesh_wide{tag} = (metal::ulong)({access});"
            );
            store!(word, format!("metal::uint(__lampas_mesh_wide{tag})"));
            store!(
                word + 1,
                format!("metal::uint(__lampas_mesh_wide{tag} >> 32u)")
            );
        }
        (ScalarKind::SignedInt, 8 | 16 | 32) => {
            store!(word, format!("as_type<metal::uint>((int)({access}))"));
        }
        (ScalarKind::UnsignedInt, 8 | 16 | 32) => {
            store!(word, format!("(metal::uint)({access})"));
        }
        (kind, width) => {
            return Err(Error::MslUnsupported(format!(
                "vertex output scalar {} width {width} cannot be mirrored",
                kind_name(kind)
            )));
        }
    }
    Ok(())
}

fn kind_name(kind: ScalarKind) -> &'static str {
    match kind {
        ScalarKind::Float => "float",
        ScalarKind::SignedInt => "signed integer",
        ScalarKind::UnsignedInt => "unsigned integer",
        ScalarKind::Bool => "bool",
    }
}

fn find_returns(
    source: &str,
    tokens: &[super::Token],
    start: usize,
    end: usize,
) -> Vec<(usize, usize)> {
    let mut returns = Vec::new();
    let mut index = start;
    while index < end {
        let is_return = tokens[index].kind == TokenKind::Ident
            && tokens[index].text(source) == "return"
            && index + 1 < end
            && tokens[index + 1].text(source) != ";";
        if is_return {
            let mut cursor = index + 1;
            let mut paren = 0i32;
            let mut bracket = 0i32;
            let mut brace = 0i32;
            let mut semicolon = None;
            while cursor < end {
                match tokens[cursor].text(source) {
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
                    ";" if paren == 0 && bracket == 0 && brace == 0 => {
                        semicolon = Some(cursor);
                        break;
                    }
                    _ => {}
                }
                cursor += 1;
            }
            if let Some(semicolon) = semicolon {
                returns.push((index, semicolon));
                index = semicolon + 1;
                continue;
            }
        }
        index += 1;
    }
    returns
}

pub fn instrument_vertex_output(
    source: &str,
    function: &str,
    mapping: &VertexMapping,
    reserved_buffers: &[u32],
) -> Result<InstrumentedVertexOutput> {
    let tokens = lex(source)?;
    let structs = collect_structs(source, &tokens)?;
    let found = find_function(source, &tokens, function, TraceStage::Vertex)?;
    if found.has_void_only {
        return Err(Error::MslUnsupported(
            "vertex entry function has a void parameter list".to_owned(),
        ));
    }
    let Some((&first_return_token, _)) = found.return_indices.split_first() else {
        return Err(Error::MslUnsupported(format!(
            "vertex function {function} has no resolvable return type"
        )));
    };
    let return_text = source[tokens[first_return_token].start..tokens[found.param_open - 1].start]
        .trim()
        .to_owned();
    if return_text == "void" || return_text.is_empty() {
        return Err(Error::MslUnsupported(format!(
            "vertex function {function} returns void and has no outputs to mirror"
        )));
    }
    let type_tokens: Vec<String> = found
        .return_indices
        .iter()
        .map(|index| tokens[*index].text(source).to_owned())
        .collect();
    let scalar_return = type_tokens
        .iter()
        .filter(|token| !is_qualifier(token))
        .any(|token| super::scalar_and_components(token).is_some());
    let layout = {
        let mut visiting = BTreeSet::new();
        let reflection_structs: std::collections::BTreeMap<String, Vec<super::ReflectionField>> =
            structs
                .iter()
                .map(|(name, def)| (name.clone(), def.fields.clone()))
                .collect();
        msl_type_layout(&type_tokens, &reflection_structs, &mut visiting, 0).ok_or_else(|| {
            Error::MslUnsupported(format!(
                "vertex function {function} return type {return_text} has no static output layout"
            ))
        })?
    };
    struct SlotPlan {
        name: String,
        built_in: Option<MeshBuiltIn>,
        pieces: Vec<Piece>,
    }
    let mut plans: Vec<SlotPlan> = Vec::new();
    match &layout {
        LayoutType::Struct { members, .. } if !scalar_return => {
            let reflection_structs: std::collections::BTreeMap<
                String,
                Vec<super::ReflectionField>,
            > = structs
                .iter()
                .map(|(name, def)| (name.clone(), def.fields.clone()))
                .collect();
            let struct_name = type_tokens
                .iter()
                .filter(|token| !is_qualifier(token))
                .filter(|token| !matches!(token.as_str(), "struct" | "metal" | "::"))
                .find(|token| reflection_structs.contains_key(*token))
                .cloned();
            let fields = struct_name
                .as_ref()
                .and_then(|name| reflection_structs.get(name));
            for member in members {
                let access = format!("__lampas_mesh_out.{}", member.name);
                let mut pieces = Vec::new();
                flatten_layout(&member.ty, &access, &mut pieces)?;
                if pieces.is_empty() {
                    continue;
                }
                let built_in = fields
                    .and_then(|fields| fields.iter().find(|field| field.name == member.name))
                    .and_then(|field| {
                        field
                            .attributes
                            .iter()
                            .find_map(|attribute| built_in_of(&attribute.name))
                    });
                plans.push(SlotPlan {
                    name: member.name.clone(),
                    built_in,
                    pieces,
                });
            }
        }
        LayoutType::Vector { .. } | LayoutType::Scalar(_) => {
            let mut pieces = Vec::new();
            flatten_layout(&layout, "__lampas_mesh_out", &mut pieces)?;
            plans.push(SlotPlan {
                name: "position".to_owned(),
                built_in: Some(MeshBuiltIn::Position),
                pieces,
            });
        }
        _ => {
            return Err(Error::MslUnsupported(format!(
                "vertex function {function} return type {return_text} cannot be mirrored"
            )));
        }
    }
    if plans.is_empty() {
        return Err(Error::MslUnsupported(format!(
            "vertex function {function} returns a struct with no mirrorable fields"
        )));
    }
    let mut slots: Vec<VertexSlot> = Vec::new();
    let mut cursor = 0u32;
    let mut writes: Vec<(u32, ScalarType, String)> = Vec::new();
    for (slot_index, plan) in plans.iter().enumerate() {
        let offset = align_up(cursor, 4)?;
        let mut leaf = Vec::new();
        let mut inner = 0u32;
        for piece in &plan.pieces {
            let width = piece.scalar.size().max(4);
            inner = align_up(inner, width.clamp(1, 4))?;
            let leaf_offset = inner;
            let words = width.div_ceil(4).max(1);
            writes.push((
                (offset + leaf_offset) / 4,
                piece.scalar,
                piece.access.clone(),
            ));
            leaf.push(OutputLeaf {
                path: Vec::new(),
                offset: leaf_offset,
                kind: LeafKind::Scalar(piece.scalar),
                member_built_in: None,
            });
            inner = inner
                .checked_add(words.checked_mul(4).ok_or(Error::LayoutOverflow)?)
                .ok_or(Error::LayoutOverflow)?;
        }
        cursor = offset.checked_add(inner).ok_or(Error::LayoutOverflow)?;
        slots.push(VertexSlot {
            variable: slot_index as u32,
            name: plan.name.clone(),
            location: None,
            component: None,
            built_in: plan.built_in,
            flat: false,
            offset,
            leaf,
        });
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
    let mut added_params = vec![format!(
        "device metal::uint* __lampas_mesh_buffer [[buffer({buffer_index})]]"
    )];
    let vertex_expr = match found
        .params
        .iter()
        .find(|param| param_has(param, "vertex_id").is_some())
    {
        Some(param) => param.name.clone(),
        None => {
            let name = "__lampas_mesh_vertex_id".to_owned();
            added_params.push(format!("metal::uint {name} [[vertex_id]]"));
            name
        }
    };
    let instance_expr = match found
        .params
        .iter()
        .find(|param| param_has(param, "instance_id").is_some())
    {
        Some(param) => param.name.clone(),
        None => {
            let name = "__lampas_mesh_instance_id".to_owned();
            added_params.push(format!("metal::uint {name} [[instance_id]]"));
            name
        }
    };
    let param_insertion = if found.params.is_empty() {
        added_params.join(", ")
    } else {
        format!(", {}", added_params.join(", "))
    };
    let prelude = format!(
        "\nmetal::uint __lampas_mesh_rel_vertex = metal::uint({vertex_expr}) - {}u;\nmetal::uint __lampas_mesh_rel_instance = metal::uint({instance_expr}) - {}u;\nmetal::uint __lampas_mesh_base = (__lampas_mesh_rel_instance * {}u + __lampas_mesh_rel_vertex) * {}u;\n",
        mapping.vertex_base,
        mapping.instance_base,
        mapping.span.max(1),
        stride / 4,
    );
    let mut mirror_body = String::new();
    for (tag, (word, scalar, access)) in writes.iter().enumerate() {
        emit_piece_writes(&mut mirror_body, *word, *scalar, access, tag)?;
    }
    let returns = find_returns(source, &tokens, found.body_open + 1, found.body_close);
    if returns.is_empty() {
        return Err(Error::MslUnsupported(format!(
            "vertex function {function} never returns its output"
        )));
    }
    let mut edits: Vec<(usize, usize, String)> = vec![
        (0, 0, "#include <metal_stdlib>\n".to_owned()),
        (tokens[found.param_close].start, 0, param_insertion),
        (tokens[found.body_open].end, 0, prelude),
    ];
    for (start, semicolon) in &returns {
        let value_start = tokens[*start + 1].start;
        let value_end = tokens[*semicolon].start;
        let value = source[value_start..value_end].trim().to_owned();
        let mut code = String::from("{\n");
        let _ = writeln!(code, "{return_text} __lampas_mesh_out = {value};");
        code.push_str(&mirror_body);
        code.push_str("return __lampas_mesh_out;\n}");
        edits.push((
            tokens[*start].start,
            tokens[*semicolon].end - tokens[*start].start,
            code,
        ));
    }
    edits.sort_by_key(|(offset, length, _)| (*offset, *length));
    let mut deduped: Vec<(usize, usize, String)> = Vec::new();
    for event in edits {
        if let Some((last_offset, last_length, _)) = deduped.last()
            && event.0 == *last_offset
            && event.1 == *last_length
        {
            continue;
        }
        deduped.push(event);
    }
    let mut output_source = String::with_capacity(source.len() + 4096);
    let mut cursor_byte = 0usize;
    for (offset, length, text) in deduped {
        if offset < cursor_byte {
            return Err(Error::MslMalformed("overlapping mesh output edits"));
        }
        output_source.push_str(&source[cursor_byte..offset]);
        output_source.push_str(&text);
        cursor_byte = offset + length;
    }
    output_source.push_str(&source[cursor_byte..]);
    Ok(InstrumentedVertexOutput {
        source: output_source,
        output: VertexOutput {
            stride,
            slot: slots,
            spec_id: 0,
        },
        buffer_index,
    })
}
