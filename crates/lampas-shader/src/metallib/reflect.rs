use std::rc::Rc;

use crate::binding::BindingKind;
use crate::dxbc::reflect::{ConstantBuffer, Reflection, ResourceBinding};
use crate::error::Result;
use crate::interface::{ScalarKind, ScalarType};
use crate::layout::{LayoutMember, LayoutType};
use crate::reflect::ShaderStage;

use super::airr::{self, Obj, Value};
use super::container::ProgramType;

const MAX_TYPE_DEPTH: u32 = 32;

fn align_up(value: u32, alignment: u32) -> u32 {
    if alignment == 0 {
        return value;
    }
    value.div_ceil(alignment).saturating_mul(alignment)
}

struct TypeBuilder<'a> {
    reflection: &'a airr::Reflection,
    depth: u32,
}

impl<'a> TypeBuilder<'a> {
    fn new(reflection: &'a airr::Reflection) -> Self {
        TypeBuilder {
            reflection,
            depth: 0,
        }
    }

    fn node(&self, value: &Value) -> Option<Rc<Obj>> {
        self.reflection.node(value)
    }

    fn scalar(&self, node: &Obj) -> Option<ScalarType> {
        let bits = node.integer("size")?.checked_mul(8)?;
        let width = u32::try_from(bits).ok()?;
        let kind = match node.kind {
            "BoolType" => ScalarKind::Bool,
            "CharType" | "ShortType" | "IntType" | "LongType" | "LLongType" => {
                ScalarKind::SignedInt
            }
            "UCharType" | "UShortType" | "UIntType" | "ULongType" | "ULLongType" => {
                ScalarKind::UnsignedInt
            }
            "HalfType" | "FloatType" | "DoubleType" => ScalarKind::Float,
            "BFloatType" => ScalarKind::BFloat16,
            _ => return None,
        };
        if width == 0 || width > 64 {
            return None;
        }
        Some(ScalarType { kind, width })
    }

    fn padded_vector(scalar: ScalarType, count: u32, packed: bool) -> Option<LayoutType> {
        if !(2..=4).contains(&count) {
            return None;
        }
        if count == 3 {
            let aligned = crate::layout::packed_bytes(scalar, 4);
            return Some(LayoutType::Padded {
                inner: Box::new(LayoutType::Vector { scalar, count }),
                size: aligned,
                align: aligned,
            });
        }
        if packed {
            let size = crate::layout::packed_bytes(scalar, count);
            return Some(LayoutType::Padded {
                inner: Box::new(LayoutType::Vector { scalar, count }),
                size,
                align: scalar.size().max(1),
            });
        }
        Some(LayoutType::Vector { scalar, count })
    }

    fn build(&mut self, node: &Obj) -> Option<LayoutType> {
        if self.depth >= MAX_TYPE_DEPTH {
            return None;
        }
        self.depth += 1;
        let result = self.build_inner(node);
        self.depth -= 1;
        result
    }

