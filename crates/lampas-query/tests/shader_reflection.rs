use lampas_core::ObjectId;
use lampas_query::constants::{ConstantBinding, ConstantKind, Constants, constants_text};
use lampas_query::reflection::{
    BindingReflection, EntryReflection, HeapBindingReflection, PushConstantReflection,
    ShaderReflection, matches_filter, reflection_text,
};
use lampas_shader::{LayoutMember, LayoutOrigin, LayoutType, ScalarKind, ScalarType};

fn float() -> ScalarType {
    ScalarType {
        kind: ScalarKind::Float,
        width: 32,
    }
}

fn struct_layout() -> LayoutType {
    LayoutType::Struct {
        name: "Params".to_owned(),
        members: vec![
            LayoutMember {
                name: "factor".to_owned(),
                offset: 0,
                ty: LayoutType::Scalar(float()),
                origin: LayoutOrigin::Declared,
            },
            LayoutMember {
                name: "color".to_owned(),
                offset: 16,
                ty: LayoutType::Vector {
                    scalar: float(),
                    count: 3,
                },
                origin: LayoutOrigin::Declared,
            },
            LayoutMember {
                name: "values".to_owned(),
                offset: 32,
                ty: LayoutType::Array {
                    element: Box::new(LayoutType::Scalar(float())),
                    length: Some(3),
                    stride: 4,
                },
                origin: LayoutOrigin::Declared,
            },
            LayoutMember {
                name: "enabled".to_owned(),
                offset: 44,
                ty: LayoutType::Padded {
                    inner: Box::new(LayoutType::Scalar(ScalarType {
                        kind: ScalarKind::Bool,
                        width: 8,
                    })),
                    size: 1,
                    align: 1,
                },
                origin: LayoutOrigin::Declared,
            },
        ],
        size: 48,
    }
}

