use std::collections::{BTreeMap, BTreeSet};

use crate::access::{Binding, BindingAccess, BindingClass};
use crate::access_trace::{KIND_BINDING, MAX_CAPACITY, access_flags, class_code, stage_code};
use crate::error::{Error, Result};
use crate::trace::TraceStage;

use super::access::{increments_lvalue, lvalue_assignment_operator};
use super::counts::parse_blocks;
use super::{
    CompileOptions, Param, Token, TokenKind, choose_buffer_index, find_function, find_matching,
    lex, param_has,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub function: String,
    pub stage: TraceStage,
    pub capacity: u32,
    pub reserved_buffers: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct Instrumented {
    pub source: String,
    pub buffer_index: u32,
    pub sites: usize,
    pub unresolved: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArrayShape {
    Scalar,
    Fixed(u32),
    Unknown,
}

struct BindingParam {
    name: String,
    binding: Binding,
    array: ArrayShape,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Site {
    class: BindingClass,
    access: BindingAccess,
    binding: u32,
    element: String,
}

fn number_token(text: &str) -> Option<u32> {
    text.trim_end_matches(['u', 'U', 'l', 'L'])
        .parse::<u32>()
        .ok()
}

fn array_shape(source: &str, tokens: &[Token], param: &Param) -> ArrayShape {
    let texts: Vec<&str> = param
        .type_indices
        .iter()
        .map(|index| tokens[*index].text(source))
        .collect();
    if let Some(position) = texts.iter().position(|text| *text == "array") {
        let Some(open) = texts
            .iter()
            .enumerate()
            .skip(position + 1)
            .find(|(_, text)| **text == "<")
            .map(|(index, _)| index)
        else {
            return ArrayShape::Unknown;
        };
        let mut depth = 0i32;
        for (index, text) in texts.iter().enumerate().skip(open) {
            match *text {
                "<" => depth += 1,
                ">" => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                "," if depth == 1 => {
                    let count = texts.get(index + 1).and_then(|text| number_token(text));
                    return count.map_or(ArrayShape::Unknown, ArrayShape::Fixed);
                }
                _ => {}
            }
        }
        return ArrayShape::Unknown;
    }
    if let Some(open) = texts.iter().position(|text| *text == "[") {
        return match (texts.get(open + 1).copied(), texts.get(open + 2).copied()) {
            (Some(number), Some("]")) => {
                number_token(number).map_or(ArrayShape::Unknown, ArrayShape::Fixed)
            }
            _ => ArrayShape::Unknown,
        };
    }
    ArrayShape::Scalar
}

fn binding_params(source: &str, tokens: &[Token], params: &[Param]) -> Vec<BindingParam> {
    let mut bindings = Vec::new();
    for param in params {
        if let Some(attribute) = param_has(param, "buffer") {
            let index = attribute.numbers.first().copied().unwrap_or(0);
            bindings.push(BindingParam {
                name: param.name.clone(),
                binding: Binding::new(BindingClass::Buffer, 0, index),
                array: ArrayShape::Scalar,
            });
        } else if let Some(attribute) = param_has(param, "texture") {
            let index = attribute.numbers.first().copied().unwrap_or(0);
            bindings.push(BindingParam {
                name: param.name.clone(),
                binding: Binding::new(BindingClass::Texture, 0, index),
                array: array_shape(source, tokens, param),
            });
        }
    }
    bindings
}

fn is_write_method(method: &str) -> bool {
    matches!(method, "write" | "store") || method.starts_with("atomic_store")
}

fn is_read_write_method(method: &str) -> bool {
    method.starts_with("atomic_exchange") || method.starts_with("atomic_fetch")
}

fn passed_as_argument(source: &str, tokens: &[Token], index: usize, start: usize) -> bool {
    index > start && matches!(tokens[index - 1].text(source), "(" | "," | "&")
}

fn classify_texture(
    source: &str,
    tokens: &[Token],
    index: usize,
    end: usize,
    start: usize,
    param: &BindingParam,
    unresolved: &mut bool,
) -> Option<Site> {
    let mut cursor = index + 1;
    let element = match param.array {
        ArrayShape::Scalar => "0u".to_owned(),
        ArrayShape::Unknown => {
            *unresolved = true;
            return None;
        }
        ArrayShape::Fixed(_) => {
            if cursor >= end || tokens[cursor].text(source) != "[" {
                *unresolved = true;
                return None;
            }
            let Some(close) = find_matching(source, tokens, cursor, "[", "]") else {
                *unresolved = true;
                return None;
            };
            if close > end || close <= cursor + 1 {
                *unresolved = true;
                return None;
            }
            let expression = source[tokens[cursor + 1].start..tokens[close - 1].end].trim();
            cursor = close + 1;
            format!("metal::uint({expression})")
        }
    };
    if cursor >= end || !matches!(tokens[cursor].text(source), "." | "->") {
        if passed_as_argument(source, tokens, index, start) {
            *unresolved = true;
            return None;
        }
        return Some(Site {
            class: BindingClass::Texture,
            access: BindingAccess::from_bools(true, false),
            binding: param.binding.binding,
            element,
        });
    }
    let Some(method) = tokens
        .get(cursor + 1)
        .filter(|_| cursor + 1 < end)
        .map(|token| token.text(source))
    else {
        *unresolved = true;
        return None;
    };
    let access = if is_write_method(method) {
        BindingAccess::from_bools(false, true)
    } else if is_read_write_method(method) {
        BindingAccess::from_bools(true, true)
    } else {
        BindingAccess::from_bools(true, false)
    };
    Some(Site {
        class: BindingClass::Texture,
        access,
        binding: param.binding.binding,
        element,
    })
}

fn classify_buffer(
    source: &str,
    tokens: &[Token],
    index: usize,
    start: usize,
    end: usize,
    param: &BindingParam,
    unresolved: &mut bool,
) -> Option<Site> {
    if passed_as_argument(source, tokens, index, start) {
        *unresolved = true;
        return None;
    }
    let access =
        if let Some(operator) = lvalue_assignment_operator(source, tokens, index, start, end) {
            BindingAccess::from_bools(operator != "=", true)
        } else if increments_lvalue(source, tokens, index, start, end) {
            BindingAccess::from_bools(true, true)
        } else {
            BindingAccess::from_bools(true, false)
        };
    Some(Site {
        class: BindingClass::Buffer,
        access,
        binding: param.binding.binding,
        element: "0u".to_owned(),
    })
}

fn helper_source(capacity: u32) -> String {
    format!(
        "#include <metal_stdlib>\nnamespace __lampas_access_trace {{\ninline void record(device metal::uint* buffer, metal::uint stage, metal::uint class_id, metal::uint flags, metal::uint binding, metal::uint element) {{\n  device metal::atomic_uint* counter = reinterpret_cast<device metal::atomic_uint*>(buffer);\n  metal::uint slot = metal::atomic_fetch_add_explicit(counter, 1u, metal::memory_order_relaxed);\n  metal::uint index = slot < {capacity}u ? slot : {capacity}u;\n  device metal::uint* record = buffer + {header}u + index * {record}u;\n  record[0] = {kind}u;\n  record[1] = flags;\n  record[2] = stage;\n  record[3] = class_id;\n  record[4] = 0u;\n  record[5] = binding;\n  record[6] = element;\n  record[7] = 0u;\n}}\n}}\n",
        header = crate::access_trace::HEADER_BYTES / 4,
        record = crate::access_trace::RECORD_BYTES / 4,
        kind = KIND_BINDING,
    )
}

pub fn instrument(source: &str, config: &Config, options: &CompileOptions) -> Result<Instrumented> {
    if config.capacity == 0 || config.capacity > MAX_CAPACITY {
        return Err(Error::AccessTraceCapacity {
            capacity: config.capacity,
            max: MAX_CAPACITY,
        });
    }
    if !matches!(
        config.stage,
        TraceStage::Vertex
            | TraceStage::Fragment
            | TraceStage::Compute
            | TraceStage::Object
            | TraceStage::Mesh
            | TraceStage::Tile
    ) {
        return Err(Error::MslUnsupported(format!(
            "Metal shader access trace does not support {} shaders",
            config.stage.name()
        )));
    }
    let processed = super::preprocess::preprocess(source, options)?;
    let source = processed.as_ref();
    let tokens = lex(source)?;
    let found = find_function(source, &tokens, &config.function, config.stage)?;
    if found.has_void_only {
        return Err(Error::MslUnsupported(
            "entry function has a void parameter list".to_owned(),
        ));
    }
    let bindings = binding_params(source, &tokens, &found.params);
    if bindings.is_empty() {
        return Ok(Instrumented {
            source: source.to_owned(),
            buffer_index: 0,
            sites: 0,
            unresolved: false,
        });
    }
    let mut names: BTreeMap<&str, &BindingParam> = BTreeMap::new();
    for binding in &bindings {
        names.insert(binding.name.as_str(), binding);
    }
    let parsed = parse_blocks(source, &tokens, found.body_open, found.body_close)?;
    let mut unresolved = false;
    let mut statement_sites: Vec<(usize, Vec<Site>)> = Vec::new();
    let mut covered = BTreeSet::new();
    let mut total_sites = 0usize;
    for block in &parsed.blocks {
        for &(start, end) in &block.spans {
            covered.extend(start..end.min(tokens.len()));
            let header = tokens
                .get(start)
                .map(|token| token.text(source))
                .unwrap_or_default();
            let mut sites = BTreeSet::new();
            for index in start..end.min(tokens.len()) {
                if tokens[index].kind != TokenKind::Ident {
                    continue;
                }
                let name = tokens[index].text(source);
                let Some(param) = names.get(name) else {
                    continue;
                };
                if index > 0 && matches!(tokens[index - 1].text(source), "." | "->") {
                    continue;
                }
                if header == "for" {
                    unresolved = true;
                    break;
                }
                let site = match param.binding.class {
                    BindingClass::Buffer => {
                        classify_buffer(source, &tokens, index, start, end, param, &mut unresolved)
                    }
                    BindingClass::Texture => {
                        classify_texture(source, &tokens, index, end, start, param, &mut unresolved)
                    }
                    _ => None,
                };
                if let Some(site) = site {
                    sites.insert(site);
                }
            }
            if unresolved {
                break;
            }
            if !sites.is_empty() {
                total_sites += sites.len();
                statement_sites.push((tokens[start].start, sites.into_iter().collect()));
            }
        }
        if unresolved {
            break;
        }
    }
    if !unresolved {
        for index in found.body_open + 1..found.body_close.min(tokens.len()) {
            if tokens[index].kind != TokenKind::Ident
                || !names.contains_key(tokens[index].text(source))
            {
                continue;
            }
            if index > 0 && matches!(tokens[index - 1].text(source), "." | "->") {
                continue;
            }
            if !covered.contains(&index) {
                unresolved = true;
                break;
            }
        }
    }
    if unresolved {
        return Ok(Instrumented {
            source: source.to_owned(),
            buffer_index: 0,
            sites: 0,
            unresolved: true,
        });
    }
    let mut used = BTreeSet::new();
    for param in &found.params {
        if let Some(attribute) = param_has(param, "buffer")
            && let Some(index) = attribute.numbers.first()
        {
            used.insert(*index);
        }
    }
    used.extend(config.reserved_buffers.iter().copied());
    let buffer_index = choose_buffer_index(&used)?;
    let param = format!("device metal::uint* __lampas_access_buffer [[buffer({buffer_index})]]");
    let param_insertion = if found.params.is_empty() {
        param
    } else {
        format!(", {param}")
    };
    let mut edits: Vec<(usize, u8, String)> = Vec::new();
    edits.push((0, 0, helper_source(config.capacity)));
    edits.push((tokens[found.param_close].start, 0, param_insertion));
    let stage = stage_code(config.stage.shader_stage());
    for (offset, sites) in &statement_sites {
        let mut code = String::new();
        for site in sites {
            code.push_str(&format!(
                "__lampas_access_trace::record(__lampas_access_buffer, {stage}u, {}u, {}u, {}u, {});\n",
                class_code(site.class),
                access_flags(site.access),
                site.binding,
                site.element
            ));
        }
        edits.push((*offset, 1, code));
    }
    for (offset, text) in parsed.wrappers {
        let priority = if text.starts_with('{') { 0 } else { 2 };
        edits.push((offset, priority, text));
    }
    edits.sort_by_key(|edit| (edit.0, edit.1));
    let mut output = String::with_capacity(
        source.len() + edits.iter().map(|(_, _, text)| text.len()).sum::<usize>(),
    );
    let mut cursor = 0usize;
    for (offset, _, text) in edits {
        if offset < cursor {
            return Err(Error::MslMalformed("overlapping instrumentation edits"));
        }
        output.push_str(&source[cursor..offset]);
        output.push_str(&text);
        cursor = offset;
    }
    output.push_str(&source[cursor..]);
    Ok(Instrumented {
        source: output,
        buffer_index,
        sites: total_sites,
        unresolved: false,
    })
}
