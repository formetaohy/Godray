use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::ObjectId;
use lampas_metal::file::{self as metal_file, Capture};
use lampas_metal::tess;
use lampas_model::metal as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-metal-tess-{name}-{}-{sequence}",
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
struct ControlPoint {
    float4 position [[attribute(0)]];
};
struct TessVertex {
    float4 position [[position]];
};
[[patch(quad, 4)]]
vertex TessVertex tess_main(patch_control_point<ControlPoint> patch [[stage_in]],
                            float2 uv [[position_in_patch]],
                            uint patch_id [[patch_id]]) {
    TessVertex out;
    float4 a = mix(patch[0].position, patch[1].position, uv.x);
    float4 b = mix(patch[2].position, patch[3].position, uv.x);
    out.position = mix(a, b, uv.y);
    return out;
}
"#;

fn patch_draw(patch_start: u32, patch_count: u32) -> md::IndirectRenderCommand {
    patch_draw_points(patch_start, patch_count, 4)
}

fn patch_draw_points(
    patch_start: u32,
    patch_count: u32,
    control_points: u32,
) -> md::IndirectRenderCommand {
    md::IndirectRenderCommand::DrawPatches(md::PatchDrawArguments {
        control_points,
        patch_start,
        patch_count,
        patch_index_buffer: None,
        patch_index_buffer_offset: 0,
        instance_count: 1,
        base_instance: 0,
        tessellation_factor_buffer: id(7),
        tessellation_factor_buffer_offset: 0,
        tessellation_factor_buffer_instance_stride: 0,
    })
}

fn write_capture_with(
    path: &Path,
    slots: Vec<Vec<md::IndirectCommand>>,
    source: &str,
    control_points: u32,
) {
    let pipeline = md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
        vertex_function: id(2),
        fragment_function: None,
        vertex_descriptor: None,
        color_attachments: Vec::new(),
        depth_attachment_format: None,
        stencil_attachment_format: None,
        sample_count: 1,
        alpha_to_coverage_enabled: false,
        rasterization_enabled: true,
        input_primitive_topology: 0,
        support_indirect_command_buffers: true,
        color_attachment_mapping_state: 0,
        tessellation: Some(md::TessellationDesc {
            patch_type: 0,
            patch_control_point_count: Some(control_points),
            partition_mode: 0,
            max_factor: 16,
            factor_scale_enabled: false,
            factor_format: 0,
            control_point_index_type: 0,
            factor_step_function: 0,
            output_winding_order: 0,
        }),
    });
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
            id: id(10),
            created: 1,
            resource: md::ResourceDesc {
                name: "indirect".to_owned(),
                kind: md::ResourceKind::IndirectCommandBuffer(indirect),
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
                name: "tess_main".to_owned(),
            },
        },
        md::Record::RenderPipeline {
            id: id(5),
            pipeline,
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![md::Command::ExecuteIndirect {
                buffer: id(10),
                range: md::IndirectRange::Range {
                    location: 0,
                    length: 2,
                },
            }],
        },
        md::Record::IndirectCommands {
            frame: 1,
            buffer: id(10),
            slots,
        },
        md::Record::FrameEnd(1),
    ];
    metal_file::write(path, &records).unwrap();
}

fn load(dir: &TempDir, name: &str, slots: Vec<Vec<md::IndirectCommand>>) -> Capture {
    load_with(dir, name, slots, MSL, 4)
}

fn load_with(
    dir: &TempDir,
    name: &str,
    slots: Vec<Vec<md::IndirectCommand>>,
    source: &str,
    control_points: u32,
) -> Capture {
    let path = dir.path().join(name);
    write_capture_with(&path, slots, source, control_points);
    Capture::load(&path, lampas_format::Verification::Complete).unwrap()
}

const BUFFER_MSL: &str = r#"
#include <metal_stdlib>
using namespace metal;
struct TessVertex {
    float4 position [[position]];
};
[[patch(triangle, 3)]]
vertex TessVertex tess_main(device float3 *control_points [[buffer(0)]],
                            float3 bary [[position_in_patch]],
                            uint patch_id [[patch_id]]) {
    TessVertex out;
    float3 p = control_points[patch_id * 3u] * bary.x
             + control_points[patch_id * 3u + 1u] * bary.y
             + control_points[patch_id * 3u + 2u] * bary.z;
    out.position = float4(p, 1.0);
    return out;
}
"#;

