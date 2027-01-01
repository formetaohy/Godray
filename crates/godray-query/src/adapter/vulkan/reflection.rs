use godray_core::ObjectId;
use godray_model::vulkan::{Object, SHADER_CODE_TYPE_SPIRV, ShaderObject};
use godray_shader::{ArrayShape, Binding, Reflection};
use godray_vulkan::frame::Capture;

use crate::reflection::{
    BindingReflection, ConstantDataReflection, EntryReflection, HeapBindingReflection,
    PushConstantReflection, ShaderReflection, TypeReflection,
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
) -> Option<godray_shader::access::AccessSet> {
    match capture.objects.get(module).map(|entry| &entry.object)? {
        Object::Shader(shader) => godray_shader::access::spirv(&shader.code),
        Object::ShaderObject(object) => {
            let words = words_of_object(object)?;
            godray_shader::access::spirv(&words)
        }
        _ => None,
    }
}

fn used_shader_labels(capture: &Capture) -> std::collections::BTreeSet<String> {
    let mut used = std::collections::BTreeSet::new();
    let mut mark = |module: ObjectId| {
        used.insert(format!("shader:{}", module.raw()));
        used.insert(format!("shaderObject:{}", module.raw()));
    };
    for entry in capture.objects.iter() {
        match &entry.object {
            Object::GraphicsPipeline(pipeline) => {
                for stage in &pipeline.stages {
                    mark(stage.module);
                }
            }
            Object::ComputePipeline(pipeline) => mark(pipeline.stage.module),
            Object::ExecutionGraphPipeline(pipeline) => {
                for stage in &pipeline.stages {
                    mark(stage.module);
                }
            }
            Object::RayTracingPipeline(pipeline) => {
                for stage in &pipeline.stages {
                    mark(stage.module);
                }
            }
            Object::IndirectExecutionSet(set) => {
                for module in &set.shaders {
                    mark(*module);
                }
            }
            _ => {}
        }
    }
    used
}

