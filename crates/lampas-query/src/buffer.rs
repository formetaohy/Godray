use std::fmt::Write as _;

use lampas_model::ContentStage;
use lampas_shader::interface::{ScalarKind, ScalarType};
use lampas_shader::layout::{LayoutType, LayoutValue};
use serde::Serialize;
use serde_json::{Map, Number, Value};

use crate::adapter::format::quote;
use crate::reflection::{BindingReflection, ShaderReflection};

const MAX_COLUMN_ARRAY: u32 = 64;
const COMPONENT_NAMES: [&str; 4] = ["x", "y", "z", "w"];

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error(
        "buffer format {0:?} is invalid; expected a scalar, vector or matrix such as f32, f32x4, float4, mat4, mat4x3 or f32x4x4"
    )]
    InvalidFormat(String),
    #[error("shader layout: {0}")]
    Layout(String),
    #[error("buffer selection: {0}")]
    Selection(String),
}

fn scalar_type(name: &str) -> Option<ScalarType> {
    let (kind, width) = match name {
        "f16" | "half" | "float16" => (ScalarKind::Float, 16),
        "f32" | "float" | "float32" => (ScalarKind::Float, 32),
        "f64" | "double" | "float64" => (ScalarKind::Float, 64),
        "i8" | "int8" | "s8" => (ScalarKind::SignedInt, 8),
        "i16" | "int16" | "s16" => (ScalarKind::SignedInt, 16),
        "i32" | "int" | "int32" | "s32" => (ScalarKind::SignedInt, 32),
        "i64" | "int64" | "s64" => (ScalarKind::SignedInt, 64),
        "u8" | "uint8" | "byte" => (ScalarKind::UnsignedInt, 8),
        "u16" | "uint16" => (ScalarKind::UnsignedInt, 16),
        "u32" | "uint" | "uint32" => (ScalarKind::UnsignedInt, 32),
        "u64" | "uint64" => (ScalarKind::UnsignedInt, 64),
        "bool" => (ScalarKind::Bool, 32),
        "bf16" | "bfloat16" => (ScalarKind::BFloat16, 16),
        "f8e4m3" | "fp8e4m3" | "float8_e4m3" | "float8e4m3" => (ScalarKind::Float8E4M3, 8),
        "f8e5m2" | "fp8e5m2" | "float8_e5m2" | "float8e5m2" => (ScalarKind::Float8E5M2, 8),
        "f8e8m0" | "float8_e8m0" | "float8e8m0" => (ScalarKind::Float8E8M0, 8),
        "f6e2m3" | "float6_e2m3" | "float6e2m3" => (ScalarKind::Float6E2M3, 6),
        "f6e3m2" | "float6_e3m2" | "float6e3m2" => (ScalarKind::Float6E3M2, 6),
        "f4e2m1" | "float4_e2m1" | "float4e2m1" => (ScalarKind::Float4E2M1, 4),
        "mxint8" => (ScalarKind::MxInt8, 8),
        _ => return None,
    };
    Some(ScalarType { kind, width })
}

const SCALAR_NAMES: [&str; 54] = [
    "float16",
    "float32",
    "float64",
    "double",
    "float",
    "half",
    "int8",
    "int16",
    "int32",
    "int64",
    "uint8",
    "uint16",
    "uint32",
    "uint64",
    "byte",
    "bool",
    "f16",
    "f32",
    "f64",
    "i8",
    "i16",
    "i32",
    "i64",
    "u8",
    "u16",
    "u32",
    "u64",
    "int",
    "uint",
    "s8",
    "s32",
    "bf16",
    "bfloat16",
    "f8e4m3",
    "fp8e4m3",
    "float8_e4m3",
    "float8e4m3",
    "f8e5m2",
    "fp8e5m2",
    "float8_e5m2",
    "float8e5m2",
    "f8e8m0",
    "float8_e8m0",
    "float8e8m0",
    "f6e2m3",
    "float6_e2m3",
    "float6e2m3",
    "f6e3m2",
    "float6_e3m2",
    "float6e3m2",
    "f4e2m1",
    "float4_e2m1",
    "float4e2m1",
    "mxint8",
];

fn parse_dims(text: &str) -> Option<Vec<u32>> {
    if text.is_empty() {
        return None;
    }
    let mut dims = Vec::new();
    for part in text.split('x') {
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let value: u32 = part.parse().ok()?;
        if !(2..=4).contains(&value) {
            return None;
        }
        dims.push(value);
    }
    Some(dims)
}

fn matrix_layout(
    scalar: ScalarType,
    rows: u32,
    columns: u32,
    row_major: bool,
    spec: &str,
) -> Result<LayoutType, Error> {
    if !(2..=4).contains(&rows) || !(2..=4).contains(&columns) {
        return Err(Error::InvalidFormat(spec.to_owned()));
    }
    let vectors = if row_major { columns } else { rows };
    let stride = scalar
        .bits()
        .checked_mul(vectors)
        .map(|bits| bits.div_ceil(8))
        .ok_or_else(|| Error::InvalidFormat(spec.to_owned()))?;
    Ok(LayoutType::Matrix {
        scalar,
        rows,
        columns,
        stride,
        row_major,
    })
}

fn dimensions_layout(
    scalar: ScalarType,
    dims: &[u32],
    row_major: bool,
    spec: &str,
) -> Result<LayoutType, Error> {
    match dims {
        [count] => Ok(LayoutType::Vector {
            scalar,
            count: *count,
        }),
        [rows, columns] => matrix_layout(scalar, *rows, *columns, row_major, spec),
        _ => Err(Error::InvalidFormat(spec.to_owned())),
    }
}

