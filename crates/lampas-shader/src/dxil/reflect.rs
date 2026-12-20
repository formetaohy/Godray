use std::collections::BTreeSet;

use crate::binding::BindingKind;
use crate::dxbc::reflect::{ConstantBuffer, Reflection, ResourceBinding};
use crate::dxil::metadata::{self, DxilMetadata};
use crate::dxil::module::{self, IrType, Module};
use crate::error::Result;
use crate::interface::{ScalarKind, ScalarType};
use crate::layout::{LayoutMember, LayoutOrigin, LayoutType};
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

pub fn resource_binding(resource: &rdat::Resource) -> ResourceBinding {
    ResourceBinding {
        name: resource.name.clone(),
        kind: binding_kind(resource.class, resource.kind),
        register: resource.lower_bound,
        space: resource.space,
        count: resource.count(),
        layout: None,
    }
}

pub fn resource_bindings(data: &RuntimeData) -> Vec<ResourceBinding> {
    data.resources.iter().map(resource_binding).collect()
}

pub fn function_bindings(
    resources: &[rdat::Resource],
    reflection: &[ResourceBinding],
    function: &rdat::Function,
) -> Vec<ResourceBinding> {
    let mut selected = BTreeSet::new();
    let mut bindings = Vec::new();
    for &index in &function.resources {
        let Some(resource) = resources.get(index as usize) else {
            continue;
        };
        if !selected.insert((resource.space, resource.class, resource.lower_bound)) {
            continue;
        }
        let mut binding = resource_binding(resource);
        if let Some(debug) = reflection.iter().find(|candidate| {
            candidate.space == binding.space
                && candidate.register == binding.register
                && candidate.kind == binding.kind
        }) {
            if !debug.name.is_empty() {
                binding.name = debug.name.clone();
            }
            if debug.layout.is_some() {
                binding.layout = debug.layout.clone();
            }
        }
        bindings.push(binding);
    }
    bindings
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryReflection {
    pub reflection: Reflection,
    pub resources: Vec<rdat::Resource>,
    pub functions: Vec<rdat::Function>,
    pub subobjects: Vec<rdat::Subobject>,
    pub linear_algebra: rdat::LinearAlgebraTables,
}

pub fn parse_runtime_data(code: &[u8]) -> Result<Option<RuntimeData>> {
    let Some(chunk) = container_chunk(code, b"RDAT") else {
        return Ok(None);
    };
    rdat::parse(chunk).map(Some)
}

fn chunk_bitcode(chunk: &[u8]) -> Option<&[u8]> {
    if chunk.get(8..12)? != b"DXIL" {
        return None;
    }
    let offset = u32::from_le_bytes(chunk.get(16..20)?.try_into().ok()?) as usize;
    let size = u32::from_le_bytes(chunk.get(20..24)?.try_into().ok()?) as usize;
    let start = 8usize.checked_add(offset)?;
    chunk.get(start..start.checked_add(size)?)
}

fn dxil_bitcode(code: &[u8]) -> Option<&[u8]> {
    chunk_bitcode(container_chunk(code, b"DXIL")?)
}

fn reflection_bitcode(code: &[u8]) -> Option<&[u8]> {
    for fourcc in [b"ILDB", b"STAT", b"DXIL"] {
        if let Some(bitcode) = container_chunk(code, fourcc).and_then(chunk_bitcode) {
            return Some(bitcode);
        }
    }
    None
}

fn metadata_from_bitcode(bitcode: &[u8]) -> Result<Option<(Module, DxilMetadata)>> {
    if bitcode.len() < 4 {
        return Ok(None);
    }
    let module = module::parse(bitcode)?;
    let metadata = metadata::decode(&module)?;
    Ok(Some((module, metadata)))
}

pub fn dxil_metadata(code: &[u8]) -> Result<Option<(Module, DxilMetadata)>> {
    let Some(bitcode) = dxil_bitcode(code) else {
        return Ok(None);
    };
    metadata_from_bitcode(bitcode)
}

fn reflection_metadata(code: &[u8]) -> Result<Option<(Module, DxilMetadata)>> {
    let Some(bitcode) = reflection_bitcode(code) else {
        return Ok(None);
    };
    metadata_from_bitcode(bitcode)
}

fn binding_name(name: &str, fallback: &str) -> String {
    if name.is_empty() {
        fallback.to_owned()
    } else {
        name.to_owned()
    }
}

fn cleaned_cbuffer_name(layout: Option<&LayoutType>, resource: &str, register: u32) -> String {
    if !resource.is_empty() {
        return resource.to_owned();
    }
    if let Some(LayoutType::Struct { name, .. }) = layout
        && !name.is_empty()
        && name != "struct"
        && name != "anon"
    {
        return name.clone();
    }
    format!("cb{register}")
}

fn natural_align(layout: &LayoutType) -> u32 {
    match layout {
        LayoutType::Scalar(scalar) => scalar.size().max(1),
        LayoutType::Vector { scalar, .. } | LayoutType::Matrix { scalar, .. } => {
            scalar.size().max(1)
        }
        LayoutType::Array { element, .. } => natural_align(element),
        LayoutType::Struct { members, .. } => members
            .iter()
            .map(|member| natural_align(&member.ty))
            .max()
            .unwrap_or(1),
        LayoutType::Opaque { size, .. } => (*size).max(1),
        LayoutType::Padded { align, .. } => (*align).max(1),
    }
}

fn align_up(value: u32, alignment: u32) -> u32 {
    if alignment <= 1 {
        return value;
    }
    value.div_ceil(alignment).saturating_mul(alignment)
}

fn natural_layout(module: &Module, ty: u32, depth: u32) -> Option<LayoutType> {
    if depth >= 32 {
        return None;
    }
    let scalar =
        |width: u32, kind: ScalarKind| Some(LayoutType::Scalar(ScalarType { kind, width }));
    match module.ty(ty)?.clone() {
        IrType::Integer(1) => scalar(32, ScalarKind::Bool),
        IrType::Integer(width) if matches!(width, 8 | 16 | 32 | 64) => {
            scalar(width, ScalarKind::UnsignedInt)
        }
        IrType::Half => scalar(16, ScalarKind::Float),
        IrType::Float => scalar(32, ScalarKind::Float),
        IrType::Double => scalar(64, ScalarKind::Float),
        IrType::Pointer(pointee) => natural_layout(module, pointee, depth + 1),
        IrType::Vector { count, element } => {
            let scalar = match natural_layout(module, element, depth + 1)? {
                LayoutType::Scalar(scalar) => scalar,
                _ => return None,
            };
            if count == 1 {
                Some(LayoutType::Scalar(scalar))
            } else if (2..=4).contains(&count) {
                Some(LayoutType::Vector {
                    scalar,
                    count: count as u32,
                })
            } else {
                None
            }
        }
        IrType::Array { count, element } => {
            let element = natural_layout(module, element, depth + 1)?;
            let alignment = natural_align(&element);
            let stride = align_up(element.size(), alignment);
            Some(LayoutType::Array {
                element: Box::new(element),
                length: u32::try_from(count).ok(),
                stride,
            })
        }
        IrType::Struct { name, elements, .. } => {
            let mut members = Vec::with_capacity(elements.len());
            let mut cursor = 0u32;
            for (index, element) in elements.iter().enumerate() {
                let ty = natural_layout(module, *element, depth + 1)?;
                let offset = align_up(cursor, natural_align(&ty));
                cursor = offset.saturating_add(ty.size());
                members.push(LayoutMember {
                    name: format!("member{index}"),
                    offset,
                    ty,
                    origin: LayoutOrigin::Inferred,
                });
            }
            let alignment = members
                .iter()
                .map(|member| natural_align(&member.ty))
                .max()
                .unwrap_or(1);
            let name = name
                .strip_prefix("struct.")
                .or_else(|| name.strip_prefix("class."))
                .unwrap_or(&name)
                .to_owned();
            Some(LayoutType::Struct {
                name,
                members,
                size: align_up(cursor, alignment),
            })
        }
        _ => None,
    }
}

fn resource_buffer_layout(
    module: &Module,
    resource: &metadata::TextureResource,
) -> Option<LayoutType> {
    if !matches!(
        resource.kind,
        rdat::KIND_STRUCTURED_BUFFER | rdat::KIND_TYPED_BUFFER
    ) {
        return None;
    }
    let mut ty = resource.ty?;
    while let Some(IrType::Array { element, .. } | IrType::Pointer(element)) = module.ty(ty) {
        ty = *element;
    }
    if let Some(IrType::Struct { name, elements, .. }) = module.ty(ty)
        && name.starts_with("class.")
        && elements.len() == 1
    {
        ty = elements[0];
    }
    natural_layout(module, ty, 0)
}

fn metadata_reflection(module: &Module, metadata: &DxilMetadata) -> Reflection {
    let mut bindings = Vec::new();
    let mut constant_buffers = Vec::new();
    for resource in &metadata.textures {
        let fallback = if resource.class == 1 {
            format!("u{}", resource.register)
        } else {
            format!("t{}", resource.register)
        };
        let kind = if resource.kind == rdat::KIND_ACCELERATION_STRUCTURE {
            BindingKind::AccelerationStructure
        } else if resource.class == 1 {
            if matches!(
                resource.kind,
                rdat::KIND_TYPED_BUFFER | rdat::KIND_RAW_BUFFER | rdat::KIND_STRUCTURED_BUFFER
            ) {
                BindingKind::StorageBuffer { read_only: false }
            } else {
                BindingKind::StorageImage { read_only: false }
            }
        } else if matches!(
            resource.kind,
            rdat::KIND_TYPED_BUFFER | rdat::KIND_RAW_BUFFER | rdat::KIND_STRUCTURED_BUFFER
        ) {
            BindingKind::StorageBuffer { read_only: true }
        } else {
            BindingKind::SampledImage {
                depth: false,
                arrayed: matches!(
                    resource.kind,
                    rdat::KIND_TEXTURE_1D_ARRAY
                        | rdat::KIND_TEXTURE_2D_ARRAY
                        | rdat::KIND_TEXTURE_2D_MS_ARRAY
                        | rdat::KIND_TEXTURE_CUBE_ARRAY
                ),
                multisampled: matches!(
                    resource.kind,
                    rdat::KIND_TEXTURE_2D_MS | rdat::KIND_TEXTURE_2D_MS_ARRAY
                ),
                combined: false,
            }
        };
        bindings.push(ResourceBinding {
            name: binding_name(&resource.name, &fallback),
            kind,
            register: resource.register,
            space: resource.space,
            count: resource.count.max(1),
            layout: resource_buffer_layout(module, resource),
        });
    }
    for sampler in &metadata.samplers {
        bindings.push(ResourceBinding {
            name: binding_name(&sampler.name, &format!("s{}", sampler.register)),
            kind: BindingKind::Sampler { comparison: false },
            register: sampler.register,
            space: sampler.space,
            count: sampler.count.max(1),
            layout: None,
        });
    }
    for cbuffer in &metadata.cbuffers {
        let layout = metadata::cbuffer_layout(module, &metadata.structs, cbuffer);
        let name = cleaned_cbuffer_name(layout.as_ref(), &cbuffer.name, cbuffer.register);
        bindings.push(ResourceBinding {
            name: name.clone(),
            kind: BindingKind::UniformBuffer,
            register: cbuffer.register,
            space: cbuffer.space,
            count: cbuffer.count.max(1),
            layout: layout.clone(),
        });
        if let Some(layout) = layout {
            constant_buffers.push(ConstantBuffer {
                name,
                register: cbuffer.register,
                space: cbuffer.space,
                count: cbuffer.count.max(1),
                layout,
            });
        }
    }
    Reflection {
        stage: ShaderStage::Compute,
        constant_buffers,
        bindings,
        linalg_matrices: metadata.linalg_matrices.clone(),
    }
}

fn merge_metadata_layouts(bindings: &mut [ResourceBinding], metadata: &[ResourceBinding]) {
    for binding in bindings {
        if binding.layout.is_some() {
            continue;
        }
        if let Some(source) = metadata.iter().find(|candidate| {
            candidate.space == binding.space
                && candidate.register == binding.register
                && candidate.kind == binding.kind
                && candidate.layout.is_some()
        }) {
            binding.layout = source.layout.clone();
        }
    }
}

pub fn reflection(code: &[u8]) -> Result<Option<Reflection>> {
    let stage = program_kind(code)
        .and_then(stage_for_kind)
        .unwrap_or(ShaderStage::Compute);
    if let Some(chunk) = container_chunk(code, b"RDAT") {
        let data = rdat::parse(chunk)?;
        let mut reflection = Reflection {
            stage,
            constant_buffers: Vec::new(),
            bindings: resource_bindings(&data),
            linalg_matrices: Vec::new(),
        };
        if let Some((module, metadata)) = reflection_metadata(code)? {
            let metadata = metadata_reflection(&module, &metadata);
            reflection.constant_buffers = metadata.constant_buffers;
            reflection.linalg_matrices = metadata.linalg_matrices;
            merge_metadata_layouts(&mut reflection.bindings, &metadata.bindings);
        }
        return Ok(Some(reflection));
    }
    match reflection_metadata(code)? {
        Some((module, metadata)) => {
            let mut reflection = metadata_reflection(&module, &metadata);
            reflection.stage = stage;
            Ok(Some(reflection))
        }
        None => Ok(None),
    }
}

pub(crate) fn debug_reflection(container: &[u8], stage: ShaderStage) -> Result<Option<Reflection>> {
    let Some(chunk) = container_chunk(container, b"ILDB") else {
        return Ok(None);
    };
    let Some(bitcode) = chunk_bitcode(chunk) else {
        return Ok(None);
    };
    let Some((module, metadata)) = metadata_from_bitcode(bitcode)? else {
        return Ok(None);
    };
    let mut reflection = metadata_reflection(&module, &metadata);
    reflection.stage = stage;
    Ok(Some(reflection))
}

pub fn library_reflection(code: &[u8], stage: ShaderStage) -> Result<Option<LibraryReflection>> {
    let Some(chunk) = container_chunk(code, b"RDAT") else {
        return Ok(None);
    };
    let data = rdat::parse(chunk)?;
    let mut constant_buffers = Vec::new();
    let mut bindings = resource_bindings(&data);
    let mut linalg_matrices = Vec::new();
    if let Some((module, metadata)) = reflection_metadata(code)? {
        let metadata = metadata_reflection(&module, &metadata);
        constant_buffers = metadata.constant_buffers;
        linalg_matrices = metadata.linalg_matrices;
        merge_metadata_layouts(&mut bindings, &metadata.bindings);
    }
    Ok(Some(LibraryReflection {
        reflection: Reflection {
            stage,
            constant_buffers,
            bindings,
            linalg_matrices,
        },
        resources: data.resources,
        functions: data.functions,
        subobjects: data.subobjects,
        linear_algebra: data.linear_algebra,
    }))
}
