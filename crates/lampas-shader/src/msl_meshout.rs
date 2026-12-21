use std::collections::BTreeMap;
use std::collections::BTreeSet;

use crate::error::{Error, Result};
use crate::interface::{MeshBuiltIn, ScalarKind, ScalarType};
use crate::meshout::{LeafKind, OutputLeaf};
use crate::msl::{
    Attribute, CompileOptions, StructDef, StructField, TokenKind, choose_buffer_index,
    collect_structs, find_function, lex, param_expression, param_has,
};
use crate::trace::TraceStage;
use crate::vsout::{VertexMapping, VertexOutput, VertexSlot};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Shape {
    Scalar(ScalarType),
    Vector {
        scalar: ScalarType,
        count: u32,
    },
    Matrix {
        scalar: ScalarType,
        columns: u32,
        rows: u32,
    },
}

impl Shape {
    fn scalar(self) -> ScalarType {
        match self {
            Shape::Scalar(scalar) | Shape::Vector { scalar, .. } | Shape::Matrix { scalar, .. } => {
                scalar
            }
        }
    }
}

#[derive(Clone)]
enum OutType {
    Shape(Shape),
    Array { element: Box<OutType>, length: u32 },
    Struct { fields: Vec<StructField> },
}

#[derive(Clone, Debug)]
pub struct InstrumentedOutput {
    pub source: String,
    pub output: VertexOutput,
    pub buffer_index: u32,
}

