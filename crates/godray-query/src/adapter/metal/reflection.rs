use godray_metal::file::Capture;
use godray_model::metal as md;
use godray_shader::dxbc::reflect::Reflection as Model;
use godray_shader::{metallib, msl};

use crate::reflection::{BindingReflection, EntryReflection, ShaderReflection};

pub fn library_reflection(library: &md::Library, function: &str) -> Result<Option<Model>, String> {
    if library.metadata_only() {
        return Err(
            "Metal library has no embedded source or metallib; reflection is unavailable"
                .to_owned(),
        );
    }
    if library.source {
        let source = std::str::from_utf8(&library.data)
            .map_err(|_| "Metal shader source is not UTF-8".to_owned())?;
        let options = godray_metal::msl_compile_options(library);
        msl::reflection(source, function, &options).map_err(|error| error.to_string())
    } else {
        metallib::reflection(&library.data, function).map_err(|error| error.to_string())
    }
}

fn convert(
    capture: &Capture,
    function_id: godray_core::ObjectId,
    function: &md::Function,
) -> ShaderReflection {
    let label = format!("function:{}", function_id.raw());
    let Some(library) = capture.libraries.get(&function.library) else {
        return ShaderReflection {
            label,
            stage: None,
            shader_model: None,
            entries: Vec::new(),
            bindings: Vec::new(),
            heap_bindings: Vec::new(),
            push_constants: Vec::new(),
            types: Vec::new(),
            features: Vec::new(),
            constant_data: Vec::new(),
            issue: Some(format!(
                "Metal library {} is missing",
                function.library.raw()
            )),
        };
    };
    match library_reflection(library, &function.name) {
        Ok(Some(reflection)) => {
            let stage = reflection.stage.name().replace(' ', "_");
            let mut bindings = Vec::new();
            let mut used = std::collections::BTreeSet::new();
            for binding in &reflection.bindings {
                let buffer = if binding.kind == godray_shader::BindingKind::UniformBuffer {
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
            let io = if library.source {
                std::str::from_utf8(&library.data)
                    .ok()
                    .and_then(|source| {
                        let options = godray_metal::msl_compile_options(library);
                        godray_shader::stageio::msl(source, &function.name, &options)
                            .ok()
                            .flatten()
                    })
                    .unwrap_or_default()
            } else {
                godray_shader::stageio::metallib(&library.data, &function.name)
                    .ok()
                    .flatten()
                    .unwrap_or_default()
            };
            let (inputs, outputs) = crate::reflection::stage_io_columns(&io);
            ShaderReflection {
                label,
                stage: Some(stage.clone()),
                shader_model: None,
                entries: vec![EntryReflection {
                    stage,
                    name: function.name.clone(),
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
            }
        }
        Ok(None) => ShaderReflection {
            label,
            stage: None,
            shader_model: None,
            entries: Vec::new(),
            bindings: Vec::new(),
            heap_bindings: Vec::new(),
            push_constants: Vec::new(),
            types: Vec::new(),
            features: Vec::new(),
            constant_data: Vec::new(),
            issue: Some(format!(
                "Metal shader source has no entry function {}",
                function.name
            )),
        },
        Err(error) => ShaderReflection {
            label,
            stage: None,
            shader_model: None,
            entries: Vec::new(),
            bindings: Vec::new(),
            heap_bindings: Vec::new(),
            push_constants: Vec::new(),
            types: Vec::new(),
            features: Vec::new(),
            constant_data: Vec::new(),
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

pub fn reflection_text(
    capture: &Capture,
    filter: Option<&str>,
    limit: Option<usize>,
) -> Result<String, crate::listing::UnknownKind> {
    let shaders = crate::reflection::filtered(reflection(capture), filter)?;
    Ok(crate::reflection::reflection_text(&shaders, limit))
}
