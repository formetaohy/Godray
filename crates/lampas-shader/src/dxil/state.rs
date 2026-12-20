use std::collections::BTreeSet;

use crate::dxbc::reflect::{ConstantBuffer, Reflection};
use crate::dxil::rdat::{self, FuncAttrib, StageExtension, SubobjectKind, SubobjectPayload};
use crate::dxil::reflect::{self, LibraryReflection};
use crate::error::Result;
use crate::reflect::ShaderStage;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignatureLocality {
    Global,
    Local,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubobjectAssociation {
    pub subobject: String,
    pub exports: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryExport {
    pub name: String,
    pub stage: ShaderStage,
    pub reflection: Reflection,
    pub local_root_arguments_table_index: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LibraryRuntime {
    pub global_signatures: Vec<(String, Vec<u8>)>,
    pub local_signatures: Vec<(String, Vec<u8>)>,
    pub associations: Vec<SubobjectAssociation>,
    pub exports: Vec<LibraryExport>,
}

fn shader_stage(shader_kind: u32) -> ShaderStage {
    match shader_kind {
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
        15 => ShaderStage::Node,
        _ => ShaderStage::Compute,
    }
}

fn local_root_arguments_table_index(function: &rdat::Function) -> Option<u32> {
    let Some(StageExtension::Node(node)) = &function.extension else {
        return None;
    };
    node.attributes
        .iter()
        .find_map(|attribute| match attribute {
            FuncAttrib::LocalRootArgumentsTableIndex(index) if *index != u32::MAX => Some(*index),
            _ => None,
        })
}

fn function_constant_buffers(
    resources: &[rdat::Resource],
    constant_buffers: &[ConstantBuffer],
    function: &rdat::Function,
) -> Vec<ConstantBuffer> {
    let mut selected = BTreeSet::new();
    for &index in &function.resources {
        let Some(resource) = resources.get(index as usize) else {
            continue;
        };
        if !(resource.class == rdat::RESOURCE_CBUFFER
            || matches!(resource.kind, rdat::KIND_CBUFFER | rdat::KIND_TBUFFER))
        {
            continue;
        }
        let upper = resource.upper_bound;
        let lower = resource.lower_bound;
        for buffer in constant_buffers {
            if buffer.space == resource.space
                && buffer.register >= lower
                && buffer.register <= upper
                && selected.insert((buffer.space, buffer.register))
            {
                break;
            }
        }
    }
    constant_buffers
        .iter()
        .filter(|buffer| selected.contains(&(buffer.space, buffer.register)))
        .cloned()
        .collect()
}

pub fn root_signature_blob(code: &[u8], name: &str) -> Result<Option<Vec<u8>>> {
    let Some(chunk) = reflect::container_chunk(code, b"RDAT") else {
        return Ok(None);
    };
    let data = rdat::parse(chunk)?;
    for subobject in &data.subobjects {
        if subobject.name != name {
            continue;
        }
        if let (
            SubobjectKind::GlobalRootSignature | SubobjectKind::LocalRootSignature,
            SubobjectPayload::RootSignature { data },
        ) = (&subobject.kind, &subobject.payload)
        {
            return Ok(Some(data.clone()));
        }
    }
    Ok(None)
}

pub fn library_runtime(code: &[u8], library: LibraryReflection) -> Result<Option<LibraryRuntime>> {
    let Some(chunk) = reflect::container_chunk(code, b"RDAT") else {
        return Ok(None);
    };
    let data = rdat::parse(chunk)?;
    let mut runtime = LibraryRuntime::default();
    for subobject in &data.subobjects {
        match (&subobject.kind, &subobject.payload) {
            (
                SubobjectKind::GlobalRootSignature,
                SubobjectPayload::RootSignature { data: blob },
            ) => {
                runtime
                    .global_signatures
                    .push((subobject.name.clone(), blob.clone()));
            }
            (SubobjectKind::LocalRootSignature, SubobjectPayload::RootSignature { data: blob }) => {
                runtime
                    .local_signatures
                    .push((subobject.name.clone(), blob.clone()));
            }
            (
                SubobjectKind::SubobjectToExportsAssociation,
                SubobjectPayload::ExportsAssociation { subobject, exports },
            ) => {
                runtime.associations.push(SubobjectAssociation {
                    subobject: subobject.clone(),
                    exports: exports.clone(),
                });
            }
            _ => {}
        }
    }
    for function in &library.functions {
        let name = if function.unmangled_name.is_empty() {
            function.name.clone()
        } else {
            function.unmangled_name.clone()
        };
        let stage = shader_stage(function.shader_kind);
        let constant_buffers = function_constant_buffers(
            &library.resources,
            &library.reflection.constant_buffers,
            function,
        );
        let bindings = crate::dxil::reflect::function_bindings(
            &library.resources,
            &library.reflection.bindings,
            function,
        );
        let mut entries: Vec<_> = library
            .reflection
            .entries
            .iter()
            .filter(|entry| entry.name == name || entry.name == function.name)
            .cloned()
            .collect();
        if entries.is_empty() {
            entries.push(crate::dxbc::reflect::ShaderEntry {
                name: name.clone(),
                shader_kind: Some(function.shader_kind),
                ..crate::dxbc::reflect::ShaderEntry::default()
            });
        }
        runtime.exports.push(LibraryExport {
            name,
            stage,
            reflection: Reflection {
                stage,
                constant_buffers,
                bindings,
                linalg_matrices: library.reflection.linalg_matrices.clone(),
                shader_model: library.reflection.shader_model,
                entries,
                features: library.reflection.features.clone(),
            },
            local_root_arguments_table_index: local_root_arguments_table_index(function),
        });
    }
    Ok(Some(runtime))
}