    fn build_inner(&mut self, node: &Obj) -> Option<LayoutType> {
        if let Some(scalar) = self.scalar(node) {
            return Some(if scalar.kind == ScalarKind::Bool {
                LayoutType::Padded {
                    inner: Box::new(LayoutType::Scalar(scalar)),
                    size: 1,
                    align: 1,
                }
            } else {
                LayoutType::Scalar(scalar)
            });
        }
        match node.kind {
            "VectorType" | "PackedVectorType" => {
                let element = node.object("element_type").and_then(|value| {
                    let value = Value::Object(value.clone());
                    self.node(&value)
                })?;
                let scalar = self.scalar(&element)?;
                let count = u32::try_from(node.integer("num_elements")?).ok()?;
                Self::padded_vector(scalar, count, node.kind == "PackedVectorType")
            }
            "MatrixType" => {
                let element = node.object("element_type").and_then(|value| {
                    let value = Value::Object(value.clone());
                    self.node(&value)
                })?;
                let scalar = self.scalar(&element)?;
                let rows = u32::try_from(node.integer("num_rows")?).ok()?;
                let columns = u32::try_from(node.integer("num_columns")?).ok()?;
                if !(2..=4).contains(&rows) || !(2..=4).contains(&columns) {
                    return None;
                }
                let stride = align_up(crate::layout::packed_bytes(scalar, rows), 16);
                Some(LayoutType::Matrix {
                    scalar,
                    rows,
                    columns,
                    stride,
                    row_major: false,
                })
            }
            "ArrayType" | "ArrayOfType" | "ArrayRefOfType" => {
                let element = node.object("element_type").and_then(|value| {
                    let value = Value::Object(value.clone());
                    self.node(&value)
                })?;
                let layout = self.build(&element)?;
                let count = node.integer("num_elements").map(|count| count as u32);
                let stride = align_up(layout.size(), layout.align());
                Some(LayoutType::Array {
                    element: Box::new(layout),
                    length: count,
                    stride,
                })
            }
            "StructType" => {
                let members = node.list("members")?;
                let mut layout_members = Vec::new();
                for member in members.iter() {
                    let Value::Object(member_node) = member else {
                        continue;
                    };
                    let Some(member) = self.node(&Value::Object(member_node.clone())) else {
                        continue;
                    };
                    if member.kind != "RecordField" {
                        continue;
                    }
                    let Some(type_value) = member.get("type").cloned() else {
                        continue;
                    };
                    let Some(type_node) = self.node(&type_value) else {
                        continue;
                    };
                    let ty = self.build(&type_node)?;
                    let offset = member
                        .integer("offset")
                        .and_then(|offset| u32::try_from(offset).ok())
                        .unwrap_or(0);
                    layout_members.push(LayoutMember {
                        name: member.text("name").unwrap_or_default().to_owned(),
                        offset,
                        ty,
                        origin: crate::layout::LayoutOrigin::Declared,
                    });
                }
                let size = node
                    .integer("size")
                    .and_then(|size| u32::try_from(size).ok())
                    .unwrap_or_else(|| {
                        layout_members
                            .iter()
                            .map(|member| member.offset.saturating_add(member.ty.size()))
                            .max()
                            .unwrap_or(0)
                    });
                Some(LayoutType::Struct {
                    name: node.text("name").unwrap_or_default().to_owned(),
                    members: layout_members,
                    size,
                })
            }
            "PointerType" => {
                let pointee = node.object("pointee_type").and_then(|value| {
                    let value = Value::Object(value.clone());
                    self.node(&value)
                })?;
                self.build(&pointee)
            }
            "VoidType" => Some(LayoutType::Opaque {
                name: "void".to_owned(),
                size: 0,
            }),
            _ => {
                let size = node
                    .integer("size")
                    .and_then(|size| u32::try_from(size).ok())
                    .unwrap_or(0);
                Some(LayoutType::Opaque {
                    name: node.kind.to_owned(),
                    size,
                })
            }
        }
    }
}

fn enum_value(object: &Obj, field: &str) -> Option<i64> {
    match object.get(field) {
        Some(Value::Enum { value, .. }) => Some(*value),
        _ => None,
    }
}

fn uint_value(object: &Obj, field: &str) -> Option<u32> {
    let value = object.object(field)?;
    if value.kind != "UIntValue" {
        return None;
    }
    u32::try_from(value.integer("value")?).ok()
}

