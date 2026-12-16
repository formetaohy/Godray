use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::ObjectId;
use lampas_metal::file::{self as metal_file, Capture};
use lampas_metal::layout;
use lampas_metal::trace;
use lampas_model::metal as md;
use lampas_shader::trace::{Invocation, TraceStage};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-metal-trace-{name}-{}-{sequence}",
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
vertex float4 vs(constant float* verts [[buffer(1)]]) {
    float x = verts[0];
    return float4(x, 0.0, 0.0, 1.0);
}
fragment float4 fs(float4 p [[position]]) {
    float x = p.x;
    return float4(x);
}
kernel void cs(uint3 gid [[thread_position_in_grid]], device float* out [[buffer(0)]]) {
    float v = out[gid.x];
    out[gid.x] = v * 2.0;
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
    let pipeline = md::RenderPipelineDesc {
        vertex_function: id(2),
        fragment_function: Some(id(3)),
        vertex_descriptor: Some(md::VertexDescriptorDesc {
            attributes: vec![Some(md::VertexAttributeDesc {
                format: 31,
                offset: 0,
                buffer_index: 0,
            })],
            layouts: vec![md::VertexBufferLayoutDesc::DEFAULT],
        }),
        color_attachments: vec![Some(md::ColorAttachmentDesc {
            pixel_format: 70,
            blending_enabled: false,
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
    };
    let data = if source {
        MSL.as_bytes().to_vec()
    } else {
        b"metallib".to_vec()
    };
    let records = vec![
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
                    length: 16,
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
            library: md::Library { source, data },
        },
        md::Record::Function {
            id: id(2),
            function: md::Function {
                library: id(1),
                name: "vs".to_owned(),
            },
        },
        md::Record::Function {
            id: id(3),
            function: md::Function {
                library: id(1),
                name: "fs".to_owned(),
            },
        },
        md::Record::Function {
            id: id(4),
            function: md::Function {
                library: id(1),
                name: "cs".to_owned(),
            },
        },
        md::Record::RenderPipeline {
            id: id(5),
            pipeline,
        },
        md::Record::ComputePipeline {
            id: id(6),
            desc: md::ComputePipelineDesc { function: id(4) },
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
                }),
                md::Command::SetRenderPipelineState(Some(id(5))),
                md::Command::SetVertexBuffer {
                    index: 0,
                    resource: Some(id(7)),
                    offset: 0,
                },
                md::Command::SetFragmentBuffer {
                    index: 1,
                    resource: Some(id(7)),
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
                md::Command::BeginCompute,
                md::Command::SetComputePipelineState(Some(id(6))),
                md::Command::SetComputeBuffer {
                    index: 0,
                    resource: Some(id(7)),
                    offset: 0,
                },
                md::Command::DispatchThreadgroups {
                    groups: [1, 1, 1],
                    threads_per_threadgroup: [4, 1, 1],
                },
                md::Command::EndEncoding,
            ],
        },
        md::Record::FrameEnd(1),
    ];
    metal_file::write(path, &records).unwrap();
}

fn load(dir: &TempDir, name: &str) -> Capture {
    let path = dir.path().join(name);
    write_capture(&path, true);
    Capture::load(&path, lampas_format::Verification::Complete).unwrap()
}

#[test]
fn plans_vertex_fragment_and_compute_traces() {
    let dir = TempDir::new("plan");
    let capture = load(&dir, "metal.lcap");

    let vertex = trace::plan(
        &capture,
        1,
        5,
        Invocation::Vertex {
            vertex: 2,
            instance: 1,
        },
        4,
    )
    .unwrap();
    assert_eq!(vertex.pipeline, id(5));
    assert_eq!(vertex.shader, id(2));
    assert_eq!(vertex.stage, TraceStage::Vertex);
    assert_eq!(vertex.event, 5);
    assert_eq!(vertex.buffer_index, 2);
    assert_eq!(vertex.points.len(), 1);
    assert_eq!(vertex.points[0].instruction, "float x = verts[0];");
    assert!(
        vertex
            .instrumented_source
            .contains("__lampas_trace_vertex_id [[vertex_id]]")
    );
    assert!(
        vertex
            .instrumented_source
            .contains("__lampas_trace_instance_id [[instance_id]]")
    );
    assert!(vertex.instrumented_source.contains("[[buffer(2)]]"));

    let fragment = trace::plan(&capture, 1, 5, Invocation::Fragment { x: 1, y: 0 }, 4).unwrap();
    assert_eq!(fragment.shader, id(3));
    assert_eq!(fragment.stage, TraceStage::Fragment);
    assert_eq!(fragment.buffer_index, 0);
    assert_eq!(fragment.points[0].instruction, "float x = p.x;");
    assert!(fragment.instrumented_source.contains("(p).x >= 1.0f"));
    assert!(fragment.instrumented_source.contains("(p).x < 2.0f"));

    let compute =
        trace::plan(&capture, 1, 10, Invocation::Compute { x: 1, y: 2, z: 3 }, 8).unwrap();
    assert_eq!(compute.pipeline, id(6));
    assert_eq!(compute.shader, id(4));
    assert_eq!(compute.stage, TraceStage::Compute);
    assert_eq!(compute.buffer_index, 1);
    assert_eq!(compute.points.len(), 1);
    assert_eq!(compute.points[0].instruction, "float v = out[gid.x];");
    assert!(
        compute
            .instrumented_source
            .contains("metal::uint((gid).z) == 3u")
    );
}

