use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::ObjectId;
use lampas_metal::file::{self as metal_file, Capture};
use lampas_metal::instrumentation;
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
    let pipeline = md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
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
    assert_eq!(vertex.points.len(), 2);
    assert_eq!(vertex.points[0].instruction, "float x = verts[0];");
    assert_eq!(
        vertex.points[1].instruction,
        "return float4(x, 0.0, 0.0, 1.0);"
    );
    assert!(
        vertex
            .instrumented
            .source()
            .expect("source")
            .contains("__lampas_trace_vertex_id [[vertex_id]]")
    );
    assert!(
        vertex
            .instrumented
            .source()
            .expect("source")
            .contains("__lampas_trace_instance_id [[instance_id]]")
    );
    assert!(
        vertex
            .instrumented
            .source()
            .expect("source")
            .contains("[[buffer(2)]]")
    );

    let fragment = trace::plan(&capture, 1, 5, Invocation::Fragment { x: 1, y: 0 }, 4).unwrap();
    assert_eq!(fragment.shader, id(3));
    assert_eq!(fragment.stage, TraceStage::Fragment);
    assert_eq!(fragment.buffer_index, 0);
    assert_eq!(fragment.points.len(), 2);
    assert_eq!(fragment.points[0].instruction, "float x = p.x;");
    assert_eq!(fragment.points[1].instruction, "return float4(x);");
    assert!(
        fragment
            .instrumented
            .source()
            .expect("source")
            .contains("(p).x >= 1.0f")
    );
    assert!(
        fragment
            .instrumented
            .source()
            .expect("source")
            .contains("(p).x < 2.0f")
    );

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
            .instrumented
            .source()
            .expect("source")
            .contains("metal::uint((gid).z) == 3u")
    );
}

#[test]
fn plans_compute_workgroup_trace_with_atomic_counter_layout() {
    use lampas_shader::trace::TraceScope;
    let dir = TempDir::new("workgroup");
    let capture = load(&dir, "metal.lcap");
    let scope = TraceScope::Workgroup {
        workgroup: [1, 2, 0],
    };
    let plan = trace::plan(&capture, 1, 10, scope, 8).unwrap();
    assert_eq!(plan.stage, TraceStage::Compute);
    assert_eq!(plan.scope, scope);
    assert_eq!(plan.buffer_bytes, 10 * 64);
    assert_eq!(plan.counter_offset, Some(9 * 64));
    let source = plan.instrumented.source().expect("source");
    assert!(source.contains("[[threadgroup_position_in_grid]]"));
    assert!(source.contains("[[thread_index_in_threadgroup]]"));
    assert!(source.contains("#include <metal_atomic>"));
    assert!(source.contains("atomic_fetch_add_explicit"));
    assert!(source.contains("metal::uint((__lampas_trace_tgid).x) == 1u"));
}

