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
    pub raw_kind_index: Option<MdRef>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryPoint {
    pub function: String,
    pub function_value: u32,
    pub global_index: usize,
    pub stage: ShaderStage,
    pub outputs: Vec<OutputDescriptor>,
    pub arguments: Vec<ArgumentDescriptor>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Interface {
    pub entries: Vec<EntryPoint>,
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
        _ => return None,
    })
}

pub fn parse(module: &Module) -> Interface {
    let mut interface = Interface::default();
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
            interface.entries.push(EntryPoint {
                function,
                function_value,
                global_index: function_value as usize,
                stage,
                outputs,
                arguments,
            });
        }
    }
    interface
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
    let mut outputs = Vec::new();
    for operand in operands {
        let Some(MetadataItem::Node {
            operands: fields, ..
        }) = module.metadata.resolve(*operand)
        else {
            continue;
        };
        let mut kind = None;
        let mut name = None;
        let mut type_name = None;
        let mut location_index = None;
        let mut location_count = None;
        let mut index = 0usize;
        while index < fields.len() {
            let reference = fields[index];
            if kind.is_none()
                && let Some(text) = md_string(module, reference)
            {
                kind = Some(text.to_owned());
                index += 1;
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
                    "air.render_target" | "air.raster_order_group" => index += 3,
                    _ => index += 1,
                }
                continue;
            }
            index += 1;
        }
        let Some(kind) = kind else {
            continue;
        };
        outputs.push(OutputDescriptor {
            kind,
            name,
            type_name,
            location_index,
            location_count,
        });
    }
    outputs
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
    while index < operands.len() {
        if let Some(text) = md_string(module, operands[index])
            && text == "air.struct_type_info"
            && index + 1 < operands.len()
        {
            parse_layout(module, operands[index + 1], depth + 1)?;
            index += 2;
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
            });
            index += 5;
        } else {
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
    if let Some(layout) = msl_basic_layout(type_name) {
        return layout;
    }
    LayoutType::Opaque {
        name: type_name.to_owned(),
        size,
    }
}

fn layout_info(info: &LayoutInfo, type_name: &str) -> LayoutType {
    let mut members = Vec::new();
    for field in &info.fields {
        let mut ty = scalar_layout(&field.type_name, field.size);
        if field.array_length > 0 {
            let stride = if field.array_length > 0 && field.size % field.array_length == 0 {
                field.size / field.array_length
            } else {
                field.size
            };
            ty = LayoutType::Array {
                element: Box::new(ty),
                length: Some(field.array_length),
                stride,
            };
        }
        members.push(LayoutMember {
            name: field.name.clone(),
            offset: field.offset,
            ty,
            origin: LayoutOrigin::Declared,
        });
    }
    let size = members
        .iter()
        .map(|member| member.offset.saturating_add(member.ty.size()))
        .max()
        .unwrap_or(0);
    LayoutType::Struct {
        name: type_name.to_owned(),
        members,
        size,
    }
}

fn argument_layout(argument: &ArgumentDescriptor) -> Option<LayoutType> {
    if let Some(info) = &argument.layout {
        let name = argument
            .arg_type_name
            .clone()
            .unwrap_or_else(|| argument.arg_name.clone().unwrap_or_default());
        return Some(layout_info(info, &name));
    }
    let size = argument.buffer_size.or(argument.arg_type_size).unwrap_or(0);
    if size == 0 {
        return None;
    }
    Some(LayoutType::Opaque {
        name: argument
            .arg_type_name
            .clone()
            .or_else(|| argument.arg_name.clone())
            .unwrap_or_default(),
        size,
    })
}

fn binding_kind(argument: &ArgumentDescriptor) -> Option<BindingKind> {
    match argument.kind.as_str() {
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
        if kind == BindingKind::UniformBuffer
            && let Some(layout) = argument_layout(argument)
        {
            constant_buffers.push(ConstantBuffer {
                name: name.clone(),
                register,
                space,
                layout,
            });
        }
        bindings.push(ResourceBinding {
            name,
            kind,
            register,
            space: 0,
            count,
        });
    }
    Reflection {
        stage: entry.stage,
        constant_buffers,
        bindings,
    }
}

pub fn reflection(module: &Module, function: &str) -> Option<Reflection> {
    let interface = parse(module);
    let entry = interface.by_name(function)?;
    Some(reflection_for_entry(module, entry))
}
