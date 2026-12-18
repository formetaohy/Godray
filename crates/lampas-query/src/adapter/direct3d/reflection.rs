use lampas_direct3d::file::Capture;
use lampas_model::direct3d as md;
use lampas_shader::BindingKind;
use lampas_shader::dxbc::reflect::Reflection;
use lampas_shader::reflect::ShaderStage;

use crate::adapter::debug::DebugSearch;
use crate::reflection::{BindingReflection, EntryReflection, ShaderReflection};

fn reflect_bytecode(
    bytecode: &[u8],
    stage: ShaderStage,
    search: &DebugSearch,
) -> Result<Option<Reflection>, String> {
    super::reflect_bytecode(bytecode, stage, search)
}

fn convert(
    label: String,
    stage: ShaderStage,
    result: Result<Option<Reflection>, String>,
) -> ShaderReflection {
    let stage_name = stage.name();
    match result {
        Ok(Some(reflection)) => {
            let mut bindings = Vec::new();
            let mut used_buffers = std::collections::BTreeSet::new();
            for binding in &reflection.bindings {
                let buffer = if binding.kind == BindingKind::UniformBuffer {
                    reflection.constant_buffers.iter().find(|buffer| {
                        buffer.space == binding.space && buffer.register == binding.register
                    })
                } else {
                    None
                };
                if let Some(buffer) = buffer {
                    used_buffers.insert((buffer.space, buffer.register));
                }
                bindings.push(BindingReflection {
                    kind: binding.kind.name().to_owned(),
                    set: binding.space,
                    binding: binding.register,
                    array: if binding.count <= 1 {
                        "scalar".to_owned()
                    } else {
                        binding.count.to_string()
                    },
                    name: binding.name.clone(),
                    size: buffer.map(|buffer| buffer.layout.size()),
                    layout: buffer.map(|buffer| buffer.layout.clone()),
                });
            }
            for buffer in &reflection.constant_buffers {
                if used_buffers.contains(&(buffer.space, buffer.register)) {
                    continue;
                }
                bindings.push(BindingReflection {
                    kind: "uniform buffer".to_owned(),
                    set: buffer.space,
                    binding: buffer.register,
                    array: "scalar".to_owned(),
                    name: buffer.name.clone(),
                    size: Some(buffer.layout.size()),
                    layout: Some(buffer.layout.clone()),
                });
            }
            bindings.sort_by(|left, right| {
                (left.set, left.binding, &left.name).cmp(&(right.set, right.binding, &right.name))
            });
            ShaderReflection {
                label,
                stage: Some(stage_name.to_owned()),
                entries: vec![EntryReflection {
                    stage: stage_name.to_owned(),
                    name: "-".to_owned(),
                    workgroup: None,
                }],
                bindings,
                push_constants: Vec::new(),
                issue: None,
            }
        }
        Ok(None) => ShaderReflection {
            label,
            stage: Some(stage_name.to_owned()),
            entries: Vec::new(),
            bindings: Vec::new(),
            push_constants: Vec::new(),
            issue: Some("shader carries no reflection chunk or metadata".to_owned()),
        },
        Err(error) => ShaderReflection {
            label,
            stage: Some(stage_name.to_owned()),
            entries: Vec::new(),
            bindings: Vec::new(),
            push_constants: Vec::new(),
            issue: Some(error),
        },
    }
}

fn push_shader(
    shaders: &mut Vec<ShaderReflection>,
    owner: &str,
    stage_name: &str,
    stage: ShaderStage,
    bytecode: &[u8],
    search: &DebugSearch,
) {
    if bytecode.is_empty() {
        return;
    }
    let label = format!("{owner}:{stage_name}");
    shaders.push(convert(
        label,
        stage,
        reflect_bytecode(bytecode, stage, search),
    ));
}