#[test]
fn plans_shader_instrumentation_for_vertex_fragment_and_compute_events() {
    let dir = TempDir::new("instrumentation");
    let capture = load(&dir, "metal.lcap");
    let vertex = instrumentation::plan(&capture, 1, 5, TraceStage::Vertex).unwrap();
    assert_eq!(vertex.pipeline, id(5));
    assert_eq!(vertex.shader, id(2));
    assert_eq!(vertex.stage, TraceStage::Vertex);
    assert_eq!(vertex.buffer_index, 2);
    assert!(
        vertex
            .instrumented
            .source()
            .expect("source")
            .contains("[[buffer(2)]]")
    );
    assert!(vertex.instrumented.source().expect("source").contains(
        "metal::atomic_fetch_add_explicit(&__lampas_count_atomic[0u], 1u, metal::memory_order_relaxed);"
    ));
    assert!(
        vertex
            .layout
            .instructions
            .iter()
            .any(|instruction| instruction.text == "float x = verts[0];")
    );
    assert!(
        vertex
            .layout
            .instructions
            .iter()
            .any(|instruction| instruction.text.contains("return float4(x"))
    );

    let fragment = instrumentation::plan(&capture, 1, 5, TraceStage::Fragment).unwrap();
    assert_eq!(fragment.shader, id(3));
    assert_eq!(fragment.buffer_index, 0);
    assert!(
        fragment
            .layout
            .instructions
            .iter()
            .any(|instruction| instruction.text == "float x = p.x;")
    );

    let compute = instrumentation::plan(&capture, 1, 10, TraceStage::Compute).unwrap();
    assert_eq!(compute.pipeline, id(6));
    assert_eq!(compute.shader, id(4));
    assert_eq!(compute.buffer_index, 1);
    assert!(
        compute
            .layout
            .instructions
            .iter()
            .any(|instruction| instruction.text == "float v = out[gid.x];")
    );
    assert!(
        compute
            .layout
            .instructions
            .iter()
            .any(|instruction| instruction.text == "out[gid.x] = v * 2.0;")
    );
    if !cfg!(target_os = "macos") {
        assert!(matches!(
            instrumentation::instrument(&capture, 1, 5, TraceStage::Fragment, false),
            Err(metal_file::Error::Metal(message)) if message.contains("only available on macOS")
        ));
    }

    let metallib_path = dir.path().join("metallib.lcap");
    write_capture(&metallib_path, false);
    let metallib = Capture::load(&metallib_path, lampas_format::Verification::Complete).unwrap();
    assert!(matches!(
        instrumentation::plan(&metallib, 1, 5, TraceStage::Fragment),
        Err(metal_file::Error::Metal(message)) if message.contains("metallib")
    ));
    assert!(matches!(
        instrumentation::plan(&capture, 1, 5, TraceStage::Tile),
        Err(metal_file::Error::Metal(message)) if message.contains("not a tile dispatch")
    ));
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
        Err(metal_file::Error::Metal(message)) if message.contains("metallib")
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
    let pipeline = md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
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
        color_attachment_mapping_state: 0,
        tessellation: None,
    });
    let source = "vertex float4 vs() { float x = 1.0; return float4(x); }";
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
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
                    color_attachments: vec![],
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

