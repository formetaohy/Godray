use lampas_core::ObjectId;
use lampas_format::Verification;
use lampas_metal::file;
use lampas_model::ContentStage;
use lampas_model::metal as md;
use lampas_shader::ShaderStage;

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn params_bytes() -> Vec<u8> {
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
    bytes
}

fn write_capture(path: &std::path::Path) {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
struct Params {
    float factor;
    float3 color;
    float values[3];
    bool enabled;
};
vertex float4 vs(uint vid [[vertex_id]],
                 constant Params &params [[buffer(0)]],
                 device float *out [[buffer(1)]]) {
    out[vid] = params.factor;
    return float4(params.color, 1.0);
}
"#;
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 1,
        }),
        md::Record::Resource {
            id: id(1),
            created: 1,
            resource: md::ResourceDesc {
                name: "params".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: 48,
                    options: 0,
                }),
            },
        },
        md::Record::Library {
            id: id(2),
            library: md::Library {
                source: true,
                data: source.as_bytes().to_vec(),
                library_type: 0,
                install_name: None,
                dynamic_libraries: Vec::new(),
                compile_options: Default::default(),
            },
        },
        md::Record::Function {
            id: id(3),
            function: md::Function {
                library: id(2),
                name: "vs".to_owned(),
            },
        },
        md::Record::BinaryFunction {
            id: id(5),
            binary: md::BinaryFunction {
                name: "vs_binary".to_owned(),
                function: id(3),
                options: 0,
            },
        },
        md::Record::PipelineLinking {
            pipeline: id(4),
            linking: md::PipelineLinkingDesc::DynamicRender {
                vertex: Some(Box::new(md::StageLinkingDesc {
                    max_call_stack_depth: 1,
                    binary_functions: vec![id(5)],
                    preloaded_libraries: Vec::new(),
                })),
                fragment: None,
                tile: None,
                object: None,
                mesh: None,
                vertex_static: None,
                fragment_static: None,
                tile_static: None,
                object_static: None,
                mesh_static: None,
                support_vertex_binary_linking: true,
                support_fragment_binary_linking: false,
                support_object_binary_linking: false,
                support_mesh_binary_linking: false,
                support_binary_linking: false,
            },
        },
        md::Record::RenderPipeline {
            id: id(4),
            pipeline: md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
                vertex_function: id(3),
                fragment_function: None,
                vertex_descriptor: None,
                color_attachments: Vec::new(),
                depth_attachment_format: None,
                stencil_attachment_format: None,
                sample_count: 1,
                alpha_to_coverage_enabled: false,
                rasterization_enabled: true,
                input_primitive_topology: 0,
                support_indirect_command_buffers: false,
                color_attachment_mapping_state: 0,
                tessellation: None,
            }),
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::BeginRenderPass(md::RenderPassDesc {
                    color_attachments: Vec::new(),
                    depth_attachment: None,
                    stencil_attachment: None,
                    render_target_width: 0,
                    render_target_height: 0,
                    render_target_array_length: 0,
                    default_raster_sample_count: 0,
                    visibility_result_buffer: None,
                    encoder_options: 0,
                    support_color_attachment_mapping: false,
                }),
                md::Command::SetRenderPipelineState(Some(id(4))),
                md::Command::SetVertexBuffer {
                    index: 0,
                    resource: Some(id(1)),
                    offset: 0,
                },
                md::Command::DrawPrimitives(md::DrawArguments {
                    primitive_type: 3,
                    vertex_start: 0,
                    vertex_count: 3,
                    instance_count: 1,
                    base_instance: 0,
                }),
                md::Command::EndEncoding,
            ],
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(1),
            data: params_bytes(),
        },
    ];
    file::write(path, &records).unwrap();
}

#[test]
fn metal_reflection_and_constants_decode_source_layouts() {
    let directory = std::env::temp_dir().join(format!(
        "lampas-query-metal-reflection-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("capture.lcap");
    write_capture(&path);
    let capture = file::Capture::load(&path, Verification::Complete).unwrap();
    assert_eq!(capture.binary_functions.len(), 1);

    let reflection = lampas_query::adapter::metal::reflection_text(&capture, None);
    assert!(reflection.starts_with("shaders 1\n"), "{reflection}");
    assert!(
        reflection.contains("shader function:3 stage=vertex\n"),
        "{reflection}"
    );
    assert!(
        reflection.contains("entry function:3 stage=vertex name=vs\n"),
        "{reflection}"
    );
    assert!(
        reflection.contains(
            "binding function:3 kind=\"uniform buffer\" set=0 binding=0 array=scalar name=params size=48\n"
        ),
        "{reflection}"
    );
    assert!(
        reflection
            .contains("layout function:3 binding=0:0 path=factor offset=0 size=4 type=float\n"),
        "{reflection}"
    );
    assert!(
        reflection
            .contains("layout function:3 binding=0:0 path=color offset=16 size=16 type=floatx3\n"),
        "{reflection}"
    );
    assert!(
        reflection.contains(
            "layout function:3 binding=0:0 path=values offset=32 size=12 type=float[3] stride=4\n"
        ),
        "{reflection}"
    );
    assert!(
        reflection
            .contains("layout function:3 binding=0:0 path=enabled offset=44 size=1 type=bool\n"),
        "{reflection}"
    );
    assert!(
        reflection.contains(
            "binding function:3 kind=\"storage buffer\" set=0 binding=1 array=scalar name=out size=4\n"
        ),
        "{reflection}"
    );
    assert!(
        reflection.contains("layout function:3 binding=0:1 path=- offset=0 size=4 type=float\n"),
        "{reflection}"
    );
    let filtered = lampas_query::adapter::metal::reflection_text(&capture, Some("3"));
    assert!(filtered.starts_with("shaders 1\n"), "{filtered}");
    assert!(filtered.contains("shader function:3"), "{filtered}");

    let constants = lampas_query::adapter::metal::constants_text(&capture, 1, 4, None).unwrap();
    assert!(
        constants.starts_with("event 4 frame 1 constants 1\n"),
        "{constants}"
    );
    assert!(
        constants.contains(
            "constant stage=vertex kind=constantBuffer name=params offset=0 size=48 binding=0 resource=1 access=read\n"
        ),
        "{constants}"
    );
    assert!(
        constants.contains(
            "value stage=vertex kind=constantBuffer path=factor offset=0 type=float value=1.5\n"
        ),
        "{constants}"
    );
    assert!(
        constants.contains(
            "value stage=vertex kind=constantBuffer path=color offset=16 type=floatx3 value=(2.0,3.0,4.0)\n"
        ),
        "{constants}"
    );
    assert!(
        constants.contains(
            "value stage=vertex kind=constantBuffer path=values offset=32 type=float[3] value=[5.0,9.0,13.0]\n"
        ),
        "{constants}"
    );
    assert!(
        constants.contains(
            "value stage=vertex kind=constantBuffer path=enabled offset=44 type=bool value=true\n"
        ),
        "{constants}"
    );

    let fragment =
        lampas_query::adapter::metal::constants_text(&capture, 1, 4, Some(ShaderStage::Fragment))
            .unwrap();
    assert!(
        fragment.starts_with("event 4 frame 1 constants 0\n"),
        "{fragment}"
    );
    let _ = std::fs::remove_dir_all(&directory);
}
