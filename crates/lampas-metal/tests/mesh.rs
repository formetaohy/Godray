use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::ObjectId;
use lampas_metal::file::{self as metal_file, Capture};
use lampas_metal::layout;
use lampas_metal::mesh;
use lampas_model::metal as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-metal-mesh-{name}-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

const MSL: &str = r#"
#include <metal_stdlib>
using namespace metal;
struct VertexOut {
    float4 position [[position]];
    float2 uv;
};
vertex VertexOut vs(uint vid [[vertex_id]], constant float4* verts [[buffer(1)]]) {
    VertexOut out;
    out.position = verts[vid];
    out.uv = float2(float(vid), 0.0);
    return out;
}
"#;

fn write_capture(path: &Path, source: bool) {
    let texture = md::TextureDesc {
        texture_type: layout::TEXTURE_TYPE_2D,
        pixel_format: 70,
        width: 2,
        height: 2,
        depth: 1,
        mipmap_level_count: 1,
        sample_count: 1,
        array_length: 1,
        usage: 5,
        options: 0,
    };
    let pipeline = md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
        vertex_function: id(2),
        fragment_function: None,
        vertex_descriptor: Some(md::VertexDescriptorDesc {
            attributes: vec![Some(md::VertexAttributeDesc {
                format: 30,
                offset: 0,
                buffer_index: 0,
            })],
            layouts: vec![md::VertexBufferLayoutDesc::DEFAULT],
        }),
        color_attachments: vec![Some(md::ColorAttachmentDesc {
            pixel_format: 70,
            blending_state: 0,
            source_rgb_blend_factor: 1,
            destination_rgb_blend_factor: 0,
            rgb_blend_operation: 0,
            source_alpha_blend_factor: 1,
            destination_alpha_blend_factor: 0,
            alpha_blend_operation: 0,
            write_mask: 0xf,
        })],
        depth_attachment_format: None,
        stencil_attachment_format: None,
        sample_count: 1,
        alpha_to_coverage_enabled: false,
        rasterization_enabled: true,
        input_primitive_topology: 0,
        support_indirect_command_buffers: false,
        color_attachment_mapping_state: 0,
        tessellation: None,
    });
    let data = if source {
        MSL.as_bytes().to_vec()
    } else {
        b"metallib".to_vec()
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::CaptureInfo(md::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            executable: "probe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md::Record::Device(md::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 3,
        }),
        md::Record::Resource {
            id: id(7),
            created: 1,
            resource: md::ResourceDesc {
                name: "buffer".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: 64,
                    options: 0,
                }),
            },
        },
        md::Record::Resource {
            id: id(8),
            created: 1,
            resource: md::ResourceDesc {
                name: "image".to_owned(),
                kind: md::ResourceKind::Texture(texture),
            },
        },
        md::Record::Library {
            id: id(1),
            library: md::Library {
                source,
                data,
                library_type: 0,
                install_name: None,
                dynamic_libraries: Vec::new(),
                compile_options: Default::default(),
            },
        },
        md::Record::Function {
            id: id(2),
            function: md::Function {
                library: id(1),
                name: "vs".to_owned(),
            },
        },
        md::Record::RenderPipeline {
            id: id(5),
            pipeline,
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::BeginRenderPass(md::RenderPassDesc {
                    color_attachments: vec![Some(md::RenderPassAttachment {
                        texture: id(8),
                        level: 0,
                        slice: 0,
                        depth_plane: 0,
                        load_action: 2,
                        store_action: 1,
                        clear_color: [0.0, 0.0, 0.0, 1.0],
                        clear_depth: 0.0,
                        clear_stencil: 0,
                        resolve_texture: None,
                        resolve_level: 0,
                        resolve_slice: 0,
                        resolve_depth_plane: 0,
                    })],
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
                md::Command::SetRenderPipelineState(Some(id(5))),
                md::Command::SetVertexBuffer {
                    index: 0,
                    resource: Some(id(7)),
                    offset: 0,
                },
                md::Command::DrawPrimitives(md::DrawArguments {
                    primitive_type: 3,
                    vertex_start: 2,
                    vertex_count: 4,
                    instance_count: 2,
                    base_instance: 0,
                }),
                md::Command::EndEncoding,
            ],
        },
        md::Record::FrameEnd(1),
    ];
    metal_file::write(path, &records).unwrap();
}

