use crate::dxbc::reflect::ConstantBuffer;
use crate::dxil::rdat::{self, SubobjectKind, SubobjectPayload};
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LibraryRuntime {
    pub global_signatures: Vec<(String, Vec<u8>)>,
    pub local_signatures: Vec<(String, Vec<u8>)>,
    pub associations: Vec<SubobjectAssociation>,
    pub constant_buffers: Vec<ConstantBuffer>,
    pub export_stage: Vec<(String, ShaderStage)>,
    pub export_functions: Vec<String>,
}

fn function_stage(shader_kind: u32) -> ShaderStage {
    match shader_kind {
        7 => ShaderStage::RayGeneration,
        8 => ShaderStage::Intersection,
        9 => ShaderStage::AnyHit,
        10 => ShaderStage::ClosestHit,
        11 => ShaderStage::Miss,
        12 => ShaderStage::Callable,
        13 => ShaderStage::Mesh,
        14 => ShaderStage::Task,
        15 => ShaderStage::Node,
        5 => ShaderStage::Compute,
        _ => ShaderStage::Compute,
    }
}

pub fn library_runtime(code: &[u8]) -> Result<Option<LibraryRuntime>> {
    let Some(chunk) = reflect::container_chunk(code, b"RDAT") else {
        return Ok(None);
    };
    let data = rdat::parse(chunk)?;
    let library: LibraryReflection = reflect::library_reflection(code, ShaderStage::Compute)?
        .unwrap_or_else(|| unreachable!("the RDAT chunk was located"));
    let mut runtime = LibraryRuntime {
        constant_buffers: library.reflection.constant_buffers,
        ..LibraryRuntime::default()
    };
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
        runtime
            .export_stage
            .push((name.clone(), function_stage(function.shader_kind)));
        runtime.export_functions.push(name);
    }
    Ok(Some(runtime))
}