#[derive(Clone, Debug)]
pub struct MeshExportConfig {
    pub function: String,
    pub span: u32,
    pub vertex_base: u32,
    pub instance_base: u32,
    pub reserved_buffers: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct MeshExportInstrumented {
    pub source: String,
    pub output: VertexOutput,
    pub buffer_index: u32,
}

pub fn instrument_vertex_export(
    source: &str,
    config: &MeshExportConfig,
    options: &CompileOptions,
) -> Result<MeshExportInstrumented> {
    let instrumented = instrument_output(
        source,
        &config.function,
        VertexMapping {
            span: config.span,
            vertex_base: config.vertex_base,
            instance_base: config.instance_base,
        },
        &config.reserved_buffers,
        options,
    )?;
    Ok(MeshExportInstrumented {
        source: instrumented.source,
        output: instrumented.output,
        buffer_index: instrumented.buffer_index,
    })
}

fn scalar_type(name: &str) -> Option<ScalarType> {
    use ScalarKind::{Bool, Float, SignedInt, UnsignedInt};
    let (kind, width) = match name {
        "bool" => (Bool, 8),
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

fn builtin_of(attributes: &[Attribute]) -> Option<MeshBuiltIn> {
    for attribute in attributes {
        match attribute.name.as_str() {
            "position" => return Some(MeshBuiltIn::Position),
            "point_size" => return Some(MeshBuiltIn::PointSize),
            "clip_distance" => return Some(MeshBuiltIn::ClipDistance),
            "render_target_array_index" => return Some(MeshBuiltIn::Layer),
            "viewport_array_index" => return Some(MeshBuiltIn::ViewportIndex),
            _ => {}
        }
    }
    None
}

pub(crate) fn clean_type_tokens(tokens: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        let token = tokens[index].as_str();
        match token {
            "metal" | "const" | "thread" | "device" | "constant" | "threadgroup" | "volatile"
            | "restrict" | "*" | "&" | "struct" | "::" => {
                index += 1;
                continue;
            }
            "unsigned" => {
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
            "signed" => {
                index += 1;
                continue;
            }
            other => out.push(other.to_owned()),
        }
        index += 1;
    }
    out
}

fn split_numeric_suffix(name: &str) -> Option<(&str, &str)> {
    let index = name.find(|c: char| c.is_ascii_digit())?;
    if index == 0 {
        return None;
    }
    Some((&name[..index], &name[index..]))
}

fn resolve_shape(tokens: &[String]) -> Option<Shape> {
    let first = tokens.first()?;
    if first == "vec" && tokens.get(1).map(String::as_str) == Some("<") {
        let scalar = scalar_type(tokens.get(2)?)?;
        let count: u32 = tokens.get(4)?.parse().ok()?;
        if !(1..=4).contains(&count) {
            return None;
        }
        return Some(Shape::Vector { scalar, count });
    }
    if first == "matrix" && tokens.get(1).map(String::as_str) == Some("<") {
        let scalar = scalar_type(tokens.get(2)?)?;
        let rows: u32 = tokens.get(4)?.parse().ok()?;
        let columns: u32 = tokens.get(6)?.parse().ok()?;
        if !(2..=4).contains(&columns) || !(2..=4).contains(&rows) {
            return None;
        }
        return Some(Shape::Matrix {
            scalar,
            columns,
            rows,
        });
    }
    if tokens.len() != 1 {
        return None;
    }
    if let Some(scalar) = scalar_type(first) {
        return Some(Shape::Scalar(scalar));
    }
    let (base, suffix) = split_numeric_suffix(first)?;
    if let Some(scalar) = scalar_type(base)
        && let Ok(count) = suffix.parse::<u32>()
        && (2..=4).contains(&count)
    {
        return Some(Shape::Vector { scalar, count });
    }
    if let Some((columns_text, rows_text)) = suffix.split_once('x')
        && let Some(scalar) = scalar_type(base)
        && let (Ok(columns), Ok(rows)) = (columns_text.parse::<u32>(), rows_text.parse::<u32>())
        && (2..=4).contains(&columns)
        && (2..=4).contains(&rows)
    {
        return Some(Shape::Matrix {
            scalar,
            columns,
            rows,
        });
    }
    None
}

fn resolve_type(
    tokens: &[String],
    array: Option<u32>,
    structs: &BTreeMap<String, StructDef>,
    depth: u32,
) -> Option<OutType> {
    if depth > 24 {
        return None;
    }
    let cleaned = clean_type_tokens(tokens);
    if cleaned.is_empty() {
        return None;
    }
    let base = if cleaned.len() == 1 && structs.contains_key(cleaned.first()?) {
        let name = cleaned.first()?;
        let definition = structs.get(name)?;
        Some(OutType::Struct {
            fields: definition.fields.clone(),
        })
    } else {
        resolve_shape(&cleaned).map(OutType::Shape)
    };
    match (base, array) {
        (Some(base), Some(length)) if length > 0 => Some(OutType::Array {
            element: Box::new(base),
            length,
        }),
        (base, _) => base,
    }
}

fn walk_type(
    ty: &OutType,
    structs: &BTreeMap<String, StructDef>,
    path: &mut Vec<String>,
    depth: u32,
    leaves: &mut Vec<(Vec<String>, Shape)>,
) -> Result<()> {
    if depth > 24 {
        return Err(Error::MslUnsupported(
            "vertex output type nesting is too deep".to_owned(),
        ));
    }
    match ty {
        OutType::Shape(shape) => {
            leaves.push((path.clone(), *shape));
        }
        OutType::Array { element, length } => {
            for index in 0..*length {
                path.push(format!("[{index}]"));
                walk_type(element, structs, path, depth + 1, leaves)?;
                path.pop();
            }
        }
        OutType::Struct { fields } => {
            for field in fields {
                let inner = resolve_type(&field.type_tokens, field.array, structs, depth + 1)
                    .ok_or_else(|| {
                        Error::MslUnsupported(format!(
                            "vertex output member {} has an unmirrorable type",
                            field.name
                        ))
                    })?;
                path.push(format!(".{}", field.name));
                walk_type(&inner, structs, path, depth + 1, leaves)?;
                path.pop();
            }
        }
    }
    Ok(())
}

fn leaf_expression(base: &str, path: &[String]) -> String {
    let mut out = base.to_owned();
    for suffix in path {
        out.push_str(suffix);
    }
    out
}

fn word_expressions(value: &str, scalar: ScalarType) -> Result<Vec<String>> {
    use ScalarKind::{BFloat16, Bool, Float, SignedInt, UnsignedInt};
    let words = match (scalar.kind, scalar.width) {
        (Float, 32) => vec![format!("as_type<metal::uint>({value})")],
        (Float, 64) => vec![
            format!("as_type<metal::uint2>({value}).x"),
            format!("as_type<metal::uint2>({value}).y"),
        ],
        (Float, 16) => vec![format!("metal::uint(as_type<metal::ushort>({value}))")],
        (BFloat16, _) => vec![format!(
            "metal::uint(as_type<metal::ushort>((bfloat)({value})))"
        )],
        (Bool, _) => vec![format!("metal::uint({value} ? 1u : 0u)")],
        (SignedInt | UnsignedInt, 32) => vec![format!("metal::uint({value})")],
        (SignedInt | UnsignedInt, 16) => vec![format!("metal::uint(metal::ushort({value}))")],
        (SignedInt | UnsignedInt, 8) => vec![format!("metal::uint(metal::uchar({value}))")],
        (SignedInt | UnsignedInt, 64) => vec![
            format!("metal::uint(metal::ulong({value}))"),
            format!("metal::uint(metal::ulong({value}) >> 32ul)"),
        ],
        (kind, width) => {
            return Err(Error::MslUnsupported(format!(
                "vertex output scalar {kind:?}/{width} cannot be widened to words"
            )));
        }
    };
    Ok(words)
}

#[allow(clippy::too_many_lines)]
pub fn instrument_output(
    source: &str,
    function: &str,
    mapping: VertexMapping,
    reserved_buffers: &[u32],
    options: &CompileOptions,
) -> Result<InstrumentedOutput> {
    if mapping.span == 0 {
        return Err(Error::MslUnsupported(
            "vertex output capture requires a non-empty vertex span".to_owned(),
        ));
    }
    let processed = super::msl::preprocess::preprocess(source, options)?;
    let source = processed.as_ref();
    if source.contains("__lampas_meshout") {
        return Err(Error::MslUnsupported(
            "shader source already uses the lampas mesh output prefix".to_owned(),
        ));
    }
    let tokens = lex(source)?;
    let structs = collect_structs(source, &tokens)?;
    let found = find_function(source, &tokens, function, TraceStage::Vertex)?;
    if found.has_void_only {
        return Err(Error::MslUnsupported(
            "vertex entry function has a void parameter list".to_owned(),
        ));
    }
    for param in &found.params {
        if param_has(param, "patch_id").is_some()
            || param_has(param, "position_in_patch").is_some()
            || param_has(param, "patch_control_point").is_some()
        {
            return Err(Error::MslUnsupported(
                "vertex output capture does not support post-tessellation vertex shaders"
                    .to_owned(),
            ));
        }
    }
    let return_tokens: Vec<String> = found
        .return_indices
        .iter()
        .map(|index| tokens[*index].text(source).to_owned())
        .collect();
    let cleaned = clean_type_tokens(&return_tokens);
    if cleaned.iter().any(|text| text == "void") {
        return Err(Error::MslUnsupported(
            "vertex entry function returns void".to_owned(),
        ));
    }
    let return_type = resolve_type(&return_tokens, None, &structs, 0).ok_or_else(|| {
        Error::MslUnsupported(format!(
            "vertex entry function return type {} is not mirrorable",
            cleaned.join(" ")
        ))
    })?;
    let mut fields = Vec::new();
    match &return_type {
        OutType::Struct { fields: members } => {
            for field in members {
                fields.push((field.clone(), builtin_of(&field.attributes)));
            }
        }
        OutType::Shape(_) => {
            fields.push((
                StructField {
                    name: "output".to_owned(),
                    attributes: Vec::new(),
                    type_tokens: return_tokens.clone(),
                    array: None,
                    valid: true,
                },
                None,
            ));
        }
        OutType::Array { .. } => {
            return Err(Error::MslUnsupported(
                "vertex entry function returns an array type".to_owned(),
            ));
        }
    }
    let mut slots = Vec::new();
    let mut cursor = 0u32;
    let mut writes: Vec<(u32, u32, String)> = Vec::new();
    for (variable, (field, built_in)) in fields.iter().enumerate() {
        let field_type =
            resolve_type(&field.type_tokens, field.array, &structs, 0).ok_or_else(|| {
                Error::MslUnsupported(format!(
                    "vertex output member {} has an unmirrorable type",
                    field.name
                ))
            })?;
        let seed = if matches!(return_type, OutType::Struct { .. }) {
            vec![format!(".{}", field.name)]
        } else {
            Vec::new()
        };
        let mut seed = seed;
        let mut leaves = Vec::new();
        walk_type(&field_type, &structs, &mut seed, 0, &mut leaves)?;
        if leaves.is_empty() {
            return Err(Error::MslUnsupported(format!(
                "vertex output member {} has no scalar leaves",
                field.name
            )));
        }
        let align = leaves
            .iter()
            .map(|(_, shape)| shape.scalar().size().max(4))
            .max()
            .unwrap_or(4);
        cursor = cursor.div_ceil(align) * align;
        let slot_offset = cursor;
        let mut leaf_cursor = 0u32;
        let mut slot_leaves = Vec::new();
        for (path, shape) in &leaves {
            let scalar = shape.scalar();
            let base_expression = leaf_expression("__lampas_meshout_value", path);
            let mut components = Vec::new();
            let count = match shape {
                Shape::Scalar(_) => {
                    components.push(base_expression.clone());
                    1u32
                }
                Shape::Vector { count, .. } => {
                    for component in 0..*count {
                        components.push(format!(
                            "{base_expression}.{}",
                            ["x", "y", "z", "w"][component as usize]
                        ));
                    }
                    *count
                }
                Shape::Matrix { columns, rows, .. } => {
                    for column in 0..*columns {
                        for row in 0..*rows {
                            components.push(format!("{base_expression}[{column}][{row}]"));
                        }
                    }
                    columns * rows
                }
            };
            let words_per_component: u32 = if scalar.width > 32 { 2 } else { 1 };
            if scalar.width < 32 {
                for (component, expression) in components.iter().enumerate() {
                    let expressions = word_expressions(expression, scalar)?;
                    if expressions.len() != 1 {
                        return Err(Error::MslUnsupported(
                            "sub-word vertex output component widens to multiple words".to_owned(),
                        ));
                    }
                    let offset = leaf_cursor;
                    leaf_cursor += 4;
                    writes.push((slot_offset, offset, expressions[0].clone()));
                    let _ = component;
                    slot_leaves.push(OutputLeaf {
                        path: Vec::new(),
                        offset,
                        kind: LeafKind::Scalar(scalar),
                        member_built_in: builtin_of(&field.attributes).or(*built_in),
                    });
                }
            } else {
                let offset = leaf_cursor;
                leaf_cursor += count * words_per_component * 4;
                for (component, expression) in components.iter().enumerate() {
                    let expressions = word_expressions(expression, scalar)?;
                    if expressions.len() != words_per_component as usize {
                        return Err(Error::MslUnsupported(
                            "vertex output component widens to an unexpected word count".to_owned(),
                        ));
                    }
                    for (word, word_expression) in expressions.iter().enumerate() {
                        writes.push((
                            slot_offset,
                            offset + component as u32 * words_per_component * 4 + word as u32 * 4,
                            word_expression.clone(),
                        ));
                    }
                }
                slot_leaves.push(OutputLeaf {
                    path: Vec::new(),
                    offset,
                    kind: LeafKind::Vector { scalar, count },
                    member_built_in: builtin_of(&field.attributes).or(*built_in),
                });
            }
        }
        cursor = slot_offset + leaf_cursor;
        slots.push(VertexSlot {
            variable: variable as u32,
            name: field.name.clone(),
            location: None,
            component: None,
            built_in: *built_in,
            flat: false,
            offset: slot_offset,
            leaf: slot_leaves,
        });
    }
    if slots.is_empty() {
        return Err(Error::MslUnsupported(
            "vertex entry function returns no output to capture".to_owned(),
        ));
    }
    let stride = (cursor.div_ceil(16) * 16).max(16);
    writes.sort_by_key(|(slot, leaf, _)| (*slot, *leaf));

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

    let vertex_param = found
        .params
        .iter()
        .find(|param| param_has(param, "vertex_id").is_some());
    let instance_param = found
        .params
        .iter()
        .find(|param| param_has(param, "instance_id").is_some());
    let mut added_params = vec![format!(
        "device metal::uint* __lampas_meshout_buffer [[buffer({buffer_index})]]"
    )];
    let vertex_expr = match vertex_param {
        Some(param) => param_expression(param),
        None => {
            let name = "__lampas_meshout_vertex_id".to_owned();
            added_params.push(format!("metal::uint {name} [[vertex_id]]"));
            name
        }
    };
    let instance_expr = match instance_param {
        Some(param) => param_expression(param),
        None => {
            let name = "__lampas_meshout_instance_id".to_owned();
            added_params.push(format!("metal::uint {name} [[instance_id]]"));
            name
        }
    };

    let body_open_byte = tokens[found.body_open].start;
    let body_close_byte = tokens[found.body_close].start;
    let body = &source[body_open_byte + 1..body_close_byte];
    let body_tokens = lex(body)?;
    let mut returns = Vec::new();
    let mut index = 0usize;
    while index < body_tokens.len() {
        let token = body_tokens[index];
        if token.kind == TokenKind::Ident && token.text(body) == "return" {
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
            "vertex entry function never returns".to_owned(),
        ));
    }

    let mut prologue = String::new();
    prologue.push_str(&format!(
        "metal::uint __lampas_meshout_vertex = metal::uint({vertex_expr}) - {}u;\n",
        mapping.vertex_base
    ));
    prologue.push_str(&format!(
        "metal::uint __lampas_meshout_instance = metal::uint({instance_expr}) - {}u;\n",
        mapping.instance_base
    ));
    prologue.push_str(&format!(
        "metal::ulong __lampas_meshout_slot = metal::ulong(__lampas_meshout_instance) * {}ul + metal::ulong(__lampas_meshout_vertex);\n",
        u64::from(mapping.span.max(1))
    ));
    prologue.push_str(&format!(
        "device metal::uint* __lampas_meshout_record = __lampas_meshout_buffer + __lampas_meshout_slot * {}ul;\n",
        u64::from(stride) / 4
    ));

    let mut insertions: Vec<(usize, String)> = Vec::new();
    for (start, end) in &returns {
        let expression = body[*start..*end].trim();
        if expression.is_empty() {
            return Err(Error::MslUnsupported(
                "vertex entry function returns nothing".to_owned(),
            ));
        }
        let mut text = format!("auto __lampas_meshout_value = {expression};\n");
        for (slot, leaf, word) in &writes {
            text.push_str(&format!(
                "__lampas_meshout_record[{}u] = {word};\n",
                (slot + leaf) / 4
            ));
        }
        insertions.push((*start - 6, text));
    }

    let mut result = String::with_capacity(source.len() + 8192);
    let param_close_byte = tokens[found.param_close].start;
    result.push_str(&source[..param_close_byte]);
    for param in &added_params {
        result.push_str(", ");
        result.push_str(param);
    }
    result.push_str(&source[param_close_byte..=body_open_byte]);
    result.push('\n');
    result.push_str(&prologue);
    let mut cursor = 0usize;
    for (start, text) in &insertions {
        result.push_str(&body[cursor..*start]);
        result.push_str(text);
        cursor = *start;
    }
    result.push_str(&body[cursor..]);
    result.push_str(&source[body_close_byte..]);
    Ok(InstrumentedOutput {
        source: result,
        output: VertexOutput {
            stride,
            slot: slots,
            spec_id: 0,
        },
        buffer_index,
    })
}
