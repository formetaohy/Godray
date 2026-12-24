use std::fmt::Write as _;

use godray_shader::LayoutType;

use crate::adapter::format::quote;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageIoColumnReflection {
    pub name: String,
    pub semantic: Option<String>,
    pub location: Option<u32>,
    pub component: Option<u32>,
    pub format: String,
    pub builtin: Option<String>,
    pub components: u8,
    pub array: Option<u32>,
    pub patch: bool,
    pub per_primitive: bool,
    pub flat: bool,
    pub no_perspective: bool,
    pub centroid: bool,
    pub sample: bool,
}

impl From<&godray_shader::stageio::StageColumn> for StageIoColumnReflection {
    fn from(column: &godray_shader::stageio::StageColumn) -> Self {
        Self {
            name: column.name.clone(),
            semantic: column.semantic.clone(),
            location: column.location,
            component: column.component,
            format: column.format.clone(),
            builtin: column.builtin.clone(),
            components: column.components,
            array: column.array,
            patch: column.patch,
            per_primitive: column.per_primitive,
            flat: column.flat,
            no_perspective: column.no_perspective,
            centroid: column.centroid,
            sample: column.sample,
        }
    }
}

pub fn stage_io_columns(
    io: &godray_shader::stageio::StageIo,
) -> (Vec<StageIoColumnReflection>, Vec<StageIoColumnReflection>) {
    (
        io.inputs
            .iter()
            .map(StageIoColumnReflection::from)
            .collect(),
        io.outputs
            .iter()
            .map(StageIoColumnReflection::from)
            .collect(),
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryReflection {
    pub stage: String,
    pub name: String,
    pub workgroup: Option<[u32; 3]>,
    pub group_shared_limit: Option<u32>,
    pub group_shared_bytes: Option<u32>,
    pub inputs: Vec<StageIoColumnReflection>,
    pub outputs: Vec<StageIoColumnReflection>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BindingReflection {
    pub kind: String,
    pub set: u32,
    pub binding: u32,
    pub array: String,
    pub name: String,
    pub size: Option<u32>,
    pub layout: Option<LayoutType>,
}

impl Eq for BindingReflection {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeapBindingReflection {
    pub heap: String,
    pub kind: String,
    pub name: String,
    pub size: Option<u32>,
    pub index: Option<u32>,
    pub dynamic: bool,
    pub layout: Option<LayoutType>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushConstantReflection {
    pub variable: u32,
    pub name: String,
    pub size: u32,
    pub bank: u32,
    pub member_offset: u32,
    pub layout: Option<LayoutType>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeReflection {
    pub kind: String,
    pub component: String,
    pub component_bits: u32,
    pub packed: bool,
    pub components: Option<u32>,
    pub rows: Option<u32>,
    pub columns: Option<u32>,
    pub shape: Option<Vec<u32>>,
    pub scope: Option<String>,
    pub usage: Option<String>,
    pub bytes: Option<u64>,
    pub dynamic: bool,
    pub id_count: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConstantDataReflection {
    pub id: u32,
    pub name: Option<String>,
    pub specialization: bool,
    pub element_bits: u32,
    pub elements: u32,
    pub utf8: bool,
    pub text: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderReflection {
    pub label: String,
    pub stage: Option<String>,
    pub shader_model: Option<String>,
    pub entries: Vec<EntryReflection>,
    pub bindings: Vec<BindingReflection>,
    pub heap_bindings: Vec<HeapBindingReflection>,
    pub push_constants: Vec<PushConstantReflection>,
    pub types: Vec<TypeReflection>,
    pub features: Vec<String>,
    pub constant_data: Vec<ConstantDataReflection>,
    pub issue: Option<String>,
}

fn append_layout(out: &mut String, label: &str, selector: &str, layout: &LayoutType) {
    for entry in layout.entries("", 0) {
        let _ = write!(
            out,
            "layout {label} {selector} path={} offset={} size={} type={}",
            quote(&entry.path),
            entry.offset,
            entry.size,
            quote(&entry.type_name)
        );
        if let Some(stride) = entry.stride {
            let _ = write!(out, " stride={stride}");
        }
        if let Some(row_major) = entry.row_major {
            let _ = write!(out, " rowMajor={}", u8::from(row_major));
        }
        if entry.origin.is_inferred() {
            out.push_str(" inferred=1");
        }
        out.push('\n');
    }
}

pub fn matches_filter(label: &str, filter: &str) -> bool {
    label == filter || label.split(':').any(|part| part == filter)
}

pub fn filtered(
    shaders: Vec<ShaderReflection>,
    filter: Option<&str>,
) -> Result<Vec<ShaderReflection>, crate::listing::UnknownKind> {
    let Some(filter) = filter else {
        return Ok(shaders);
    };
    if !shaders
        .iter()
        .any(|shader| matches_filter(&shader.label, filter))
    {
        return Err(crate::listing::UnknownKind::new(
            "shader",
            filter,
            shaders.iter().map(|shader| shader.label.clone()),
        ));
    }
    Ok(shaders
        .into_iter()
        .filter(|shader| matches_filter(&shader.label, filter))
        .collect())
}

pub fn reflection_text(shaders: &[ShaderReflection], limit: Option<usize>) -> String {
    let shown = limit.map_or(shaders.len(), |limit| limit.min(shaders.len()));
    let mut out = format!("shaders {}\n", shaders.len());
    for shader in &shaders[..shown] {
        let _ = write!(out, "shader {}", shader.label);
        if let Some(stage) = &shader.stage {
            let _ = write!(out, " stage={}", quote(stage));
        }
        out.push('\n');
        if let Some(issue) = &shader.issue {
            let _ = writeln!(out, "issue {} {}", shader.label, quote(issue));
            continue;
        }
        if let Some(version) = &shader.shader_model {
            let _ = writeln!(
                out,
                "shaderModel {} version={}",
                shader.label,
                quote(version)
            );
        }
        for entry in &shader.entries {
            let _ = write!(
                out,
                "entry {} stage={} name={}",
                shader.label,
                quote(&entry.stage),
                quote(&entry.name)
            );
            if let Some(workgroup) = entry.workgroup {
                let _ = write!(
                    out,
                    " workgroup={}x{}x{}",
                    workgroup[0], workgroup[1], workgroup[2]
                );
            }
            if let Some(limit) = entry.group_shared_limit {
                let _ = write!(out, " groupSharedLimit={limit}");
            }
            if let Some(bytes) = entry.group_shared_bytes {
                let _ = write!(out, " groupSharedBytes={bytes}");
            }
            out.push('\n');
            for (direction, columns) in [("input", &entry.inputs), ("output", &entry.outputs)] {
                for column in columns {
                    let _ = write!(
                        out,
                        "io {} stage={} entry={} dir={} name={}",
                        shader.label,
                        quote(&entry.stage),
                        quote(&entry.name),
                        direction,
                        quote(&column.name)
                    );
                    if let Some(location) = column.location {
                        let _ = write!(out, " location={location}");
                    }
                    if let Some(semantic) = &column.semantic {
                        let _ = write!(out, " semantic={}", quote(semantic));
                    }
                    if let Some(component) = column.component {
                        let _ = write!(out, " component={component}");
                    }
                    let _ = write!(
                        out,
                        " type={} components={}",
                        quote(&column.format),
                        column.components
                    );
                    if let Some(builtin) = &column.builtin {
                        let _ = write!(out, " builtin={}", quote(builtin));
                    }
                    if let Some(array) = column.array {
                        let _ = write!(out, " array={array}");
                    }
                    if column.patch {
                        out.push_str(" patch=1");
                    }
                    if column.per_primitive {
                        out.push_str(" perPrimitive=1");
                    }
                    if column.flat {
                        out.push_str(" flat=1");
                    }
                    if column.no_perspective {
                        out.push_str(" noPerspective=1");
                    }
                    if column.centroid {
                        out.push_str(" centroid=1");
                    }
                    if column.sample {
                        out.push_str(" sample=1");
                    }
                    out.push('\n');
                }
            }
        }
        for binding in &shader.bindings {
            let _ = write!(
                out,
                "binding {} kind={} set={} binding={} array={} name={}",
                shader.label,
                quote(&binding.kind),
                binding.set,
                binding.binding,
                quote(&binding.array),
                quote(&binding.name)
            );
            if let Some(size) = binding.size {
                let _ = write!(out, " size={size}");
            }
            out.push('\n');
            if let Some(layout) = &binding.layout {
                let selector = format!("binding={}:{}", binding.set, binding.binding);
                append_layout(&mut out, &shader.label, &selector, layout);
            }
        }
        for binding in &shader.heap_bindings {
            let _ = write!(
                out,
                "heap {} heap={} kind={} name={}",
                shader.label,
                quote(&binding.heap),
                quote(&binding.kind),
                quote(&binding.name)
            );
            if let Some(index) = binding.index {
                let _ = write!(out, " index={index}");
            }
            if binding.dynamic {
                out.push_str(" dynamic=1");
            }
            if let Some(size) = binding.size {
                let _ = write!(out, " size={size}");
            }
            out.push('\n');
            if let Some(layout) = &binding.layout {
                let selector = match binding.index {
                    Some(index) => format!("heap={}:{index}", binding.heap),
                    None => format!("heap={}:{}", binding.heap, quote(&binding.name)),
                };
                append_layout(&mut out, &shader.label, &selector, layout);
            }
        }
        for block in &shader.push_constants {
            let _ = writeln!(
                out,
                "pushConstant {} variable={} name={} size={} bank={} memberOffset={}",
                shader.label,
                block.variable,
                quote(&block.name),
                block.size,
                block.bank,
                block.member_offset
            );
            if let Some(layout) = &block.layout {
                let selector = format!("pushConstant={}", block.variable);
                append_layout(&mut out, &shader.label, &selector, layout);
            }
        }
        for ty in &shader.types {
            let _ = write!(
                out,
                "type {} kind={} component={} componentBits={} packed={}",
                shader.label,
                quote(&ty.kind),
                quote(&ty.component),
                ty.component_bits,
                u8::from(ty.packed)
            );
            if let Some(components) = ty.components {
                let _ = write!(out, " components={components}");
            }
            if ty.dynamic {
                out.push_str(" dynamic=1");
            }
            if ty.id_count {
                out.push_str(" idCount=1");
            }
            if let Some(rows) = ty.rows {
                let _ = write!(out, " rows={rows}");
            }
            if let Some(columns) = ty.columns {
                let _ = write!(out, " columns={columns}");
            }
            if let Some(shape) = &ty.shape {
                let _ = write!(
                    out,
                    " shape={}",
                    shape
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join("x")
                );
            }
            if let Some(scope) = &ty.scope {
                let _ = write!(out, " scope={}", quote(scope));
            }
            if let Some(usage) = &ty.usage {
                let _ = write!(out, " usage={}", quote(usage));
            }
            if let Some(bytes) = ty.bytes {
                let _ = write!(out, " bytes={bytes}");
            }
            out.push('\n');
        }
        for feature in &shader.features {
            let _ = writeln!(out, "feature {} name={}", shader.label, quote(feature));
        }
        for constant in &shader.constant_data {
            let _ = write!(
                out,
                "constantData {} id={} elementBits={} elements={} utf8={}",
                shader.label,
                constant.id,
                constant.element_bits,
                constant.elements,
                u8::from(constant.utf8)
            );
            if constant.specialization {
                out.push_str(" specialization=1");
            }
            if let Some(name) = &constant.name {
                let _ = write!(out, " name={}", quote(name));
            }
            if let Some(text) = &constant.text {
                let _ = write!(out, " text={}", quote(text));
            }
            out.push('\n');
        }
    }
    if shown < shaders.len() {
        let _ = writeln!(out, "more {}", shaders.len() - shown);
    }
    out
}
