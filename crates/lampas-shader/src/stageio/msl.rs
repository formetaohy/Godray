use std::collections::BTreeMap;

use super::{StageColumn, StageIo, vector_format};
use crate::error::{Error, Result};
use crate::interface::ScalarKind;
use crate::msl::{
    Attribute, CompileOptions, FoundFunction, Param, StructField, Token, TokenKind,
    collect_reflection_structs, find_function, is_qualifier, lex, param_has,
    preprocess::preprocess, scalar_and_components,
};
use crate::trace::TraceStage;

fn attribute<'a>(attributes: &'a [Attribute], name: &str) -> Option<&'a Attribute> {
    attributes.iter().find(|attribute| attribute.name == name)
}

fn builtin_of(name: &str) -> Option<String> {
    Some(
        match name {
            "position" => "Position",
            "point_size" => "PointSize",
            "clip_distance" => "ClipDistance",
            "cull_distance" => "CullDistance",
            "primitive_id" => "PrimitiveId",
            "primitive_culled" => "CullPrimitive",
            "render_target_array_index" => "Layer",
            "viewport_array_index" => "ViewportIndex",
            "vertex_id" => "VertexId",
            "instance_id" => "InstanceId",
            "base_vertex" => "BaseVertex",
            "base_instance" => "BaseInstance",
            "sample_id" => "SampleId",
            "sample_mask" => "SampleMask",
            "thread_position_in_grid" => "ThreadPositionInGrid",
            "thread_position_in_threadgroup" => "ThreadPositionInThreadgroup",
            "threadgroup_position_in_grid" => "ThreadgroupPositionInGrid",
            "thread_index_in_threadgroup" => "ThreadIndexInThreadgroup",
            "threadgroups_per_grid" => "ThreadgroupsPerGrid",
            "threads_per_threadgroup" => "ThreadsPerThreadgroup",
            "thread_index_in_simdgroup" => "ThreadIndexInSimdgroup",
            "simdgroup_index_in_threadgroup" => "SimdgroupIndexInThreadgroup",
            "threads_per_simdgroup" => "ThreadsPerSimdgroup",
            "simdgroups_per_threadgroup" => "SimdgroupsPerThreadgroup",
            "threadgroup_grid" => "ThreadgroupGrid",
            "border_color" => "BorderColor",
            _ => return None,
        }
        .to_owned(),
    )
}

fn source_scalar_label(scalar: crate::msl::SourceScalar) -> (&'static str, ScalarKind, u32) {
    use crate::msl::SourceScalar;
    match scalar {
        SourceScalar::Bool => ("bool", ScalarKind::Bool, 32),
        SourceScalar::SignedInt => ("int", ScalarKind::SignedInt, 32),
        SourceScalar::UnsignedInt => ("uint", ScalarKind::UnsignedInt, 32),
        SourceScalar::Float => ("float", ScalarKind::Float, 32),
        SourceScalar::Half => ("half", ScalarKind::Float, 16),
        SourceScalar::BFloat => ("bfloat16", ScalarKind::BFloat16, 16),
        SourceScalar::Long => ("int64", ScalarKind::SignedInt, 64),
        SourceScalar::Ulong => ("uint64", ScalarKind::UnsignedInt, 64),
    }
}

fn type_format(tokens: &[String]) -> Option<(String, u8)> {
    if tokens.iter().any(|token| token == "vec") {
        let scalar_name = tokens
            .iter()
            .find(|token| scalar_and_components(token).is_some())?;
        let value = scalar_and_components(scalar_name)?;
        let count = tokens
            .iter()
            .skip_while(|token| scalar_and_components(token).is_none())
            .skip(1)
            .find_map(|token| token.parse::<u32>().ok())
            .unwrap_or(value.components);
        let (_, kind, width) = source_scalar_label(value.scalar);
        return Some((vector_format(kind, width, count), count.min(4) as u8));
    }
    let token = tokens
        .iter()
        .rev()
        .find(|token| scalar_and_components(token).is_some())?;
    let value = scalar_and_components(token)?;
    let (_, kind, width) = source_scalar_label(value.scalar);
    Some((
        vector_format(kind, width, value.components),
        value.components.min(4) as u8,
    ))
}

fn type_name_of_tokens(tokens: &[String]) -> Option<String> {
    tokens
        .iter()
        .rev()
        .find(|token| {
            !is_qualifier(token)
                && !matches!(
                    token.as_str(),
                    "metal" | "*" | "&" | "&&" | "," | "::" | "{" | "}" | "(" | ")"
                )
                && token != &"unsigned"
                && token != &"signed"
        })
        .cloned()
}

