use crate::binding::BindingKind;
use crate::dxbc::reflect::{Reflection, ResourceBinding};
use crate::error::Result;
use crate::reflect::ShaderStage;

use super::rdat::{self, RuntimeData};

pub fn container_chunk<'a>(code: &'a [u8], fourcc: &[u8; 4]) -> Option<&'a [u8]> {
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

fn program_kind(code: &[u8]) -> Option<u32> {
    let chunk = container_chunk(code, b"DXIL")?;
    let token = u32::from_le_bytes(*chunk.first_chunk::<4>()?);
    let kind = (token >> 16) & 0xffff;
    (kind < 16).then_some(kind)
}

fn stage_for_kind(kind: u32) -> Option<ShaderStage> {
    Some(match kind {
        0 => ShaderStage::Fragment,
        1 => ShaderStage::Vertex,
        2 => ShaderStage::Geometry,
        3 => ShaderStage::TessellationControl,
        4 => ShaderStage::TessellationEvaluation,
        5 => ShaderStage::Compute,
        7 => ShaderStage::RayGeneration,
        8 => ShaderStage::Intersection,
        9 => ShaderStage::AnyHit,
        10 => ShaderStage::ClosestHit,
        11 => ShaderStage::Miss,
        12 => ShaderStage::Callable,
        13 => ShaderStage::Mesh,
        14 => ShaderStage::Task,
        _ => return None,
    })
}

fn binding_kind(class: u32, kind: u32) -> BindingKind {
    let textured = matches!(
        kind,
        rdat::KIND_TEXTURE_1D
            | rdat::KIND_TEXTURE_2D
            | rdat::KIND_TEXTURE_3D
            | rdat::KIND_TEXTURE_CUBE
            | rdat::KIND_TEXTURE_1D_ARRAY
            | rdat::KIND_TEXTURE_2D_ARRAY
            | rdat::KIND_TEXTURE_CUBE_ARRAY
    );
    let multisampled = matches!(
        kind,
        rdat::KIND_TEXTURE_2D_MS | rdat::KIND_TEXTURE_2D_MS_ARRAY
    );
    let arrayed = matches!(
        kind,
        rdat::KIND_TEXTURE_1D_ARRAY
            | rdat::KIND_TEXTURE_2D_ARRAY
            | rdat::KIND_TEXTURE_2D_MS_ARRAY
            | rdat::KIND_TEXTURE_CUBE_ARRAY
            | rdat::KIND_FEEDBACK_TEXTURE_2D_ARRAY
    );
    let feedback = matches!(
        kind,
        rdat::KIND_FEEDBACK_TEXTURE_2D | rdat::KIND_FEEDBACK_TEXTURE_2D_ARRAY
    );
    if kind == rdat::KIND_ACCELERATION_STRUCTURE {
        return BindingKind::AccelerationStructure;
    }
    if class == rdat::RESOURCE_CBUFFER || kind == rdat::KIND_CBUFFER || kind == rdat::KIND_TBUFFER {
        return BindingKind::UniformBuffer;
    }
    if class == rdat::RESOURCE_SAMPLER || kind == rdat::KIND_SAMPLER {
        return BindingKind::Sampler { comparison: false };
    }
    if class == rdat::RESOURCE_UAV {
        if textured || multisampled || feedback {
            return BindingKind::StorageImage { read_only: false };
        }
        return BindingKind::StorageBuffer { read_only: false };
    }
    if textured || multisampled || feedback {
        return BindingKind::SampledImage {
            depth: false,
            arrayed,
            multisampled,
            combined: false,
        };
    }
    BindingKind::StorageBuffer { read_only: true }
}

pub fn resource_bindings(data: &RuntimeData) -> Vec<ResourceBinding> {
    let mut bindings = Vec::with_capacity(data.resources.len());
    for resource in &data.resources {
        bindings.push(ResourceBinding {
            name: resource.name.clone(),
            kind: binding_kind(resource.class, resource.kind),
            register: resource.lower_bound,
            space: resource.space,
            count: resource.count(),
        });
    }
    bindings
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryReflection {
    pub reflection: Reflection,
    pub functions: Vec<rdat::Function>,
    pub subobjects: Vec<rdat::Subobject>,
}

pub fn parse_runtime_data(code: &[u8]) -> Result<Option<RuntimeData>> {
    let Some(chunk) = container_chunk(code, b"RDAT") else {
        return Ok(None);
    };
    rdat::parse(chunk).map(Some)
}

pub fn reflection(code: &[u8]) -> Result<Option<Reflection>> {
    let Some(chunk) = container_chunk(code, b"RDAT") else {
        return Ok(None);
    };
    let data = rdat::parse(chunk)?;
    let stage = program_kind(code)
        .and_then(stage_for_kind)
        .unwrap_or(ShaderStage::Compute);
    Ok(Some(Reflection {
        stage,
        constant_buffers: Vec::new(),
        bindings: resource_bindings(&data),
    }))
}

pub fn library_reflection(code: &[u8], stage: ShaderStage) -> Result<Option<LibraryReflection>> {
    let Some(chunk) = container_chunk(code, b"RDAT") else {
        return Ok(None);
    };
    let data = rdat::parse(chunk)?;
    Ok(Some(LibraryReflection {
        reflection: Reflection {
            stage,
            constant_buffers: Vec::new(),
            bindings: resource_bindings(&data),
        },
        functions: data.functions,
        subobjects: data.subobjects,
    }))
}