fn write_extended_capture(path: &Path) {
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
    let source = r#"
#include <metal_stdlib>
using namespace metal;
[[object]] void obj(uint3 gid [[thread_position_in_grid]], device float* data [[buffer(0)]]) { float o = data[gid.x]; }
[[mesh]] void mesh_fn(uint3 gid [[thread_position_in_grid]], device float* data [[buffer(0)]]) { float m = data[gid.x]; }
fragment float4 fs(float4 p [[position]]) { float x = p.x; return float4(x); }
kernel void tile_fn(uint2 gid [[thread_position_in_grid]], device float* data [[buffer(0)]]) { float t = data[gid.x]; }
kernel void cs(uint3 gid [[thread_position_in_grid]], device float* data [[buffer(0)]]) { float c = data[gid.x]; }
vertex float4 vs(uint vid [[vertex_id]], device float* data [[buffer(0)]]) { float a = data[vid]; return float4(a); }
"#;
    let color = md::ColorAttachmentDesc {
        pixel_format: 70,
        blending_state: 0,
        source_rgb_blend_factor: 1,
        destination_rgb_blend_factor: 0,
        rgb_blend_operation: 0,
        source_alpha_blend_factor: 1,
        destination_alpha_blend_factor: 0,
        alpha_blend_operation: 0,
        write_mask: 0xf,
    };
    let icb =
        |command_types: u64, inherit_pipeline_state: bool, inherit_buffers: bool, max: u32| {
            md::ResourceDesc {
                name: String::new(),
                kind: md::ResourceKind::IndirectCommandBuffer(md::IndirectCommandBufferDesc {
                    command_types,
                    inherit_pipeline_state,
                    inherit_buffers,
                    inherit_depth_stencil_state: false,
                    inherit_depth_bias: false,
                    inherit_depth_clip_mode: false,
                    inherit_cull_mode: false,
                    inherit_front_facing_winding: false,
                    inherit_triangle_fill_mode: false,
                    max_command_count: max,
                    max_vertex_buffer_bind_count: 4,
                    max_fragment_buffer_bind_count: 4,
                    max_kernel_buffer_bind_count: 4,
                    max_kernel_threadgroup_memory_bind_count: 0,
                    max_object_buffer_bind_count: 0,
                    max_mesh_buffer_bind_count: 0,
                    max_object_threadgroup_memory_bind_count: 0,
                    support_ray_tracing: false,
                    support_dynamic_attribute_stride: false,
                    support_color_attachment_mapping: false,
                    options: 0,
                }),
            }
        };
    let render_pass = md::RenderPassDesc {
        color_attachments: vec![Some(md::RenderPassAttachment {
            texture: id(8),
            level: 0,
            slice: 0,
            depth_plane: 0,
            load_action: 2,
            store_action: 1,
            clear_color: [0.0; 4],
            clear_depth: 0.0,
            clear_stencil: 0,
            resolve_texture: None,
            resolve_level: 0,
            resolve_slice: 0,
            resolve_depth_plane: 0,
        })],
        depth_attachment: None,
        stencil_attachment: None,
        render_target_width: 2,
        render_target_height: 2,
        render_target_array_length: 0,
        default_raster_sample_count: 0,
        visibility_result_buffer: None,
        encoder_options: 0,
        support_color_attachment_mapping: false,
    };
    let draw = || {
        md::IndirectRenderCommand::DrawPrimitives(md::DrawArguments {
            primitive_type: 3,
            vertex_start: 0,
            vertex_count: 3,
            instance_count: 1,
            base_instance: 0,
        })
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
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
        md::Record::Resource {
            id: id(20),
            created: 1,
            resource: icb(0, false, false, 2),
        },
        md::Record::Resource {
            id: id(21),
            created: 1,
            resource: icb(md::INDIRECT_COMMAND_CONCURRENT_DISPATCH, false, false, 1),
        },
        md::Record::Resource {
            id: id(22),
            created: 1,
            resource: md::ResourceDesc {
                name: "range".to_owned(),
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    length: 8,
                    options: 0,
                }),
            },
        },
        md::Record::Library {
            id: id(1),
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
            id: id(2),
            function: md::Function {
                library: id(1),
                name: "obj".to_owned(),
            },
        },
        md::Record::Function {
            id: id(3),
            function: md::Function {
                library: id(1),
                name: "mesh_fn".to_owned(),
            },
        },
        md::Record::Function {
            id: id(4),
            function: md::Function {
                library: id(1),
                name: "fs".to_owned(),
            },
        },
        md::Record::Function {
            id: id(5),
            function: md::Function {
                library: id(1),
                name: "tile_fn".to_owned(),
            },
        },
        md::Record::Function {
            id: id(6),
            function: md::Function {
                library: id(1),
                name: "cs".to_owned(),
            },
        },
        md::Record::Function {
            id: id(9),
            function: md::Function {
                library: id(1),
                name: "vs".to_owned(),
            },
        },
        md::Record::RenderPipeline {
            id: id(10),
            pipeline: md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
                vertex_function: id(9),
                fragment_function: Some(id(4)),
                vertex_descriptor: Some(md::VertexDescriptorDesc {
                    attributes: vec![Some(md::VertexAttributeDesc {
                        format: 31,
                        offset: 0,
                        buffer_index: 0,
                    })],
                    layouts: vec![md::VertexBufferLayoutDesc::DEFAULT],
                }),
                color_attachments: vec![Some(color)],
                depth_attachment_format: None,
                stencil_attachment_format: None,
                sample_count: 1,
                alpha_to_coverage_enabled: false,
                rasterization_enabled: true,
                input_primitive_topology: 0,
                support_indirect_command_buffers: true,
                color_attachment_mapping_state: 0,
                tessellation: None,
            }),
        },
        md::Record::RenderPipeline {
            id: id(11),
            pipeline: md::RenderPipelineDesc::Mesh(md::MeshPipelineDesc {
                object_function: Some(id(2)),
                mesh_function: Some(id(3)),
                fragment_function: Some(id(4)),
                color_attachments: vec![Some(color)],
                depth_attachment_format: None,
                stencil_attachment_format: None,
                sample_count: 1,
                alpha_to_coverage_enabled: false,
                alpha_to_one_enabled: false,
                rasterization_enabled: true,
                support_indirect_command_buffers: false,
                color_attachment_mapping_state: 0,
                payload_memory_length: 64,
                max_total_threads_per_object_threadgroup: 32,
                max_total_threads_per_mesh_threadgroup: 64,
                max_total_threadgroups_per_mesh_grid: 1024,
                object_threadgroup_size_is_multiple_of_thread_execution_width: false,
                mesh_threadgroup_size_is_multiple_of_thread_execution_width: false,
                required_threads_per_object_threadgroup: [0, 0, 0],
                required_threads_per_mesh_threadgroup: [0, 0, 0],
            }),
        },
        md::Record::RenderPipeline {
            id: id(12),
            pipeline: md::RenderPipelineDesc::Tile(md::TilePipelineDesc {
                tile_function: id(5),
                color_attachments: vec![Some(70)],
                sample_count: 1,
                threadgroup_size_matches_tile_size: false,
                max_total_threads_per_threadgroup: 256,
                required_threads_per_threadgroup: [0, 0, 0],
            }),
        },
        md::Record::ComputePipeline {
            id: id(13),
            desc: md::ComputePipelineDesc { function: id(6) },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::BeginRenderPass(render_pass.clone()),
                md::Command::SetRenderPipelineState(Some(id(11))),
                md::Command::SetMeshBuffer {
                    index: 1,
                    resource: Some(id(7)),
                    offset: 0,
                },
                md::Command::DrawMeshThreadgroups {
                    threadgroups: [1, 1, 1],
                    threads_per_object: [4, 1, 1],
                    threads_per_mesh: [8, 1, 1],
                },
                md::Command::SetRenderPipelineState(Some(id(12))),
                md::Command::SetTileBuffer {
                    index: 0,
                    resource: Some(id(7)),
                    offset: 0,
                },
                md::Command::DispatchThreadsPerTile {
                    threads_per_tile: [4, 4, 1],
                },
                md::Command::EndEncoding,
                md::Command::BeginRenderPass(render_pass),
                md::Command::ExecuteIndirect {
                    buffer: id(20),
                    range: md::IndirectRange::Range {
                        location: 0,
                        length: 1,
                    },
                },
                md::Command::ExecuteIndirect {
                    buffer: id(20),
                    range: md::IndirectRange::Buffer {
                        buffer: id(22),
                        offset: 0,
                    },
                },
                md::Command::EndEncoding,
                md::Command::BeginCompute,
                md::Command::SetComputePipelineState(Some(id(13))),
                md::Command::ExecuteIndirect {
                    buffer: id(21),
                    range: md::IndirectRange::Range {
                        location: 0,
                        length: 1,
                    },
                },
                md::Command::EndEncoding,
            ],
        },
        md::Record::IndirectCommands {
            frame: 1,
            buffer: id(20),
            slots: vec![
                vec![
                    md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(
                        Some(id(10)),
                    )),
                    md::IndirectCommand::Render(md::IndirectRenderCommand::SetVertexBuffer {
                        index: 1,
                        resource: Some(id(7)),
                        offset: 0,
                    }),
                    md::IndirectCommand::Render(draw()),
                ],
                vec![
                    md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(
                        Some(id(10)),
                    )),
                    md::IndirectCommand::Render(md::IndirectRenderCommand::SetVertexBuffer {
                        index: 0,
                        resource: Some(id(7)),
                        offset: 0,
                    }),
                    md::IndirectCommand::Render(draw()),
                ],
            ],
        },
        md::Record::IndirectCommands {
            frame: 1,
            buffer: id(21),
            slots: vec![vec![
                md::IndirectCommand::Compute(md::IndirectComputeCommand::SetComputePipelineState(
                    Some(id(13)),
                )),
                md::IndirectCommand::Compute(md::IndirectComputeCommand::SetKernelBuffer {
                    index: 1,
                    resource: Some(id(7)),
                    offset: 0,
                }),
                md::IndirectCommand::Compute(md::IndirectComputeCommand::DispatchThreadgroups {
                    groups: [1, 1, 1],
                    threads_per_threadgroup: [4, 1, 1],
                }),
            ]],
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: lampas_model::ContentStage::Start,
            resource: id(22),
            data: vec![1, 0, 0, 0, 1, 0, 0, 0],
        },
    ];
    metal_file::write(path, &records).unwrap();
}