fn block_scaled_format(name: &str) -> Option<LayoutType> {
    let (kind, width) = match name {
        "mxfp4" | "mxfp4e2m1" => (ScalarKind::Float4E2M1, 4),
        "mxfp6e2m3" => (ScalarKind::Float6E2M3, 6),
        "mxfp6e3m2" => (ScalarKind::Float6E3M2, 6),
        "mxfp8" | "mxfp8e4m3" => (ScalarKind::Float8E4M3, 8),
        "mxfp8e5m2" => (ScalarKind::Float8E5M2, 8),
        "mxint8block" | "mxint8_32" => (ScalarKind::MxInt8, 8),
        _ => return None,
    };
    Some(LayoutType::BlockScaled {
        scalar: ScalarType { kind, width },
        block: 32,
    })
}

pub fn parse_format(spec: &str, row_major: bool) -> Result<LayoutType, Error> {
    let lower = spec.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return Err(Error::InvalidFormat(spec.to_owned()));
    }
    if let Some(layout) = block_scaled_format(&lower) {
        return Ok(layout);
    }
    if let Some(scalar) = scalar_type(&lower) {
        return Ok(LayoutType::Scalar(scalar));
    }
    if let Some(rest) = lower.strip_prefix("mat") {
        let dims = parse_dims(rest).ok_or_else(|| Error::InvalidFormat(spec.to_owned()))?;
        let (rows, columns) = match dims.as_slice() {
            [size] => (*size, *size),
            [rows, columns] => (*rows, *columns),
            _ => return Err(Error::InvalidFormat(spec.to_owned())),
        };
        return matrix_layout(
            ScalarType {
                kind: ScalarKind::Float,
                width: 32,
            },
            rows,
            columns,
            row_major,
            spec,
        );
    }
    if let Some((base, rest)) = lower.split_once('x')
        && let Some(scalar) = scalar_type(base)
    {
        let dims = parse_dims(rest).ok_or_else(|| Error::InvalidFormat(spec.to_owned()))?;
        return dimensions_layout(scalar, &dims, row_major, spec);
    }
    let mut names = SCALAR_NAMES;
    names.sort_unstable_by_key(|name| std::cmp::Reverse(name.len()));
    for name in names {
        let Some(rest) = lower.strip_prefix(name) else {
            continue;
        };
        let rest = rest.strip_prefix('x').unwrap_or(rest);
        if rest.is_empty() {
            continue;
        }
        let Some(scalar) = scalar_type(name) else {
            continue;
        };
        let Some(dims) = parse_dims(rest) else {
            continue;
        };
        return dimensions_layout(scalar, &dims, row_major, spec);
    }
    Err(Error::InvalidFormat(spec.to_owned()))
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReflectedLayout {
    pub layout: LayoutType,
    pub stride: u32,
    pub description: String,
}

fn binding_matches(binding: &BindingReflection, filter: &str) -> bool {
    if binding.name == filter {
        return true;
    }
    if let Some((set, slot)) = filter.split_once(':')
        && set.parse::<u32>() == Ok(binding.set)
        && slot.parse::<u32>() == Ok(binding.binding)
    {
        return true;
    }
    filter.parse::<u32>() == Ok(binding.binding)
}

fn binding_label(shader: &ShaderReflection, binding: &BindingReflection) -> String {
    format!(
        "{} {}:{} name={} kind={}",
        shader.label,
        binding.set,
        binding.binding,
        quote(&binding.name),
        quote(&binding.kind)
    )
}

enum LayoutCandidate<'a> {
    Binding(&'a BindingReflection),
    Heap(&'a crate::reflection::HeapBindingReflection),
}

impl<'a> LayoutCandidate<'a> {
    fn layout(&self) -> Option<&'a LayoutType> {
        match self {
            Self::Binding(binding) => binding.layout.as_ref(),
            Self::Heap(binding) => binding.layout.as_ref(),
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::Binding(binding) => &binding.name,
            Self::Heap(binding) => &binding.name,
        }
    }

    fn matches(&self, filter: &str) -> bool {
        if self.name() == filter {
            return true;
        }
        match self {
            Self::Binding(binding) => binding_matches(binding, filter),
            Self::Heap(binding) => {
                let filter = filter.strip_prefix("heap=").unwrap_or(filter);
                filter == binding.heap
                    || binding.index.is_some_and(|index| {
                        filter.parse::<u32>() == Ok(index)
                            || filter.split_once(':').is_some_and(|(heap, slot)| {
                                heap == binding.heap && slot.parse::<u32>() == Ok(index)
                            })
                    })
            }
        }
    }

    fn label(&self, shader: &ShaderReflection) -> String {
        match self {
            Self::Binding(binding) => binding_label(shader, binding),
            Self::Heap(binding) => format!(
                "{} heap={} index={} name={} kind={}",
                shader.label,
                binding.heap,
                binding
                    .index
                    .map_or_else(|| "dynamic".to_owned(), |index| index.to_string()),
                quote(&binding.name),
                quote(&binding.kind)
            ),
        }
    }
}