fn indirect_command_buffer(
    inherit_pipeline_state: bool,
    inherit_buffers: bool,
) -> md::IndirectCommandBufferDesc {
    md::IndirectCommandBufferDesc {
        command_types: 0,
        inherit_pipeline_state,
        inherit_buffers,
        inherit_depth_stencil_state: false,
        inherit_depth_bias: false,
        inherit_depth_clip_mode: false,
        inherit_cull_mode: false,
        inherit_front_facing_winding: false,
        inherit_triangle_fill_mode: false,
        max_command_count: 2,
        max_vertex_buffer_bind_count: 4,
        max_fragment_buffer_bind_count: 0,
        max_kernel_buffer_bind_count: 0,
        max_kernel_threadgroup_memory_bind_count: 0,
        max_object_buffer_bind_count: 0,
        max_mesh_buffer_bind_count: 0,
        max_object_threadgroup_memory_bind_count: 0,
        support_ray_tracing: false,
        support_dynamic_attribute_stride: false,
        support_color_attachment_mapping: false,
        options: 0,
    }
}

fn load(dir: &TempDir, name: &str, source: bool) -> Capture {
    let path = dir.path().join(name);
    write_capture(&path, source);
    Capture::load(&path, lampas_format::Verification::Complete).unwrap()
}

#[test]
fn scan_draw_reads_direct_draw_arguments() {
    let dir = TempDir::new("scan");
    let capture = load(&dir, "scan.lpcap", true);
    let scan = mesh::scan_draw(&capture, 1, 4, None).expect("scan");
    assert!(!scan.indexed);
    assert_eq!(scan.vertex_count, 4);
    assert_eq!(scan.instance_count, 2);
    assert_eq!(scan.first_vertex, 2);
    assert_eq!(scan.primitive_type, 3);
}

#[test]
fn scan_draw_rejects_non_draw_events() {
    let dir = TempDir::new("scan-reject");
    let capture = load(&dir, "scan-reject.lpcap", true);
    let error = mesh::scan_draw(&capture, 1, 1, None).expect_err("begin pass is not a draw");
    assert!(format!("{error}").contains("not a draw"), "{error}");
    let error = mesh::scan_draw(&capture, 1, 99, None).expect_err("missing event");
    assert!(format!("{error}").contains("no event 99"), "{error}");
}

#[test]
fn plan_mesh_capture_instruments_vertex_output() {
    let dir = TempDir::new("plan");
    let capture = load(&dir, "plan.lpcap", true);
    let scan = mesh::scan_draw(&capture, 1, 4, None).expect("scan");
    let plan = mesh::plan_mesh_capture(&capture, 1, 4, &scan, &[]).expect("plan");
    assert_eq!(plan.pipeline, id(5));
    assert_eq!(plan.span, 4);
    assert_eq!(plan.vertex_base, 2);
    assert_eq!(plan.instance_count, 2);
    assert_eq!(plan.instrumented.output.slot.len(), 2);
    assert_eq!(
        plan.instrumented.output.slot[0].built_in,
        Some(lampas_shader::interface::MeshBuiltIn::Position)
    );
    assert_eq!(plan.instrumented.output.slot[0].name, "position");
    assert_eq!(plan.instrumented.output.stride % 16, 0);
    assert!(
        plan.buffer_bytes >= u64::from(plan.span) * 2 * u64::from(plan.instrumented.output.stride)
    );
    assert!(
        plan.instrumented.source.contains("__lampas_meshout_buffer"),
        "{}",
        plan.instrumented.source
    );
    assert!(
        plan.instrumented
            .source
            .contains("__lampas_meshout_vertex = metal::uint(vid) - 2u"),
        "{}",
        plan.instrumented.source
    );
    assert!(
        plan.instrumented
            .source
            .contains("metal::uint __lampas_meshout_instance_id [[instance_id]]"),
        "{}",
        plan.instrumented.source
    );
}