fn type_name_of_indices(source: &str, tokens: &[Token], indices: &[usize]) -> Option<String> {
    indices
        .iter()
        .rev()
        .filter_map(|index| {
            let token = tokens[*index];
            if token.kind != TokenKind::Ident {
                return None;
            }
            let text = token.text(source);
            (!is_qualifier(text) && text != "metal").then(|| text.to_owned())
        })
        .find(|name| name != "unsigned" && name != "signed")
}

fn tokens_of_indices(source: &str, tokens: &[Token], indices: &[usize]) -> Vec<String> {
    indices
        .iter()
        .map(|index| tokens[*index].text(source).to_owned())
        .collect()
}

fn struct_columns(
    structs: &BTreeMap<String, Vec<StructField>>,
    name: &str,
    depth: u32,
) -> Vec<StageColumn> {
    if depth > 8 {
        return Vec::new();
    }
    let Some(fields) = structs.get(name) else {
        return Vec::new();
    };
    let mut columns = Vec::new();
    for field in fields {
        if !field.valid {
            continue;
        }
        if field.array.is_none()
            && let Some(nested) = type_name_of_tokens(&field.type_tokens)
            && structs.contains_key(&nested)
        {
            for mut column in struct_columns(structs, &nested, depth + 1) {
                column.name = format!("{}.{}", field.name, column.name);
                columns.push(column);
            }
            continue;
        }
        let (format, components) = type_format(&field.type_tokens).unwrap_or_else(|| {
            let fallback =
                type_name_of_tokens(&field.type_tokens).unwrap_or_else(|| "unknown".to_owned());
            (fallback, 0)
        });
        let builtin = field
            .attributes
            .iter()
            .find_map(|attribute| builtin_of(&attribute.name));
        let location = if builtin.is_some() {
            None
        } else {
            attribute(&field.attributes, "attribute")
                .or_else(|| attribute(&field.attributes, "user"))
                .and_then(|attribute| attribute.numbers.first().copied())
        };
        let flat = attribute(&field.attributes, "flat").is_some()
            || field.type_tokens.iter().any(|token| token == "flat");
        columns.push(StageColumn {
            name: field.name.clone(),
            semantic: None,
            location,
            component: None,
            format,
            builtin,
            components,
            array: field.array,
            patch: false,
            per_primitive: false,
            flat,
        });
    }
    columns
}

fn mesh_alias_types(source: &str, tokens: &[Token]) -> BTreeMap<String, (String, String)> {
    let mut aliases = BTreeMap::new();
    let mut index = 0usize;
    while index + 3 < tokens.len() {
        if tokens[index].kind == TokenKind::Ident
            && tokens[index].text(source) == "using"
            && tokens[index + 1].kind == TokenKind::Ident
            && tokens[index + 2].text(source) == "="
        {
            let alias = tokens[index + 1].text(source).to_owned();
            let mut cursor = index + 3;
            while cursor < tokens.len() && tokens[cursor].text(source) != "<" {
                if tokens[cursor].text(source) == ";" {
                    break;
                }
                cursor += 1;
            }
            if cursor < tokens.len() && tokens[cursor].text(source) == "<" {
                let open = cursor;
                let mut depth = 0i32;
                let mut groups: Vec<Vec<String>> = Vec::new();
                let mut current = Vec::new();
                let mut inner_angle = 0i32;
                while cursor < tokens.len() {
                    let text = tokens[cursor].text(source);
                    if text == "<" {
                        if depth > 0 {
                            inner_angle += 1;
                        }
                        depth += 1;
                        if depth == 1 {
                            cursor += 1;
                            continue;
                        }
                    } else if text == ">" {
                        inner_angle -= 1;
                        depth -= 1;
                        if depth == 0 {
                            if !current.is_empty() {
                                groups.push(std::mem::take(&mut current));
                            }
                            break;
                        }
                    } else if text == "," && depth == 1 && inner_angle <= 0 {
                        groups.push(std::mem::take(&mut current));
                        cursor += 1;
                        continue;
                    }
                    if depth >= 1 && cursor > open {
                        current.push(text.to_owned());
                    }
                    cursor += 1;
                }
                if groups.len() >= 2
                    && let (Some(vertex), Some(primitive)) = (
                        type_name_of_tokens(&groups[0]),
                        type_name_of_tokens(&groups[1]),
                    )
                {
                    aliases.insert(alias, (vertex, primitive));
                }
            }
        }
        index += 1;
    }
    aliases
}