pub fn resolve_reflection_layout(
    shaders: &[ShaderReflection],
    shader_filter: Option<&str>,
    binding_filter: Option<&str>,
) -> Result<ReflectedLayout, Error> {
    let bindings: Vec<(&ShaderReflection, LayoutCandidate<'_>)> = shaders
        .iter()
        .filter(|shader| {
            shader_filter
                .is_none_or(|filter| crate::reflection::matches_filter(&shader.label, filter))
        })
        .flat_map(|shader| {
            shader
                .bindings
                .iter()
                .filter(|binding| binding.kind.contains("buffer"))
                .map(move |binding| (shader, LayoutCandidate::Binding(binding)))
                .chain(
                    shader
                        .heap_bindings
                        .iter()
                        .filter(|binding| binding.kind.contains("buffer"))
                        .map(move |binding| (shader, LayoutCandidate::Heap(binding))),
                )
        })
        .collect();
    let selected: Vec<(&ShaderReflection, LayoutCandidate<'_>)> = match binding_filter {
        Some(filter) => bindings
            .into_iter()
            .filter(|(_, binding)| binding.matches(filter))
            .collect(),
        None => bindings
            .into_iter()
            .filter(|(_, binding)| binding.layout().is_some())
            .collect(),
    };
    if selected.is_empty() {
        return Err(Error::Layout(match (shader_filter, binding_filter) {
            (None, None) => {
                "no shader buffer binding carries a reflection layout; pass --format".to_owned()
            }
            (shader, binding) => format!(
                "no buffer binding matches shader={} binding={} with a reflection layout",
                shader.unwrap_or("*"),
                binding.unwrap_or("*")
            ),
        }));
    }
    if selected.len() > 1 {
        let choices: Vec<String> = selected
            .iter()
            .take(8)
            .map(|(shader, binding)| binding.label(shader))
            .collect();
        return Err(Error::Layout(format!(
            "shader layout selection is ambiguous; select --binding from {}",
            choices.join("; ")
        )));
    }
    let (shader, binding) = &selected[0];
    let Some(layout) = binding.layout() else {
        return Err(Error::Layout(format!(
            "{} has no reflection layout; pass --format and optional --stride",
            binding.label(shader)
        )));
    };
    let stride = layout.size();
    if stride == 0 && !layout.has_runtime_array() {
        return Err(Error::Layout(format!(
            "{} has an empty reflection layout",
            binding.label(shader)
        )));
    }
    let description = match binding {
        LayoutCandidate::Binding(binding) => format!(
            "shader={} binding={}:{} name={} type={}",
            shader.label,
            binding.set,
            binding.binding,
            quote(&binding.name),
            quote(&layout.type_name())
        ),
        LayoutCandidate::Heap(binding) => format!(
            "shader={} heap={} index={} name={} type={}",
            shader.label,
            binding.heap,
            binding
                .index
                .map_or_else(|| "dynamic".to_owned(), |index| index.to_string()),
            quote(&binding.name),
            quote(&layout.type_name())
        ),
    };
    Ok(ReflectedLayout {
        layout: layout.clone(),
        stride,
        description,
    })
}

fn join_path(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}.{name}")
    }
}

fn index_path(prefix: &str, index: u32) -> String {
    if prefix.is_empty() {
        format!("value[{index}]")
    } else {
        format!("{prefix}[{index}]")
    }
}

fn member_name(name: &str, index: usize) -> String {
    if name.is_empty() {
        format!("field{index}")
    } else {
        name.to_owned()
    }
}

fn collect_columns(layout: &LayoutType, prefix: &str, out: &mut Vec<String>) {
    match layout {
        LayoutType::Scalar(_) | LayoutType::Opaque { .. } => {
            out.push(if prefix.is_empty() {
                "value".to_owned()
            } else {
                prefix.to_owned()
            });
        }
        LayoutType::Vector { count, .. } => {
            for index in 0..*count {
                let component = COMPONENT_NAMES
                    .get(index as usize)
                    .copied()
                    .map_or_else(|| format!("{index}"), str::to_owned);
                out.push(if prefix.is_empty() {
                    component
                } else {
                    format!("{prefix}.{component}")
                });
            }
        }
        LayoutType::BlockScaled { block, .. } => {
            for index in 0..*block {
                out.push(index_path(prefix, index));
            }
        }
        LayoutType::Matrix { rows, columns, .. } => {
            for row in 0..*rows {
                for column in 0..*columns {
                    if prefix.is_empty() {
                        out.push(format!("value[{row}][{column}]"));
                    } else {
                        out.push(format!("{prefix}[{row}][{column}]"));
                    }
                }
            }
        }
        LayoutType::Array {
            element, length, ..
        } => match length {
            Some(length) => {
                for index in 0..(*length).min(MAX_COLUMN_ARRAY) {
                    let child = index_path(prefix, index);
                    collect_columns(element, &child, out);
                }
            }
            None => out.push(format!(
                "{}[]",
                if prefix.is_empty() { "value" } else { prefix }
            )),
        },
        LayoutType::Struct { members, .. } => {
            for (index, member) in members.iter().enumerate() {
                let name = member_name(&member.name, index);
                let child = join_path(prefix, &name);
                collect_columns(&member.ty, &child, out);
            }
        }
        LayoutType::Padded { inner, .. } => collect_columns(inner, prefix, out),
    }
}