fn struct_type_info_layout(
    reflection: &airr::Reflection,
    info: &Rc<Obj>,
    fallback_name: &str,
    depth: u32,
) -> Option<LayoutType> {
    if depth > MAX_TYPE_DEPTH {
        return None;
    }
    let fields = info.list("fields")?;
    let mut builder = TypeBuilder::new(reflection);
    let mut members = Vec::new();
    for field in fields.iter() {
        let Value::Object(field) = field else {
            continue;
        };
        if field.kind != "StructTypeInfoField" {
            continue;
        }
        let name = field
            .text("field_name")
            .unwrap_or_else(|| field.text("type_name").unwrap_or_default())
            .to_owned();
        let offset = u32::try_from(field.integer("offset").unwrap_or(0)).unwrap_or(0);
        let size = u32::try_from(field.integer("size").unwrap_or(0)).unwrap_or(0);
        let entries = field.integer("array_entries").unwrap_or(0) as u32;
        let nested_info = field
            .get("struct_type_info")
            .and_then(|value| reflection.node(value))
            .filter(|node| node.kind == "StructTypeInfo");
        let inline_type = field
            .get("inline_type_info")
            .and_then(|value| reflection.node(value));
        let ty = if let Some(node) = inline_type {
            builder.build(&node)?
        } else if let Some(nested) = nested_info {
            struct_type_info_layout(reflection, &nested, &name, depth + 1)?
        } else {
            let type_name = field.text("type_name").unwrap_or("unknown");
            crate::msl::parse_layout_text(type_name).unwrap_or(LayoutType::Opaque {
                name: type_name.to_owned(),
                size,
            })
        };
        let ty = if entries > 1 {
            let stride = if size > 0 && size % entries == 0 {
                size / entries
            } else {
                align_up(ty.size(), ty.align())
            };
            LayoutType::Array {
                element: Box::new(ty),
                length: Some(entries),
                stride,
            }
        } else {
            ty
        };
        members.push(LayoutMember {
            name,
            offset,
            ty,
            origin: crate::layout::LayoutOrigin::Declared,
        });
    }
    let size = members
        .iter()
        .map(|member| member.offset.saturating_add(member.ty.size()))
        .max()
        .unwrap_or(0);
    Some(LayoutType::Struct {
        name: fallback_name.to_owned(),
        members,
        size,
    })
}

fn argument_layout(
    reflection: &airr::Reflection,
    argument: &Obj,
    name: &str,
) -> Option<LayoutType> {
    if let Some(info) = argument
        .get("struct_type_info")
        .and_then(|value| reflection.node(value))
        .filter(|node| node.kind == "StructTypeInfo")
        && let Some(layout) = struct_type_info_layout(reflection, &info, name, 0)
    {
        return Some(layout);
    }
    if let Some(inline) = argument.get("inline_type_info")
        && let Some(node) = reflection.node(inline)
    {
        let mut builder = TypeBuilder::new(reflection);
        if let Some(layout) = builder.build(&node) {
            return Some(layout);
        }
    }
    let size = argument
        .integer("buffer_size")
        .and_then(|size| u32::try_from(size).ok())
        .or_else(|| uint_value(argument, "type_size"))
        .unwrap_or(0);
    if size == 0 {
        return None;
    }
    let type_name = argument.text("type_name").unwrap_or(name);
    if let Some(layout) = crate::msl::parse_layout_text(type_name) {
        return Some(layout);
    }
    Some(LayoutType::Opaque {
        name: type_name.to_owned(),
        size,
    })
}

fn resource_binding(
    kind: BindingKind,
    argument: &Obj,
    name: String,
    layout: Option<LayoutType>,
) -> Option<ResourceBinding> {
    let register = uint_value(argument, "location_index").unwrap_or(0);
    let count = uint_value(argument, "location_count").unwrap_or(1).max(1);
    Some(ResourceBinding {
        name,
        kind,
        register,
        space: 0,
        count,
        layout,
    })
}

fn buffer_kind(argument: &Obj) -> BindingKind {
    let address_space = enum_value(argument, "address_space").unwrap_or(1);
    if argument.kind == "ConstantArg" || address_space == 2 {
        return BindingKind::UniformBuffer;
    }
    let read_only = matches!(enum_value(argument, "access_qualifier"), Some(1));
    BindingKind::StorageBuffer { read_only }
}

fn texture_kind(argument: &Obj) -> BindingKind {
    match enum_value(argument, "access_qualifier") {
        Some(2) => BindingKind::StorageImage { read_only: false },
        Some(3) => BindingKind::StorageImage { read_only: false },
        _ => BindingKind::SampledImage {
            depth: false,
            arrayed: false,
            multisampled: false,
            combined: false,
        },
    }
}

fn stage_of(node: &Obj, program: ProgramType) -> ShaderStage {
    match node.kind {
        "KernelFunction" => ShaderStage::Compute,
        "VertexFunction" => ShaderStage::Vertex,
        "FragmentFunction" => ShaderStage::Fragment,
        "MeshFunction" => ShaderStage::Mesh,
        "ObjectFunction" => ShaderStage::Object,
        _ => match program {
            ProgramType::Vertex => ShaderStage::Vertex,
            ProgramType::Fragment => ShaderStage::Fragment,
            ProgramType::Mesh => ShaderStage::Mesh,
            ProgramType::Object => ShaderStage::Object,
            ProgramType::Intersection => ShaderStage::Intersection,
            _ => ShaderStage::Compute,
        },
    }
}

