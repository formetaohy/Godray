use std::collections::HashSet;

use crate::binding::BindingKind;
use crate::dxil::linalg::MatrixType;
use crate::error::{Error, Result};
use crate::interface::{ScalarKind, ScalarType};
use crate::layout::{LayoutMember, LayoutType};
use crate::reflect::ShaderStage;

const HEADER_BYTES: usize = 28;
const MAX_TYPE_DEPTH: u32 = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceBinding {
    pub name: String,
    pub kind: BindingKind,
    pub register: u32,
    pub space: u32,
    pub count: u32,
    pub layout: Option<LayoutType>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConstantBuffer {
    pub name: String,
    pub register: u32,
    pub space: u32,
    pub count: u32,
    pub layout: LayoutType,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShaderEntry {
    pub name: String,
    pub shader_kind: Option<u32>,
    pub num_threads: Option<[u32; 3]>,
    pub group_shared_limit: Option<u32>,
    pub group_shared_bytes: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reflection {
    pub stage: ShaderStage,
    pub constant_buffers: Vec<ConstantBuffer>,
    pub bindings: Vec<ResourceBinding>,
    pub linalg_matrices: Vec<MatrixType>,
    pub shader_model: Option<(u32, u32)>,
    pub entries: Vec<ShaderEntry>,
    pub features: Vec<String>,
}

struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    fn u32(&self, offset: usize) -> Result<u32> {
        let end = offset
            .checked_add(4)
            .ok_or(Error::DxbcMalformed("RDEF offset overflow"))?;
        let bytes = self
            .data
            .get(offset..end)
            .ok_or(Error::DxbcMalformed("RDEF is truncated"))?;
        Ok(u32::from_le_bytes(
            bytes.try_into().expect("four byte slice"),
        ))
    }

    fn string(&self, offset: u32) -> Result<String> {
        let start = usize::try_from(offset).map_err(|_| Error::DxbcMalformed("RDEF offset"))?;
        let rest = self
            .data
            .get(start..)
            .ok_or(Error::DxbcMalformed("RDEF string is outside the chunk"))?;
        let end = rest
            .iter()
            .position(|byte| *byte == 0)
            .ok_or(Error::DxbcMalformed("RDEF string is unterminated"))?;
        std::str::from_utf8(&rest[..end])
            .map(str::to_owned)
            .map_err(|_| Error::DxbcMalformed("RDEF string is not UTF-8"))
    }
}

struct Layout<'a> {
    reader: &'a Reader<'a>,
    type_size: usize,
    member_size: usize,
}

fn stage(target: u32) -> Result<ShaderStage> {
    let kind = target >> 16;
    match kind {
        0xffff => Ok(ShaderStage::Fragment),
        0xfffe => Ok(ShaderStage::Vertex),
        0x4753 => Ok(ShaderStage::Geometry),
        0x4853 => Ok(ShaderStage::TessellationControl),
        0x4453 => Ok(ShaderStage::TessellationEvaluation),
        0x4353 => Ok(ShaderStage::Compute),
        _ => Err(Error::DxbcUnsupported(format!(
            "RDEF program type {kind:#x}"
        ))),
    }
}

pub fn scalar_type(kind: u16) -> Option<ScalarType> {
    let scalar = match kind {
        1 => ScalarType {
            kind: ScalarKind::Bool,
            width: 32,
        },
        2 => ScalarType {
            kind: ScalarKind::SignedInt,
            width: 32,
        },
        3 => ScalarType {
            kind: ScalarKind::Float,
            width: 32,
        },
        19 => ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 32,
        },
        39 => ScalarType {
            kind: ScalarKind::Float,
            width: 64,
        },
        52..=54 => ScalarType {
            kind: ScalarKind::Float,
            width: 16,
        },
        55 | 56 => ScalarType {
            kind: ScalarKind::SignedInt,
            width: 16,
        },
        57 | 59 => ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 16,
        },
        58 => ScalarType {
            kind: ScalarKind::SignedInt,
            width: 16,
        },
        20 => ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 8,
        },
        60 => ScalarType {
            kind: ScalarKind::Float,
            width: 16,
        },
        61 => ScalarType {
            kind: ScalarKind::SignedInt,
            width: 64,
        },
        62 => ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 64,
        },
        _ => return None,
    };
    Some(scalar)
}

