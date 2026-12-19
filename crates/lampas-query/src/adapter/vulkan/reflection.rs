use lampas_core::ObjectId;
use lampas_frame::Capture;
use lampas_model::vulkan::{Object, SHADER_CODE_TYPE_SPIRV, ShaderObject};
use lampas_shader::{ArrayShape, Binding, Reflection};

use crate::reflection::{
    BindingReflection, EntryReflection, HeapBindingReflection, PushConstantReflection,
    ShaderReflection,
};

pub fn words_of_object(object: &ShaderObject) -> Option<Vec<u32>> {
    if object.code_type != SHADER_CODE_TYPE_SPIRV
        || object.code.is_empty()
        || !object.code.len().is_multiple_of(4)
    {
        return None;
    }
    Some(
        object
            .code
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| u32::from_le_bytes(*chunk))
            .collect(),
    )
}

pub(crate) fn module_reflection(capture: &Capture, module: ObjectId) -> Option<Reflection> {
    match capture.objects.get(module).map(|entry| &entry.object)? {
        Object::Shader(shader) => Reflection::parse(&shader.code).ok(),
        Object::ShaderObject(object) => {
            let words = words_of_object(object)?;
            Reflection::parse(&words).ok()
        }
        _ => None,
    }
}

pub(crate) fn module_access(
    capture: &Capture,
    module: ObjectId,
) -> Option<lampas_shader::access::AccessSet> {
    match capture.objects.get(module).map(|entry| &entry.object)? {
        Object::Shader(shader) => lampas_shader::access::spirv(&shader.code),
        Object::ShaderObject(object) => {
            let words = words_of_object(object)?;
            lampas_shader::access::spirv(&words)
        }
        _ => None,
    }
}

pub fn reflection_text(capture: &Capture, filter: Option<&str>) -> String {
    let shaders = crate::reflection::filtered(reflection(capture), filter);
    crate::reflection::reflection_text(&shaders)
}

pub(crate) fn entry_bindings<'a>(
    reflection: &'a Reflection,
    entry_point: &str,
) -> Vec<&'a Binding> {
    let index = reflection
        .entry_points
        .iter()
        .position(|entry| entry.name == entry_point)
        .or_else(|| (reflection.entry_points.len() == 1).then_some(0));
    let bindings = index
        .and_then(|index| reflection.bindings_of(index))
        .unwrap_or_default();
    if bindings.is_empty() && !reflection.bindings.is_empty() {
        return reflection.bindings.iter().collect();
    }
    bindings
}

fn array_name(shape: ArrayShape) -> String {
    match shape {
        ArrayShape::Scalar => "scalar".to_owned(),
        ArrayShape::Fixed(length) => length.to_string(),
        ArrayShape::Runtime => "runtime".to_owned(),
    }
}

pub(crate) fn convert_reflection(label: String, reflection: Reflection) -> ShaderReflection {
    let entries: Vec<EntryReflection> = reflection
        .entry_points
        .iter()
        .map(|entry| EntryReflection {
            stage: entry.stage.name().to_owned(),
            name: entry.name.clone(),
            workgroup: (entry.workgroup_size != [0, 0, 0]).then_some(entry.workgroup_size),
        })
        .collect();
    let stage = (entries.len() == 1).then(|| entries[0].stage.clone());
    let bindings = reflection
        .bindings
        .iter()
        .map(|binding| BindingReflection {
            kind: binding.kind.name().to_owned(),
            set: binding.group,
            binding: binding.binding,
            array: array_name(binding.array),
            name: binding.name.clone(),
            size: binding.buffer_size,
            layout: binding.layout.clone(),
        })
        .collect();
    let heap_bindings = reflection
        .heap_bindings
        .iter()
        .map(|binding| HeapBindingReflection {
            heap: binding.heap.name().to_owned(),
            kind: binding.kind.name().to_owned(),
            name: binding.name.clone(),
            size: binding.layout.as_ref().map(|layout| layout.size()),
        })
        .collect();
    let push_constants = reflection
        .push_constant_blocks
        .iter()
        .map(|block| PushConstantReflection {
            variable: block.variable,
            name: block.name.clone(),
            size: block
                .layout
                .as_ref()
                .map(|layout| layout.size())
                .unwrap_or(0),
            bank: block.bank,
            member_offset: block.member_offset,
            layout: block.layout.clone(),
        })
        .collect();
    ShaderReflection {
        label,
        stage,
        entries,
        bindings,
        heap_bindings,
        push_constants,
        issue: None,
    }
}

pub fn reflection(capture: &Capture) -> Vec<ShaderReflection> {
    let mut shaders = Vec::new();
    for entry in capture.objects.iter() {
        let (label, result) = match &entry.object {
            Object::Shader(shader) => (
                format!("shader:{}", entry.id.raw()),
                Reflection::parse(&shader.code),
            ),
            Object::ShaderObject(object) => {
                let label = format!("shaderObject:{}", entry.id.raw());
                match words_of_object(object) {
                    Some(words) => (label, Reflection::parse(&words)),
                    None => {
                        shaders.push(ShaderReflection {
                            label,
                            stage: None,
                            entries: Vec::new(),
                            bindings: Vec::new(),
                            heap_bindings: Vec::new(),
                            push_constants: Vec::new(),
                            issue: Some("shader object code is not SPIR-V".to_owned()),
                        });
                        continue;
                    }
                }
            }
            _ => continue,
        };
        match result {
            Ok(reflection) => shaders.push(convert_reflection(label, reflection)),
            Err(error) => shaders.push(ShaderReflection {
                label,
                stage: None,
                entries: Vec::new(),
                bindings: Vec::new(),
                heap_bindings: Vec::new(),
                push_constants: Vec::new(),
                issue: Some(error.to_string()),
            }),
        }
    }
    shaders
}