fn function_lists(program: ProgramType) -> Vec<&'static str> {
    match program {
        ProgramType::Compute => vec!["kernel_functions"],
        ProgramType::Vertex => vec!["vertex_functions"],
        ProgramType::Fragment => vec!["fragment_functions"],
        ProgramType::Mesh => vec!["mesh_functions"],
        ProgramType::Object => vec!["object_functions"],
        ProgramType::Intersection => vec!["intersection_functions"],
        ProgramType::Visible => vec!["visible_functions"],
        ProgramType::CoreImage => vec!["ci_functions"],
        ProgramType::Unqualified => Vec::new(),
    }
}

fn select_function(
    reflection: &airr::Reflection,
    name: &str,
    program: ProgramType,
) -> Option<Rc<Obj>> {
    let mut candidates = function_lists(program);
    candidates.extend([
        "kernel_functions",
        "vertex_functions",
        "fragment_functions",
        "mesh_functions",
        "object_functions",
        "intersection_functions",
        "visible_functions",
        "ci_functions",
    ]);
    let mut seen = std::collections::HashSet::new();
    for list in candidates {
        if !seen.insert(list) {
            continue;
        }
        for function in reflection.functions(list) {
            if function.text("name") == Some(name) {
                return Some(function);
            }
        }
    }
    None
}

pub fn reflect(bytes: &[u8], function: &str, program: ProgramType) -> Result<Option<Reflection>> {
    let reflection = airr::parse(bytes)?;
    let Some(node) = select_function(&reflection, function, program) else {
        return Ok(None);
    };
    let stage = stage_of(&node, program);
    let mut bindings = Vec::new();
    let mut constant_buffers = Vec::new();
    let Some(arguments) = node.list("arguments") else {
        return Ok(Some(Reflection {
            stage,
            constant_buffers,
            bindings,
            linalg_matrices: Vec::new(),
            shader_model: None,
            entries: Vec::new(),
            features: Vec::new(),
        }));
    };
    for value in arguments.iter() {
        let Some(argument) = reflection.node(value) else {
            continue;
        };
        let name = argument.text("name").unwrap_or_default().to_owned();
        match argument.kind {
            "BufferArg" | "IndirectBufferArg" | "ConstantArg" => {
                let kind = buffer_kind(&argument);
                let layout = kind
                    .buffered()
                    .then(|| argument_layout(&reflection, &argument, &name))
                    .flatten();
                if let Some(binding) =
                    resource_binding(kind, &argument, name.clone(), layout.clone())
                {
                    if kind == BindingKind::UniformBuffer
                        && let Some(layout) = layout
                    {
                        constant_buffers.push(ConstantBuffer {
                            name: name.clone(),
                            register: binding.register,
                            space: binding.space,
                            count: binding.count.max(1),
                            layout,
                        });
                    }
                    bindings.push(binding);
                }
            }
            "TextureArg" => {
                if let Some(binding) =
                    resource_binding(texture_kind(&argument), &argument, name, None)
                {
                    bindings.push(binding);
                }
            }
            "SamplerArg" => {
                if let Some(binding) = resource_binding(
                    BindingKind::Sampler { comparison: false },
                    &argument,
                    name,
                    None,
                ) {
                    bindings.push(binding);
                }
            }
            "InstanceAccelerationStructureArg" | "PrimitiveAccelerationStructureArg" => {
                if let Some(binding) =
                    resource_binding(BindingKind::AccelerationStructure, &argument, name, None)
                {
                    bindings.push(binding);
                }
            }
            _ => {}
        }
    }
    Ok(Some(Reflection {
        stage,
        constant_buffers,
        bindings,
        linalg_matrices: Vec::new(),
        shader_model: None,
        entries: Vec::new(),
        features: Vec::new(),
    }))
}
