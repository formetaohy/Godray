use std::ffi::CStr;

use lampas_shader::dxbc::reflect::{
    ConstantBuffer, Reflection, ResourceBinding, binding_kind_from_input_type, matrix_stride,
    scalar_type,
};
use lampas_shader::layout::{LayoutMember, LayoutType};
use lampas_shader::reflect::ShaderStage;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_SHADER_BUFFER_DESC, D3D12_SHADER_DESC, D3D12_SHADER_INPUT_BIND_DESC,
    D3D12_SHADER_TYPE_DESC, D3D12_SHADER_VARIABLE_DESC, ID3D12ShaderReflection,
    ID3D12ShaderReflectionType,
};
use windows::core::PCSTR;

const MAX_TYPE_DEPTH: u32 = 32;

fn cstr(value: PCSTR) -> String {
    if value.0.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(value.0.cast()) }
        .to_string_lossy()
        .into_owned()
}

fn align16(value: u32) -> u32 {
    value.saturating_add(15) & !15
}

fn convert_type(ty: &ID3D12ShaderReflectionType, depth: u32) -> Result<LayoutType, String> {
    if depth >= MAX_TYPE_DEPTH {
        return Err("Direct3D 12 reflection type nesting exceeds the limit".to_owned());
    }
    let mut desc = D3D12_SHADER_TYPE_DESC::default();
    unsafe { ty.GetDesc(&mut desc) }
        .map_err(|error| format!("Direct3D 12 reflection type query failed: {error}"))?;
    let class = desc.Class.0 as u16;
    let var_type = desc.Type.0 as u16;
    let rows = desc.Rows.max(1);
    let columns = desc.Columns.max(1);
    let base = match class {
        0 => LayoutType::Scalar(
            scalar_type(var_type)
                .ok_or_else(|| format!("unsupported Direct3D 12 variable type {var_type}"))?,
        ),
        1 => {
            let scalar = scalar_type(var_type)
                .ok_or_else(|| format!("unsupported Direct3D 12 variable type {var_type}"))?;
            let count = if columns > 1 { columns } else { rows };
            LayoutType::Vector { scalar, count }
        }
        2 | 3 => {
            let scalar = scalar_type(var_type)
                .ok_or_else(|| format!("unsupported Direct3D 12 variable type {var_type}"))?;
            let row_major = class == 2;
            LayoutType::Matrix {
                scalar,
                rows,
                columns,
                stride: matrix_stride(scalar, rows, columns, row_major),
                row_major,
            }
        }
        5 => {
            let mut members = Vec::new();
            for index in 0..desc.Members {
                let member = unsafe { ty.GetMemberTypeByIndex(index) }
                    .ok_or_else(|| "Direct3D 12 struct member type is missing".to_owned())?;
                let mut member_desc = D3D12_SHADER_TYPE_DESC::default();
                unsafe { member.GetDesc(&mut member_desc) }
                    .map_err(|error| format!("Direct3D 12 member type query failed: {error}"))?;
                let name = cstr(unsafe { ty.GetMemberTypeName(index) });
                let ty = convert_type(&member, depth + 1)?;
                let origin = if name.is_empty() {
                    lampas_shader::layout::LayoutOrigin::Inferred
                } else {
                    lampas_shader::layout::LayoutOrigin::Declared
                };
                members.push(LayoutMember {
                    name: if name.is_empty() {
                        format!("member{index}")
                    } else {
                        name
                    },
                    offset: member_desc.Offset,
                    ty,
                    origin,
                });
            }
            let size = members
                .iter()
                .map(|member| member.offset.saturating_add(member.ty.size()))
                .max()
                .unwrap_or(0);
            let name = cstr(desc.Name);
            LayoutType::Struct {
                name: if name.is_empty() {
                    "struct".to_owned()
                } else {
                    name
                },
                members,
                size,
            }
        }
        other => LayoutType::Opaque {
            name: format!("class{other}"),
            size: 0,
        },
    };
    if desc.Elements > 0 {
        let stride = align16(base.size());
        Ok(LayoutType::Array {
            element: Box::new(base),
            length: Some(desc.Elements),
            stride,
        })
    } else {
        Ok(base)
    }
}

