use godray_direct3d::opengl::Capture;
use godray_model::opengl as md;

use crate::reflection::{BindingReflection, EntryReflection, ShaderReflection};

pub fn reflection_text(
    capture: &Capture,
    filter: Option<&str>,
    _pdb_dirs: &[std::path::PathBuf],
    limit: Option<usize>,
) -> Result<String, crate::listing::UnknownKind> {
    let shaders = crate::reflection::filtered(reflection(capture), filter)?;
    Ok(crate::reflection::reflection_text(&shaders, limit))
}

pub fn reflection(capture: &Capture) -> Vec<ShaderReflection> {
    let mut shaders = Vec::new();
    for (id, shader) in &capture.shaders {
        let label = format!("shader:{}", id.raw());
        let stage = shader.stage.name().to_owned();
        let mut bindings = Vec::new();
        for program in capture.programs.values() {
            if !program.shaders.contains(id) {
                continue;
            }
            for uniform in &program.uniforms {
                bindings.push(BindingReflection {
                    kind: md::names::uniform_type_name(uniform.kind).to_owned(),
                    set: 0,
                    binding: uniform.location.max(0) as u32,
                    array: if uniform.size <= 1 {
                        "scalar".to_owned()
                    } else {
                        uniform.size.to_string()
                    },
                    name: uniform.name.clone(),
                    size: None,
                    layout: None,
                });
            }
            for attribute in &program.attributes {
                bindings.push(BindingReflection {
                    kind: "attribute".to_owned(),
                    set: 0,
                    binding: attribute.location.max(0) as u32,
                    array: if attribute.size <= 1 {
                        "scalar".to_owned()
                    } else {
                        attribute.size.to_string()
                    },
                    name: attribute.name.clone(),
                    size: None,
                    layout: None,
                });
            }
        }
        bindings.sort_by(|left, right| {
            (left.set, left.binding, &left.name).cmp(&(right.set, right.binding, &right.name))
        });
        bindings.dedup();
        shaders.push(ShaderReflection {
            label,
            stage: Some(stage.clone()),
            shader_model: None,
            entries: vec![EntryReflection {
                stage,
                name: "main".to_owned(),
                workgroup: None,
                group_shared_limit: None,
                group_shared_bytes: None,
                inputs: Vec::new(),
                outputs: Vec::new(),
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
    shaders
}
