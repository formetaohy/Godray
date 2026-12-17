use std::collections::{BTreeMap, BTreeSet};

use crate::binding::BindingKind;
use crate::error::{Error, Result};
use crate::interface::{ScalarKind, ScalarType};
use crate::layout::{LayoutMember, LayoutType};
use crate::reflect::ShaderStage;

use super::reflect::{ConstantBuffer, Reflection, ResourceBinding};

const OPCODE_DCL_RESOURCE: u32 = 88;
const OPCODE_DCL_CONSTANT_BUFFER: u32 = 89;
const OPCODE_DCL_SAMPLER: u32 = 90;
const OPCODE_DCL_UAV_TYPED: u32 = 156;
const OPCODE_DCL_UAV_RAW: u32 = 157;
const OPCODE_DCL_UAV_STRUCTURED: u32 = 158;
const OPCODE_DCL_RESOURCE_RAW: u32 = 161;
const OPCODE_DCL_RESOURCE_STRUCTURED: u32 = 162;
const OPCODE_CUSTOM_DATA: u32 = 53;

const OPERAND_CONSTANT_BUFFER: u32 = 8;
const OPERAND_SAMPLER: u32 = 6;
const OPERAND_RESOURCE: u32 = 7;
const OPERAND_UAV: u32 = 30;

fn shader_chunk(code: &[u8]) -> Option<&[u8]> {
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
        let fourcc = code.get(offset..offset.checked_add(4)?)?;
        if fourcc != b"SHEX" && fourcc != b"SHDR" {
            continue;
        }
        let size = read(offset.checked_add(4)?)? as usize;
        let start = offset.checked_add(8)?;
        return code.get(start..start.checked_add(size)?);
    }
    None
}

fn stage(program_type: u32) -> Option<ShaderStage> {
    Some(match program_type {
        0 => ShaderStage::Fragment,
        1 => ShaderStage::Vertex,
        2 => ShaderStage::Geometry,
        3 => ShaderStage::TessellationControl,
        4 => ShaderStage::TessellationEvaluation,
        5 => ShaderStage::Compute,
        _ => return None,
    })
}

fn register_type(operand: u32) -> u32 {
    (operand >> 12) & 0xff
}

fn operand_dimension(operand: u32) -> u32 {
    (operand >> 20) & 3
}

fn sampled_kind(dimension: u32) -> BindingKind {
    BindingKind::SampledImage {
        depth: false,
        arrayed: matches!(dimension, 7..=10),
        multisampled: matches!(dimension, 4 | 9),
        combined: false,
    }
}

#[derive(Default)]
struct Entry {
    count: u32,
    used_slots: BTreeSet<u32>,
}