#[test]
fn reflection_text_formats_entries_bindings_layouts_and_issues() {
    let shader = ShaderReflection {
        label: "shader:7".to_owned(),
        stage: Some("vertex".to_owned()),
        shader_model: None,
        entries: vec![EntryReflection {
            stage: "vertex".to_owned(),
            name: "main".to_owned(),
            workgroup: None,
            group_shared_limit: None,
            group_shared_bytes: None,
        }],
        bindings: vec![
            BindingReflection {
                kind: "uniform buffer".to_owned(),
                set: 0,
                binding: 2,
                array: "scalar".to_owned(),
                name: "params".to_owned(),
                size: Some(48),
                layout: Some(struct_layout()),
            },
            BindingReflection {
                kind: "sampler".to_owned(),
                set: 1,
                binding: 3,
                array: "4".to_owned(),
                name: "samples".to_owned(),
                size: None,
                layout: None,
            },
        ],
        heap_bindings: vec![HeapBindingReflection {
            heap: "resource".to_owned(),
            kind: "storage buffer".to_owned(),
            name: "heap".to_owned(),
            size: Some(16),
            index: Some(2),
            dynamic: false,
            layout: None,
        }],
        push_constants: vec![PushConstantReflection {
            variable: 9,
            name: "Push".to_owned(),
            size: 32,
            bank: 2,
            member_offset: 16,
            layout: Some(LayoutType::Struct {
                name: "Push".to_owned(),
                members: vec![LayoutMember {
                    name: "near".to_owned(),
                    offset: 0,
                    ty: LayoutType::Vector {
                        scalar: float(),
                        count: 4,
                    },
                    origin: LayoutOrigin::Declared,
                }],
                size: 16,
            }),
        }],
        types: Vec::new(),
        features: Vec::new(),
        constant_data: Vec::new(),
        issue: None,
    };
    let broken = ShaderReflection {
        label: "shader:8".to_owned(),
        stage: None,
        shader_model: None,
        entries: Vec::new(),
        bindings: Vec::new(),
        heap_bindings: Vec::new(),
        push_constants: Vec::new(),
        types: Vec::new(),
        features: Vec::new(),
        constant_data: Vec::new(),
        issue: Some("missing reflection chunk".to_owned()),
    };
    let text = reflection_text(&[shader, broken]);
    assert!(text.starts_with("shaders 2\n"), "{text}");
    assert!(text.contains("shader shader:7 stage=vertex\n"), "{text}");
    assert!(
        text.contains("entry shader:7 stage=vertex name=main\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "binding shader:7 kind=\"uniform buffer\" set=0 binding=2 array=scalar name=params size=48\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("layout shader:7 binding=0:2 path=factor offset=0 size=4 type=float\n"),
        "{text}"
    );
    assert!(
        text.contains("layout shader:7 binding=0:2 path=color offset=16 size=12 type=floatx3\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "layout shader:7 binding=0:2 path=values offset=32 size=12 type=float[3] stride=4\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("binding shader:7 kind=sampler set=1 binding=3 array=4 name=samples\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "heap shader:7 heap=resource kind=\"storage buffer\" name=heap index=2 size=16\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "pushConstant shader:7 variable=9 name=Push size=32 bank=2 memberOffset=16\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("layout shader:7 pushConstant=9 path=near offset=0 size=16 type=floatx4\n"),
        "{text}"
    );
    assert!(
        text.contains("issue shader:8 \"missing reflection chunk\"\n"),
        "{text}"
    );
}

#[test]
fn constants_text_decodes_layout_values_and_preserves_issues() {
    let layout = struct_layout();
    let mut bytes = vec![0u8; 48];
    bytes[0..4].copy_from_slice(&1.5f32.to_le_bytes());
    for (index, value) in [2.0f32, 3.0, 4.0].into_iter().enumerate() {
        let offset = 16 + index * 4;
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    for (index, value) in [5.0f32, 9.0, 13.0].into_iter().enumerate() {
        let offset = 32 + index * 4;
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes[44] = 1;
    let constants = Constants {
        frame: 2,
        event: 9,
        elements: Vec::new(),
        bindings: vec![
            ConstantBinding {
                stage: "vertex".to_owned(),
                kind: ConstantKind::ConstantBuffer,
                set: Some(0),
                binding: Some(2),
                bank: None,
                node: None,
                name: "params".to_owned(),
                resource: Some(ObjectId::from_raw(4)),
                offset: 16,
                size: 48,
                layout: Some(layout),
                bytes: Some(bytes),
                issue: None,
                access: None,
            },
            ConstantBinding {
                stage: "fragment".to_owned(),
                kind: ConstantKind::PushConstant,
                set: None,
                binding: None,
                bank: Some(0),
                node: None,
                name: "Push".to_owned(),
                resource: None,
                offset: 0,
                size: 16,
                layout: None,
                bytes: None,
                issue: Some("push constants are not bound for this stage".to_owned()),
                access: None,
            },
        ],
    };
    let text = constants_text(&constants);
    assert!(text.starts_with("event 9 frame 2 constants 2\n"), "{text}");
    assert!(
        text.contains(
            "constant stage=vertex kind=constantBuffer name=params offset=16 size=48 set=0 binding=2 resource=4\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "value stage=vertex kind=constantBuffer path=factor offset=0 type=float value=1.5\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "value stage=vertex kind=constantBuffer path=color offset=16 type=floatx3 value=(2.0,3.0,4.0)\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "value stage=vertex kind=constantBuffer path=values offset=32 type=float[3] value=[5.0,9.0,13.0]\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "value stage=vertex kind=constantBuffer path=enabled offset=44 type=bool value=true\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "constant stage=fragment kind=pushConstant name=Push offset=0 size=16 bank=0 issue=\"push constants are not bound for this stage\"\n"
        ),
        "{text}"
    );
}

#[test]
fn reflection_filters_match_any_label_component() {
    assert!(matches_filter("pipeline:7:ps", "pipeline:7:ps"));
    assert!(matches_filter("pipeline:7:ps", "7"));
    assert!(matches_filter("pipeline:7:ps", "ps"));
    assert!(matches_filter("state:2:library:0", "2"));
    assert!(!matches_filter("pipeline:7:ps", "0"));
}

#[test]
fn reflection_types_render_cooperative_and_linalg_metadata() {
    use lampas_query::reflection::TypeReflection;
    use lampas_query::view::ReflectionView;
    let shader = ShaderReflection {
        label: "shader:9".to_owned(),
        stage: Some("compute".to_owned()),
        shader_model: None,
        entries: Vec::new(),
        bindings: Vec::new(),
        heap_bindings: Vec::new(),
        push_constants: Vec::new(),
        features: Vec::new(),
        constant_data: Vec::new(),
        types: vec![
            TypeReflection {
                kind: "cooperativeMatrix".to_owned(),
                component: "float32".to_owned(),
                component_bits: 32,
                packed: false,
                components: None,
                rows: Some(16),
                columns: Some(16),
                scope: Some("subgroup".to_owned()),
                usage: Some("accumulator".to_owned()),
                bytes: Some(1024),
                dynamic: false,
                id_count: false,
            },
            TypeReflection {
                kind: "cooperativeVectorMatrix".to_owned(),
                component: "int8_packed".to_owned(),
                component_bits: 8,
                packed: true,
                components: None,
                rows: Some(8),
                columns: Some(8),
                scope: None,
                usage: Some("a".to_owned()),
                bytes: Some(64),
                dynamic: false,
                id_count: false,
            },
            TypeReflection {
                kind: "vector".to_owned(),
                component: "float32".to_owned(),
                component_bits: 32,
                packed: false,
                components: Some(8),
                rows: None,
                columns: None,
                scope: None,
                usage: None,
                bytes: Some(32),
                dynamic: false,
                id_count: true,
            },
            TypeReflection {
                kind: "linearAlgebraMatrix".to_owned(),
                component: "packed_s8x32".to_owned(),
                component_bits: 8,
                packed: true,
                components: None,
                rows: Some(16),
                columns: Some(16),
                scope: Some("wave".to_owned()),
                usage: Some("a".to_owned()),
                bytes: Some(256),
                dynamic: false,
                id_count: false,
            },
        ],
        issue: None,
    };
    let text = reflection_text(std::slice::from_ref(&shader));
    let expected_matrix = "type shader:9 kind=cooperativeMatrix component=float32 componentBits=32 packed=0 rows=16 columns=16 scope=subgroup usage=accumulator bytes=1024\n";
    assert!(text.contains(expected_matrix), "{text}");
    assert!(
        text.contains(
            "type shader:9 kind=cooperativeVectorMatrix component=int8_packed componentBits=8 packed=1 rows=8 columns=8 usage=a bytes=64\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "type shader:9 kind=vector component=float32 componentBits=32 packed=0 components=8 idCount=1 bytes=32\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "type shader:9 kind=linearAlgebraMatrix component=packed_s8x32 componentBits=8 packed=1 rows=16 columns=16 scope=wave usage=a bytes=256\n"
        ),
        "{text}"
    );
    let view = ReflectionView::new(std::slice::from_ref(&shader));
    let json = serde_json::to_value(&view).unwrap();
    let ty = &json["shaders"][0]["types"][1];
    assert_eq!(ty["kind"], "cooperativeVectorMatrix");
    assert_eq!(ty["component"], "int8_packed");
    assert_eq!(ty["component_bits"], 8);
    assert_eq!(ty["packed"], true);
    assert_eq!(ty["bytes"], 64);
    assert!(ty.get("components").is_none());
    assert!(ty.get("dynamic").is_none());
}

fn untyped_heap_shader_words() -> Vec<u32> {
    fn inst(opcode: u32, operands: &[u32]) -> Vec<u32> {
        let mut words = vec![((operands.len() as u32 + 1) << 16) | opcode];
        words.extend_from_slice(operands);
        words
    }
    let mut words = vec![0x0723_0203, 0x0001_0000, 0, 100, 0];
    words.extend(inst(17, &[1]));
    words.extend(inst(17, &[5128]));
    words.extend(inst(14, &[0, 1]));
    words.extend(inst(15, &[5, 1, 0x6e69_616d, 0, 10]));
    words.extend(inst(16, &[1, 17, 1, 1, 1]));
    words.extend(inst(71, &[10, 11, 5123]));
    words.extend(inst(19, &[2]));
    words.extend(inst(21, &[3, 32, 0]));
    words.extend(inst(43, &[3, 5, 0]));
    words.extend(inst(4417, &[6, 0]));
    words.extend(inst(4417, &[7, 12]));
    words.extend(inst(5115, &[8, 12]));
    words.extend(inst(29, &[9, 8]));
    words.extend(inst(4418, &[6, 10, 0]));
    words.extend(inst(30, &[14, 3]));
    words.extend(inst(33, &[15, 2]));
    words.extend(inst(54, &[2, 1, 0, 15]));
    words.extend(inst(248, &[24]));
    words.extend(inst(4419, &[6, 25, 9, 10, 5]));
    words.extend(inst(5119, &[7, 26, 25]));
    words.extend(inst(4419, &[7, 27, 14, 26, 5]));
    words.extend(inst(61, &[3, 28, 27]));
    words.extend(inst(253, &[]));
    words.extend(inst(56, &[]));
    words
}

#[test]
fn vulkan_reflection_reports_untyped_descriptor_heap_bindings() {
    let mut capture = lampas_frame::Capture::blank(lampas_core::GraphicsApi::Vulkan);
    capture.objects.insert(
        ObjectId::from_raw(7),
        Some(0),
        "heap shader".to_owned(),
        lampas_model::vulkan::Object::Shader(lampas_model::vulkan::Shader {
            code: untyped_heap_shader_words(),
        }),
    );
    let text = lampas_query::adapter::vulkan::vulkan_reflection_text(&capture, None);
    assert!(text.contains("shader shader:7 stage=compute\n"), "{text}");
    assert!(
        text.contains(
            "heap shader:7 heap=resource kind=\"readonly storage buffer\" name=- size=4\n"
        ),
        "{text}"
    );
}