fn align16(value: u32) -> Option<u32> {
    value.checked_add(15).map(|value| value & !15)
}

pub fn matrix_stride(scalar: ScalarType, rows: u32, columns: u32, row_major: bool) -> u32 {
    let vectors = if row_major { columns } else { rows };
    align16(vectors.saturating_mul(scalar.size())).unwrap_or(u32::MAX)
}

struct TypeParser<'a, 'b> {
    layout: &'b Layout<'a>,
    visiting: HashSet<u32>,
    depth: u32,
    natural_arrays: bool,
}

impl TypeParser<'_, '_> {
    fn parse(&mut self, offset: u32) -> Result<LayoutType> {
        if self.depth >= MAX_TYPE_DEPTH || !self.visiting.insert(offset) {
            return Err(Error::DxbcMalformed("RDEF type recursion exceeds limit"));
        }
        self.depth += 1;
        let result = self.parse_inner(offset);
        self.depth -= 1;
        self.visiting.remove(&offset);
        result
    }

    fn parse_inner(&mut self, offset: u32) -> Result<LayoutType> {
        let offset = offset as usize;
        let reader = self.layout.reader;
        let class = (reader.u32(offset)? & 0xffff) as u16;
        let var_type = (reader.u32(offset)? >> 16) as u16;
        let rows = reader.u32(offset + 4)? & 0xffff;
        let columns = reader.u32(offset + 4)? >> 16;
        let elements = reader.u32(offset + 8)? & 0xffff;
        let members = reader.u32(offset + 8)? >> 16;
        let member_offset = reader.u32(offset + 12)?;
        let name = if self.layout.type_size >= 36 {
            reader.string(reader.u32(offset + 32)?)?
        } else {
            String::new()
        };
        let base = match class {
            0 => {
                let scalar = scalar_type(var_type).ok_or_else(|| {
                    Error::DxbcUnsupported(format!("RDEF scalar type {var_type}"))
                })?;
                LayoutType::Scalar(scalar)
            }
            1 => {
                let scalar = scalar_type(var_type).ok_or_else(|| {
                    Error::DxbcUnsupported(format!("RDEF vector type {var_type}"))
                })?;
                let count = if columns > 1 { columns } else { rows.max(1) };
                LayoutType::Vector { scalar, count }
            }
            2 | 3 => {
                let scalar = scalar_type(var_type).ok_or_else(|| {
                    Error::DxbcUnsupported(format!("RDEF matrix type {var_type}"))
                })?;
                let row_major = class == 2;
                let rows = rows.max(1);
                let columns = columns.max(1);
                let stride = matrix_stride(scalar, rows, columns, row_major);
                LayoutType::Matrix {
                    scalar,
                    rows,
                    columns,
                    stride,
                    row_major,
                }
            }
            5 => {
                let mut parsed_members = Vec::new();
                for index in 0..members {
                    let entry = member_offset as usize
                        + (index as usize)
                            .checked_mul(self.layout.member_size)
                            .ok_or(Error::DxbcMalformed("RDEF member offset overflow"))?;
                    let member_name = reader.string(reader.u32(entry)?)?;
                    let member_type = self.parse(reader.u32(entry + 4)?)?;
                    let member_byte_offset = reader.u32(entry + 8)?;
                    parsed_members.push(LayoutMember {
                        name: member_name,
                        offset: member_byte_offset,
                        ty: member_type,
                        origin: crate::layout::LayoutOrigin::Declared,
                    });
                }
                let size = parsed_members
                    .iter()
                    .map(|member| member.offset.saturating_add(member.ty.size()))
                    .max()
                    .unwrap_or(0);
                LayoutType::Struct {
                    name: if name.is_empty() {
                        format!("struct{offset:x}")
                    } else {
                        name
                    },
                    members: parsed_members,
                    size,
                }
            }
            other => LayoutType::Opaque {
                name: format!("class{other}"),
                size: 0,
            },
        };
        if elements > 0 {
            let stride = if self.natural_arrays {
                base.size()
            } else {
                align16(base.size()).ok_or(Error::DxbcMalformed("RDEF array overflow"))?
            };
            Ok(LayoutType::Array {
                element: Box::new(base),
                length: Some(elements),
                stride,
            })
        } else {
            Ok(base)
        }
    }
}