fn find_function_any(
    source: &str,
    tokens: &[Token],
    function: &str,
) -> Result<Option<FoundFunction>> {
    for stage in [
        TraceStage::Vertex,
        TraceStage::Fragment,
        TraceStage::Compute,
        TraceStage::Object,
        TraceStage::Mesh,
    ] {
        match find_function(source, tokens, function, stage) {
            Ok(value) => return Ok(Some(value)),
            Err(Error::MslMalformed(message)) => return Err(Error::MslMalformed(message)),
            Err(Error::MslUnsupported(_)) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(None)
}

fn append_columns(target: &mut Vec<StageColumn>, columns: Vec<StageColumn>) -> Result<()> {
    for column in columns {
        StageColumn::push(target, column)?;
    }
    Ok(())
}

fn parameter_columns(source: &str, tokens: &[Token], param: &Param) -> Vec<StageColumn> {
    let type_texts = tokens_of_indices(source, tokens, &param.type_indices);
    let Some((format, components)) = type_format(&type_texts) else {
        return Vec::new();
    };
    let builtin = param
        .attributes
        .iter()
        .find_map(|attribute| builtin_of(&attribute.name))
        .or_else(|| {
            param
                .attributes
                .iter()
                .find(|attribute| {
                    !matches!(
                        attribute.name.as_str(),
                        "buffer"
                            | "texture"
                            | "sampler"
                            | "stage_in"
                            | "payload"
                            | "position"
                            | "threadgroup"
                            | "raster_order_group"
                    )
                })
                .and_then(|attribute| builtin_of(&attribute.name))
        });
    let Some(builtin) = builtin else {
        return Vec::new();
    };
    vec![StageColumn {
        name: param.name.clone(),
        semantic: None,
        location: None,
        component: None,
        format,
        builtin: Some(builtin),
        components,
        array: None,
        patch: false,
        per_primitive: false,
        flat: false,
    }]
}

#[allow(clippy::too_many_arguments)]
fn build_io(
    source: &str,
    tokens: &[Token],
    found: &FoundFunction,
    structs: &BTreeMap<String, Vec<StructField>>,
    aliases: &BTreeMap<String, (String, String)>,
) -> Result<StageIo> {
    let mut io = StageIo::default();
    for param in &found.params {
        if param_has(param, "stage_in").is_some() {
            if let Some(type_name) = type_name_of_indices(source, tokens, &param.type_indices) {
                append_columns(&mut io.inputs, struct_columns(structs, &type_name, 0))?;
            }
            continue;
        }
        if param_has(param, "payload").is_some() {
            if let Some(type_name) = type_name_of_indices(source, tokens, &param.type_indices) {
                let columns = struct_columns(structs, &type_name, 0);
                if found.qualifier == TraceStage::Object {
                    append_columns(&mut io.outputs, columns)?;
                } else {
                    append_columns(&mut io.inputs, columns)?;
                }
            }
            continue;
        }
        if let Some(type_name) = type_name_of_indices(source, tokens, &param.type_indices)
            && let Some((vertex, primitive)) = aliases.get(&type_name)
        {
            let mut vertex_columns = struct_columns(structs, vertex, 0);
            for column in &mut vertex_columns {
                column.per_primitive = false;
            }
            append_columns(&mut io.outputs, vertex_columns)?;
            let mut primitive_columns = struct_columns(structs, primitive, 0);
            for column in &mut primitive_columns {
                column.per_primitive = true;
            }
            append_columns(&mut io.outputs, primitive_columns)?;
            continue;
        }
        if param_has(param, "buffer").is_none()
            && param_has(param, "texture").is_none()
            && param_has(param, "sampler").is_none()
            && param_has(param, "threadgroup").is_none()
        {
            append_columns(&mut io.inputs, parameter_columns(source, tokens, param))?;
        }
    }
    let return_tokens = tokens_of_indices(source, tokens, &found.return_indices);
    if let Some(type_name) = type_name_of_tokens(&return_tokens) {
        if structs.contains_key(&type_name) {
            append_columns(&mut io.outputs, struct_columns(structs, &type_name, 0))?;
        } else if let Some((format, components)) = type_format(&return_tokens) {
            StageColumn::push(
                &mut io.outputs,
                StageColumn {
                    name: "return".to_owned(),
                    semantic: None,
                    location: None,
                    component: None,
                    format,
                    builtin: None,
                    components,
                    array: None,
                    patch: false,
                    per_primitive: false,
                    flat: false,
                },
            )?;
        }
    }
    Ok(io)
}

pub fn msl(source: &str, function: &str, options: &CompileOptions) -> Result<Option<StageIo>> {
    let processed = preprocess(source, options)?;
    let source = processed.as_ref();
    let tokens = lex(source)?;
    let Some(found) = find_function_any(source, &tokens, function)? else {
        return Ok(None);
    };
    let structs = collect_reflection_structs(source, &tokens)?;
    let aliases = mesh_alias_types(source, &tokens);
    build_io(source, &tokens, &found, &structs, &aliases).map(Some)
}
