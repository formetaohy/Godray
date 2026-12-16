use lampas_metal::file::Capture;
use lampas_model::metal as md;
use lampas_shader::msl;

use crate::reflection::{BindingReflection, EntryReflection, ShaderReflection};

fn convert(
    capture: &Capture,
    function_id: lampas_core::ObjectId,
    function: &md::Function,
) -> ShaderReflection {
    let label = format!("function:{}", function_id.raw());
    let Some(library) = capture.libraries.get(&function.library) else {
        return ShaderReflection {
            label,
            stage: None,
            entries: Vec::new(),
            bindings: Vec::new(),
            push_constants: Vec::new(),
            issue: Some(format!(
                "Metal library {} is missing",
                function.library.raw()
            )),
        };
    };
    if !library.source {
        return ShaderReflection {
            label,
            stage: None,
            entries: Vec::new(),
            bindings: Vec::new(),
            push_constants: Vec::new(),
            issue: Some(
                "Metal metallib reflection is not available offline; capture source libraries"
                    .to_owned(),
            ),
        };
    }
    let Ok(source) = std::str::from_utf8(&library.data) else {
        return ShaderReflection {
            label,
            stage: None,
            entries: Vec::new(),
            bindings: Vec::new(),
            push_constants: Vec::new(),
            issue: Some("Metal shader source is not UTF-8".to_owned()),
        };
    };
    match msl::reflection(source, &function.name) {
        Ok(Some(reflection)) => {
            let stage = reflection.stage.name().replace(' ', "_");
            let mut bindings = Vec::new();
            let mut used = std::collections::BTreeSet::new();
            for binding in &reflection.bindings {
                let buffer = if binding.kind == lampas_shader::BindingKind::UniformBuffer {
                    reflection
                        .constant_buffers
                        .iter()
                        .find(|buffer| buffer.register == binding.register)
                } else {
                    None
                };
                if let Some(buffer) = buffer {
                    used.insert(buffer.register);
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
                if used.contains(&buffer.register) {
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
                stage: Some(stage.clone()),
                entries: vec![EntryReflection {
                    stage,
                    name: function.name.clone(),
                    workgroup: None,
                }],
                bindings,
                push_constants: Vec::new(),
                issue: None,
            }
        }
        Ok(None) => ShaderReflection {
            label,
            stage: None,
            entries: Vec::new(),
            bindings: Vec::new(),
            push_constants: Vec::new(),
            issue: Some(format!(
                "Metal shader source has no entry function {}",
                function.name
            )),
        },
        Err(error) => ShaderReflection {
            label,
            stage: None,
            entries: Vec::new(),
            bindings: Vec::new(),
            push_constants: Vec::new(),
            issue: Some(error.to_string()),
        },
    }
}

pub fn reflection(capture: &Capture) -> Vec<ShaderReflection> {
    capture
        .functions
        .iter()
        .map(|(id, function)| convert(capture, *id, function))
        .collect()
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
