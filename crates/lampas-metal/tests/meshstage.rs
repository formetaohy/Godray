use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::ObjectId;
use lampas_metal::file::{self as metal_file, Capture};
use lampas_metal::meshstage;
use lampas_model::metal as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-metal-meshstage-{name}-{}-{sequence}",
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

struct MeshVertex {
    float4 position [[position]];
};

struct MeshPrimitive {
    uint primitive_id [[primitive_id]];
};

struct Payload {
    uint meshlet;
};

[[object]]
void object_main(object_data Payload &payload [[payload]],
                 uint lane [[thread_index_in_threadgroup]],
                 uint3 group [[threadgroup_position_in_grid]],
                 metal::mesh_grid_properties grid) {
    payload.meshlet = lane;
    if (lane == 0u) {
        grid.set_threadgroups_per_grid(uint3(2u, 1u, 1u));
    }
}

[[mesh]]
void mesh_main(metal::mesh<MeshVertex, MeshPrimitive, 4, 2, metal::topology::triangle> output,
               object_data Payload const &payload [[payload]],
               uint tid [[thread_index_in_threadgroup]],
               uint3 group [[threadgroup_position_in_grid]]) {
    if (tid < 3u) {
        MeshVertex vertex;
        vertex.position = float4(float(tid), 0.0, 0.0, 1.0);
        output.set_vertex(tid, vertex);
    }
    if (tid == 0u) {
        output.set_index(0u, 0u);
        output.set_index(1u, 1u);
        output.set_index(2u, 2u);
        output.set_primitive_count(1u);
    }
}
"#;

fn pipeline() -> md::RenderPipelineDesc {
    md::RenderPipelineDesc::Mesh(md::MeshPipelineDesc {
        object_function: Some(id(11)),
        mesh_function: Some(id(12)),
        fragment_function: None,
        color_attachments: Vec::new(),
        depth_attachment_format: None,
        stencil_attachment_format: None,
        sample_count: 1,
        alpha_to_coverage_enabled: false,
        alpha_to_one_enabled: false,
        rasterization_enabled: true,
        support_indirect_command_buffers: true,
        color_attachment_mapping_state: 0,
        payload_memory_length: 16,
        max_total_threads_per_object_threadgroup: 4,
        max_total_threads_per_mesh_threadgroup: 4,
        max_total_threadgroups_per_mesh_grid: 64,
        object_threadgroup_size_is_multiple_of_thread_execution_width: false,
        mesh_threadgroup_size_is_multiple_of_thread_execution_width: false,
        required_threads_per_object_threadgroup: [0, 0, 0],
        required_threads_per_mesh_threadgroup: [0, 0, 0],
    })
}

fn render_pass() -> md::RenderPassDesc {
    md::RenderPassDesc {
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
    }
}

fn draw_mesh_threads(threads: [u32; 3]) -> md::Command {
    md::Command::DrawMeshThreads {
        threads,
        threads_per_object: [2, 2, 1],
        threads_per_mesh: [2, 2, 1],
    }
}

fn indirect_mesh_threads(threads: [u32; 3]) -> md::IndirectCommand {
    md::IndirectCommand::Render(md::IndirectRenderCommand::DrawMeshThreads {
        threads,
        threads_per_object: [2, 2, 1],
        threads_per_mesh: [2, 2, 1],
    })
}

fn write_capture(path: &Path, commands: Vec<md::Command>, slots: Vec<Vec<md::IndirectCommand>>) {
    let indirect = md::IndirectCommandBufferDesc {
        command_types: 0,
        inherit_pipeline_state: false,
        inherit_buffers: false,
        inherit_depth_stencil_state: false,
        inherit_depth_bias: false,
        inherit_depth_clip_mode: false,
        inherit_cull_mode: false,
        inherit_front_facing_winding: false,
        inherit_triangle_fill_mode: false,
        max_command_count: 4,
        max_vertex_buffer_bind_count: 0,
        max_fragment_buffer_bind_count: 0,
        max_kernel_buffer_bind_count: 0,
        max_kernel_threadgroup_memory_bind_count: 0,
        max_object_buffer_bind_count: 4,
        max_mesh_buffer_bind_count: 4,
        max_object_threadgroup_memory_bind_count: 0,
        support_ray_tracing: false,
        support_dynamic_attribute_stride: false,
        support_color_attachment_mapping: false,
        options: 0,
    };
    let buffer = |name: &str, length: u64| md::ResourceDesc {
        name: name.to_owned(),
        kind: md::ResourceKind::Buffer(md::BufferDesc { length, options: 0 }),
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
            id: id(30),
            created: 1,
            resource: buffer("indirect-args", 12),
        },
        md::Record::Resource {
            id: id(40),
            created: 1,
            resource: md::ResourceDesc {
                name: "indirect-commands".to_owned(),
                kind: md::ResourceKind::IndirectCommandBuffer(indirect),
            },
        },
        md::Record::Library {
            id: id(10),
            library: md::Library {
                source: true,
                data: MSL.as_bytes().to_vec(),
                library_type: 0,
                install_name: None,
                dynamic_libraries: Vec::new(),
                compile_options: Default::default(),
            },
        },
        md::Record::Function {
            id: id(11),
            function: md::Function {
                library: id(10),
                name: "object_main".to_owned(),
            },
        },
        md::Record::Function {
            id: id(12),
            function: md::Function {
                library: id(10),
                name: "mesh_main".to_owned(),
            },
        },
        md::Record::RenderPipeline {
            id: id(20),
            pipeline: pipeline(),
        },
        md::Record::FrameBegin(1),
        md::Record::Commands { frame: 1, commands },
        md::Record::IndirectCommands {
            frame: 1,
            buffer: id(40),
            slots,
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: lampas_model::ContentStage::Start,
            resource: id(30),
            data: vec![2, 0, 0, 0, 3, 0, 0, 0, 1, 0, 0, 0],
        },
    ];
    metal_file::write(path, &records).unwrap();
}

