use std::path::PathBuf;

use godray_core::ObjectId;
use godray_model::ContentStage;
use godray_model::opengl as md;
use godray_opengl::Capture;
use godray_shader::{LayoutMember, LayoutOrigin, LayoutType, ScalarKind, ScalarType, ShaderStage};

use crate::adapter::Error;
use crate::adapter::opengl::report::{GlState, UniformValue, apply_state_command};
use crate::constants::{ConstantBinding, ConstantKind, Constants};

fn uniform_layout(kind: u32) -> Option<LayoutType> {
    let float = ScalarType {
        kind: ScalarKind::Float,
        width: 32,
    };
    match kind {
        md::gl::FLOAT => Some(LayoutType::Scalar(float)),
        md::gl::FLOAT_VEC2 | md::gl::FLOAT_VEC3 | md::gl::FLOAT_VEC4 => {
            let count = match kind {
                md::gl::FLOAT_VEC2 => 2,
                md::gl::FLOAT_VEC3 => 3,
                _ => 4,
            };
            Some(LayoutType::Vector {
                scalar: float,
                count,
            })
        }
        md::gl::INT => Some(LayoutType::Scalar(ScalarType {
            kind: ScalarKind::SignedInt,
            width: 32,
        })),
        md::gl::INT_VEC2 | md::gl::INT_VEC3 | md::gl::INT_VEC4 => {
            let count = match kind {
                md::gl::INT_VEC2 => 2,
                md::gl::INT_VEC3 => 3,
                _ => 4,
            };
            Some(LayoutType::Vector {
                scalar: ScalarType {
                    kind: ScalarKind::SignedInt,
                    width: 32,
                },
                count,
            })
        }
        md::gl::UNSIGNED_INT => Some(LayoutType::Scalar(ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 32,
        })),
        md::gl::UNSIGNED_INT_VEC2 | md::gl::UNSIGNED_INT_VEC3 | md::gl::UNSIGNED_INT_VEC4 => {
            let count = match kind {
                md::gl::UNSIGNED_INT_VEC2 => 2,
                md::gl::UNSIGNED_INT_VEC3 => 3,
                _ => 4,
            };
            Some(LayoutType::Vector {
                scalar: ScalarType {
                    kind: ScalarKind::UnsignedInt,
                    width: 32,
                },
                count,
            })
        }
        md::gl::BOOL => Some(LayoutType::Scalar(ScalarType {
            kind: ScalarKind::Bool,
            width: 32,
        })),
        md::gl::BOOL_VEC2 | md::gl::BOOL_VEC3 | md::gl::BOOL_VEC4 => {
            let count = match kind {
                md::gl::BOOL_VEC2 => 2,
                md::gl::BOOL_VEC3 => 3,
                _ => 4,
            };
            Some(LayoutType::Vector {
                scalar: ScalarType {
                    kind: ScalarKind::Bool,
                    width: 32,
                },
                count,
            })
        }
        md::gl::FLOAT_MAT2
        | md::gl::FLOAT_MAT3
        | md::gl::FLOAT_MAT4
        | md::gl::FLOAT_MAT2X3
        | md::gl::FLOAT_MAT2X4
        | md::gl::FLOAT_MAT3X2
        | md::gl::FLOAT_MAT3X4
        | md::gl::FLOAT_MAT4X2
        | md::gl::FLOAT_MAT4X3 => {
            let (rows, columns) = match kind {
                md::gl::FLOAT_MAT2 => (2, 2),
                md::gl::FLOAT_MAT3 => (3, 3),
                md::gl::FLOAT_MAT4 => (4, 4),
                md::gl::FLOAT_MAT2X3 => (3, 2),
                md::gl::FLOAT_MAT2X4 => (4, 2),
                md::gl::FLOAT_MAT3X2 => (2, 3),
                md::gl::FLOAT_MAT3X4 => (4, 3),
                md::gl::FLOAT_MAT4X2 => (2, 4),
                _ => (3, 4),
            };
            Some(LayoutType::Matrix {
                scalar: float,
                rows,
                columns,
                stride: rows * 4,
                row_major: false,
            })
        }
        _ => None,
    }
}