fn unwrap_buffer_layout(layout: LayoutType) -> Option<LayoutType> {
    match layout {
        LayoutType::Struct { members, .. }
            if members.len() == 1 && members[0].name == "$Element" =>
        {
            Some(members.into_iter().next().expect("single member").ty)
        }
        other => Some(other),
    }
}

fn convert_shader(
    reflection: &ID3D12ShaderReflection,
    stage: ShaderStage,
) -> Result<Reflection, String> {
    let mut desc = D3D12_SHADER_DESC::default();
    unsafe { reflection.GetDesc(&mut desc) }
        .map_err(|error| format!("Direct3D 12 shader reflection query failed: {error}"))?;
    let mut bindings = Vec::with_capacity(desc.BoundResources as usize);
    for index in 0..desc.BoundResources {
        let mut binding = D3D12_SHADER_INPUT_BIND_DESC::default();
        unsafe { reflection.GetResourceBindingDesc(index, &mut binding) }
            .map_err(|error| format!("Direct3D 12 resource binding query failed: {error}"))?;
        let kind = binding_kind_from_input_type(binding.Type.0 as u32);
        let layout = if kind.buffered() {
            unsafe { reflection.GetVariableByName(binding.Name) }
                .and_then(|variable| unsafe { variable.GetType() })
                .and_then(|ty| convert_type(&ty, 0).ok())
                .and_then(unwrap_buffer_layout)
        } else {
            None
        };
        bindings.push(ResourceBinding {
            name: cstr(binding.Name),
            kind,
            register: binding.BindPoint,
            space: binding.Space,
            count: binding.BindCount,
            layout,
        });
    }
    let mut constant_buffers = Vec::with_capacity(desc.ConstantBuffers as usize);
    for index in 0..desc.ConstantBuffers {
        let Some(buffer) = (unsafe { reflection.GetConstantBufferByIndex(index) }) else {
            continue;
        };
        let mut buffer_desc = D3D12_SHADER_BUFFER_DESC::default();
        unsafe { buffer.GetDesc(&mut buffer_desc) }
            .map_err(|error| format!("Direct3D 12 constant buffer query failed: {error}"))?;
        let mut members = Vec::with_capacity(buffer_desc.Variables as usize);
        for variable_index in 0..buffer_desc.Variables {
            let Some(variable) = (unsafe { buffer.GetVariableByIndex(variable_index) }) else {
                continue;
            };
            let mut variable_desc = D3D12_SHADER_VARIABLE_DESC::default();
            unsafe { variable.GetDesc(&mut variable_desc) }
                .map_err(|error| format!("Direct3D 12 variable query failed: {error}"))?;
            let Some(ty) = (unsafe { variable.GetType() }) else {
                continue;
            };
            let layout = convert_type(&ty, 0)?;
            members.push(LayoutMember {
                name: cstr(variable_desc.Name),
                offset: variable_desc.StartOffset,
                ty: layout,
                origin: lampas_shader::layout::LayoutOrigin::Declared,
            });
        }
        let name = cstr(buffer_desc.Name);
        let binding = bindings.iter().find(|binding| {
            binding.name == name && binding.kind == lampas_shader::BindingKind::UniformBuffer
        });
        let register = binding.map_or(0, |binding| binding.register);
        let space = binding.map_or(0, |binding| binding.space);
        let count = binding.map_or(1, |binding| binding.count.max(1));
        constant_buffers.push(ConstantBuffer {
            layout: LayoutType::Struct {
                name: name.clone(),
                members,
                size: buffer_desc.Size,
            },
            name,
            register,
            space,
            count,
        });
    }
    Ok(Reflection {
        stage,
        constant_buffers,
        bindings,
        linalg_matrices: Vec::new(),
        shader_model: None,
        entries: Vec::new(),
        features: Vec::new(),
    })
}

pub fn reflect_shader(bytecode: &[u8], stage: ShaderStage) -> Result<Option<Reflection>, String> {
    match lampas_shader::direct3d::reflection(bytecode, stage) {
        Ok(Some(reflection)) => return Ok(Some(reflection)),
        Ok(None) => {}
        Err(error) => return Err(error.to_string()),
    }
    if !lampas_shader::dxil::is_dxil_container(bytecode) {
        return Ok(None);
    }
    let interface = super::dxc::create_shader_reflection_interface(bytecode)?;
    convert_shader(&interface, stage).map(Some)
}