pub fn reflection(capture: &Capture, pdb_dirs: &[std::path::PathBuf]) -> Vec<ShaderReflection> {
    let search = DebugSearch::new(&capture.path, &capture.debug_files, pdb_dirs);
    let mut shaders = Vec::new();
    for (id, pipeline) in &capture.pipelines {
        let owner = format!("pipeline:{}", id.raw());
        match pipeline {
            md::PipelineDesc::Graphics(graphics) => {
                push_shader(
                    &mut shaders,
                    &owner,
                    "vs",
                    ShaderStage::Vertex,
                    &graphics.vs,
                    &search,
                );
                push_shader(
                    &mut shaders,
                    &owner,
                    "hs",
                    ShaderStage::TessellationControl,
                    &graphics.hs,
                    &search,
                );
                push_shader(
                    &mut shaders,
                    &owner,
                    "ds",
                    ShaderStage::TessellationEvaluation,
                    &graphics.ds,
                    &search,
                );
                push_shader(
                    &mut shaders,
                    &owner,
                    "gs",
                    ShaderStage::Geometry,
                    &graphics.gs,
                    &search,
                );
                push_shader(
                    &mut shaders,
                    &owner,
                    "ps",
                    ShaderStage::Fragment,
                    &graphics.ps,
                    &search,
                );
            }
            md::PipelineDesc::Compute(compute) => {
                push_shader(
                    &mut shaders,
                    &owner,
                    "cs",
                    ShaderStage::Compute,
                    &compute.cs,
                    &search,
                );
            }
            md::PipelineDesc::Stream(stream) => {
                for subobject in &stream.subobjects {
                    match subobject {
                        md::PipelineSubobject::VertexShader(bytes) => {
                            push_shader(
                                &mut shaders,
                                &owner,
                                "vs",
                                ShaderStage::Vertex,
                                bytes,
                                &search,
                            );
                        }
                        md::PipelineSubobject::PixelShader(bytes) => {
                            push_shader(
                                &mut shaders,
                                &owner,
                                "ps",
                                ShaderStage::Fragment,
                                bytes,
                                &search,
                            );
                        }
                        md::PipelineSubobject::DomainShader(bytes) => {
                            push_shader(
                                &mut shaders,
                                &owner,
                                "ds",
                                ShaderStage::TessellationEvaluation,
                                bytes,
                                &search,
                            );
                        }
                        md::PipelineSubobject::HullShader(bytes) => {
                            push_shader(
                                &mut shaders,
                                &owner,
                                "hs",
                                ShaderStage::TessellationControl,
                                bytes,
                                &search,
                            );
                        }
                        md::PipelineSubobject::GeometryShader(bytes) => {
                            push_shader(
                                &mut shaders,
                                &owner,
                                "gs",
                                ShaderStage::Geometry,
                                bytes,
                                &search,
                            );
                        }
                        md::PipelineSubobject::ComputeShader(bytes) => {
                            push_shader(
                                &mut shaders,
                                &owner,
                                "cs",
                                ShaderStage::Compute,
                                bytes,
                                &search,
                            );
                        }
                        md::PipelineSubobject::AmplificationShader(bytes) => {
                            push_shader(
                                &mut shaders,
                                &owner,
                                "as",
                                ShaderStage::Task,
                                bytes,
                                &search,
                            );
                        }
                        md::PipelineSubobject::MeshShader(bytes) => {
                            push_shader(
                                &mut shaders,
                                &owner,
                                "ms",
                                ShaderStage::Mesh,
                                bytes,
                                &search,
                            );
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    for (id, state_object) in &capture.state_objects {
        let mut index = 0usize;
        for subobject in &state_object.desc.subobjects {
            if let md::StateSubobject::DxilLibrary { library, .. } = subobject {
                let label = format!("state:{}:library:{index}", id.raw());
                shaders.push(library_shader_reflection(label, library));
                index += 1;
            }
        }
    }
    shaders
}

fn library_shader_reflection(label: String, library: &[u8]) -> ShaderReflection {
    if library.is_empty() {
        return ShaderReflection {
            label,
            stage: Some("library".to_owned()),
            entries: Vec::new(),
            bindings: Vec::new(),
            push_constants: Vec::new(),
            issue: Some("DXIL library is empty".to_owned()),
        };
    }
    let result = lampas_shader::dxil::reflect::library_reflection(library, ShaderStage::Compute);
    match result {
        Ok(Some(library)) => {
            let entries = library
                .functions
                .iter()
                .filter(|function| function.shader_kind < 16)
                .map(|function| {
                    let stage = function_stage_name(function.shader_kind);
                    let workgroup = match &function.extension {
                        Some(lampas_shader::dxil::rdat::StageExtension::Node(node)) => {
                            Some(node.num_threads())
                        }
                        Some(lampas_shader::dxil::rdat::StageExtension::Compute(info)) => {
                            Some(info.num_threads)
                        }
                        Some(lampas_shader::dxil::rdat::StageExtension::Mesh(info)) => {
                            Some(info.num_threads)
                        }
                        Some(lampas_shader::dxil::rdat::StageExtension::Amplification(info)) => {
                            Some(info.num_threads)
                        }
                        _ => None,
                    };
                    EntryReflection {
                        stage: stage.to_owned(),
                        name: if function.unmangled_name.is_empty() {
                            function.name.clone()
                        } else {
                            function.unmangled_name.clone()
                        },
                        workgroup,
                    }
                })
                .collect();
            let bindings = library
                .reflection
                .bindings
                .iter()
                .map(|binding| BindingReflection {
                    kind: binding.kind.name().to_owned(),
                    set: binding.space,
                    binding: binding.register,
                    array: if binding.count <= 1 {
                        "scalar".to_owned()
                    } else {
                        binding.count.to_string()
                    },
                    name: binding.name.clone(),
                    size: None,
                    layout: None,
                })
                .collect();
            ShaderReflection {
                label,
                stage: Some("library".to_owned()),
                entries,
                bindings,
                push_constants: Vec::new(),
                issue: None,
            }
        }
        Ok(None) => ShaderReflection {
            label,
            stage: Some("library".to_owned()),
            entries: Vec::new(),
            bindings: Vec::new(),
            push_constants: Vec::new(),
            issue: Some("DXIL library carries no runtime data chunk".to_owned()),
        },
        Err(error) => ShaderReflection {
            label,
            stage: Some("library".to_owned()),
            entries: Vec::new(),
            bindings: Vec::new(),
            push_constants: Vec::new(),
            issue: Some(error.to_string()),
        },
    }
}

fn function_stage_name(kind: u32) -> &'static str {
    match kind {
        0 => "pixel",
        1 => "vertex",
        2 => "geometry",
        3 => "hull",
        4 => "domain",
        5 => "compute",
        6 => "library",
        7 => "ray generation",
        8 => "intersection",
        9 => "any hit",
        10 => "closest hit",
        11 => "miss",
        12 => "callable",
        13 => "mesh",
        14 => "amplification",
        15 => "node",
        _ => "unknown",
    }
}

pub fn reflection_text(
    capture: &Capture,
    filter: Option<&str>,
    pdb_dirs: &[std::path::PathBuf],
) -> String {
    let shaders: Vec<_> = reflection(capture, pdb_dirs)
        .into_iter()
        .filter(|shader| match filter {
            Some(filter) => crate::reflection::matches_filter(&shader.label, filter),
            None => true,
        })
        .collect();
    crate::reflection::reflection_text(&shaders)
}

#[cfg(test)]
mod tests {
    use super::reflect_bytecode;
    use crate::adapter::debug::DebugSearch;
    use lampas_shader::reflect::ShaderStage;
    use std::collections::BTreeMap;

    fn dxbc_without_rdef() -> Vec<u8> {
        let mut code = vec![0u8; 40];
        code[..4].copy_from_slice(b"DXBC");
        code[28..32].copy_from_slice(&1u32.to_le_bytes());
        code[32..36].copy_from_slice(&36u32.to_le_bytes());
        code[36..40].copy_from_slice(b"SHEX");
        code.extend_from_slice(&0u32.to_le_bytes());
        code
    }

    #[test]
    fn stripped_dxbc_reports_no_reflection_without_runtime_probe() {
        let files = BTreeMap::new();
        let search = DebugSearch::new(std::path::Path::new("capture.lcap"), &files, &[]);
        assert!(
            reflect_bytecode(&dxbc_without_rdef(), ShaderStage::Vertex, &search)
                .unwrap()
                .is_none()
        );
    }
}