fn inline_layout(uniform: &md::ProgramUniform, value: &UniformValue) -> Option<LayoutType> {
    let element = uniform_layout(uniform.kind)?;
    let count = if value.count > 1 {
        value.count
    } else if uniform.size > 1 {
        uniform.size as u32
    } else {
        1
    };
    if count <= 1 {
        Some(element)
    } else {
        let stride = element.size();
        Some(LayoutType::Array {
            element: Box::new(element),
            length: Some(count),
            stride,
        })
    }
}

fn inline_bytes(
    state: &GlState,
    program: ObjectId,
    uniform: &md::ProgramUniform,
    value: &UniformValue,
) -> Option<Vec<u8>> {
    if value.count > 1 || uniform.size <= 1 {
        return Some(value.data.clone());
    }
    let mut data = Vec::new();
    for offset in 0..uniform.size.max(0) {
        let entry = state.uniforms.get(&(program, uniform.location + offset))?;
        data.extend_from_slice(&entry.data);
    }
    Some(data)
}

fn block_member_name<'a>(name: &'a str, block: &str) -> &'a str {
    let name = name
        .strip_prefix(block)
        .and_then(|rest| rest.strip_prefix('.'))
        .unwrap_or(name);
    name.strip_suffix("[0]").unwrap_or(name)
}

fn uniform_block_layout(block: &md::ProgramUniformBlock) -> Option<LayoutType> {
    if block.members.is_empty() {
        return None;
    }
    let mut members = Vec::with_capacity(block.members.len());
    for member in &block.members {
        let element = uniform_layout(member.kind)?;
        let count = member.size.max(1);
        let ty = match element {
            LayoutType::Matrix {
                scalar,
                rows,
                columns,
                ..
            } => {
                let stride = if member.matrix_stride > 0 {
                    member.matrix_stride
                } else {
                    rows.saturating_mul(4)
                };
                let matrix = LayoutType::Matrix {
                    scalar,
                    rows,
                    columns,
                    stride,
                    row_major: member.row_major,
                };
                if count > 1 {
                    let lines = if member.row_major { rows } else { columns };
                    let array_stride = if member.array_stride > 0 {
                        member.array_stride
                    } else {
                        stride.saturating_mul(lines)
                    };
                    LayoutType::Array {
                        element: Box::new(matrix),
                        length: Some(count),
                        stride: array_stride,
                    }
                } else {
                    matrix
                }
            }
            other if count > 1 => {
                let stride = if member.array_stride > 0 {
                    member.array_stride
                } else {
                    other.size()
                };
                LayoutType::Array {
                    element: Box::new(other),
                    length: Some(count),
                    stride,
                }
            }
            other => other,
        };
        members.push(LayoutMember {
            name: block_member_name(&member.name, &block.name).to_owned(),
            offset: member.offset,
            ty,
            origin: LayoutOrigin::Declared,
        });
    }
    if members.is_empty() {
        return None;
    }
    let size = block.data_size.max(
        members
            .iter()
            .map(|member| member.offset.saturating_add(member.ty.size()))
            .max()
            .unwrap_or(0),
    );
    Some(LayoutType::Struct {
        name: block.name.clone(),
        members,
        size,
    })
}

fn uniform_block_bytes(
    capture: &Capture,
    frame: u32,
    buffer: ObjectId,
    offset: u64,
    size: u64,
) -> Option<Vec<u8>> {
    let content = capture
        .content(frame, buffer, ContentStage::End)
        .or_else(|| capture.content(frame, buffer, ContentStage::Start))?;
    let start = usize::try_from(offset).ok()?;
    let length = usize::try_from(size).ok()?;
    content
        .get(start..start.checked_add(length)?)
        .map(<[u8]>::to_vec)
}

pub fn constants_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage_filter: Option<ShaderStage>,
    pdb_dirs: &[PathBuf],
) -> Result<String, Error> {
    Ok(crate::constants::constants_text(&constants_report(
        capture,
        frame,
        event,
        stage_filter,
        pdb_dirs,
    )?))
}

