use lampas_core::ObjectId;
use lampas_frame::Capture;
use lampas_model::vulkan::{Object, SHADER_CODE_TYPE_SPIRV, ShaderObject};
use lampas_shader::{ArrayShape, Binding, Reflection};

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

fn scalar_bits(scalar: lampas_shader::ScalarType) -> u32 {
    if scalar.kind == lampas_shader::ScalarKind::Bool {
        32
    } else {
        scalar.width
    }
}

fn scalar_name(scalar: lampas_shader::ScalarType) -> String {
    if scalar.kind == lampas_shader::ScalarKind::Bool {
        "bool".to_owned()
    } else {
        scalar.name().to_owned()
    }
}

fn convert_type(ty: &lampas_shader::ReflectedType) -> TypeReflection {
    match ty {
        lampas_shader::ReflectedType::Scalar { scalar } => TypeReflection {
            kind: "scalar".to_owned(),
            component: scalar_name(*scalar).to_owned(),
            component_bits: scalar_bits(*scalar),
            packed: false,
            components: None,
            rows: None,
            columns: None,
            scope: None,
            usage: None,
            bytes: ty.byte_size(),
            dynamic: false,
            id_count: false,
        },
        lampas_shader::ReflectedType::Vector {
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
            scope: None,
            usage: None,
            bytes: ty.byte_size(),
            dynamic: components.is_none(),
            id_count: *id_count,
        },
        lampas_shader::ReflectedType::CooperativeMatrix {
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
            scope: Some(lampas_shader::cooperative::scope_name(*scope).to_owned()),
            usage: Some(lampas_shader::cooperative::usage_name(*usage).to_owned()),
            bytes: ty.byte_size(),
            dynamic: false,
            id_count: false,
        },
        lampas_shader::ReflectedType::CooperativeVectorMatrix {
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
            scope: None,
            usage: Some(lampas_shader::cooperative::usage_name(*usage).to_owned()),
            bytes: ty.byte_size(),
            dynamic: false,
            id_count: false,
        },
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
            group_shared_limit: None,
            group_shared_bytes: None,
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
                }
            }
            _ => continue,
        };
        match result {
            Ok(reflection) => shaders.push(convert_reflection(label, reflection)),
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

#[cfg(test)]
mod tests {
    use super::convert_reflection;
    use lampas_shader::cooperative::component_format;
    use lampas_shader::reflect::{EntryPoint, ShaderStage};
    use lampas_shader::{ReflectedType, Reflection, ScalarKind, ScalarType};

    #[test]
    fn cooperative_and_long_vector_types_convert_to_reflection_view() {
        let scalar = ScalarType {
            kind: ScalarKind::Float,
            width: 32,
        };
        let reflection = Reflection {
            entry_points: vec![EntryPoint {
                name: "main".to_owned(),
                stage: ShaderStage::Compute,
                workgroup_size: [1, 1, 1],
                interface: Vec::new(),
            }],
            bindings: Vec::new(),
            heap_bindings: Vec::new(),
            heap_complete: true,
            push_constant_bytes: 0,
            push_constant_blocks: Vec::new(),
            features: Vec::new(),
            constant_data: Vec::new(),
            types: vec![
                ReflectedType::CooperativeMatrix {
                    component: Some(scalar),
                    scope: 3,
                    rows: 16,
                    columns: 16,
                    usage: 2,
                },
                ReflectedType::CooperativeVectorMatrix {
                    component: component_format(1000491000).expect("packed int8 format"),
                    rows: 8,
                    columns: 8,
                    usage: 0,
                },
                ReflectedType::Vector {
                    component: scalar,
                    components: None,
                    id_count: true,
                },
            ],
        };
        let shader = convert_reflection("shader:1".to_owned(), reflection);
        assert_eq!(shader.types.len(), 3);
        let matrix = &shader.types[0];
        assert_eq!(matrix.kind, "cooperativeMatrix");
        assert_eq!(matrix.component, "float");
        assert_eq!(matrix.component_bits, 32);
        assert_eq!(matrix.rows, Some(16));
        assert_eq!(matrix.scope.as_deref(), Some("subgroup"));
        assert_eq!(matrix.usage.as_deref(), Some("accumulator"));
        assert_eq!(matrix.bytes, Some(1024));
        let ext = &shader.types[1];
        assert_eq!(ext.kind, "cooperativeVectorMatrix");
        assert_eq!(ext.component, "int8_packed");
        assert_eq!(ext.component_bits, 8);
        assert!(ext.packed);
        assert_eq!(ext.bytes, Some(64));
        let vector = &shader.types[2];
        assert_eq!(vector.kind, "vector");
        assert!(vector.id_count);
        assert!(vector.dynamic);
        assert_eq!(vector.components, None);
        assert_eq!(vector.bytes, None);
    }

    #[test]
    fn shader_extensions_surface_features_and_constant_data() {
        let reflection = Reflection {
            entry_points: Vec::new(),
            bindings: Vec::new(),
            heap_bindings: Vec::new(),
            heap_complete: true,
            push_constant_bytes: 0,
            push_constant_blocks: Vec::new(),
            types: Vec::new(),
            features: vec![
                "AbortKHR".to_owned(),
                "ConstantDataKHR".to_owned(),
                "SplitBarrierEXT".to_owned(),
            ],
            constant_data: vec![lampas_shader::ConstantData {
                id: 10,
                name: Some("greeting".to_owned()),
                specialization: false,
                element_bits: 8,
                elements: 6,
                utf8: true,
                text: Some("hello".to_owned()),
            }],
        };
        let shader = convert_reflection("shader:1".to_owned(), reflection);
        assert_eq!(shader.features.len(), 3);
        assert_eq!(shader.constant_data.len(), 1);
        assert_eq!(shader.constant_data[0].text.as_deref(), Some("hello"));
        let view = crate::view::ShaderReflectionView::from(&shader);
        let json = serde_json::to_value(&view).unwrap();
        assert_eq!(json["constant_data"][0]["text"], "hello");
        assert_eq!(json["constant_data"][0]["utf8"], true);
        let text = crate::reflection::reflection_text(std::slice::from_ref(&shader));
        assert!(text.contains("feature shader:1 name=AbortKHR"), "{text}");
        assert!(
            text.contains("constantData shader:1 id=10 elementBits=8 elements=6 utf8=1 name=greeting text=hello"),
            "{text}"
        );
    }
    #[test]
    fn encoded_float_scalar_reflects_as_scalar_type() {
        let reflection = Reflection {
            entry_points: Vec::new(),
            bindings: Vec::new(),
            heap_bindings: Vec::new(),
            heap_complete: true,
            push_constant_bytes: 0,
            push_constant_blocks: Vec::new(),
            types: vec![
                ReflectedType::Scalar {
                    scalar: ScalarType::from_float(lampas_shader::FloatEncoding::BFloat16, 16),
                },
                ReflectedType::Vector {
                    component: ScalarType::from_float(lampas_shader::FloatEncoding::Float8E4M3, 8),
                    components: Some(2),
                    id_count: false,
                },
            ],
            features: vec!["BFloat16TypeKHR".to_owned(), "Float8EXT".to_owned()],
            constant_data: Vec::new(),
        };
        let shader = convert_reflection("shader:2".to_owned(), reflection);
        assert_eq!(shader.types.len(), 2);
        assert_eq!(shader.types[0].kind, "scalar");
        assert_eq!(shader.types[0].component, "bfloat16");
        assert_eq!(shader.types[0].component_bits, 16);
        assert_eq!(shader.types[0].bytes, Some(2));
        assert_eq!(shader.types[1].kind, "vector");
        assert_eq!(shader.types[1].component, "float8_e4m3");
        assert_eq!(shader.types[1].components, Some(2));
        assert_eq!(shader.types[1].bytes, Some(2));
        let view = crate::view::ShaderReflectionView::from(&shader);
        let json = serde_json::to_value(&view).unwrap();
        assert_eq!(json["types"][0]["kind"], "scalar");
        assert_eq!(json["types"][0]["component"], "bfloat16");
        assert_eq!(json["features"][0], "BFloat16TypeKHR");
        let text = crate::reflection::reflection_text(std::slice::from_ref(&shader));
        assert!(
            text.contains("type shader:2 kind=scalar component=bfloat16"),
            "{text}"
        );
        assert!(text.contains("feature shader:2 name=Float8EXT"), "{text}");
    }
}