#[test]
fn plan_mesh_capture_supports_indirect_command_buffers() {
    let dir = TempDir::new("indirect-buffer");
    let path = dir.path().join("indirect-buffer.lpcap");
    write_capture(&path, true);
    let mut capture = Capture::load(&path, lampas_format::Verification::Complete).unwrap();
    capture.resources.insert(
        id(10),
        metal_file::Resource {
            id: id(10),
            created: 1,
            resource: md::ResourceDesc {
                name: "indirect".to_owned(),
                kind: md::ResourceKind::IndirectCommandBuffer(indirect_command_buffer(
                    false, false,
                )),
            },
        },
    );
    let frame = capture.frames.get_mut(&1).expect("frame");
    frame.commands[3] = md::Command::ExecuteIndirect {
        buffer: id(10),
        range: md::IndirectRange::Range {
            location: 0,
            length: 1,
        },
    };
    frame.indirect_commands.insert(
        id(10),
        vec![vec![
            md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(Some(
                id(5),
            ))),
            md::IndirectCommand::Render(md::IndirectRenderCommand::DrawPrimitives(
                md::DrawArguments {
                    primitive_type: 3,
                    vertex_start: 2,
                    vertex_count: 4,
                    instance_count: 2,
                    base_instance: 0,
                },
            )),
        ]],
    );
    let scan = mesh::scan_draw(&capture, 1, 4, None).expect("scan");
    assert_eq!(scan.pipeline, Some(id(5)));
    assert_eq!(scan.vertex_count, 4);
    assert_eq!(
        scan.indirect.as_ref().map(|indirect| indirect.buffer),
        Some(id(10))
    );
    let plan = mesh::plan_mesh_capture(&capture, 1, 4, &scan, &[]).expect("plan");
    let indirect = plan.indirect.expect("indirect plan");
    assert_eq!(indirect.buffer, id(10));
    assert_eq!((indirect.start, indirect.count), (0, 1));
    assert!(!indirect.inherit_pipeline_state);
    assert!(!indirect.inherit_buffers);
}

#[test]
fn scan_draw_rejects_multiple_indirect_draws_in_one_range() {
    let dir = TempDir::new("indirect-multiple");
    let path = dir.path().join("indirect-multiple.lpcap");
    write_capture(&path, true);
    let mut capture = Capture::load(&path, lampas_format::Verification::Complete).unwrap();
    capture.resources.insert(
        id(10),
        metal_file::Resource {
            id: id(10),
            created: 1,
            resource: md::ResourceDesc {
                name: "indirect".to_owned(),
                kind: md::ResourceKind::IndirectCommandBuffer(indirect_command_buffer(
                    false, false,
                )),
            },
        },
    );
    let draw = md::IndirectCommand::Render(md::IndirectRenderCommand::DrawPrimitives(
        md::DrawArguments {
            primitive_type: 3,
            vertex_start: 0,
            vertex_count: 3,
            instance_count: 1,
            base_instance: 0,
        },
    ));
    let frame = capture.frames.get_mut(&1).expect("frame");
    frame.commands[3] = md::Command::ExecuteIndirect {
        buffer: id(10),
        range: md::IndirectRange::Range {
            location: 0,
            length: 2,
        },
    };
    frame.indirect_commands.insert(
        id(10),
        vec![
            vec![
                md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(
                    Some(id(5)),
                )),
                draw.clone(),
            ],
            vec![
                md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(
                    Some(id(5)),
                )),
                draw,
            ],
        ],
    );
    let error = mesh::scan_draw(&capture, 1, 4, None).expect_err("multiple draws");
    assert!(format!("{error}").contains("multiple draws"), "{error}");
}

