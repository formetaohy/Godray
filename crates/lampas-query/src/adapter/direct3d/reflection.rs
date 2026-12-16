use lampas_direct3d::file::Capture;
use lampas_model::direct3d as md;
use lampas_shader::BindingKind;
use lampas_shader::dxbc::reflect::{self, Reflection};
use lampas_shader::reflect::ShaderStage;

use crate::reflection::{BindingReflection, EntryReflection, ShaderReflection};

fn reflect_bytecode(bytecode: &[u8], stage: ShaderStage) -> Result<Option<Reflection>, String> {
    match reflect::reflection(bytecode) {
        Ok(Some(mut reflection)) => {
            reflection.stage = stage;
            Ok(Some(reflection))
        }
        Ok(None) => lampas_direct3d::windows::reflect_d3d12_shader(bytecode, stage),
        Err(error) => Err(error.to_string()),
    }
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
) {
    if bytecode.is_empty() {
        return;
    }
    let label = format!("{owner}:{stage_name}");
    shaders.push(convert(label, stage, reflect_bytecode(bytecode, stage)));
}

pub fn reflection(capture: &Capture) -> Vec<ShaderReflection> {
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
                );
                push_shader(
                    &mut shaders,
                    &owner,
                    "hs",
                    ShaderStage::TessellationControl,
                    &graphics.hs,
                );
                push_shader(
                    &mut shaders,
                    &owner,
                    "ds",
                    ShaderStage::TessellationEvaluation,
                    &graphics.ds,
                );
                push_shader(
                    &mut shaders,
                    &owner,
                    "gs",
                    ShaderStage::Geometry,
                    &graphics.gs,
                );
                push_shader(
                    &mut shaders,
                    &owner,
                    "ps",
                    ShaderStage::Fragment,
                    &graphics.ps,
                );
            }
            md::PipelineDesc::Compute(compute) => {
                push_shader(
                    &mut shaders,
                    &owner,
                    "cs",
                    ShaderStage::Compute,
                    &compute.cs,
                );
            }
            md::PipelineDesc::Stream(stream) => {
                for subobject in &stream.subobjects {
                    match subobject {
                        md::PipelineSubobject::VertexShader(bytes) => {
                            push_shader(&mut shaders, &owner, "vs", ShaderStage::Vertex, bytes);
                        }
                        md::PipelineSubobject::PixelShader(bytes) => {
                            push_shader(&mut shaders, &owner, "ps", ShaderStage::Fragment, bytes);
                        }
                        md::PipelineSubobject::DomainShader(bytes) => {
                            push_shader(
                                &mut shaders,
                                &owner,
                                "ds",
                                ShaderStage::TessellationEvaluation,
                                bytes,
                            );
                        }
                        md::PipelineSubobject::HullShader(bytes) => {
                            push_shader(
                                &mut shaders,
                                &owner,
                                "hs",
                                ShaderStage::TessellationControl,
                                bytes,
                            );
                        }
                        md::PipelineSubobject::GeometryShader(bytes) => {
                            push_shader(&mut shaders, &owner, "gs", ShaderStage::Geometry, bytes);
                        }
                        md::PipelineSubobject::ComputeShader(bytes) => {
                            push_shader(&mut shaders, &owner, "cs", ShaderStage::Compute, bytes);
                        }
                        md::PipelineSubobject::AmplificationShader(bytes) => {
                            push_shader(&mut shaders, &owner, "as", ShaderStage::Task, bytes);
                        }
                        md::PipelineSubobject::MeshShader(bytes) => {
                            push_shader(&mut shaders, &owner, "ms", ShaderStage::Mesh, bytes);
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
                let exports = match subobject {
                    md::StateSubobject::DxilLibrary { exports, .. } => exports
                        .iter()
                        .map(|export| export.name.as_str())
                        .collect::<Vec<_>>()
                        .join(","),
                    _ => String::new(),
                };
                shaders.push(ShaderReflection {
                    label,
                    stage: Some("library".to_owned()),
                    entries: Vec::new(),
                    bindings: Vec::new(),
                    push_constants: Vec::new(),
                    issue: if library.is_empty() {
                        Some("DXIL library is empty".to_owned())
                    } else if exports.is_empty() {
                        Some("DXIL library reflection is not decoded yet".to_owned())
                    } else {
                        Some(format!(
                            "DXIL library reflection is not decoded yet (exports: {exports})"
                        ))
                    },
                });
                index += 1;
            }
        }
    }
    shaders
}

pub fn reflection_text(capture: &Capture, filter: Option<&str>) -> String {
    let shaders: Vec<_> = reflection(capture)
        .into_iter()
        .filter(|shader| match filter {
            Some(filter) => crate::reflection::matches_filter(&shader.label, filter),
            None => true,
        })
        .collect();
    crate::reflection::reflection_text(&shaders)
}
