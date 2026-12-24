use godray_direct3d::d3d11::Capture;
use godray_shader::BindingKind;

use crate::adapter::debug::DebugSearch;
use crate::reflection::{BindingReflection, EntryReflection, ShaderReflection};

pub fn reflection_text(
    capture: &Capture,
    filter: Option<&str>,
    pdb_dirs: &[std::path::PathBuf],
    limit: Option<usize>,
) -> Result<String, crate::listing::UnknownKind> {
    let shaders = crate::reflection::filtered(reflection(capture, pdb_dirs), filter)?;
    Ok(crate::reflection::reflection_text(&shaders, limit))
}

pub fn reflection(capture: &Capture, pdb_dirs: &[std::path::PathBuf]) -> Vec<ShaderReflection> {
    let search = DebugSearch::new(&capture.path, &capture.debug_files, pdb_dirs);
    let mut shaders = Vec::new();
    for (id, shader) in &capture.shaders {
        let label = format!("shader:{}", id.raw());
        let mapped = super::access::shader_stage(shader.stage);
        let stage = mapped.name().to_owned();
        match search.reflect(&shader.bytecode, mapped) {
            Ok(Some(reflection)) => {
                let io =
                    godray_shader::stageio::shader_io(&shader.bytecode, mapped).unwrap_or_default();
                let (inputs, outputs) = crate::reflection::stage_io_columns(&io);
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
                    let layout = binding
                        .layout
                        .clone()
                        .or_else(|| buffer.map(|buffer| buffer.layout.clone()));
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
                        size: layout.as_ref().map(godray_shader::LayoutType::size),
                        layout,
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
                    (left.set, left.binding, &left.name).cmp(&(
                        right.set,
                        right.binding,
                        &right.name,
                    ))
                });
                shaders.push(ShaderReflection {
                    label,
                    stage: Some(stage.clone()),
                    shader_model: None,
                    entries: vec![EntryReflection {
                        stage: stage.clone(),
                        name: "-".to_owned(),
                        workgroup: None,
                        group_shared_limit: None,
                        group_shared_bytes: None,
                        inputs,
                        outputs,
                    }],
                    bindings,
                    heap_bindings: Vec::new(),
                    push_constants: Vec::new(),
                    types: Vec::new(),
                    features: Vec::new(),
                    constant_data: Vec::new(),
                    issue: None,
                });
            }
            Ok(None) => shaders.push(ShaderReflection {
                label,
                stage: Some(stage),
                shader_model: None,
                entries: Vec::new(),
                bindings: Vec::new(),
                heap_bindings: Vec::new(),
                push_constants: Vec::new(),
                types: Vec::new(),
                features: Vec::new(),
                constant_data: Vec::new(),
                issue: Some("Direct3D 11 shader has no RDEF reflection chunk".to_owned()),
            }),
            Err(error) => shaders.push(ShaderReflection {
                label,
                stage: Some(stage),
                shader_model: None,
                entries: Vec::new(),
                bindings: Vec::new(),
                heap_bindings: Vec::new(),
                push_constants: Vec::new(),
                types: Vec::new(),
                features: Vec::new(),
                constant_data: Vec::new(),
                issue: Some(error),
            }),
        }
    }
    shaders
}