pub fn binding_kind_from_input_type(input_type: u32) -> BindingKind {
    match input_type {
        0 => BindingKind::UniformBuffer,
        1 | 5 | 7 => BindingKind::StorageBuffer { read_only: true },
        2 => BindingKind::SampledImage {
            depth: false,
            arrayed: false,
            multisampled: false,
            combined: false,
        },
        3 => BindingKind::Sampler { comparison: false },
        4 => BindingKind::StorageImage { read_only: false },
        6 | 8 | 9 | 10 | 11 => BindingKind::StorageBuffer { read_only: false },
        12 => BindingKind::AccelerationStructure,
        _ => BindingKind::StorageBuffer { read_only: false },
    }
}

pub(crate) fn container_chunk<'a>(code: &'a [u8], fourcc: &[u8; 4]) -> Option<&'a [u8]> {
    if code.len() < 32 || &code[..4] != b"DXBC" {
        return None;
    }
    let read = |offset: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            code.get(offset..offset.checked_add(4)?)?.try_into().ok()?,
        ))
    };
    let count = read(28)? as usize;
    for index in 0..count {
        let offset = read(32usize.checked_add(index.checked_mul(4)?)?)? as usize;
        let kind = code.get(offset..offset.checked_add(4)?)?;
        if kind != fourcc {
            continue;
        }
        let size = read(offset.checked_add(4)?)? as usize;
        let start = offset.checked_add(8)?;
        return code.get(start..start.checked_add(size)?);
    }
    None
}

pub fn has_rdef(code: &[u8]) -> bool {
    container_chunk(code, b"RDEF").is_some()
}

pub fn reflection(code: &[u8]) -> Result<Option<Reflection>> {
    let Some(chunk) = container_chunk(code, b"RDEF") else {
        return super::recover::recover(code);
    };
    parse_rdef(chunk).map(Some)
}

fn resource_element_layout(layout: LayoutType) -> Option<LayoutType> {
    match layout {
        LayoutType::Struct { members, .. }
            if members.len() == 1 && members[0].name == "$Element" =>
        {
            Some(members.into_iter().next().expect("single member").ty)
        }
        _ => None,
    }
}

