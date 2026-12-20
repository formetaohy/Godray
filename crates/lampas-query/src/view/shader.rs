use serde::Serialize;

use lampas_shader::LayoutType;
use lampas_shader::debug::{ShaderDebugInfo, ShaderLine};

use crate::reflection::{
    BindingReflection, ConstantDataReflection, EntryReflection, HeapBindingReflection,
    PushConstantReflection, ShaderReflection,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LayoutEntryView {
    pub path: String,
    pub offset: u32,
    pub size: u32,
    #[serde(rename = "type")]
    pub type_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stride: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row_major: Option<bool>,
    pub inferred: bool,
}

impl LayoutEntryView {
    pub fn list(layout: &LayoutType) -> Vec<Self> {
        layout
            .entries("", 0)
            .into_iter()
            .map(|entry| Self {
                path: entry.path,
                offset: entry.offset,
                size: entry.size,
                type_name: entry.type_name,
                stride: entry.stride,
                row_major: entry.row_major,
                inferred: entry.origin.is_inferred(),
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EntryReflectionView {
    pub stage: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workgroup: Option<[u32; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_shared_limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_shared_bytes: Option<u32>,
}

impl From<&EntryReflection> for EntryReflectionView {
    fn from(entry: &EntryReflection) -> Self {
        Self {
            stage: entry.stage.clone(),
            name: entry.name.clone(),
            workgroup: entry.workgroup,
            group_shared_limit: entry.group_shared_limit,
            group_shared_bytes: entry.group_shared_bytes,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BindingReflectionView {
    pub kind: String,
    pub set: u32,
    pub binding: u32,
    pub array: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub layout: Vec<LayoutEntryView>,
}

impl From<&BindingReflection> for BindingReflectionView {
    fn from(binding: &BindingReflection) -> Self {
        Self {
            kind: binding.kind.clone(),
            set: binding.set,
            binding: binding.binding,
            array: binding.array.clone(),
            name: binding.name.clone(),
            size: binding.size,
            layout: binding
                .layout
                .as_ref()
                .map(LayoutEntryView::list)
                .unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HeapBindingReflectionView {
    pub heap: String,
    pub kind: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dynamic: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub layout: Vec<LayoutEntryView>,
}

impl From<&HeapBindingReflection> for HeapBindingReflectionView {
    fn from(binding: &HeapBindingReflection) -> Self {
        Self {
            heap: binding.heap.clone(),
            kind: binding.kind.clone(),
            name: binding.name.clone(),
            size: binding.size,
            index: binding.index,
            dynamic: binding.dynamic,
            layout: binding
                .layout
                .as_ref()
                .map(LayoutEntryView::list)
                .unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PushConstantReflectionView {
    pub variable: u32,
    pub name: String,
    pub size: u32,
    pub bank: u32,
    pub member_offset: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub layout: Vec<LayoutEntryView>,
}

impl From<&PushConstantReflection> for PushConstantReflectionView {
    fn from(block: &PushConstantReflection) -> Self {
        Self {
            variable: block.variable,
            name: block.name.clone(),
            size: block.size,
            bank: block.bank,
            member_offset: block.member_offset,
            layout: block
                .layout
                .as_ref()
                .map(LayoutEntryView::list)
                .unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TypeReflectionView {
    pub kind: String,
    pub component: String,
    pub component_bits: u32,
    pub packed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub components: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dynamic: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub id_count: bool,
}

impl From<&crate::reflection::TypeReflection> for TypeReflectionView {
    fn from(ty: &crate::reflection::TypeReflection) -> Self {
        Self {
            kind: ty.kind.clone(),
            component: ty.component.clone(),
            component_bits: ty.component_bits,
            packed: ty.packed,
            components: ty.components,
            rows: ty.rows,
            columns: ty.columns,
            scope: ty.scope.clone(),
            usage: ty.usage.clone(),
            bytes: ty.bytes,
            dynamic: ty.dynamic,
            id_count: ty.id_count,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ConstantDataReflectionView {
    pub id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub specialization: bool,
    pub element_bits: u32,
    pub elements: u32,
    pub utf8: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl From<&ConstantDataReflection> for ConstantDataReflectionView {
    fn from(constant: &ConstantDataReflection) -> Self {
        Self {
            id: constant.id,
            name: constant.name.clone(),
            specialization: constant.specialization,
            element_bits: constant.element_bits,
            elements: constant.elements,
            utf8: constant.utf8,
            text: constant.text.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ShaderReflectionView {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shader_model: Option<String>,
    pub entries: Vec<EntryReflectionView>,
    pub bindings: Vec<BindingReflectionView>,
    pub heap_bindings: Vec<HeapBindingReflectionView>,
    pub push_constants: Vec<PushConstantReflectionView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub types: Vec<TypeReflectionView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub constant_data: Vec<ConstantDataReflectionView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue: Option<String>,
}

impl From<&ShaderReflection> for ShaderReflectionView {
    fn from(shader: &ShaderReflection) -> Self {
        Self {
            label: shader.label.clone(),
            stage: shader.stage.clone(),
            shader_model: shader.shader_model.clone(),
            entries: shader.entries.iter().map(Into::into).collect(),
            bindings: shader.bindings.iter().map(Into::into).collect(),
            heap_bindings: shader.heap_bindings.iter().map(Into::into).collect(),
            push_constants: shader.push_constants.iter().map(Into::into).collect(),
            types: shader.types.iter().map(Into::into).collect(),
            features: shader.features.clone(),
            constant_data: shader.constant_data.iter().map(Into::into).collect(),
            issue: shader.issue.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ReflectionView {
    pub shaders: Vec<ShaderReflectionView>,
}

impl ReflectionView {
    pub fn new(shaders: &[ShaderReflection]) -> Self {
        Self {
            shaders: shaders.iter().map(Into::into).collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ShaderEntryPointView {
    pub stage: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workgroup: Option<[u32; 3]>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ShaderBindingView {
    pub set: u32,
    pub binding: u32,
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ShaderHeapBindingView {
    pub heap: String,
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ShaderFunctionView {
    pub id: u32,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ShaderLineView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function: Option<String>,
    pub offset: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub line: u32,
    pub column: u32,
}

impl ShaderLineView {
    pub fn new(line: &ShaderLine, function: Option<&str>) -> Self {
        Self {
            function: function.map(str::to_owned),
            offset: line.offset,
            file: line.file.clone(),
            line: line.line,
            column: line.column,
        }
    }

    pub fn push_info(
        out: &mut Vec<ShaderLineView>,
        info: &ShaderDebugInfo,
        function: Option<&str>,
    ) {
        out.extend(
            info.line_table
                .iter()
                .map(|line| ShaderLineView::new(line, function)),
        );
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ShaderView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<u32>,
    pub owner: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub words: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<ShaderEntryPointView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bindings: Vec<ShaderBindingView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub heap_bindings: Vec<ShaderHeapBindingView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push_constant_bytes: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub used_by: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub functions: Vec<ShaderFunctionView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exports: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_output: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class_linkage: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub line_table: Vec<ShaderLineView>,
}

fn quote_debug(text: &str) -> String {
    let bare = !text.is_empty()
        && text.chars().all(|character| {
            !character.is_whitespace() && character != '"' && !character.is_control()
        });
    if bare {
        return text.to_owned();
    }
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for character in text.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}

pub fn debug_columns(info: Option<&ShaderDebugInfo>) -> String {
    match info {
        Some(info) => format!(
            "{} {} {}",
            info.language.as_deref().unwrap_or("-"),
            info.source
                .as_deref()
                .map(quote_debug)
                .unwrap_or_else(|| "-".to_owned()),
            info.line_table.len()
        ),
        None => "- - 0".to_owned(),
    }
}

pub fn debug_line_rows(owner: &str, info: Option<&ShaderDebugInfo>) -> Vec<String> {
    let Some(info) = info else {
        return Vec::new();
    };
    let mut view = ShaderView::default();
    ShaderLineView::push_info(&mut view.line_table, info, None);
    view.line_rows(owner)
}

impl ShaderView {
    pub fn debug_columns(&self) -> String {
        format!(
            "{} {} {}",
            self.language.as_deref().unwrap_or("-"),
            self.source
                .as_deref()
                .map(quote_debug)
                .unwrap_or_else(|| "-".to_owned()),
            self.line_table.len()
        )
    }

    pub fn line_rows(&self, owner: &str) -> Vec<String> {
        self.line_table
            .iter()
            .map(|line| {
                let function = line
                    .function
                    .as_deref()
                    .map(|function| format!(" function={}", quote_debug(function)))
                    .unwrap_or_default();
                format!(
                    "line owner={} offset={} file={} line={} column={}{function}",
                    quote_debug(owner),
                    line.offset,
                    line.file
                        .as_deref()
                        .map(quote_debug)
                        .unwrap_or_else(|| "-".to_owned()),
                    line.line,
                    line.column
                )
            })
            .collect()
    }

    pub fn with_debug_info(mut self, info: Option<&ShaderDebugInfo>) -> Self {
        if let Some(info) = info {
            self.language = info.language.clone();
            self.source = info.source.clone();
            ShaderLineView::push_info(&mut self.line_table, info, None);
        }
        self
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ShadersView {
    pub shaders: Vec<ShaderView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ShaderMatchView {
    pub shader: String,
    pub stage: String,
    pub line: usize,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ShaderSearchView {
    pub total: usize,
    pub shown: usize,
    pub matches: Vec<ShaderMatchView>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_shader::{LayoutMember, LayoutOrigin, ScalarType};

    #[test]
    fn reflection_view_expands_layout_entries_and_issues() {
        let layout = LayoutType::Struct {
            name: "Globals".to_owned(),
            members: vec![LayoutMember {
                name: "scale".to_owned(),
                offset: 0,
                ty: LayoutType::Scalar(ScalarType {
                    kind: lampas_shader::ScalarKind::Float,
                    width: 32,
                }),
                origin: LayoutOrigin::Declared,
            }],
            size: 16,
        };
        let shaders = vec![
            ShaderReflection {
                label: "shader:1".to_owned(),
                stage: Some("vertex".to_owned()),
                shader_model: None,
                entries: vec![EntryReflection {
                    stage: "vertex".to_owned(),
                    name: "main".to_owned(),
                    workgroup: None,
                    group_shared_limit: None,
                    group_shared_bytes: None,
                }],
                bindings: vec![BindingReflection {
                    kind: "uniform buffer".to_owned(),
                    set: 0,
                    binding: 2,
                    array: "scalar".to_owned(),
                    name: "Globals".to_owned(),
                    size: Some(16),
                    layout: Some(layout),
                }],
                heap_bindings: Vec::new(),
                push_constants: Vec::new(),
                types: Vec::new(),
                features: Vec::new(),
                constant_data: Vec::new(),
                issue: None,
            },
            ShaderReflection {
                label: "shader:2".to_owned(),
                stage: None,
                shader_model: None,
                entries: Vec::new(),
                bindings: Vec::new(),
                heap_bindings: Vec::new(),
                push_constants: Vec::new(),
                types: Vec::new(),
                features: Vec::new(),
                constant_data: Vec::new(),
                issue: Some("broken".to_owned()),
            },
        ];
        let view = ReflectionView::new(&shaders);
        let json = serde_json::to_value(&view).unwrap();
        assert_eq!(json["shaders"][0]["label"], "shader:1");
        assert_eq!(json["shaders"][0]["entries"][0]["name"], "main");
        let binding = &json["shaders"][0]["bindings"][0];
        assert_eq!(binding["kind"], "uniform buffer");
        assert_eq!(binding["set"], 0);
        assert_eq!(binding["binding"], 2);
        assert_eq!(binding["size"], 16);
        assert_eq!(binding["layout"][0]["path"], "");
        assert_eq!(binding["layout"][1]["path"], "scale");
        assert_eq!(binding["layout"][1]["offset"], 0);
        assert_eq!(binding["layout"][1]["type"], "float");
        assert_eq!(binding["layout"][1]["inferred"], false);
        assert_eq!(json["shaders"][1]["issue"], "broken");
    }
}