fn indirect_slots(draws: Vec<md::IndirectRenderCommand>) -> Vec<Vec<md::IndirectCommand>> {
    vec![vec![
        md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(Some(id(
            5,
        )))),
        md::IndirectCommand::Render(draws[0].clone()),
    ]]
}

#[test]
fn plans_indirect_patch_draw_capture() {
    let dir = TempDir::new("plan");
    let capture = load(&dir, "plan.lpcap", indirect_slots(vec![patch_draw(2, 3)]));
    assert!(tess::is_tess_event(&capture, 1, 1));
    let plan = tess::plan_tess_capture(&capture, 1, 1).expect("plan");
    assert_eq!(plan.pipeline, id(5));
    assert_eq!(plan.patch_start, 2);
    assert_eq!(plan.patch_count, 3);
    assert_eq!(plan.patch_control_points, 4);
    let indirect = plan.indirect.expect("indirect plan");
    assert_eq!(indirect.buffer, id(10));
    assert_eq!((indirect.start, indirect.count), (0, 2));
    assert!(!indirect.inherit_pipeline_state);
    assert!(!indirect.inherit_buffers);
    assert!(
        plan.shader
            .source()
            .expect("source")
            .contains("__lampas_tess_buf")
    );
}

#[test]
fn plans_buffer_read_patch_control_point_cage() {
    let dir = TempDir::new("buffer-cage");
    let capture = load_with(
        &dir,
        "buffer-cage.lpcap",
        indirect_slots(vec![patch_draw_points(0, 1, 3)]),
        BUFFER_MSL,
        3,
    );
    let plan = tess::plan_tess_capture(&capture, 1, 1).expect("plan");
    let cage = plan.output.cage.as_ref().expect("cage");
    assert_eq!(cage.control_points, 3);
    assert!(
        plan.shader
            .source()
            .expect("source")
            .contains("control_points[metal::ulong(__lampas_tess_patch) * 3ul + 2u].z"),
        "{}",
        plan.shader.source().expect("source")
    );
}

#[test]
fn merges_indirect_range_with_multiple_patch_draws() {
    let dir = TempDir::new("multiple");
    let capture = load(
        &dir,
        "multiple.lpcap",
        vec![
            vec![
                md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(
                    Some(id(5)),
                )),
                md::IndirectCommand::Render(patch_draw(0, 1)),
            ],
            vec![
                md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(
                    Some(id(5)),
                )),
                md::IndirectCommand::Render(patch_draw(1, 1)),
            ],
        ],
    );
    assert!(tess::is_tess_event(&capture, 1, 1));
    let plan = tess::plan_tess_capture(&capture, 1, 1).expect("plan");
    assert_eq!(plan.pipeline, id(5));
    assert_eq!(plan.patch_start, 0);
    assert_eq!(plan.patch_count, 2);
    let indirect = plan.indirect.expect("indirect plan");
    assert_eq!(indirect.buffer, id(10));
    assert_eq!((indirect.start, indirect.count), (0, 2));
    assert!(
        plan.shader
            .source()
            .expect("source")
            .contains("__lampas_tess_patch < 2u")
    );
}

#[test]
fn rejects_indirect_range_with_mixed_patch_control_points() {
    let dir = TempDir::new("mixed-points");
    let mut other = patch_draw(1, 1);
    let md::IndirectRenderCommand::DrawPatches(draw) = &mut other else {
        unreachable!("patch_draw builds a DrawPatches command");
    };
    draw.control_points = 3;
    let capture = load(
        &dir,
        "mixed.lpcap",
        vec![
            vec![
                md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(
                    Some(id(5)),
                )),
                md::IndirectCommand::Render(patch_draw(0, 1)),
            ],
            vec![
                md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(
                    Some(id(5)),
                )),
                md::IndirectCommand::Render(other),
            ],
        ],
    );
    let error = tess::plan_tess_capture(&capture, 1, 1).expect_err("mixed points");
    assert!(
        format!("{error}").contains("control points"),
        "mixed control point draws must be rejected: {error}"
    );
}