pub fn parse_rdef(chunk: &[u8]) -> Result<Reflection> {
    let reader = Reader { data: chunk };
    let cb_count = reader.u32(0)? as usize;
    let cb_offset = reader.u32(4)? as usize;
    let bind_count = reader.u32(8)? as usize;
    let bind_offset = reader.u32(12)? as usize;
    let target = reader.u32(16)?;
    let tag = chunk
        .get(HEADER_BYTES..HEADER_BYTES + 4)
        .ok_or(Error::DxbcMalformed("RDEF directory is truncated"))?;
    let shader_model_5 = tag == b"RD11" || tag == [0x13, 0x13, 0x44, 0x25];
    let (cb_size, binding_size, variable_size, type_size, member_size) = if shader_model_5 {
        (
            reader.u32(36)? as usize,
            reader.u32(40)? as usize,
            reader.u32(44)? as usize,
            reader.u32(48)? as usize,
            reader.u32(52)? as usize,
        )
    } else {
        (24, 32, 24, 16, 12)
    };
    if cb_size < 24 || binding_size < 32 || variable_size < 24 || type_size < 16 || member_size < 12
    {
        return Err(Error::DxbcMalformed("RDEF record sizes are invalid"));
    }
    let is_51 = binding_size >= 40;
    let layout = Layout {
        reader: &reader,
        type_size,
        member_size,
    };
    let mut bindings = Vec::with_capacity(bind_count.min(4096));
    for index in 0..bind_count {
        let offset = bind_offset
            .checked_add(
                index
                    .checked_mul(binding_size)
                    .ok_or(Error::DxbcMalformed("RDEF binding offset overflow"))?,
            )
            .ok_or(Error::DxbcMalformed("RDEF binding offset overflow"))?;
        let name = reader.string(reader.u32(offset)?)?;
        let input_type = reader.u32(offset + 4)?;
        let register = reader.u32(offset + 20)?;
        let count = reader.u32(offset + 24)?;
        let space = if is_51 { reader.u32(offset + 32)? } else { 0 };
        bindings.push(ResourceBinding {
            name,
            kind: binding_kind_from_input_type(input_type),
            register,
            space,
            count,
            layout: None,
        });
    }
    let mut constant_buffers = Vec::with_capacity(cb_count.min(4096));
    for index in 0..cb_count {
        let offset = cb_offset
            .checked_add(
                index
                    .checked_mul(cb_size)
                    .ok_or(Error::DxbcMalformed("RDEF constant buffer offset overflow"))?,
            )
            .ok_or(Error::DxbcMalformed("RDEF constant buffer offset overflow"))?;
        let name = reader.string(reader.u32(offset)?)?;
        let variables = reader.u32(offset + 4)? as usize;
        let variable_offset = reader.u32(offset + 8)? as usize;
        let size = reader.u32(offset + 12)?;
        let resource_info = bindings.iter().any(|binding| {
            binding.name == name && matches!(binding.kind, BindingKind::StorageBuffer { .. })
        });
        let binding = bindings
            .iter()
            .find(|binding| binding.name == name && binding.kind == BindingKind::UniformBuffer);
        let register = binding.map_or(0, |binding| binding.register);
        let space = binding.map_or(0, |binding| binding.space);
        let count = binding.map_or(1, |binding| binding.count.max(1));
        let mut members = Vec::with_capacity(variables.min(4096));
        for variable in 0..variables {
            let offset = variable_offset
                .checked_add(
                    variable
                        .checked_mul(variable_size)
                        .ok_or(Error::DxbcMalformed("RDEF variable offset overflow"))?,
                )
                .ok_or(Error::DxbcMalformed("RDEF variable offset overflow"))?;
            let variable_name = reader.string(reader.u32(offset)?)?;
            let start_offset = reader.u32(offset + 4)?;
            let type_offset = reader.u32(offset + 16)?;
            let ty = TypeParser {
                layout: &layout,
                visiting: HashSet::new(),
                depth: 0,
                natural_arrays: resource_info,
            }
            .parse(type_offset)?;
            members.push(LayoutMember {
                name: variable_name,
                offset: start_offset,
                ty,
                origin: crate::layout::LayoutOrigin::Declared,
            });
        }
        let layout = LayoutType::Struct {
            name: name.clone(),
            members,
            size,
        };
        if let Some(binding) = bindings
            .iter_mut()
            .find(|binding| binding.name == name && binding.kind == BindingKind::UniformBuffer)
        {
            binding.layout = Some(layout.clone());
        }
        constant_buffers.push(ConstantBuffer {
            name,
            register,
            space,
            count,
            layout,
        });
    }
    let mut pseudo_buffers = std::collections::BTreeSet::new();
    for (index, buffer) in constant_buffers.iter().enumerate() {
        let Some(binding) = bindings.iter_mut().find(|binding| {
            binding.name == buffer.name && matches!(binding.kind, BindingKind::StorageBuffer { .. })
        }) else {
            continue;
        };
        if let Some(layout) = resource_element_layout(buffer.layout.clone()) {
            binding.layout = Some(layout);
            pseudo_buffers.insert(index);
        }
    }
    let mut index = 0usize;
    constant_buffers.retain(|_| {
        let keep = !pseudo_buffers.contains(&index);
        index += 1;
        keep
    });
    Ok(Reflection {
        stage: stage(target)?,
        constant_buffers,
        bindings,
        linalg_matrices: Vec::new(),
        shader_model: None,
        entries: Vec::new(),
        features: Vec::new(),
    })
}
