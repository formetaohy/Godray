use crate::binding::BindingKind;
use crate::dxbc::reflect::{ConstantBuffer, Reflection, ResourceBinding};
use crate::layout::{LayoutMember, LayoutOrigin, LayoutType};
use crate::msl::msl_basic_layout;
use crate::reflect::ShaderStage;

use super::ir::{GlobalKind, MdRef, MetadataItem, Module};

const MAX_LAYOUT_DEPTH: u32 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
    ReadWrite,
    Sample,
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StructField {
    pub offset: u32,
    pub size: u32,
    pub array_length: u32,
    pub type_name: String,
    pub name: String,
    pub nested: Option<Box<LayoutInfo>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayoutInfo {
    pub fields: Vec<StructField>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputDescriptor {
    pub kind: String,
    pub name: Option<String>,
    pub type_name: Option<String>,
    pub location_index: Option<u32>,
    pub location_count: Option<u32>,
    pub render_target: Option<u32>,
    pub data_index: Option<u32>,
    pub clip_distance_array_size: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchInfo {
    pub domain: String,
    pub control_points: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshInfo {
    pub vertex_outputs: Vec<OutputDescriptor>,
    pub primitive_outputs: Vec<OutputDescriptor>,
    pub max_vertices: u32,
    pub max_primitives: u32,
    pub topology: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArgumentDescriptor {
    pub param_index: u32,
    pub kind: String,
    pub location_index: Option<u32>,
    pub location_count: Option<u32>,
    pub address_space: Option<u32>,
    pub buffer_size: Option<u32>,
    pub arg_type_size: Option<u32>,
    pub arg_type_align_size: Option<u32>,
    pub arg_type_name: Option<String>,
    pub arg_name: Option<String>,
    pub access: Access,
    pub unused: bool,
    pub layout: Option<LayoutInfo>,
    pub mesh: Option<MeshInfo>,
    pub raw_kind_index: Option<MdRef>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AirVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AirLanguageVersion {
    pub name: String,
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryPoint {
    pub function: String,
    pub function_value: u32,
    pub global_index: usize,
    pub stage: ShaderStage,
    pub outputs: Vec<OutputDescriptor>,
    pub arguments: Vec<ArgumentDescriptor>,
    pub patch: Option<PatchInfo>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Interface {
    pub entries: Vec<EntryPoint>,
    pub version: Option<AirVersion>,
    pub language_version: Option<AirLanguageVersion>,
}

impl Interface {
    pub fn entry(&self, function: &str, stage: Option<ShaderStage>) -> Option<&EntryPoint> {
        self.entries.iter().find(|entry| {
            entry.function == function && stage.is_none_or(|stage| entry.stage == stage)
        })
    }

    pub fn by_name(&self, function: &str) -> Option<&EntryPoint> {
        self.entries.iter().find(|entry| entry.function == function)
    }
}

fn named_stage(name: &str) -> Option<ShaderStage> {
    Some(match name {
        "air.kernel" => ShaderStage::Compute,
        "air.vertex" => ShaderStage::Vertex,
        "air.fragment" => ShaderStage::Fragment,
        "air.mesh" => ShaderStage::Mesh,
        "air.object" => ShaderStage::Object,
        "air.tile" => ShaderStage::Tile,
        _ => return None,
    })
}

pub fn parse(module: &Module) -> Interface {
    let mut interface = Interface {
        entries: Vec::new(),
        version: parse_version(module, "air.version").map(|fields| AirVersion {
            major: fields.first().copied().unwrap_or(0),
            minor: fields.get(1).copied().unwrap_or(0),
            patch: fields.get(2).copied().unwrap_or(0),
        }),
        language_version: None,
    };
    if let Some(operands) = named_node(module, "air.language_version") {
        let mut strings = operands
            .iter()
            .filter_map(|operand| md_string(module, *operand));
        if let Some(name) = strings.next() {
            let fields: Vec<u32> = operands
                .iter()
                .filter_map(|operand| md_integer(module, *operand))
                .take(3)
                .map(|value| u32::try_from(value).unwrap_or(0))
                .collect();
            interface.language_version = Some(AirLanguageVersion {
                name: name.to_owned(),
                major: fields.first().copied().unwrap_or(0),
                minor: fields.get(1).copied().unwrap_or(0),
                patch: fields.get(2).copied().unwrap_or(0),
            });
        }
    }
    for (name, operands) in &module.metadata.named {
        let Some(stage) = named_stage(name) else {
            continue;
        };
        for operand in operands {
            let Some(MetadataItem::Node {
                operands: entry, ..
            }) = module.metadata.resolve(*operand)
            else {
                continue;
            };
            if entry.len() < 3 {
                continue;
            }
            let Some((function_value, function)) = entry_function(module, entry[0]) else {
                continue;
            };
            let outputs = parse_outputs(module, entry[1]);
            let arguments = parse_arguments(module, entry[2]);
            let patch = parse_patch(module, &entry[3..]);
            interface.entries.push(EntryPoint {
                function,
                function_value,
                global_index: function_value as usize,
                stage,
                outputs,
                arguments,
                patch,
            });
        }
    }
    interface
}

fn parse_patch(module: &Module, extra: &[MdRef]) -> Option<PatchInfo> {
    let mut domain = None;
    let mut control_points = 0;
    for reference in extra {
        let Some(MetadataItem::Node { operands, .. }) = module.metadata.resolve(*reference) else {
            continue;
        };
        let mut index = 0usize;
        while index < operands.len() {
            let Some(tag) = md_string(module, operands[index]) else {
                index += 1;
                continue;
            };
            match tag {
                "air.patch" => {
                    if let Some(value) = operands
                        .get(index + 1)
                        .and_then(|value| md_string(module, *value))
                    {
                        domain = Some(value.to_owned());
                        index += 2;
                    } else {
                        index += 1;
                    }
                }
                "air.patch_control_point" => {
                    if let Some(value) = operands
                        .get(index + 1)
                        .and_then(|value| md_integer(module, *value))
                        .and_then(|value| u32::try_from(value).ok())
                    {
                        control_points = value;
                        index += 2;
                    } else {
                        index += 1;
                    }
                }
                _ => index += 1,
            }
        }
    }
    Some(PatchInfo {
        domain: domain?,
        control_points,
    })
}

fn named_node<'a>(module: &'a Module, name: &str) -> Option<&'a [MdRef]> {
    let (_, operands) = module
        .metadata
        .named
        .iter()
        .find(|(candidate, _)| candidate == name)?;
    let reference = operands.first().copied()?;
    let MetadataItem::Node { operands, .. } = module.metadata.resolve(reference)? else {
        return None;
    };
    Some(operands.as_slice())
}

fn parse_version(module: &Module, name: &str) -> Option<Vec<u32>> {
    let operands = named_node(module, name)?;
    let values: Vec<u32> = operands
        .iter()
        .filter_map(|operand| md_integer(module, *operand))
        .take(3)
        .map(|value| u32::try_from(value).unwrap_or(0))
        .collect();
    (!values.is_empty()).then_some(values)
}

fn entry_function(module: &Module, reference: MdRef) -> Option<(u32, String)> {
    let Some(MetadataItem::Value { value, .. }) = module.metadata.resolve(reference) else {
        return None;
    };
    let global = module.global(*value)?;
    if global.kind != GlobalKind::Function {
        return None;
    }
    Some((*value, global.name.clone()))
}

fn parse_outputs(module: &Module, reference: MdRef) -> Vec<OutputDescriptor> {
    let Some(MetadataItem::Node { operands, .. }) = module.metadata.resolve(reference) else {
        return Vec::new();
    };
    parse_output_list(module, operands)
}

fn parse_output_list(module: &Module, references: &[MdRef]) -> Vec<OutputDescriptor> {
    let mut outputs = Vec::new();
    for reference in references {
        let Some(MetadataItem::Node { operands, .. }) = module.metadata.resolve(*reference) else {
            continue;
        };
        if let Some(output) = parse_output_fields(module, operands) {
            outputs.push(output);
        }
    }
    outputs
}

fn parse_output_fields(module: &Module, fields: &[MdRef]) -> Option<OutputDescriptor> {
    let mut kind = None;
    let mut name = None;
    let mut type_name = None;
    let mut location_index = None;
    let mut location_count = None;
    let mut render_target = None;
    let mut data_index = None;
    let mut clip_distance_array_size = None;
    let mut index = 0usize;
    while index < fields.len() {
        let reference = fields[index];
        if kind.is_none()
            && let Some(text) = md_string(module, reference)
        {
            kind = Some(text.to_owned());
            index += 1;
            if text == "air.render_target"
                && let Some(value) = fields
                    .get(index)
                    .and_then(|value| md_integer(module, *value))
            {
                render_target = u32::try_from(value).ok();
            }
            if matches!(text, "air.mesh_vertex_data" | "air.mesh_primitive_data")
                && let Some(value) = fields
                    .get(index)
                    .and_then(|value| md_integer(module, *value))
            {
                data_index = u32::try_from(value).ok();
                index += 1;
            }
            continue;
        }
        if let Some(key) = md_string(module, reference) {
            match key {
                "air.arg_type_name" => {
                    type_name = fields
                        .get(index + 1)
                        .and_then(|value| md_string(module, *value))
                        .map(str::to_owned);
                    index += 2;
                }
                "air.arg_name" => {
                    name = fields
                        .get(index + 1)
                        .and_then(|value| md_string(module, *value))
                        .map(str::to_owned);
                    index += 2;
                }
                "air.location_index" => {
                    location_index = fields
                        .get(index + 1)
                        .and_then(|value| md_integer(module, *value))
                        .and_then(|value| u32::try_from(value).ok());
                    location_count = fields
                        .get(index + 2)
                        .and_then(|value| md_integer(module, *value))
                        .and_then(|value| u32::try_from(value).ok());
                    index += 3;
                }
                "air.render_target" => {
                    if render_target.is_none() {
                        render_target = fields
                            .get(index + 1)
                            .and_then(|value| md_integer(module, *value))
                            .and_then(|value| u32::try_from(value).ok());
                    }
                    index += 2;
                }
                "air.clip_distance_array_size" => {
                    clip_distance_array_size = fields
                        .get(index + 1)
                        .and_then(|value| md_integer(module, *value))
                        .and_then(|value| u32::try_from(value).ok());
                    index += 2;
                }
                "air.raster_order_group" => index += 2,
                _ => index += 1,
            }
            continue;
        }
        index += 1;
    }
    Some(OutputDescriptor {
        kind: kind?,
        name,
        type_name,
        location_index,
        location_count,
        render_target,
        data_index,
        clip_distance_array_size,
    })
}

fn parse_mesh(module: &Module, reference: MdRef) -> Option<MeshInfo> {
    let MetadataItem::Node { operands, .. } = module.metadata.resolve(reference)? else {
        return None;
    };
    let mut index = 0usize;
    if operands
        .first()
        .and_then(|operand| md_string(module, *operand))
        .is_some()
    {
        index = 1;
    }
    let vertex_outputs = operands
        .get(index)
        .map(|operand| parse_outputs(module, *operand))
        .unwrap_or_default();
    let primitive_outputs = operands
        .get(index + 1)
        .map(|operand| parse_outputs(module, *operand))
        .unwrap_or_default();
    let mut integers = operands[index + 2..]
        .iter()
        .filter_map(|operand| md_integer(module, *operand));
    let max_vertices = integers
        .next()
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(0);
    let max_primitives = integers
        .next()
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(0);
    let topology = operands[index + 2..]
        .iter()
        .find_map(|operand| md_string(module, *operand))
        .map(str::to_owned);
    Some(MeshInfo {
        vertex_outputs,
        primitive_outputs,
        max_vertices,
        max_primitives,
        topology,
    })
}

fn parse_arguments(module: &Module, reference: MdRef) -> Vec<ArgumentDescriptor> {
    let Some(MetadataItem::Node { operands, .. }) = module.metadata.resolve(reference) else {
        return Vec::new();
    };
    let mut arguments = Vec::new();
    for operand in operands {
        let Some(MetadataItem::Node {
            operands: fields, ..
        }) = module.metadata.resolve(*operand)
        else {
            continue;
        };
        if let Some(argument) = parse_argument(module, fields) {
            arguments.push(argument);
        }
    }
    arguments
}

fn parse_argument(module: &Module, fields: &[MdRef]) -> Option<ArgumentDescriptor> {
    let param_index = fields
        .first()
        .and_then(|value| md_integer(module, *value))
        .and_then(|value| u32::try_from(value).ok())?;
    let mut argument = ArgumentDescriptor {
        param_index,
        kind: String::new(),
        location_index: None,
        location_count: None,
        address_space: None,
        buffer_size: None,
        arg_type_size: None,
        arg_type_align_size: None,
        arg_type_name: None,
        arg_name: None,
        access: Access::None,
        unused: false,
        layout: None,
        mesh: None,
        raw_kind_index: None,
    };
    let mut index = 1usize;
    while index < fields.len() {
        let reference = fields[index];
        if argument.kind.is_empty()
            && let Some(text) = md_string(module, reference)
        {
            if text == "air.function_constant" {
                index += 2;
                continue;
            }
            argument.kind = text.to_owned();
            argument.raw_kind_index = fields.get(index).copied();
            index += 1;
            if text == "air.mesh"
                && let Some(mesh) = fields
                    .get(index)
                    .and_then(|operand| parse_mesh(module, *operand))
            {
                argument.mesh = Some(mesh);
                index += 1;
            }
            continue;
        }
        let Some(key) = md_string(module, reference) else {
            index += 1;
            continue;
        };
        match key {
            "air.function_constant" => index += 2,
            "air.location_index" => {
                argument.location_index = fields
                    .get(index + 1)
                    .and_then(|value| md_integer(module, *value))
                    .and_then(|value| u32::try_from(value).ok());
                argument.location_count = fields
                    .get(index + 2)
                    .and_then(|value| md_integer(module, *value))
                    .and_then(|value| u32::try_from(value).ok());
                index += 3;
            }
            "air.buffer_size" => {
                argument.buffer_size = fields
                    .get(index + 1)
                    .and_then(|value| md_integer(module, *value))
                    .and_then(|value| u32::try_from(value).ok());
                index += 2;
            }
            "air.address_space" => {
                argument.address_space = fields
                    .get(index + 1)
                    .and_then(|value| md_integer(module, *value))
                    .and_then(|value| u32::try_from(value).ok());
                index += 2;
            }
            "air.arg_type_size" => {
                argument.arg_type_size = fields
                    .get(index + 1)
                    .and_then(|value| md_integer(module, *value))
                    .and_then(|value| u32::try_from(value).ok());
                index += 2;
            }
            "air.arg_type_align_size" => {
                argument.arg_type_align_size = fields
                    .get(index + 1)
                    .and_then(|value| md_integer(module, *value))
                    .and_then(|value| u32::try_from(value).ok());
                index += 2;
            }
            "air.arg_type_name" => {
                argument.arg_type_name = fields
                    .get(index + 1)
                    .and_then(|value| md_string(module, *value))
                    .map(str::to_owned);
                index += 2;
            }
            "air.arg_name" => {
                argument.arg_name = fields
                    .get(index + 1)
                    .and_then(|value| md_string(module, *value))
                    .map(str::to_owned);
                index += 2;
            }
            "air.struct_type_info" => {
                if let Some(info) = fields.get(index + 1).copied() {
                    argument.layout = parse_layout(module, info, 0);
                }
                index += 2;
            }
            "air.mesh" => {
                if argument.mesh.is_none()
                    && let Some(mesh) = fields
                        .get(index + 1)
                        .and_then(|operand| parse_mesh(module, *operand))
                {
                    argument.mesh = Some(mesh);
                }
                index += 2;
            }
            "air.arg_unused" => {
                argument.unused = true;
                index += 1;
            }
            "air.read" => {
                argument.access = Access::Read;
                index += 1;
            }
            "air.write" => {
                argument.access = Access::Write;
                index += 1;
            }
            "air.read_write" => {
                argument.access = Access::ReadWrite;
                index += 1;
            }
            "air.sample" => {
                argument.access = Access::Sample;
                index += 1;
            }
            "air.render_target" | "air.raster_order_group" => index += 2,
            _ => index += 1,
        }
    }
    if argument.kind.is_empty() {
        return None;
    }
    Some(argument)
}

fn parse_layout(module: &Module, reference: MdRef, depth: u32) -> Option<LayoutInfo> {
    if depth > MAX_LAYOUT_DEPTH {
        return None;
    }
    let Some(MetadataItem::Node { operands, .. }) = module.metadata.resolve(reference) else {
        return None;
    };
    let mut fields = Vec::new();
    let mut index = 0usize;
    let mut pending_nested: Option<Box<LayoutInfo>> = None;
    while index < operands.len() {
        if let Some(text) = md_string(module, operands[index]) {
            match text {
                "air.struct_type_info" => {
                    if let Some(nested) = operands
                        .get(index + 1)
                        .and_then(|operand| parse_layout(module, *operand, depth + 1))
                    {
                        pending_nested = Some(Box::new(nested));
                    }
                    index += 2;
                    continue;
                }
                "air.indirect_argument" | "air.render_target" | "air.raster_order_group" => {
                    index += 2;
                    continue;
                }
                _ => {}
            }
        }
        if index + 5 > operands.len() {
            break;
        }
        let offset = md_integer(module, operands[index]).and_then(|v| u32::try_from(v).ok());
        let size = md_integer(module, operands[index + 1]).and_then(|v| u32::try_from(v).ok());
        let array_length =
            md_integer(module, operands[index + 2]).and_then(|v| u32::try_from(v).ok());
        let type_name = md_string(module, operands[index + 3]);
        let name = md_string(module, operands[index + 4]);
        if let (Some(offset), Some(size), Some(array_length), Some(type_name), Some(name)) =
            (offset, size, array_length, type_name, name)
        {
            fields.push(StructField {
                offset,
                size,
                array_length,
                type_name: type_name.to_owned(),
                name: name.to_owned(),
                nested: pending_nested.take(),
            });
            index += 5;
            while index + 1 < operands.len() {
                let Some(tag) = md_string(module, operands[index]) else {
                    break;
                };
                if matches!(
                    tag,
                    "air.indirect_argument" | "air.render_target" | "air.raster_order_group"
                ) {
                    index += 2;
                } else {
                    break;
                }
            }
        } else {
            pending_nested = None;
            index += 1;
        }
    }
    if fields.is_empty() && !operands.is_empty() {
        return None;
    }
    Some(LayoutInfo { fields })
}

fn md_string(module: &Module, reference: MdRef) -> Option<&str> {
    match reference {
        MdRef::String(index) => module
            .metadata
            .strings
            .get(index as usize)
            .map(String::as_str),
        _ => None,
    }
}

fn md_integer(module: &Module, reference: MdRef) -> Option<i64> {
    match module.metadata.resolve(reference)? {
        MetadataItem::Value { value, .. } => module.integer_value(*value),
        _ => None,
    }
}

fn scalar_layout(type_name: &str, size: u32) -> LayoutType {
    let name = type_name.strip_prefix("metal::").unwrap_or(type_name);
    if let Some(layout) = msl_basic_layout(name) {
        return layout;
    }
    LayoutType::Opaque {
        name: type_name.to_owned(),
        size,
    }
}

fn layout_info(info: &LayoutInfo, type_name: &str, declared_size: Option<u32>) -> LayoutType {
    let mut members = Vec::new();
    for field in &info.fields {
        let base = if let Some(nested) = &field.nested {
            layout_info(nested, &field.type_name, Some(field.size))
        } else {
            scalar_layout(&field.type_name, field.size)
        };
        let ty = if field.array_length > 0 {
            let stride = if field.size >= base.size() && field.size > 0 {
                field.size
            } else {
                base.size()
            };
            LayoutType::Array {
                element: Box::new(base),
                length: Some(field.array_length),
                stride,
            }
        } else {
            base
        };
        members.push(LayoutMember {
            name: field.name.clone(),
            offset: field.offset,
            ty,
            origin: LayoutOrigin::Declared,
        });
    }
    let computed = members
        .iter()
        .map(|member| member.offset.saturating_add(member.ty.size()))
        .max()
        .unwrap_or(0);
    let size = declared_size
        .map(|size| size.max(computed))
        .unwrap_or(computed);
    LayoutType::Struct {
        name: type_name.to_owned(),
        members,
        size,
    }
}

fn argument_layout(argument: &ArgumentDescriptor) -> Option<LayoutType> {
    let name = argument
        .arg_type_name
        .clone()
        .unwrap_or_else(|| argument.arg_name.clone().unwrap_or_default());
    if let Some(info) = &argument.layout {
        return Some(layout_info(info, &name, argument.arg_type_size));
    }
    let size = argument.arg_type_size.or(argument.buffer_size).unwrap_or(0);
    if size == 0 {
        return None;
    }
    let bare = name.strip_prefix("metal::").unwrap_or(&name);
    if let Some(layout) = msl_basic_layout(bare) {
        return Some(layout);
    }
    Some(LayoutType::Opaque { name, size })
}

fn binding_kind(argument: &ArgumentDescriptor) -> Option<BindingKind> {
    match argument.kind.as_str() {
        "air.constant" => Some(BindingKind::UniformBuffer),
        "air.buffer" | "air.indirect_buffer" | "air.indirect_constant" => {
            let address_space = argument.address_space.unwrap_or(1);
            if argument.kind == "air.indirect_constant" || address_space == 2 {
                Some(BindingKind::UniformBuffer)
            } else {
                Some(BindingKind::StorageBuffer {
                    read_only: argument.access == Access::Read,
                })
            }
        }
        "air.texture" | "air.texture_buffer" => Some(match argument.access {
            Access::Write | Access::ReadWrite => BindingKind::StorageImage { read_only: false },
            _ => BindingKind::SampledImage {
                depth: false,
                arrayed: false,
                multisampled: false,
                combined: false,
            },
        }),
        "air.sampler" => Some(BindingKind::Sampler { comparison: false }),
        "air.instance_acceleration_structure" | "air.primitive_acceleration_structure" => {
            Some(BindingKind::AccelerationStructure)
        }
        _ => None,
    }
}

pub fn reflection_for_entry(_module: &Module, entry: &EntryPoint) -> Reflection {
    let mut bindings = Vec::new();
    let mut constant_buffers = Vec::new();
    for argument in &entry.arguments {
        let Some(kind) = binding_kind(argument) else {
            continue;
        };
        let name = argument.arg_name.clone().unwrap_or_default();
        let register = argument.location_index.unwrap_or(0);
        let count = argument.location_count.unwrap_or(1).max(1);
        let space = argument.address_space.unwrap_or(0);
        let layout = kind.buffered().then(|| argument_layout(argument)).flatten();
        if kind == BindingKind::UniformBuffer
            && let Some(layout) = layout.clone()
        {
            constant_buffers.push(ConstantBuffer {
                name: name.clone(),
                register,
                space,
                count,
                layout,
            });
        }
        bindings.push(ResourceBinding {
            name,
            kind,
            register,
            space: 0,
            count,
            layout,
        });
    }
    Reflection {
        stage: entry.stage,
        constant_buffers,
        bindings,
        linalg_matrices: Vec::new(),
        shader_model: None,
        entries: Vec::new(),
        features: Vec::new(),
    }
}

pub fn reflection(module: &Module, function: &str) -> Option<Reflection> {
    let interface = parse(module);
    let entry = interface.by_name(function)?;
    Some(reflection_for_entry(module, entry))
}