pub(super) fn recover(code: &[u8]) -> Result<Option<Reflection>> {
    let Some(chunk) = shader_chunk(code) else {
        return Ok(None);
    };
    if chunk.is_empty() || chunk.len() % 4 != 0 {
        return Ok(None);
    }
    let tokens: Vec<u32> = chunk
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .collect();
    if tokens.len() < 2 {
        return Ok(None);
    }
    let Some(stage) = stage(tokens[0] >> 16) else {
        return Ok(None);
    };
    let major = (tokens[0] >> 4) & 0xf;
    let minor = tokens[0] & 0xf;
    let five_one = major == 5 && minor >= 1;
    let mut constant_buffers: BTreeMap<(u32, u32), Entry> = BTreeMap::new();
    let mut bindings: BTreeMap<(u32, u32, String), ResourceBinding> = BTreeMap::new();
    let mut cursor = 2usize;
    while cursor < tokens.len() {
        let token = tokens[cursor];
        let opcode = token & 0x7ff;
        if opcode == OPCODE_CUSTOM_DATA {
            let length = *tokens
                .get(cursor + 1)
                .ok_or(Error::DxbcMalformed("truncated custom data"))?
                as usize;
            if length < 2 {
                return Err(Error::DxbcMalformed("invalid custom data length"));
            }
            cursor = cursor
                .checked_add(length)
                .filter(|next| *next <= tokens.len())
                .ok_or(Error::DxbcMalformed("truncated custom data"))?;
            continue;
        }
        let length = ((token >> 24) & 0x7f) as usize;
        if length == 0 {
            return Ok(None);
        }
        let mut operands = cursor + 1;
        if token & 0x8000_0000 != 0 && operands < tokens.len() {
            operands += 1;
        }
        let end = cursor
            .checked_add(length)
            .filter(|next| *next <= tokens.len())
            .ok_or(Error::DxbcMalformed("truncated instruction"))?;
        let operand_start = operands.min(end);
        let operands = tokens.get(operand_start..end).unwrap_or(&[]);
        if let Some(first) = operands.first().copied() {
            match opcode {
                OPCODE_DCL_CONSTANT_BUFFER => {
                    if register_type(first) == OPERAND_CONSTANT_BUFFER
                        && operand_dimension(first) == 2
                        && operands.len() >= 3
                    {
                        let register = operands[1];
                        let count = operands[2];
                        let entry = constant_buffers.entry((0, register)).or_default();
                        entry.count = entry.count.max(count);
                        bindings.insert(
                            (0, register, "cb".to_owned()),
                            ResourceBinding {
                                name: format!("cb{register}"),
                                kind: BindingKind::UniformBuffer,
                                register,
                                space: 0,
                                count: 1,
                            },
                        );
                    }
                }
                OPCODE_DCL_RESOURCE => {
                    let dimension = (token >> 11) & 0x1f;
                    if register_type(first) == OPERAND_RESOURCE && operands.len() >= 2 {
                        let register = operands[1];
                        let space = if five_one && operands.len() >= 4 {
                            operands[3]
                        } else {
                            0
                        };
                        let kind = sampled_kind(dimension);
                        bindings.insert(
                            (space, register, format!("{kind:?}")),
                            ResourceBinding {
                                name: format!("t{register}"),
                                kind,
                                register,
                                space,
                                count: 1,
                            },
                        );
                    }
                }
                OPCODE_DCL_SAMPLER => {
                    if register_type(first) == OPERAND_SAMPLER && operands.len() >= 2 {
                        let register = operands[1];
                        bindings.insert(
                            (0, register, "sampler".to_owned()),
                            ResourceBinding {
                                name: format!("s{register}"),
                                kind: BindingKind::Sampler { comparison: false },
                                register,
                                space: 0,
                                count: 1,
                            },
                        );
                    }
                }
                OPCODE_DCL_RESOURCE_RAW | OPCODE_DCL_RESOURCE_STRUCTURED => {
                    if register_type(first) == OPERAND_RESOURCE && operands.len() >= 2 {
                        let register = operands[1];
                        let kind = BindingKind::StorageBuffer { read_only: true };
                        bindings.insert(
                            (0, register, "structured".to_owned()),
                            ResourceBinding {
                                name: format!("t{register}"),
                                kind,
                                register,
                                space: 0,
                                count: 1,
                            },
                        );
                    }
                }
                OPCODE_DCL_UAV_TYPED | OPCODE_DCL_UAV_RAW | OPCODE_DCL_UAV_STRUCTURED => {
                    let register = if five_one {
                        operands.get(2).copied()
                    } else if register_type(first) == OPERAND_UAV {
                        operands.get(1).copied()
                    } else {
                        None
                    };
                    if let Some(register) = register {
                        let kind = if opcode == OPCODE_DCL_UAV_TYPED {
                            BindingKind::StorageImage { read_only: false }
                        } else {
                            BindingKind::StorageBuffer { read_only: false }
                        };
                        bindings.insert(
                            (0, register, format!("{kind:?}")),
                            ResourceBinding {
                                name: format!("u{register}"),
                                kind,
                                register,
                                space: 0,
                                count: 1,
                            },
                        );
                    }
                }
                _ => {}
            }
        }
        for window in tokens[operand_start..end].windows(3) {
            let operand = window[0];
            if register_type(operand) != OPERAND_CONSTANT_BUFFER || operand_dimension(operand) != 2
            {
                continue;
            }
            if let Some(entry) = constant_buffers.get_mut(&(0, window[1])) {
                entry.used_slots.insert(window[2]);
            }
        }
        cursor = end;
    }
    let float4 = ScalarType {
        kind: ScalarKind::Float,
        width: 32,
    };
    let constant_buffers = constant_buffers
        .into_iter()
        .filter(|((_, register), _)| {
            bindings.values().any(|binding| {
                binding.kind == BindingKind::UniformBuffer && binding.register == *register
            })
        })
        .map(|((space, register), entry)| {
            let name = format!("cb{register}");
            let members = entry
                .used_slots
                .into_iter()
                .filter(|slot| *slot < entry.count)
                .map(|slot| LayoutMember {
                    name: format!("{name}[{slot}]"),
                    offset: slot.saturating_mul(16),
                    ty: LayoutType::Vector {
                        scalar: float4,
                        count: 4,
                    },
                })
                .collect();
            ConstantBuffer {
                layout: LayoutType::Struct {
                    name: name.clone(),
                    members,
                    size: entry.count.saturating_mul(16),
                },
                name,
                register,
                space,
            }
        })
        .collect();
    Ok(Some(Reflection {
        stage,
        constant_buffers,
        bindings: bindings.into_values().collect(),
    }))
}