#[test]
fn plan_rejects_unsupported_inputs() {
    let dir = TempDir::new("reject");
    let capture = load(&dir, "metal.lcap");
    let vertex = Invocation::Vertex {
        vertex: 0,
        instance: 0,
    };
    assert!(matches!(
        trace::plan(&capture, 1, 5, vertex, 0),
        Err(metal_file::Error::Metal(message)) if message.contains("outside 1..=")
    ));
    assert!(matches!(
        trace::plan(&capture, 1, 5, vertex, lampas_shader::trace::MAX_CAPACITY + 1),
        Err(metal_file::Error::Metal(message)) if message.contains("outside 1..=")
    ));
    assert!(matches!(
        trace::plan(&capture, 1, 0, vertex, 4),
        Err(metal_file::Error::InvalidOverride(message)) if message.contains("event 0 does not exist")
    ));
    assert!(matches!(
        trace::plan(&capture, 1, 99, vertex, 4),
        Err(metal_file::Error::InvalidOverride(message)) if message.contains("event 99 does not exist")
    ));
    assert!(matches!(
        trace::plan(&capture, 1, 1, vertex, 4),
        Err(metal_file::Error::Metal(message)) if message.contains("not a draw")
    ));
    assert!(matches!(
        trace::plan(&capture, 1, 10, vertex, 4),
        Err(metal_file::Error::Metal(message)) if message.contains("not a draw")
    ));
    assert!(matches!(
        trace::plan(
            &capture,
            1,
            5,
            Invocation::Compute { x: 0, y: 0, z: 0 },
            4
        ),
        Err(metal_file::Error::Metal(message)) if message.contains("not a dispatch")
    ));
    assert!(matches!(
        trace::plan(
            &capture,
            1,
            5,
            Invocation::Ray {
                stage: TraceStage::RayGeneration,
                x: 0,
                y: 0,
                z: 0,
            },
            4
        ),
        Err(metal_file::Error::Metal(message)) if message.contains("ray-generation")
    ));
    assert!(matches!(
        trace::plan(
            &capture,
            1,
            4,
            Invocation::Fragment { x: 0, y: 0 },
            4
        ),
        Err(metal_file::Error::Metal(message)) if message.contains("not a draw")
    ));
    let missing_frame = trace::plan(&capture, 2, 5, vertex, 4);
    assert!(matches!(
        missing_frame,
        Err(metal_file::Error::MissingFrame { frame: 2 })
    ));
    let metallib_path = dir.path().join("metallib.lcap");
    write_capture(&metallib_path, false);
    let metallib = Capture::load(&metallib_path, lampas_format::Verification::Complete).unwrap();
    assert!(matches!(
        trace::plan(&metallib, 1, 5, vertex, 4),
        Err(metal_file::Error::Metal(message)) if message.contains("captured MSL source")
    ));
}

#[test]
fn plan_reports_missing_pipeline_and_stage_mismatch() {
    let dir = TempDir::new("state");
    let path = dir.path().join("missing.lcap");
    let texture = md::TextureDesc {
        texture_type: layout::TEXTURE_TYPE_2D,
        pixel_format: 70,
        width: 1,
        height: 1,
        depth: 1,
        mipmap_level_count: 1,
        sample_count: 1,
        array_length: 1,
        usage: 5,
        options: 0,
    };
    let pipeline = md::RenderPipelineDesc {
        vertex_function: id(2),
        fragment_function: Some(id(2)),
        vertex_descriptor: None,
        color_attachments: vec![],
        depth_attachment_format: None,
        stencil_attachment_format: None,
        sample_count: 1,
        alpha_to_coverage_enabled: false,
        rasterization_enabled: true,
        input_primitive_topology: 0,
        support_indirect_command_buffers: false,
    };
    let source = "vertex float4 vs() { float x = 1.0; return float4(x); }";
    let records = vec![
        md::Record::Device(md::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 1,
        }),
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
                source: true,
                data: source.as_bytes().to_vec(),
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
                    color_attachments: vec![],
                    depth_attachment: None,
                    stencil_attachment: None,
                    render_target_width: 0,
                    render_target_height: 0,
                    render_target_array_length: 0,
                    default_raster_sample_count: 0,
                }),
                md::Command::DrawPrimitives(md::DrawArguments {
                    primitive_type: 3,
                    vertex_start: 0,
                    vertex_count: 1,
                    instance_count: 1,
                    base_instance: 0,
                }),
                md::Command::SetRenderPipelineState(Some(id(5))),
                md::Command::DrawPrimitives(md::DrawArguments {
                    primitive_type: 3,
                    vertex_start: 0,
                    vertex_count: 1,
                    instance_count: 1,
                    base_instance: 0,
                }),
                md::Command::EndEncoding,
            ],
        },
        md::Record::FrameEnd(1),
    ];
    metal_file::write(&path, &records).unwrap();
    let capture = Capture::load(&path, lampas_format::Verification::Complete).unwrap();
    let vertex = Invocation::Vertex {
        vertex: 0,
        instance: 0,
    };
    assert!(matches!(
        trace::plan(&capture, 1, 2, vertex, 4),
        Err(metal_file::Error::Metal(message)) if message.contains("no render pipeline bound")
    ));
    assert!(matches!(
        trace::plan(
            &capture,
            1,
            4,
            Invocation::Fragment { x: 0, y: 0 },
            4
        ),
        Err(metal_file::Error::Metal(message)) if message.contains("vertex shader, not fragment")
    ));
}