pub fn constants_text_with_dynamic(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage_filter: Option<ShaderStage>,
    pdb_dirs: &[PathBuf],
    _dynamic: Option<&godray_shader::access_trace::DynamicAccess>,
) -> Result<String, Error> {
    constants_text(capture, frame, event, stage_filter, pdb_dirs)
}

pub fn constants_report(
    capture: &Capture,
    frame: u32,
    event: u32,
    _stage_filter: Option<ShaderStage>,
    _pdb_dirs: &[PathBuf],
) -> Result<Constants, Error> {
    constants_report_with_dynamic(capture, frame, event, None, &[], None)
}

pub fn constants_report_with_dynamic(
    capture: &Capture,
    frame: u32,
    event: u32,
    _stage_filter: Option<ShaderStage>,
    _pdb_dirs: &[PathBuf],
    _dynamic: Option<&godray_shader::access_trace::DynamicAccess>,
) -> Result<Constants, Error> {
    let entry = capture
        .frames
        .get(&frame)
        .ok_or_else(|| Error::UnsupportedQuery(format!("frame {frame} is missing")))?;
    let command = entry
        .commands
        .get(event.saturating_sub(1) as usize)
        .filter(|_| event != 0)
        .ok_or_else(|| Error::MissingEvent {
            path: capture.path.clone(),
            event,
        })?;
    let mut state = GlState::new(capture);
    for candidate in &entry.commands[..event as usize - 1] {
        apply_state_command(capture, &mut state, candidate);
    }
    apply_state_command(capture, &mut state, command);
    let program = state.current_program;
    let mut bindings = Vec::new();
    if !program.is_none()
        && let Some(info) = capture.programs.get(&program)
    {
        for uniform in &info.uniforms {
            let Some(value) = state.uniforms.get(&(program, uniform.location)) else {
                continue;
            };
            let layout = if md::names::is_sampler_type(uniform.kind) {
                None
            } else {
                inline_layout(uniform, value)
            };
            let bytes = layout
                .as_ref()
                .and_then(|_| inline_bytes(&state, program, uniform, value));
            if bytes.as_ref().is_some_and(|data| {
                layout
                    .as_ref()
                    .is_some_and(|layout| data.len() < layout.size() as usize)
            }) {
                continue;
            }
            let type_name = md::names::uniform_type_name(uniform.kind);
            bindings.push(ConstantBinding {
                stage: "all".to_owned(),
                node: None,
                kind: ConstantKind::Inline,
                set: Some(0),
                binding: Some(uniform.location.max(0) as u32),
                bank: None,
                name: uniform.name.clone(),
                resource: None,
                offset: 0,
                size: value.data.len() as u64,
                layout,
                bytes,
                issue: md::names::is_sampler_type(uniform.kind)
                    .then(|| format!("{type_name} count {}", value.count)),
                access: None,
            });
        }
        for block in &info.uniform_blocks {
            let Some(bound) = state
                .indexed_buffers
                .get(&(md::gl::UNIFORM_BUFFER, block.binding))
            else {
                continue;
            };
            if bound.buffer.is_none() {
                continue;
            }
            let offset = bound.offset.max(0) as u64;
            let buffer_size = capture
                .resources
                .get(&bound.buffer)
                .and_then(|resource| match &resource.resource.kind {
                    md::ResourceKind::Buffer(buffer) => Some(buffer.size),
                    _ => None,
                })
                .unwrap_or(0);
            let bound_size = if bound.size > 0 {
                bound.size as u64
            } else {
                buffer_size.saturating_sub(offset)
            };
            let size = match block.data_size {
                0 => bound_size,
                data_size => u64::from(data_size).min(bound_size),
            };
            let bytes = uniform_block_bytes(capture, frame, bound.buffer, offset, size);
            let layout = uniform_block_layout(block);
            bindings.push(ConstantBinding {
                stage: "all".to_owned(),
                node: None,
                kind: ConstantKind::ConstantBuffer,
                set: Some(0),
                binding: Some(block.binding),
                bank: None,
                name: block.name.clone(),
                resource: Some(bound.buffer),
                offset,
                size,
                layout,
                bytes,
                issue: None,
                access: None,
            });
        }
    }
    Ok(Constants {
        frame,
        event,
        bindings,
        elements: Vec::new(),
    })
}