fn flatten(layout: &LayoutType, value: &LayoutValue, prefix: &str, cells: &mut Vec<String>) {
    let unavailable = LayoutValue::Unavailable;
    match layout {
        LayoutType::Padded { inner, .. } => flatten(inner, value, prefix, cells),
        LayoutType::Scalar(_) | LayoutType::Opaque { .. } => cells.push(value.render()),
        LayoutType::Vector { count, .. } | LayoutType::BlockScaled { block: count, .. } => {
            match value {
                LayoutValue::Vector(values) => {
                    for index in 0..*count {
                        cells.push(
                            values
                                .get(index as usize)
                                .map_or_else(|| "?".to_owned(), LayoutValue::render),
                        );
                    }
                }
                other => {
                    let rendered = other.render();
                    for _ in 0..*count {
                        cells.push(rendered.clone());
                    }
                }
            }
        }
        LayoutType::Matrix { rows, columns, .. } => match value {
            LayoutValue::Matrix(values) => {
                for row in 0..*rows {
                    for column in 0..*columns {
                        let cell = values
                            .get(row as usize)
                            .and_then(|value| match value {
                                LayoutValue::Vector(components) => components.get(column as usize),
                                _ => None,
                            })
                            .map_or_else(|| "?".to_owned(), LayoutValue::render);
                        cells.push(cell);
                    }
                }
            }
            other => {
                let rendered = other.render();
                for _ in 0..rows.saturating_mul(*columns) {
                    cells.push(rendered.clone());
                }
            }
        },
        LayoutType::Array {
            element, length, ..
        } => match (value, length) {
            (LayoutValue::Array { values, .. }, Some(length)) => {
                for index in 0..(*length).min(MAX_COLUMN_ARRAY) {
                    let child = index_path(prefix, index);
                    let item = values.get(index as usize).unwrap_or(&unavailable);
                    flatten(element, item, &child, cells);
                }
            }
            (LayoutValue::Array { .. }, None) => cells.push(value.render()),
            (_, Some(length)) => {
                for index in 0..(*length).min(MAX_COLUMN_ARRAY) {
                    let child = index_path(prefix, index);
                    flatten(element, &unavailable, &child, cells);
                }
            }
            (_, None) => cells.push(value.render()),
        },
        LayoutType::Struct { members, .. } => {
            let values = match value {
                LayoutValue::Struct(values) => Some(values.as_slice()),
                _ => None,
            };
            for (index, member) in members.iter().enumerate() {
                let name = member_name(&member.name, index);
                let child = join_path(prefix, &name);
                let member_value = values
                    .and_then(|values| {
                        values
                            .iter()
                            .find(|(member_value_name, _)| *member_value_name == name)
                            .or_else(|| values.get(index))
                            .map(|(_, value)| value)
                    })
                    .unwrap_or(&unavailable);
                flatten(&member.ty, member_value, &child, cells);
            }
        }
    }
}

fn value_json(value: &LayoutValue) -> Value {
    match value {
        LayoutValue::Bool(value) => Value::Bool(*value),
        LayoutValue::Signed(value) => Value::Number(Number::from(*value)),
        LayoutValue::Unsigned(value) => Value::Number(Number::from(*value)),
        LayoutValue::Float(value) => Number::from_f64(*value)
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(LayoutValue::Float(*value).render())),
        LayoutValue::Vector(values) => Value::Array(values.iter().map(value_json).collect()),
        LayoutValue::Matrix(values) => Value::Array(values.iter().map(value_json).collect()),
        LayoutValue::Array { values, .. } => Value::Array(values.iter().map(value_json).collect()),
        LayoutValue::Struct(members) => {
            let mut map = Map::new();
            for (name, value) in members {
                map.insert(name.clone(), value_json(value));
            }
            Value::Object(map)
        }
        LayoutValue::Unavailable => Value::Null,
    }
}