#[test]
fn plans_mesh_tile_and_indirect_traces() {
    let dir = TempDir::new("extended");
    let path = dir.path().join("extended.lcap");
    write_extended_capture(&path);
    let capture = Capture::load(&path, lampas_format::Verification::Complete).unwrap();

    let object = trace::plan(&capture, 1, 4, Invocation::Object { x: 1, y: 2, z: 0 }, 4).unwrap();
    assert_eq!(object.pipeline, id(11));
    assert_eq!(object.shader, id(2));
    assert_eq!(object.stage, TraceStage::Object);
    assert_eq!(object.buffer_index, 1);
    assert_eq!(object.points[0].instruction, "float o = data[gid.x];");
    assert!(
        object
            .instrumented
            .source()
            .expect("source")
            .contains("(gid).x) == 1u")
    );
    assert!(object.indirect.is_none());

    let mesh = trace::plan(&capture, 1, 4, Invocation::Mesh { x: 3, y: 4, z: 0 }, 4).unwrap();
    assert_eq!(mesh.shader, id(3));
    assert_eq!(mesh.stage, TraceStage::Mesh);
    assert!(
        mesh.instrumented
            .source()
            .expect("source")
            .contains("(gid).x) == 3u")
    );

    let fragment = trace::plan(&capture, 1, 4, Invocation::Fragment { x: 1, y: 0 }, 4).unwrap();
    assert_eq!(fragment.shader, id(4));
    assert_eq!(fragment.stage, TraceStage::Fragment);
    assert!(
        fragment
            .instrumented
            .source()
            .expect("source")
            .contains("(p).x >= 1.0f")
    );

    let tile = trace::plan(&capture, 1, 7, Invocation::Tile { x: 2, y: 1, z: 0 }, 4).unwrap();
    assert_eq!(tile.pipeline, id(12));
    assert_eq!(tile.shader, id(5));
    assert_eq!(tile.stage, TraceStage::Tile);
    assert_eq!(tile.buffer_index, 1);
    assert!(
        tile.instrumented
            .source()
            .expect("source")
            .contains("(gid).x) == 2u")
    );

    let vertex_icb = trace::plan(
        &capture,
        1,
        10,
        Invocation::Vertex {
            vertex: 1,
            instance: 0,
        },
        4,
    )
    .unwrap();
    assert_eq!(vertex_icb.pipeline, id(10));
    assert_eq!(vertex_icb.shader, id(9));
    assert_eq!(vertex_icb.buffer_index, 2);
    assert_eq!(
        vertex_icb.indirect,
        Some(trace::IndirectTracePlan {
            buffer: id(20),
            start: 0,
            count: 1,
            inherit_pipeline_state: false,
            inherit_buffers: false,
        })
    );

    let buffered_range = trace::plan(
        &capture,
        1,
        11,
        Invocation::Vertex {
            vertex: 1,
            instance: 0,
        },
        4,
    )
    .unwrap();
    assert_eq!(buffered_range.buffer_index, 1);
    assert_eq!(
        buffered_range.indirect,
        Some(trace::IndirectTracePlan {
            buffer: id(20),
            start: 1,
            count: 1,
            inherit_pipeline_state: false,
            inherit_buffers: false,
        })
    );

    let compute_icb =
        trace::plan(&capture, 1, 15, Invocation::Compute { x: 1, y: 2, z: 0 }, 4).unwrap();
    assert_eq!(compute_icb.pipeline, id(13));
    assert_eq!(compute_icb.shader, id(6));
    assert_eq!(compute_icb.buffer_index, 2);
    assert_eq!(
        compute_icb.indirect,
        Some(trace::IndirectTracePlan {
            buffer: id(21),
            start: 0,
            count: 1,
            inherit_pipeline_state: false,
            inherit_buffers: false,
        })
    );

    assert!(matches!(
        trace::plan(
            &capture,
            1,
            4,
            Invocation::Vertex {
                vertex: 0,
                instance: 0
            },
            4
        ),
        Err(metal_file::Error::Metal(message)) if message.contains("not a draw")
    ));
    assert!(matches!(
        trace::plan(
            &capture,
            1,
            4,
            Invocation::Tile { x: 0, y: 0, z: 0 },
            4
        ),
        Err(metal_file::Error::Metal(message)) if message.contains("not a tile dispatch")
    ));
    assert!(matches!(
        trace::plan(
            &capture,
            1,
            15,
            Invocation::Fragment { x: 0, y: 0 },
            4
        ),
        Err(metal_file::Error::Metal(message)) if message.contains("compute indirect command buffer")
    ));
}
