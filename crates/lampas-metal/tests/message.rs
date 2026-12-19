use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::ObjectId;
use lampas_metal::file::{self as metal_file, Capture};
use lampas_metal::layout;
use lampas_metal::message;
use lampas_model::metal as md;
use lampas_shader::trace::TraceStage;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-metal-message-{name}-{}-{sequence}",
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
#include <metal_logging>
#include <metal_stdlib>
using namespace metal;
vertex float4 vs(constant float* verts [[buffer(1)]]) {
    os_log_default.log("vs x=%.2f", verts[0]);
    return float4(verts[0], 0.0, 0.0, 1.0);
}
fragment float4 fs(float4 p [[position]]) {
    os_log_default.log_info("pixel %.1f,%.1f", p.x, p.y);
    return float4(p.x);
}
kernel void cs(uint3 gid [[thread_position_in_grid]], device float* out [[buffer(0)]]) {
    os_log_default.log_error("gid=%u f=%1.2f", gid.x, out[gid.x]);
    out[gid.x] = 2.0;
}
"#;

const QUIET_MSL: &str = r#"
#include <metal_stdlib>
using namespace metal;
vertex float4 vs(constant float* verts [[buffer(1)]]) {
    return float4(verts[0], 0.0, 0.0, 1.0);
}
"#;

fn write_capture(path: &Path, source: &str) {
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
        vertex_descriptor: None,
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
                    index: 1,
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

fn load(dir: &TempDir, name: &str, source: &str) -> Capture {
    let path = dir.path().join(name);
    write_capture(&path, source);
    Capture::load(&path, lampas_format::Verification::Complete).unwrap()
}

#[test]
fn plans_messages_for_every_stage_with_global_site_base() {
    let dir = TempDir::new("plan");
    let capture = load(&dir, "metal.lcap", MSL);
    let vertex = message::plan(&capture, 1, 5, TraceStage::Vertex, 0, 8).unwrap();
    assert_eq!(vertex.pipeline, id(5));
    assert_eq!(vertex.shader, id(2));
    assert_eq!(vertex.sites.len(), 1);
    assert_eq!(vertex.sites[0].site, 0);
    assert_eq!(vertex.sites[0].format, "vs x=%.2f");
    assert_eq!(vertex.buffer_index, 0);
    assert!(
        vertex
            .instrumented
            .source()
            .expect("source")
            .contains("metal::atomic_fetch_add_explicit")
    );
    let fragment = message::plan(&capture, 1, 5, TraceStage::Fragment, 7, 8).unwrap();
    assert_eq!(fragment.shader, id(3));
    assert_eq!(fragment.sites.len(), 1);
    assert_eq!(fragment.sites[0].site, 7);
    assert_eq!(fragment.sites[0].format, "pixel %.1f,%.1f");
    assert_eq!(fragment.buffer_index, 0);
    let compute = message::plan(&capture, 1, 10, TraceStage::Compute, 0, 8).unwrap();
    assert_eq!(compute.pipeline, id(6));
    assert_eq!(compute.shader, id(4));
    assert_eq!(compute.sites[0].format, "gid=%u f=%1.2f");
    assert_eq!(compute.buffer_index, 1);
    assert!(
        compute
            .instrumented
            .source()
            .expect("source")
            .contains("__lampas_message_buffer [[buffer(1)]]")
    );
}

#[test]
fn collect_requires_source_and_runs_only_on_macos() {
    let dir = TempDir::new("collect");
    let capture = load(&dir, "metal.lcap", MSL);
    let metallib = dir.path().join("metallib.lcap");
    write_capture(&metallib, MSL);
    let quiet = load(&dir, "quiet.lcap", QUIET_MSL);
    assert!(message::collect(&capture, 1, 1, None, false, 8).is_err());
    assert!(matches!(
        message::collect(&capture, 1, 5, Some(TraceStage::Tile), false, 8),
        Err(metal_file::Error::Metal(message)) if message.contains("not a tile dispatch")
    ));
    assert!(matches!(
        message::collect(&capture, 1, 5, Some(TraceStage::Vertex), false, 0),
        Err(metal_file::Error::Metal(message)) if message.contains("outside 1..=")
    ));
    let empty = message::collect(&quiet, 1, 5, Some(TraceStage::Vertex), false, 8).unwrap();
    assert_eq!(empty.pipeline, id(5));
    assert!(empty.sites.is_empty());
    assert!(empty.records.is_empty());
    if !cfg!(target_os = "macos") {
        assert!(matches!(
            message::collect(&capture, 1, 5, Some(TraceStage::Vertex), false, 8),
            Err(metal_file::Error::Metal(message)) if message.contains("only available on macOS")
        ));
        assert!(matches!(
            message::collect(&capture, 1, 10, None, false, 8),
            Err(metal_file::Error::Metal(message)) if message.contains("only available on macOS")
        ));
    }
}

#[test]
fn plan_rejects_metallib_and_bad_events() {
    let dir = TempDir::new("reject");
    let path = dir.path().join("metal.lcap");
    write_capture(&path, MSL);
    let mut capture = Capture::load(&path, lampas_format::Verification::Complete).unwrap();
    capture.libraries.get_mut(&id(1)).unwrap().source = false;
    capture.libraries.get_mut(&id(1)).unwrap().data = b"metallib".to_vec();
    assert!(matches!(
        message::plan(&capture, 1, 5, TraceStage::Vertex, 0, 8),
        Err(metal_file::Error::Metal(message)) if message.contains("metallib parsing")
    ));
    let capture = load(&dir, "valid.lcap", MSL);
    assert!(matches!(
        message::plan(&capture, 1, 0, TraceStage::Vertex, 0, 8),
        Err(metal_file::Error::InvalidOverride(message)) if message.contains("event 0 does not exist")
    ));
    assert!(matches!(
        message::plan(&capture, 1, 10, TraceStage::Vertex, 0, 8),
        Err(metal_file::Error::Metal(message)) if message.contains("not a draw")
    ));
    assert!(matches!(
        message::plan(&capture, 1, 5, TraceStage::Fragment, 0, 8),
        Ok(plan) if plan.sites.len() == 1
    ));
}