#[test]
fn scan_draw_inherits_pipeline_state_for_indirect_command_buffer() {
    let dir = TempDir::new("indirect-inherit");
    let path = dir.path().join("indirect-inherit.lpcap");
    write_capture(&path, true);
    let mut capture = Capture::load(&path, lampas_format::Verification::Complete).unwrap();
    capture.resources.insert(
        id(10),
        metal_file::Resource {
            id: id(10),
            created: 1,
            resource: md::ResourceDesc {
                name: "indirect".to_owned(),
                kind: md::ResourceKind::IndirectCommandBuffer(indirect_command_buffer(true, true)),
            },
        },
    );
    let frame = capture.frames.get_mut(&1).expect("frame");
    frame.commands[3] = md::Command::ExecuteIndirect {
        buffer: id(10),
        range: md::IndirectRange::Range {
            location: 0,
            length: 1,
        },
    };
    frame.indirect_commands.insert(
        id(10),
        vec![vec![md::IndirectCommand::Render(
            md::IndirectRenderCommand::DrawPrimitives(md::DrawArguments {
                primitive_type: 3,
                vertex_start: 1,
                vertex_count: 3,
                instance_count: 1,
                base_instance: 4,
            }),
        )]],
    );
    let scan = mesh::scan_draw(&capture, 1, 4, None).expect("scan");
    assert_eq!(scan.pipeline, Some(id(5)));
    assert_eq!(scan.first_vertex, 1);
    assert_eq!(scan.base_instance, 4);
    let plan = mesh::plan_mesh_capture(&capture, 1, 4, &scan, &[]).expect("plan");
    assert_eq!(plan.pipeline, id(5));
    let indirect = plan.indirect.expect("indirect plan");
    assert!(indirect.inherit_pipeline_state);
    assert!(indirect.inherit_buffers);
}

#[test]
fn plan_mesh_capture_rejects_metallib_only_shaders() {
    let dir = TempDir::new("metallib");
    let capture = load(&dir, "metallib.lpcap", false);
    let scan = mesh::scan_draw(&capture, 1, 4, None).expect("scan");
    let error = mesh::plan_mesh_capture(&capture, 1, 4, &scan, &[]).expect_err("metallib");
    assert!(format!("{error}").contains("metallib"), "{error}");
}

#[test]
fn scan_draw_reads_indirect_arguments() {
    let dir = TempDir::new("indirect");
    let path = dir.path().join("indirect.lpcap");
    write_capture(&path, true);
    let mut capture = Capture::load(&path, lampas_format::Verification::Complete).unwrap();
    let frame = capture.frames.get_mut(&1).expect("frame");
    frame.commands[3] = md::Command::DrawPrimitivesIndirect {
        primitive_type: 3,
        indirect_buffer: id(7),
        indirect_buffer_offset: 4,
    };
    let mut words = vec![0u8; 20];
    for (index, value) in [7u32, 3, 5, 11].iter().enumerate() {
        words[4 + index * 4..8 + index * 4].copy_from_slice(&value.to_le_bytes());
    }
    let scan = mesh::scan_draw(&capture, 1, 4, Some(&words)).expect("indirect");
    assert!(!scan.indexed);
    assert_eq!(scan.vertex_count, 7);
    assert_eq!(scan.instance_count, 3);
    assert_eq!(scan.first_vertex, 5);
    assert_eq!(scan.base_instance, 11);
    assert_eq!(scan.primitive_type, 3);
    assert!(scan.indirect.is_none());
    let frame = capture.frames.get_mut(&1).expect("frame");
    frame.commands[3] = md::Command::DrawIndexedPrimitivesIndirect {
        primitive_type: 3,
        index_type: 1,
        index_buffer: Some(id(9)),
        index_buffer_offset: 8,
        indirect_buffer: id(7),
        indirect_buffer_offset: 0,
    };
    let mut indexed = vec![0u8; 20];
    for (index, value) in [6u32, 2, 4, (-3i32) as u32, 9].iter().enumerate() {
        indexed[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    let scan = mesh::scan_draw(&capture, 1, 4, Some(&indexed)).expect("indexed indirect");
    assert!(scan.indexed);
    assert_eq!(scan.vertex_count, 6);
    assert_eq!(scan.instance_count, 2);
    assert_eq!(scan.index_start, 4);
    assert_eq!(scan.base_vertex, -3);
    assert_eq!(scan.base_instance, 9);
    assert_eq!(scan.index_buffer, Some((id(9), 8, 1)));
}