#[derive(Clone, Debug)]
pub struct Request {
    pub frame: u32,
    pub resource: u32,
    pub kind: String,
    pub name: String,
    pub stage: ContentStage,
    pub event: Option<u32>,
    pub layout: LayoutType,
    pub layout_source: String,
    pub bytes: Vec<u8>,
    pub offset: u64,
    pub stride: Option<u32>,
    pub count: Option<u32>,
    pub first: u32,
    pub limit: Option<u32>,
    pub page: Option<u32>,
    pub page_size: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BufferRowView {
    pub index: u32,
    pub offset: u64,
    pub values: Value,
    #[serde(skip)]
    cells: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BufferView {
    pub frame: u32,
    pub resource: u32,
    pub kind: String,
    pub name: String,
    pub stage: &'static str,
    pub event: Option<u32>,
    pub content_bytes: u64,
    pub offset: u64,
    pub stride: u32,
    pub layout: String,
    pub layout_source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_size: Option<u32>,
    pub selected: u32,
    pub first: u32,
    pub shown: usize,
    pub columns: Vec<String>,
    pub rows: Vec<BufferRowView>,
}

impl BufferView {
    pub fn build(request: Request) -> Result<Self, Error> {
        let layout_size = request.layout.size();
        let runtime_tail = request.layout.has_runtime_array();
        let data_len = request.bytes.len() as u64;
        if request.offset > data_len {
            return Err(Error::Selection(format!(
                "offset {} is beyond content size {data_len}",
                request.offset
            )));
        }
        let available = data_len - request.offset;
        let stride = match (request.stride, runtime_tail) {
            (Some(stride), _) => stride,
            (None, true) => {
                if available == 0 {
                    1
                } else {
                    u32::try_from(available)
                        .map_err(|_| Error::Selection("row size exceeds 32-bit range".to_owned()))?
                }
            }
            (None, false) => layout_size,
        };
        if stride == 0 {
            return Err(Error::Selection(
                "row stride must be greater than zero".to_owned(),
            ));
        }
        if layout_size > stride {
            return Err(Error::Selection(format!(
                "row layout size {layout_size} exceeds stride {stride}"
            )));
        }
        let selected = match request.count {
            Some(count) => {
                let needed = u64::from(stride)
                    .checked_mul(u64::from(count))
                    .ok_or_else(|| Error::Selection("selection size overflows".to_owned()))?;
                if needed > available {
                    return Err(Error::Selection(format!(
                        "selection offset {} stride {stride} count {count} needs {needed} byte(s) but content has {available} byte(s)",
                        request.offset
                    )));
                }
                count
            }
            None => u32::try_from(available / u64::from(stride))
                .map_err(|_| Error::Selection("row count exceeds 32-bit range".to_owned()))?,
        };
        let (first, limit, page, page_size) = match request.page {
            Some(page) => {
                if request.first != 0 || request.limit.is_some() {
                    return Err(Error::Selection(
                        "page cannot be combined with first or limit".to_owned(),
                    ));
                }
                let page_size = request.page_size.unwrap_or(64);
                if page_size == 0 {
                    return Err(Error::Selection(
                        "page size must be greater than zero".to_owned(),
                    ));
                }
                let first = page
                    .checked_mul(page_size)
                    .ok_or_else(|| Error::Selection("page offset overflows".to_owned()))?;
                (first, page_size, Some(page), Some(page_size))
            }
            None => {
                if request.page_size.is_some() {
                    return Err(Error::Selection("page size requires page".to_owned()));
                }
                let limit = request.limit.unwrap_or(u32::MAX);
                if limit == 0 {
                    return Err(Error::Selection(
                        "limit must be greater than zero".to_owned(),
                    ));
                }
                (request.first, limit, None, None)
            }
        };
        if selected == 0 {
            if first != 0 {
                return Err(Error::Selection(format!(
                    "row {first} is beyond selected row count 0"
                )));
            }
        } else if first >= selected {
            return Err(Error::Selection(format!(
                "row {first} is beyond selected row count {selected}"
            )));
        }
        let shown = if selected == 0 {
            0
        } else {
            limit.min(selected - first)
        };
        let columns = if runtime_tail {
            vec!["value".to_owned()]
        } else {
            let mut columns = Vec::new();
            collect_columns(&request.layout, "", &mut columns);
            columns
        };
        let mut rows = Vec::with_capacity(shown as usize);
        for offset_row in 0..shown {
            let index = first + offset_row;
            let byte_offset = request
                .offset
                .checked_add(
                    u64::from(index)
                        .checked_mul(u64::from(stride))
                        .ok_or_else(|| Error::Selection("row offset overflows".to_owned()))?,
                )
                .ok_or_else(|| Error::Selection("row offset overflows".to_owned()))?;
            let start = usize::try_from(byte_offset)
                .map_err(|_| Error::Selection("row offset exceeds address space".to_owned()))?;
            let end = start
                .checked_add(stride as usize)
                .ok_or_else(|| Error::Selection("row end overflows".to_owned()))?;
            let row_bytes = request
                .bytes
                .get(start..end)
                .ok_or_else(|| Error::Selection("selected row extends past content".to_owned()))?;
            let value = request.layout.decode(row_bytes);
            let mut cells = Vec::with_capacity(columns.len());
            if runtime_tail {
                cells.push(value.render());
            } else {
                flatten(&request.layout, &value, "", &mut cells);
            }
            if cells.len() != columns.len() {
                return Err(Error::Selection(format!(
                    "decoded row carries {} value(s) for {} column(s)",
                    cells.len(),
                    columns.len()
                )));
            }
            rows.push(BufferRowView {
                index,
                offset: byte_offset,
                values: value_json(&value),
                cells,
            });
        }
        Ok(Self {
            frame: request.frame,
            resource: request.resource,
            kind: request.kind,
            name: request.name,
            stage: request.stage.name(),
            event: request.event,
            content_bytes: data_len,
            offset: request.offset,
            stride,
            layout: request.layout.type_name(),
            layout_source: request.layout_source,
            page,
            page_size,
            selected,
            first,
            shown: rows.len(),
            columns,
            rows,
        })
    }

    pub fn text(&self) -> String {
        let mut out = format!(
            "buffer frame={} resource={} kind={} name={} stage={} event={} bytes={} offset={} stride={} layout={} source={} selected={} first={} shown={}",
            self.frame,
            self.resource,
            self.kind,
            quote(&self.name),
            self.stage,
            self.event
                .map_or_else(|| "-".to_owned(), |event| event.to_string()),
            self.content_bytes,
            self.offset,
            self.stride,
            quote(&self.layout),
            quote(&self.layout_source),
            self.selected,
            self.first,
            self.shown
        );
        if let (Some(page), Some(page_size)) = (self.page, self.page_size) {
            let _ = write!(out, " page={page} pageSize={page_size}");
        }
        out.push('\n');
        out.push_str("columns index offset");
        for column in &self.columns {
            out.push(' ');
            out.push_str(&quote(column));
        }
        out.push('\n');
        for row in &self.rows {
            let _ = write!(out, "{} {}", row.index, row.offset);
            for cell in &row.cells {
                out.push(' ');
                out.push_str(cell);
            }
            out.push('\n');
        }
        out
    }

    pub fn csv(&self) -> String {
        let mut out = String::from("index,offset");
        for column in &self.columns {
            out.push(',');
            out.push_str(&csv_field(column));
        }
        out.push('\n');
        for row in &self.rows {
            let _ = write!(out, "{},{}", row.index, row.offset);
            for cell in &row.cells {
                out.push(',');
                out.push_str(&csv_field(cell));
            }
            out.push('\n');
        }
        out
    }
}

fn csv_field(text: &str) -> String {
    if !text.contains([',', '"', '\n', '\r']) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        if character == '"' {
            out.push('"');
        }
        out.push(character);
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_shader::ScalarKind;
    use lampas_shader::layout::LayoutMember;

    fn scalar(kind: ScalarKind, width: u32) -> ScalarType {
        ScalarType { kind, width }
    }

    fn binding(
        label: &str,
        kind: &str,
        name: &str,
        set: u32,
        slot: u32,
        layout: Option<LayoutType>,
    ) -> ShaderReflection {
        ShaderReflection {
            label: label.to_owned(),
            stage: Some("compute".to_owned()),
            shader_model: None,
            entries: Vec::new(),
            bindings: vec![BindingReflection {
                kind: kind.to_owned(),
                set,
                binding: slot,
                array: "scalar".to_owned(),
                name: name.to_owned(),
                size: layout.as_ref().map(LayoutType::size),
                layout,
            }],
            heap_bindings: Vec::new(),
            push_constants: Vec::new(),
            types: Vec::new(),
            features: Vec::new(),
            constant_data: Vec::new(),
            issue: None,
        }
    }

    fn request(layout: LayoutType, bytes: Vec<u8>) -> Request {
        Request {
            frame: 1,
            resource: 7,
            kind: "buffer".to_owned(),
            name: "particles".to_owned(),
            stage: ContentStage::End,
            event: None,
            layout,
            layout_source: "format f32x2".to_owned(),
            bytes,
            offset: 0,
            stride: None,
            count: None,
            first: 0,
            limit: None,
            page: None,
            page_size: None,
        }
    }

    #[test]
    fn parses_scalar_vector_and_matrix_formats() {
        assert_eq!(
            parse_format("f32", false).unwrap(),
            LayoutType::Scalar(scalar(ScalarKind::Float, 32))
        );
        assert_eq!(
            parse_format("u8x4", false).unwrap(),
            LayoutType::Vector {
                scalar: scalar(ScalarKind::UnsignedInt, 8),
                count: 4,
            }
        );
        assert_eq!(
            parse_format("float3", false).unwrap(),
            LayoutType::Vector {
                scalar: scalar(ScalarKind::Float, 32),
                count: 3,
            }
        );
        assert_eq!(
            parse_format("mat4x3", false).unwrap(),
            LayoutType::Matrix {
                scalar: scalar(ScalarKind::Float, 32),
                rows: 4,
                columns: 3,
                stride: 16,
                row_major: false,
            }
        );
        assert_eq!(
            parse_format("f32x2x3", true).unwrap(),
            LayoutType::Matrix {
                scalar: scalar(ScalarKind::Float, 32),
                rows: 2,
                columns: 3,
                stride: 12,
                row_major: true,
            }
        );
        assert_eq!(
            parse_format("float4x2", false).unwrap(),
            LayoutType::Matrix {
                scalar: scalar(ScalarKind::Float, 32),
                rows: 4,
                columns: 2,
                stride: 16,
                row_major: false,
            }
        );
        assert_eq!(
            parse_format("bf16x2", false).unwrap(),
            LayoutType::Vector {
                scalar: scalar(ScalarKind::BFloat16, 16),
                count: 2,
            }
        );
        assert_eq!(
            parse_format("fp8e5m2", false).unwrap(),
            LayoutType::Scalar(scalar(ScalarKind::Float8E5M2, 8))
        );
        assert_eq!(
            parse_format("mxint8x4", false).unwrap(),
            LayoutType::Vector {
                scalar: scalar(ScalarKind::MxInt8, 8),
                count: 4,
            }
        );
        assert_eq!(
            parse_format("f4e2m1", false).unwrap(),
            LayoutType::Scalar(scalar(ScalarKind::Float4E2M1, 4))
        );
        for invalid in ["", "f32x5", "mat1", "float9", "nope", "f32xx4", "mxint8x5"] {
            assert!(parse_format(invalid, false).is_err(), "{invalid}");
        }
    }

    #[test]
    fn decodes_rows_and_pages_explicit_vectors() {
        let bytes = [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let layout = parse_format("f32x2", false).unwrap();
        let mut view_request = request(layout, bytes);
        view_request.page = Some(1);
        view_request.page_size = Some(1);
        let view = BufferView::build(view_request).unwrap();
        assert_eq!(view.columns, vec!["x", "y"]);
        assert_eq!(view.selected, 3);
        assert_eq!(view.first, 1);
        assert_eq!(view.shown, 1);
        assert_eq!(view.page, Some(1));
        assert_eq!(view.page_size, Some(1));
        assert_eq!(view.rows[0].index, 1);
        assert_eq!(view.rows[0].offset, 8);
        assert_eq!(view.rows[0].cells, vec!["3.0", "4.0"]);
        assert_eq!(view.rows[0].values, serde_json::json!([3.0, 4.0]));
        let text = view.text();
        assert!(text.contains("buffer frame=1 resource=7 kind=buffer name=particles stage=end event=- bytes=24 offset=0 stride=8"));
        assert!(text.contains("page=1 pageSize=1"));
        assert!(text.contains("columns index offset x y"));
        assert!(text.contains("1 8 3.0 4.0"));
        assert_eq!(view.csv(), "index,offset,x,y\n1,8,3.0,4.0\n");
        let mut full = request(parse_format("f32x2", false).unwrap(), {
            let mut data = Vec::new();
            for value in [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0] {
                data.extend_from_slice(&value.to_le_bytes());
            }
            data
        });
        full.offset = 8;
        full.count = Some(1);
        let view = BufferView::build(full).unwrap();
        assert_eq!(view.shown, 1);
        assert_eq!(view.rows[0].values, serde_json::json!([3.0, 4.0]));
    }

    #[test]
    fn decodes_matrices_in_both_major_orders() {
        let row_major = parse_format("f32x2x2", true).unwrap();
        let mut data = Vec::new();
        for value in [1.0f32, 2.0, 3.0, 4.0] {
            data.extend_from_slice(&value.to_le_bytes());
        }
        let view = BufferView::build(request(row_major, data.clone())).unwrap();
        assert_eq!(
            view.columns,
            vec!["value[0][0]", "value[0][1]", "value[1][0]", "value[1][1]"]
        );
        assert_eq!(view.rows[0].cells, vec!["1.0", "2.0", "3.0", "4.0"]);
        assert_eq!(
            view.rows[0].values,
            serde_json::json!([[1.0, 2.0], [3.0, 4.0]])
        );
        let column_major = parse_format("f32x2x2", false).unwrap();
        let mut data = Vec::new();
        for value in [1.0f32, 3.0, 2.0, 4.0] {
            data.extend_from_slice(&value.to_le_bytes());
        }
        let view = BufferView::build(request(column_major, data)).unwrap();
        assert_eq!(view.rows[0].cells, vec!["1.0", "2.0", "3.0", "4.0"]);
        assert_eq!(
            view.rows[0].values,
            serde_json::json!([[1.0, 2.0], [3.0, 4.0]])
        );
    }

    #[test]
    fn decodes_reflection_structs_arrays_and_nested_paths() {
        let layout = LayoutType::Struct {
            name: "Particle".to_owned(),
            members: vec![
                LayoutMember {
                    name: "position".to_owned(),
                    offset: 0,
                    ty: LayoutType::Vector {
                        scalar: scalar(ScalarKind::Float, 32),
                        count: 3,
                    },
                    origin: lampas_shader::LayoutOrigin::Declared,
                },
                LayoutMember {
                    name: "flags".to_owned(),
                    offset: 12,
                    ty: LayoutType::Array {
                        element: Box::new(LayoutType::Scalar(scalar(ScalarKind::UnsignedInt, 16))),
                        length: Some(2),
                        stride: 2,
                    },
                    origin: lampas_shader::LayoutOrigin::Declared,
                },
                LayoutMember {
                    name: "matrix".to_owned(),
                    offset: 16,
                    ty: LayoutType::Matrix {
                        scalar: scalar(ScalarKind::Float, 32),
                        rows: 2,
                        columns: 2,
                        stride: 8,
                        row_major: false,
                    },
                    origin: lampas_shader::LayoutOrigin::Inferred,
                },
            ],
            size: 32,
        };
        let mut data = Vec::new();
        for value in [1.0f32, 2.0, 3.0] {
            data.extend_from_slice(&value.to_le_bytes());
        }
        data.extend_from_slice(&[0x7bu8, 0, 0x01, 0]);
        for value in [10.0f32, 20.0, 30.0, 40.0] {
            data.extend_from_slice(&value.to_le_bytes());
        }
        let view = BufferView::build(request(layout, data)).unwrap();
        assert_eq!(
            view.columns,
            vec![
                "position.x",
                "position.y",
                "position.z",
                "flags[0]",
                "flags[1]",
                "matrix[0][0]",
                "matrix[0][1]",
                "matrix[1][0]",
                "matrix[1][1]"
            ]
        );
        assert_eq!(
            view.rows[0].cells,
            vec![
                "1.0", "2.0", "3.0", "123", "1", "10.0", "30.0", "20.0", "40.0"
            ]
        );
        assert_eq!(
            view.rows[0].values["position"],
            serde_json::json!([1.0, 2.0, 3.0])
        );
        assert_eq!(view.rows[0].values["flags"], serde_json::json!([123, 1]));
        assert_eq!(
            view.rows[0].values["matrix"],
            serde_json::json!([[10.0, 30.0], [20.0, 40.0]])
        );
    }

    #[test]
    fn decodes_runtime_array_tail_from_binding_bytes() {
        let layout = LayoutType::Struct {
            name: "Block".to_owned(),
            members: vec![
                LayoutMember {
                    name: "count".to_owned(),
                    offset: 0,
                    ty: LayoutType::Scalar(scalar(ScalarKind::UnsignedInt, 32)),
                    origin: lampas_shader::LayoutOrigin::Declared,
                },
                LayoutMember {
                    name: "data".to_owned(),
                    offset: 4,
                    ty: LayoutType::Array {
                        element: Box::new(LayoutType::Scalar(scalar(ScalarKind::UnsignedInt, 32))),
                        length: None,
                        stride: 4,
                    },
                    origin: lampas_shader::LayoutOrigin::Declared,
                },
            ],
            size: 4,
        };
        let mut bytes = Vec::new();
        for value in [7u32, 10, 20, 30] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let view = BufferView::build(request(layout, bytes)).unwrap();
        assert_eq!(view.columns, vec!["value"]);
        assert_eq!(view.selected, 1);
        assert_eq!(view.shown, 1);
        assert_eq!(view.rows[0].values["data"], serde_json::json!([10, 20, 30]));
        assert_eq!(view.rows[0].cells, vec!["{count=7,data=[10,20,30]}"]);
    }

    #[test]
    fn resolves_shader_reflection_bindings_and_reports_ambiguity() {
        let layout = LayoutType::Struct {
            name: "Globals".to_owned(),
            members: vec![LayoutMember {
                name: "scale".to_owned(),
                offset: 0,
                ty: LayoutType::Scalar(scalar(ScalarKind::Float, 32)),
                origin: lampas_shader::LayoutOrigin::Declared,
            }],
            size: 16,
        };
        let second = LayoutType::Struct {
            name: "Other".to_owned(),
            members: Vec::new(),
            size: 4,
        };
        let shaders = vec![
            binding(
                "shader:1",
                "uniform buffer",
                "Globals",
                0,
                2,
                Some(layout.clone()),
            ),
            binding("shader:1", "storage buffer", "other", 0, 3, Some(second)),
            binding("shader:2", "storage buffer", "items", 0, 5, None),
        ];
        let resolved =
            resolve_reflection_layout(&shaders, Some("shader:1"), Some("Globals")).unwrap();
        assert_eq!(resolved.layout, layout);
        assert_eq!(resolved.stride, 16);
        assert!(resolved.description.contains("binding=0:2"));
        let resolved = resolve_reflection_layout(&shaders, None, Some("0:2")).unwrap();
        assert_eq!(resolved.layout, layout);
        let error = resolve_reflection_layout(&shaders, None, Some("items")).unwrap_err();
        assert!(error.to_string().contains("has no reflection layout"));
        let error = resolve_reflection_layout(&shaders, None, None).unwrap_err();
        assert!(error.to_string().contains("ambiguous"));
        let error = resolve_reflection_layout(&shaders, Some("shader:9"), None).unwrap_err();
        assert!(error.to_string().contains("no buffer binding matches"));
    }

    #[test]
    fn rejects_invalid_selections_and_pages() {
        let layout = parse_format("f32x2", false).unwrap();
        let data = vec![0u8; 32];
        let mut stale = request(layout.clone(), data.clone());
        stale.offset = 40;
        assert!(
            BufferView::build(stale)
                .unwrap_err()
                .to_string()
                .contains("beyond content")
        );
        let mut short = request(layout.clone(), data.clone());
        short.count = Some(9);
        assert!(
            BufferView::build(short)
                .unwrap_err()
                .to_string()
                .contains("needs 72")
        );
        let mut narrow = request(layout.clone(), data.clone());
        narrow.stride = Some(4);
        assert!(
            BufferView::build(narrow)
                .unwrap_err()
                .to_string()
                .contains("exceeds stride")
        );
        let mut zero = request(layout.clone(), data.clone());
        zero.stride = Some(0);
        assert!(
            BufferView::build(zero)
                .unwrap_err()
                .to_string()
                .contains("greater than zero")
        );
        let mut page = request(layout.clone(), data.clone());
        page.page = Some(2);
        page.page_size = Some(3);
        assert!(
            BufferView::build(page)
                .unwrap_err()
                .to_string()
                .contains("beyond selected row count")
        );
        let mut empty = request(layout.clone(), data.clone());
        empty.page = Some(0);
        empty.page_size = Some(0);
        assert!(
            BufferView::build(empty)
                .unwrap_err()
                .to_string()
                .contains("page size")
        );
        let mut limit = request(layout.clone(), data.clone());
        limit.limit = Some(0);
        assert!(
            BufferView::build(limit)
                .unwrap_err()
                .to_string()
                .contains("limit")
        );
        let mut orphan = request(layout, data);
        orphan.page_size = Some(2);
        assert!(
            BufferView::build(orphan)
                .unwrap_err()
                .to_string()
                .contains("requires page")
        );
    }

    #[test]
    fn parses_and_decodes_packed_sub_byte_and_block_formats() {
        assert_eq!(
            parse_format("mxfp4", false).unwrap(),
            LayoutType::BlockScaled {
                scalar: scalar(ScalarKind::Float4E2M1, 4),
                block: 32,
            }
        );
        assert_eq!(
            parse_format("mxfp6e3m2", false).unwrap(),
            LayoutType::BlockScaled {
                scalar: scalar(ScalarKind::Float6E3M2, 6),
                block: 32,
            }
        );
        assert_eq!(
            parse_format("mxint8block", false).unwrap(),
            LayoutType::BlockScaled {
                scalar: scalar(ScalarKind::MxInt8, 8),
                block: 32,
            }
        );
        let packed = parse_format("f4e2m1x4", false).unwrap();
        assert_eq!(packed.size(), 2);
        let view = BufferView::build(request(packed, vec![0x42, 0x67])).unwrap();
        assert_eq!(view.columns, vec!["x", "y", "z", "w"]);
        assert_eq!(view.rows[0].cells, vec!["1.0", "2.0", "6.0", "4.0"]);
        assert_eq!(view.stride, 2);

        let f6 = parse_format("f6e2m3x2", false).unwrap();
        assert_eq!(f6.size(), 2);
        let mut data = vec![0u8; 2];
        data[0] = 0x08;
        data[1] = 0x03;
        let view = BufferView::build(request(f6, data)).unwrap();
        assert_eq!(view.rows[0].cells, vec!["1.0", "1.5"]);

        let block = parse_format("mxfp4", false).unwrap();
        let mut bytes = vec![128u8];
        bytes.extend(std::iter::repeat_n(0x42u8, 16));
        let view = BufferView::build(request(block, bytes)).unwrap();
        assert_eq!(view.columns.len(), 32);
        assert_eq!(view.columns[0], "value[0]");
        assert_eq!(view.columns[31], "value[31]");
        assert_eq!(view.rows[0].cells[0], "2.0");
        assert_eq!(view.rows[0].cells[1], "4.0");
        assert_eq!(view.stride, 17);
    }
}