pub fn reflection_text(
    capture: &Capture,
    filter: Option<&str>,
    limit: Option<usize>,
) -> Result<String, crate::listing::UnknownKind> {
    if filter.is_some() {
        let shaders = crate::reflection::filtered(reflection(capture), filter)?;
        return Ok(crate::reflection::reflection_text(&shaders, limit));
    }
    let total = capture
        .objects
        .iter()
        .filter(|entry| matches!(entry.object, Object::Shader(_) | Object::ShaderObject(_)))
        .count();
    let used = used_shader_labels(capture);
    let shaders = reflection_where(capture, |label| {
        used.contains(label) || label.starts_with("shaderObject:")
    });
    let used_count = shaders.len();
    let mut text = crate::reflection::reflection_text(&shaders, limit);
    let header = format!("shaders {used_count}\n");
    if let Some(rest) = text.strip_prefix(&header) {
        text = format!(
            "shaders {used_count} used={used_count} unused={}\n{rest}",
            total - used_count
        );
    }
    Ok(text)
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

fn scalar_bits(scalar: godray_shader::ScalarType) -> u32 {
    if scalar.kind == godray_shader::ScalarKind::Bool {
        32
    } else {
        scalar.width
    }
}

fn scalar_name(scalar: godray_shader::ScalarType) -> String {
    if scalar.kind == godray_shader::ScalarKind::Bool {
        "bool".to_owned()
    } else {
        scalar.name().to_owned()
    }
}

fn convert_type(ty: &godray_shader::ReflectedType) -> TypeReflection {
    match ty {
        godray_shader::ReflectedType::Scalar { scalar } => TypeReflection {
            kind: "scalar".to_owned(),
            component: scalar_name(*scalar).to_owned(),
            component_bits: scalar_bits(*scalar),
            packed: false,
            components: None,
            rows: None,
            columns: None,
            shape: None,
            scope: None,
            usage: None,
            bytes: ty.byte_size(),
            dynamic: false,
            id_count: false,
        },
        godray_shader::ReflectedType::Vector {
            component,
            components,
            id_count,
        } => TypeReflection {
            kind: "vector".to_owned(),
            component: scalar_name(*component),
            component_bits: scalar_bits(*component),
            packed: false,
            components: *components,
            rows: None,
            columns: None,
            shape: None,
            scope: None,
            usage: None,
            bytes: ty.byte_size(),
            dynamic: components.is_none(),
            id_count: *id_count,
        },
        godray_shader::ReflectedType::CooperativeMatrix {
            component,
            scope,
            rows,
            columns,
            usage,
        } => TypeReflection {
            kind: "cooperativeMatrix".to_owned(),
            component: component.map_or_else(|| "unknown".to_owned(), scalar_name),
            component_bits: component.map_or(0, scalar_bits),
            packed: false,
            components: None,
            rows: Some(*rows),
            columns: Some(*columns),
            shape: None,
            scope: Some(godray_shader::cooperative::scope_name(*scope).to_owned()),
            usage: Some(godray_shader::cooperative::usage_name(*usage).to_owned()),
            bytes: ty.byte_size(),
            dynamic: false,
            id_count: false,
        },
        godray_shader::ReflectedType::CooperativeVectorMatrix {
            component,
            rows,
            columns,
            usage,
        } => TypeReflection {
            kind: "cooperativeVectorMatrix".to_owned(),
            component: component.name.to_owned(),
            component_bits: component.bits,
            packed: component.packed,
            components: None,
            rows: Some(*rows),
            columns: Some(*columns),
            shape: None,
            scope: None,
            usage: Some(godray_shader::cooperative::usage_name(*usage).to_owned()),
            bytes: ty.byte_size(),
            dynamic: false,
            id_count: false,
        },
        godray_shader::ReflectedType::Tensor {
            component,
            rank,
            shape,
        } => TypeReflection {
            kind: "tensor".to_owned(),
            component: component.map_or_else(|| "unknown".to_owned(), scalar_name),
            component_bits: component.map_or(0, scalar_bits),
            packed: false,
            components: None,
            rows: *rank,
            columns: None,
            shape: (!shape.is_empty()).then(|| shape.clone()),
            scope: None,
            usage: None,
            bytes: ty.byte_size(),
            dynamic: false,
            id_count: false,
        },
    }
}

pub(crate) fn convert_reflection(
    label: String,
    reflection: Reflection,
    words: &[u32],
) -> ShaderReflection {
    let entries: Vec<EntryReflection> = reflection
        .entry_points
        .iter()
        .map(|entry| {
            let io = godray_shader::stageio::spirv(words, entry.stage, Some(&entry.name))
                .unwrap_or_default();
            let (inputs, outputs) = crate::reflection::stage_io_columns(&io);
            EntryReflection {
                stage: entry.stage.name().to_owned(),
                name: entry.name.clone(),
                workgroup: (entry.workgroup_size != [0, 0, 0]).then_some(entry.workgroup_size),
                group_shared_limit: None,
                group_shared_bytes: None,
                inputs,
                outputs,
            }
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
            index: None,
            dynamic: false,
            layout: binding.layout.clone(),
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
        shader_model: None,
        entries,
        bindings,
        heap_bindings,
        push_constants,
        types: reflection.types.iter().map(convert_type).collect(),
        features: reflection.features.clone(),
        constant_data: reflection
            .constant_data
            .iter()
            .map(|constant| ConstantDataReflection {
                id: constant.id,
                name: constant.name.clone(),
                specialization: constant.specialization,
                element_bits: constant.element_bits,
                elements: constant.elements,
                utf8: constant.utf8,
                text: constant.text.clone(),
            })
            .collect(),
        issue: None,
    }
}

fn reflection_where(capture: &Capture, include: impl Fn(&str) -> bool) -> Vec<ShaderReflection> {
    let mut shaders = Vec::new();
    for entry in capture.objects.iter() {
        let label = match &entry.object {
            Object::Shader(_) => format!("shader:{}", entry.id.raw()),
            Object::ShaderObject(_) => format!("shaderObject:{}", entry.id.raw()),
            _ => continue,
        };
        if !include(&label) {
            continue;
        }
        let (words, result) = match &entry.object {
            Object::Shader(shader) => (
                (!shader.code.is_empty()).then(|| shader.code.clone()),
                Reflection::parse(&shader.code),
            ),
            Object::ShaderObject(object) => match words_of_object(object) {
                Some(words) => (Some(words.clone()), Reflection::parse(&words)),
                None => {
                    shaders.push(ShaderReflection {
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
                        issue: Some("shader object code is not SPIR-V".to_owned()),
                    });
                    continue;
                }
            },
            _ => continue,
        };
        match result {
            Ok(reflection) => {
                let words = words.unwrap_or_default();
                shaders.push(convert_reflection(label, reflection, &words));
            }
            Err(error) => shaders.push(ShaderReflection {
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
            }),
        }
    }
    shaders
}

pub fn reflection(capture: &Capture) -> Vec<ShaderReflection> {
    reflection_where(capture, |_| true)
}