fn load(dir: &TempDir, name: &str, commands: Vec<md::Command>) -> Capture {
    let path = dir.path().join(name);
    let base = render_pass();
    let mut all = vec![
        md::Command::BeginRenderPass(base),
        md::Command::SetRenderPipelineState(Some(id(20))),
    ];
    all.extend(commands);
    all.push(md::Command::EndEncoding);
    write_capture(&path, all, Vec::new());
    Capture::load(&path, lampas_format::Verification::Complete).unwrap()
}

#[test]
fn scans_mesh_threads_and_threadgroup_indirect_draws() {
    let dir = TempDir::new("scan");
    let capture = load(
        &dir,
        "scan.lpcap",
        vec![
            draw_mesh_threads([8, 4, 1]),
            md::Command::DrawMeshThreadgroupsIndirect {
                indirect_buffer: id(30),
                indirect_buffer_offset: 0,
                threads_per_object: [1, 1, 1],
                threads_per_mesh: [1, 1, 1],
            },
        ],
    );
    assert!(meshstage::is_meshstage_event(&capture, 1, 3));
    let scan = meshstage::scan_mesh_draw(&capture, 1, 3).expect("threads scan");
    assert_eq!(scan.pipeline, id(20));
    assert_eq!(scan.threadgroups, [4, 2, 1]);
    assert!(scan.indirect.is_none());
    let plan = meshstage::plan_meshstage_capture(&capture, 3, &scan).expect("threads plan");
    assert_eq!(plan.pipeline, id(20));
    assert!(plan.indirect.is_none());
    assert!(plan.meshlet_slots >= 8);

    let scan = meshstage::scan_mesh_draw(&capture, 1, 4).expect("indirect scan");
    assert_eq!(scan.pipeline, id(20));
    assert_eq!(scan.threadgroups, [2, 3, 1]);
    let plan = meshstage::plan_meshstage_capture(&capture, 4, &scan).expect("indirect plan");
    assert_eq!(plan.pipeline, id(20));
    assert!(plan.indirect.is_none());
    assert!(plan.meshlet_slots >= 6);
}

#[test]
fn plans_indirect_command_buffer_mesh_capture() {
    let dir = TempDir::new("icb");
    let path = dir.path().join("icb.lpcap");
    write_capture(
        &path,
        vec![
            md::Command::BeginRenderPass(render_pass()),
            md::Command::ExecuteIndirect {
                buffer: id(40),
                range: md::IndirectRange::Range {
                    location: 0,
                    length: 1,
                },
            },
            md::Command::EndEncoding,
        ],
        vec![vec![
            md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(Some(
                id(20),
            ))),
            indirect_mesh_threads([4, 4, 1]),
        ]],
    );
    let capture = Capture::load(&path, lampas_format::Verification::Complete).unwrap();
    assert!(meshstage::is_meshstage_event(&capture, 1, 2));
    let scan = meshstage::scan_mesh_draw(&capture, 1, 2).expect("icb scan");
    assert_eq!(scan.pipeline, id(20));
    assert_eq!(scan.threadgroups, [2, 2, 1]);
    let indirect = scan.indirect.expect("indirect plan");
    assert_eq!(indirect.buffer, id(40));
    assert_eq!((indirect.start, indirect.count), (0, 1));
    assert!(!indirect.inherit_pipeline_state);
    assert!(!indirect.inherit_buffers);
    let plan = meshstage::plan_meshstage_capture(&capture, 2, &scan).expect("icb plan");
    assert_eq!(plan.indirect, Some(indirect));
    assert!(
        plan.instrumented
            .source()
            .expect("source")
            .contains("__lampas_mesh_buffer")
    );
}

#[test]
fn rejects_indirect_range_with_multiple_mesh_draws() {
    let dir = TempDir::new("multiple");
    let path = dir.path().join("multiple.lpcap");
    write_capture(
        &path,
        vec![
            md::Command::BeginRenderPass(render_pass()),
            md::Command::ExecuteIndirect {
                buffer: id(40),
                range: md::IndirectRange::Range {
                    location: 0,
                    length: 2,
                },
            },
            md::Command::EndEncoding,
        ],
        vec![
            vec![
                md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(
                    Some(id(20)),
                )),
                indirect_mesh_threads([2, 2, 1]),
            ],
            vec![
                md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(
                    Some(id(20)),
                )),
                indirect_mesh_threads([2, 2, 1]),
            ],
        ],
    );
    let capture = Capture::load(&path, lampas_format::Verification::Complete).unwrap();
    let error = meshstage::scan_mesh_draw(&capture, 1, 2).expect_err("multiple mesh draws");
    assert!(
        format!("{error}").contains("executes 2 mesh draws"),
        "{error}"
    );
}

#[test]
fn rejects_mesh_threads_without_threadgroup_size() {
    let dir = TempDir::new("zero-unit");
    let capture = load(
        &dir,
        "zero-unit.lpcap",
        vec![md::Command::DrawMeshThreads {
            threads: [4, 4, 1],
            threads_per_object: [2, 2, 1],
            threads_per_mesh: [0, 2, 1],
        }],
    );
    let error = meshstage::scan_mesh_draw(&capture, 1, 3).expect_err("zero mesh threadgroup size");
    assert!(
        format!("{error}").contains("zero threads per mesh threadgroup"),
        "{error}"
    );
}
