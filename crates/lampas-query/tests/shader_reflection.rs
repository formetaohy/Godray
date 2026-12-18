use lampas_core::ObjectId;
use lampas_query::constants::{ConstantBinding, ConstantKind, Constants, constants_text};
use lampas_query::reflection::{
    BindingReflection, EntryReflection, PushConstantReflection, ShaderReflection, matches_filter,
    reflection_text,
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
        entries: vec![EntryReflection {
            stage: "vertex".to_owned(),
            name: "main".to_owned(),
            workgroup: None,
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
        push_constants: vec![PushConstantReflection {
            variable: 9,
            name: "Push".to_owned(),
            size: 32,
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
        issue: None,
    };
    let broken = ShaderReflection {
        label: "shader:8".to_owned(),
        stage: None,
        entries: Vec::new(),
        bindings: Vec::new(),
        push_constants: Vec::new(),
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
        text.contains("pushConstant shader:7 variable=9 name=Push size=32\n"),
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
