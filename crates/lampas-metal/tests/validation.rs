use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::{Architecture, CaptureEnvironment, ObjectId, OperatingSystem};
use lampas_format::Verification;
use lampas_metal::ValidationReport;
use lampas_metal::file::{self, Capture};
use lampas_metal::validation::{validate_frame, validation_text};
use lampas_model::metal as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-metal-validation-{name}-{}-{sequence}",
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

fn texture_desc() -> md::TextureDesc {
    md::TextureDesc {
        texture_type: 2,
        pixel_format: 70,
        width: 4,
        height: 4,
        depth: 1,
        mipmap_level_count: 1,
        sample_count: 1,
        array_length: 1,
        usage: 5,
        options: 0,
    }
}

fn render_pass() -> md::RenderPassDesc {
    md::RenderPassDesc {
        color_attachments: vec![Some(md::RenderPassAttachment {
            texture: id(2),
            level: 0,
            slice: 0,
            depth_plane: 0,
            load_action: 2,
            store_action: 1,
            clear_color: [0.0, 0.25, 0.5, 1.0],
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
    }
}

fn valid_commands() -> Vec<md::Command> {
    vec![
        md::Command::SetArgumentTableState {
            table: id(24),
            state: md::ArgumentTableState {
                buffers: vec![
                    (0, md::ArgumentBufferBinding::Resource { resource: id(22) }),
                    (1, md::ArgumentBufferBinding::Resource { resource: id(20) }),
                    (2, md::ArgumentBufferBinding::Resource { resource: id(21) }),
                    (3, md::ArgumentBufferBinding::Resource { resource: id(1) }),
                ],
                textures: Vec::new(),
                samplers: Vec::new(),
            },
        },
        md::Command::BeginRenderPass(render_pass()),
        md::Command::SetRenderPipelineState(Some(id(12))),
        md::Command::SetRenderAccelerationStructure {
            stage: md::RENDER_STAGE_VERTEX,
            index: 0,
            acceleration_structure: Some(id(22)),
        },
        md::Command::SetRenderVisibleFunctionTable {
            stage: md::RENDER_STAGE_FRAGMENT,
            index: 1,
            table: Some(id(20)),
        },
        md::Command::SetRenderIntersectionFunctionTable {
            stage: md::RENDER_STAGE_TILE,
            index: 2,
            table: Some(id(21)),
        },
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
        md::Command::BeginCompute,
        md::Command::SetComputePipelineState(Some(id(13))),
        md::Command::SetComputeAccelerationStructure {
            index: 0,
            acceleration_structure: Some(id(22)),
        },
        md::Command::SetComputeVisibleFunctionTable {
            index: 1,
            table: Some(id(20)),
        },
        md::Command::SetComputeIntersectionFunctionTable {
            index: 2,
            table: Some(id(21)),
        },
        md::Command::DispatchThreadgroups {
            groups: [1, 2, 3],
            threads_per_threadgroup: [4, 1, 1],
        },
        md::Command::EndEncoding,
    ]
}

fn records() -> Vec<md::Record> {
    vec![
        md::Record::CaptureEnvironment(CaptureEnvironment {
            os: OperatingSystem::MacOs,
            architecture: Architecture::AArch64,
            machine: Some("studio".to_owned()),
            device: None,
        }),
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
            id: id(1),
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
            id: id(2),
            created: 1,
            resource: md::ResourceDesc {
                name: "image".to_owned(),
                kind: md::ResourceKind::Texture(texture_desc()),
            },
        },
        md::Record::Library {
            id: id(10),
            library: md::Library {
                source: true,
                data: b"vertex float4 v() { return float4(1); }".to_vec(),
                library_type: 0,
                install_name: None,
                dynamic_libraries: Vec::new(),
                compile_options: md::CompileOptions {
                    language_version: Some((3 << 16) | 1),
                    preprocessor_macros: vec![md::PreprocessorMacro {
                        name: "FEATURE".to_owned(),
                        value: md::PreprocessorMacroValue::Number("7".to_owned()),
                    }],
                },
            },
        },
        md::Record::Function {
            id: id(11),
            function: md::Function {
                library: id(10),
                name: "v".to_owned(),
            },
        },
        md::Record::RenderPipeline {
            id: id(12),
            pipeline: md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
                vertex_function: id(11),
                fragment_function: None,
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
            }),
        },
        md::Record::ComputePipeline {
            id: id(13),
            desc: md::ComputePipelineDesc { function: id(11) },
        },
        md::Record::FunctionHandle {
            id: id(14),
            handle: md::FunctionHandle::RenderPipelineName {
                pipeline: id(12),
                name: "v".to_owned(),
                stage: md::RENDER_STAGE_VERTEX,
            },
        },
        md::Record::Resource {
            id: id(20),
            created: 1,
            resource: md::ResourceDesc {
                name: "visible".to_owned(),
                kind: md::ResourceKind::VisibleFunctionTable(md::FunctionTableDesc {
                    pipeline: id(12),
                    stage: md::RENDER_STAGE_VERTEX,
                    function_count: 2,
                }),
            },
        },
        md::Record::Resource {
            id: id(21),
            created: 1,
            resource: md::ResourceDesc {
                name: "intersection".to_owned(),
                kind: md::ResourceKind::IntersectionFunctionTable(md::FunctionTableDesc {
                    pipeline: id(12),
                    stage: md::RENDER_STAGE_FRAGMENT,
                    function_count: 2,
                }),
            },
        },
        md::Record::Resource {
            id: id(22),
            created: 1,
            resource: md::ResourceDesc {
                name: "acceleration".to_owned(),
                kind: md::ResourceKind::AccelerationStructure(md::AccelerationStructureDesc {
                    size: 256,
                    descriptor: None,
                }),
            },
        },
        md::Record::FunctionTableState {
            frame: 1,
            table: id(20),
            state: md::FunctionTableState::Visible {
                functions: [(0, Some(id(14))), (1, None)].into_iter().collect(),
            },
        },
        md::Record::FunctionTableState {
            frame: 1,
            table: id(21),
            state: md::FunctionTableState::Intersection {
                functions: [(0, Some(id(14)))].into_iter().collect(),
                buffers: [(
                    0,
                    md::FunctionBufferBinding {
                        buffer: Some(id(1)),
                        offset: 16,
                    },
                )]
                .into_iter()
                .collect(),
                visible_function_tables: [(0, Some(id(20)))].into_iter().collect(),
                opaque_triangles: [(0, 1)].into_iter().collect(),
                opaque_curves: [(1, 2)].into_iter().collect(),
            },
        },
        md::Record::ArgumentTable {
            id: id(24),
            desc: md::ArgumentTableDesc {
                max_buffer_bind_count: 4,
                max_texture_bind_count: 4,
                max_sampler_state_bind_count: 4,
                initialize_bindings: true,
                support_attribute_strides: true,
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: valid_commands(),
        },
        md::Record::Present {
            frame: 1,
            texture: id(2),
        },
        md::Record::FrameEnd(1),
    ]
}

fn load(dir: &TempDir) -> Capture {
    let path = dir.path().join("capture.lcap");
    file::write(&path, &records()).unwrap();
    Capture::load(&path, Verification::Complete).unwrap()
}

fn errors_for(capture: &mut Capture, commands: Vec<md::Command>) -> ValidationReport {
    capture.frames.get_mut(&1).unwrap().commands = commands;
    validate_frame(capture, 1, None)
}

fn assert_error(report: &ValidationReport, needle: &str) {
    assert!(report.errors > 0, "{report:?}");
    assert!(
        report
            .messages
            .iter()
            .any(|message| message.contains(needle)),
        "{report:?}"
    );
}

#[test]
fn metal_replay_validation_accepts_valid_frame() {
    let dir = TempDir::new("valid");
    let capture = load(&dir);
    let report = validate_frame(&capture, 1, None);
    assert_eq!(report.errors, 0);
    assert!(report.messages.is_empty(), "{report:?}");
    assert_eq!(validation_text(&report), "validation errors 0\n");

    let partial = validate_frame(&capture, 1, Some(6));
    assert_eq!(partial.errors, 0, "{partial:?}");

    let missing = validate_frame(&capture, 9, None);
    assert_error(&missing, "frame is missing");
    let outside = validate_frame(&capture, 1, Some(99));
    assert_error(&outside, "replay boundary event 99 is outside 16 commands");
    let text = validation_text(&outside);
    assert!(text.contains("validation errors 1\n"), "{text}");
    assert!(
        text.contains("validation error frame 1: replay boundary"),
        "{text}"
    );
}

#[test]
fn metal_replay_validation_reports_state_and_resource_errors() {
    let dir = TempDir::new("errors");
    let mut capture = load(&dir);

    let report = errors_for(
        &mut capture,
        vec![
            md::Command::BeginRenderPass(render_pass()),
            md::Command::DrawPrimitives(md::DrawArguments {
                primitive_type: 3,
                vertex_start: 0,
                vertex_count: 3,
                instance_count: 1,
                base_instance: 0,
            }),
            md::Command::EndEncoding,
        ],
    );
    assert_error(&report, "draw-primitives has no render pipeline bound");

    let report = errors_for(
        &mut capture,
        vec![
            md::Command::BeginRenderPass(render_pass()),
            md::Command::SetRenderPipelineState(Some(id(13))),
            md::Command::DrawPrimitives(md::DrawArguments {
                primitive_type: 3,
                vertex_start: 0,
                vertex_count: 3,
                instance_count: 1,
                base_instance: 0,
            }),
            md::Command::EndEncoding,
        ],
    );
    assert_error(&report, "render pipeline 13 does not exist");

    let report = errors_for(
        &mut capture,
        vec![
            md::Command::BeginRenderPass(render_pass()),
            md::Command::BeginBlit,
            md::Command::EndEncoding,
        ],
    );
    assert_error(&report, "encoder begins while another encoder is active");

    let report = errors_for(
        &mut capture,
        vec![
            md::Command::BeginCompute,
            md::Command::DispatchThreadgroups {
                groups: [1, 1, 1],
                threads_per_threadgroup: [1, 1, 1],
            },
            md::Command::EndEncoding,
        ],
    );
    assert_error(&report, "dispatch has no compute pipeline bound");

    let report = errors_for(&mut capture, vec![md::Command::BeginBlit]);
    assert_error(
        &report,
        "command encoder is not ended before the command buffer finishes",
    );

    let report = errors_for(
        &mut capture,
        vec![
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
            md::Command::EndEncoding,
        ],
    );
    assert_error(&report, "render pass has no attachments");

    let report = errors_for(
        &mut capture,
        vec![
            md::Command::BeginRenderPass(md::RenderPassDesc {
                visibility_result_buffer: None,
                encoder_options: 0,
                support_color_attachment_mapping: false,
                ..render_pass()
            }),
            md::Command::SetVisibilityResultMode { mode: 1, offset: 4 },
            md::Command::EndEncoding,
        ],
    );
    assert_error(&report, "visibility result offset 4 is not a multiple of 8");
    assert_error(
        &report,
        "visibility result mode is enabled without a visibility result buffer",
    );

    let report = errors_for(
        &mut capture,
        vec![
            md::Command::BeginRenderPass(render_pass()),
            md::Command::SetRenderPipelineState(Some(id(12))),
            md::Command::SetVertexBuffer {
                index: 0,
                resource: Some(id(1)),
                offset: 65,
            },
            md::Command::SetRenderVisibleFunctionTable {
                stage: md::RENDER_STAGE_VERTEX,
                index: 31,
                table: Some(id(20)),
            },
            md::Command::SetRenderIntersectionFunctionTable {
                stage: md::RENDER_STAGE_OBJECT,
                index: 2,
                table: Some(id(20)),
            },
            md::Command::EndEncoding,
        ],
    );
    assert_error(
        &report,
        "binds buffer 1 at offset 65 beyond its 64-byte length",
    );
    assert_error(
        &report,
        "visible function table slot 31 exceeds the Metal limit 30",
    );
    assert_error(&report, "render binding stage 8 is invalid");
    assert_error(&report, "resource 20 is not an intersection function table");

    let report = errors_for(
        &mut capture,
        vec![
            md::Command::SetArgumentTableState {
                table: id(24),
                state: md::ArgumentTableState {
                    buffers: vec![(0, md::ArgumentBufferBinding::Resource { resource: id(2) })],
                    textures: Vec::new(),
                    samplers: Vec::new(),
                },
            },
            md::Command::BeginRenderPass(render_pass()),
            md::Command::EndEncoding,
        ],
    );
    assert_error(
        &report,
        "argument table binds resource 2 that cannot occupy a buffer slot",
    );

    let report = errors_for(
        &mut capture,
        vec![
            md::Command::BeginRenderPass(render_pass()),
            md::Command::SetRenderPipelineState(Some(id(12))),
            md::Command::DispatchThreadsPerTile {
                threads_per_tile: [1, 1, 1],
            },
            md::Command::EndEncoding,
        ],
    );
    assert_error(
        &report,
        "render pipeline 12 is a vertex pipeline but the command requires tile",
    );
}

#[test]
fn metal_replay_validation_checks_render_pass_resolve_extent() {
    let dir = TempDir::new("resolve");
    let mut capture = load(&dir);
    let mut attachment_texture = texture_desc();
    attachment_texture.sample_count = 4;
    capture.resources.get_mut(&id(2)).unwrap().resource.kind =
        md::ResourceKind::Texture(attachment_texture);
    let resolve = md::TextureDesc {
        width: 2,
        ..texture_desc()
    };
    capture.resources.insert(
        id(3),
        file::Resource {
            id: id(3),
            created: 1,
            resource: md::ResourceDesc {
                name: "resolve".to_owned(),
                kind: md::ResourceKind::Texture(resolve),
            },
        },
    );
    let mut pass = render_pass();
    let attachment = pass.color_attachments[0].as_mut().unwrap();
    attachment.resolve_texture = Some(id(3));
    let report = validate_frame(&capture, 1, None);
    assert_eq!(report.errors, 0);
    assert!(report.messages.is_empty(), "{report:?}");

    let report = errors_for(
        &mut capture,
        vec![md::Command::BeginRenderPass(pass), md::Command::EndEncoding],
    );
    assert_error(
        &report,
        "resolve texture 3 extent does not match its attachment",
    );
}

fn render_pass_with_options(encoder_options: u32) -> md::RenderPassDesc {
    md::RenderPassDesc {
        encoder_options,
        ..render_pass()
    }
}

fn render_segment(encoder_options: u32) -> [md::Command; 5] {
    [
        md::Command::BeginRenderPass(render_pass_with_options(encoder_options)),
        md::Command::SetRenderPipelineState(Some(id(12))),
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
    ]
}

#[test]
fn metal_replay_validation_tracks_suspended_render_passes() {
    let dir = TempDir::new("suspend");
    let mut capture = load(&dir);
    let mut commands = Vec::new();
    commands.extend(render_segment(md::RENDER_ENCODER_OPTION_SUSPENDING));
    commands.extend(render_segment(
        md::RENDER_ENCODER_OPTION_RESUMING | md::RENDER_ENCODER_OPTION_SUSPENDING,
    ));
    commands.extend(render_segment(md::RENDER_ENCODER_OPTION_RESUMING));
    let report = errors_for(&mut capture, commands);
    assert_eq!(report.errors, 0, "{report:?}");

    let report = errors_for(
        &mut capture,
        vec![
            md::Command::BeginRenderPass(render_pass_with_options(4)),
            md::Command::EndEncoding,
        ],
    );
    assert_error(&report, "unknown flags");

    let report = errors_for(
        &mut capture,
        vec![
            md::Command::BeginRenderPass(render_pass_with_options(
                md::RENDER_ENCODER_OPTION_RESUMING,
            )),
            md::Command::EndEncoding,
        ],
    );
    assert_error(&report, "resuming render pass has no suspended render pass");

    let report = errors_for(
        &mut capture,
        vec![
            md::Command::BeginRenderPass(render_pass_with_options(
                md::RENDER_ENCODER_OPTION_SUSPENDING,
            )),
            md::Command::EndEncoding,
        ],
    );
    assert_error(
        &report,
        "suspended render pass is not resumed before the command buffer finishes",
    );

    let report = errors_for(
        &mut capture,
        vec![
            md::Command::BeginRenderPass(render_pass_with_options(
                md::RENDER_ENCODER_OPTION_SUSPENDING,
            )),
            md::Command::EndEncoding,
            md::Command::BeginCompute,
            md::Command::EndEncoding,
        ],
    );
    assert_error(
        &report,
        "suspended render pass was not resumed before the next encoder",
    );

    let mut mismatched = render_pass_with_options(md::RENDER_ENCODER_OPTION_RESUMING);
    mismatched.render_target_width = 2;
    let report = errors_for(
        &mut capture,
        vec![
            md::Command::BeginRenderPass(render_pass_with_options(
                md::RENDER_ENCODER_OPTION_SUSPENDING,
            )),
            md::Command::EndEncoding,
            md::Command::BeginRenderPass(mismatched),
            md::Command::EndEncoding,
        ],
    );
    assert_error(
        &report,
        "resuming render pass does not match the suspended render pass",
    );
}

fn machine_learning_capture() -> Capture {
    let dir = TempDir::new("machine-learning");
    let path = dir.path().join("machine-learning.lcap");
    let records = vec![
        md::Record::CaptureEnvironment(CaptureEnvironment::current()),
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
            id: id(1),
            created: 1,
            resource: md::ResourceDesc {
                name: "intermediates".to_owned(),
                kind: md::ResourceKind::Heap(md::HeapDesc {
                    size: 4096,
                    resource_options: 0,
                    heap_type: 1,
                    sparse_page_size: 102,
                    max_compatible_placement_sparse_page_size: 103,
                }),
            },
        },
        md::Record::Resource {
            id: id(2),
            created: 1,
            resource: md::ResourceDesc {
                name: "input".to_owned(),
                kind: md::ResourceKind::Tensor(md::TensorDesc {
                    dimensions: vec![4, 2],
                    strides: None,
                    data_type: md::TENSOR_DATA_TYPE_FLOAT16,
                    usage: md::TENSOR_USAGE_COMPUTE | md::TENSOR_USAGE_MACHINE_LEARNING,
                    resource_options: 0,
                    buffer: None,
                }),
            },
        },
        md::Record::Resource {
            id: id(3),
            created: 1,
            resource: md::ResourceDesc {
                name: "output".to_owned(),
                kind: md::ResourceKind::Tensor(md::TensorDesc {
                    dimensions: vec![2, 4],
                    strides: None,
                    data_type: md::TENSOR_DATA_TYPE_FLOAT16,
                    usage: md::TENSOR_USAGE_COMPUTE | md::TENSOR_USAGE_MACHINE_LEARNING,
                    resource_options: 0,
                    buffer: None,
                }),
            },
        },
        md::Record::Library {
            id: id(4),
            library: md::Library {
                source: true,
                data: b"kernel void ml() {}".to_vec(),
                library_type: 0,
                install_name: None,
                dynamic_libraries: Vec::new(),
                compile_options: Default::default(),
            },
        },
        md::Record::Function {
            id: id(5),
            function: md::Function {
                library: id(4),
                name: "ml".to_owned(),
            },
        },
        md::Record::MachineLearningPipeline {
            id: id(6),
            desc: md::MachineLearningPipelineDesc {
                function: id(5),
                input_dimensions: vec![md::TensorInputDimensions {
                    buffer_index: 0,
                    dimensions: vec![4, 2],
                }],
                bindings: vec![
                    md::MachineLearningBinding {
                        name: "input".to_owned(),
                        index: 0,
                        binding_type: md::BINDING_TYPE_TENSOR,
                        access: 0,
                        tensor_data_type: Some(md::TENSOR_DATA_TYPE_FLOAT16),
                        dimensions: Some(vec![4, 2]),
                    },
                    md::MachineLearningBinding {
                        name: "output".to_owned(),
                        index: 1,
                        binding_type: md::BINDING_TYPE_TENSOR,
                        access: 2,
                        tensor_data_type: Some(md::TENSOR_DATA_TYPE_FLOAT16),
                        dimensions: Some(vec![2, 4]),
                    },
                ],
                intermediates_heap_size: 2048,
            },
        },
        md::Record::ArgumentTable {
            id: id(7),
            desc: md::ArgumentTableDesc {
                max_buffer_bind_count: 4,
                max_texture_bind_count: 4,
                max_sampler_state_bind_count: 2,
                initialize_bindings: true,
                support_attribute_strides: false,
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: machine_learning_commands(),
        },
        md::Record::FrameEnd(1),
    ];
    file::write(&path, &records).unwrap();
    Capture::load(&path, Verification::Complete).unwrap()
}

fn machine_learning_commands() -> Vec<md::Command> {
    vec![
        md::Command::BeginMachineLearning,
        md::Command::SetMachineLearningPipelineState(Some(id(6))),
        md::Command::SetMachineLearningArgumentTable(Some(id(7))),
        md::Command::SetArgumentTableState {
            table: id(7),
            state: md::ArgumentTableState {
                buffers: vec![
                    (0, md::ArgumentBufferBinding::Resource { resource: id(2) }),
                    (1, md::ArgumentBufferBinding::Resource { resource: id(3) }),
                ],
                textures: Vec::new(),
                samplers: Vec::new(),
            },
        },
        md::Command::DispatchNetwork {
            intermediates_heap: id(1),
        },
        md::Command::EndEncoding,
        md::Command::BeginCompute,
        md::Command::CopyTensor {
            source: id(2),
            source_origin: vec![0, 0],
            source_dimensions: vec![4, 2],
            destination: id(3),
            destination_origin: vec![0, 0],
            destination_dimensions: vec![2, 4],
        },
        md::Command::EndEncoding,
    ]
}

#[test]
fn metal_replay_validation_accepts_machine_learning_frame() {
    let mut capture = machine_learning_capture();
    let report = validate_frame(&capture, 1, None);
    assert_eq!(report.errors, 0, "{report:?}");
    assert_eq!(validate_frame(&capture, 1, Some(5)).errors, 0);

    let mut commands = machine_learning_commands();
    commands[4] = md::Command::DispatchNetwork {
        intermediates_heap: id(99),
    };
    let report = errors_for(&mut capture, commands);
    assert_error(&report, "is not a heap");

    let mut commands = machine_learning_commands();
    commands[3] = md::Command::SetArgumentTableState {
        table: id(7),
        state: md::ArgumentTableState {
            buffers: vec![(0, md::ArgumentBufferBinding::Resource { resource: id(2) })],
            textures: Vec::new(),
            samplers: Vec::new(),
        },
    };
    let report = errors_for(&mut capture, commands);
    assert_error(&report, "has no tensor bound");

    let mut commands = machine_learning_commands();
    commands[3] = md::Command::SetArgumentTableState {
        table: id(7),
        state: md::ArgumentTableState {
            buffers: vec![
                (0, md::ArgumentBufferBinding::Resource { resource: id(3) }),
                (1, md::ArgumentBufferBinding::Resource { resource: id(3) }),
            ],
            textures: Vec::new(),
            samplers: Vec::new(),
        },
    };
    let report = errors_for(&mut capture, commands);
    assert_error(&report, "expects dimensions");

    let mut commands = machine_learning_commands();
    commands[4] = md::Command::DispatchNetwork {
        intermediates_heap: id(1),
    };
    commands[5] = md::Command::EndEncoding;
    commands[6] = md::Command::EndEncoding;
    let report = errors_for(&mut capture, commands);
    assert_error(&report, "end-encoding has no active encoder");

    let mut commands = machine_learning_commands();
    commands.insert(1, md::Command::BeginCompute);
    let report = errors_for(&mut capture, commands);
    assert_error(&report, "encoder begins while another encoder is active");

    let mut commands = machine_learning_commands();
    commands[7].clone_from(&md::Command::CopyTensor {
        source: id(2),
        source_origin: vec![0, 0],
        source_dimensions: vec![4, 1],
        destination: id(3),
        destination_origin: vec![0, 0],
        destination_dimensions: vec![2, 4],
    });
    let report = errors_for(&mut capture, commands);
    assert_error(&report, "do not match destination elements");

    let mut commands = machine_learning_commands();
    commands[1] = md::Command::SetMachineLearningPipelineState(Some(id(99)));
    let report = errors_for(&mut capture, commands);
    assert_error(&report, "machine learning pipeline 99 does not exist");

    let mut commands = machine_learning_commands();
    commands.remove(0);
    let report = errors_for(&mut capture, commands);
    assert_error(&report, "is not valid inside the current command encoder");
}

#[test]
fn metal_replay_validation_checks_metal4_attachment_views_and_barriers() {
    let dir = TempDir::new("metal4");
    let mut capture = load(&dir);
    capture.texture_views.insert(
        id(80),
        md::TextureViewDesc {
            pool: id(81),
            index: 0,
            source: md::TextureViewSource::Texture {
                texture: id(2),
                descriptor: None,
            },
        },
    );
    let mut mapping_pass = render_pass();
    mapping_pass.support_color_attachment_mapping = true;
    let report = errors_for(
        &mut capture,
        vec![
            md::Command::BeginRenderPass(mapping_pass),
            md::Command::SetRenderPipelineState(Some(id(12))),
            md::Command::SetColorAttachmentMap(Some(md::ColorAttachmentMapping {
                physical: [1, 0, 2, 3, 4, 5, 6, 7],
            })),
            md::Command::SetColorAttachmentMap(None),
            md::Command::SetColorStoreAction {
                action: 1,
                index: 0,
            },
            md::Command::SetDepthStoreAction(1),
            md::Command::SetStencilStoreAction(1),
            md::Command::Barrier(md::Barrier {
                kind: md::BARRIER_CONSUMER,
                after_stages: md::BARRIER_ALL_STAGES,
                before_stages: md::BARRIER_KNOWN_STAGES,
                visibility: 3,
            }),
            md::Command::SetArgumentTableState {
                table: id(24),
                state: md::ArgumentTableState {
                    buffers: Vec::new(),
                    textures: vec![(0, Some(id(80)))],
                    samplers: Vec::new(),
                },
            },
            md::Command::Barrier(md::Barrier {
                kind: md::BARRIER_PRODUCER,
                after_stages: 1 << 0,
                before_stages: 1 << 27,
                visibility: 1,
            }),
            md::Command::Barrier(md::Barrier {
                kind: md::BARRIER_ENCODER,
                after_stages: 1 << 1,
                before_stages: 1 << 4,
                visibility: 0,
            }),
            md::Command::EndEncoding,
        ],
    );
    assert_eq!(report.errors, 0, "{report:?}");

    let report = errors_for(
        &mut capture,
        vec![
            md::Command::BeginRenderPass(render_pass()),
            md::Command::SetColorAttachmentMap(Some(md::ColorAttachmentMapping::IDENTITY)),
            md::Command::SetColorAttachmentMap(Some(md::ColorAttachmentMapping {
                physical: [8, 1, 2, 3, 4, 5, 6, 7],
            })),
            md::Command::SetColorStoreAction {
                action: 6,
                index: 8,
            },
            md::Command::SetDepthStoreAction(6),
            md::Command::SetStencilStoreAction(6),
            md::Command::EndEncoding,
        ],
    );
    assert_error(
        &report,
        "color attachment map requires a render pass with supportColorAttachmentMapping",
    );
    assert_error(&report, "color attachment map exceeds 8 attachments");
    assert_error(&report, "color store action 6 is invalid");
    assert_error(&report, "color store action index 8 exceeds 8 attachments");
    assert_error(&report, "depth or stencil store action 6 is invalid");

    let report = errors_for(
        &mut capture,
        vec![
            md::Command::Barrier(md::Barrier {
                kind: md::BARRIER_CONSUMER,
                after_stages: 1,
                before_stages: 1,
                visibility: 0,
            }),
            md::Command::BeginCompute,
            md::Command::Barrier(md::Barrier {
                kind: 3,
                after_stages: 0,
                before_stages: 1 << 25,
                visibility: 4,
            }),
            md::Command::EndEncoding,
        ],
    );
    assert_error(&report, "barrier is not valid outside a command encoder");
    assert_error(&report, "barrier kind 3 is invalid");
    assert_error(&report, "barrier visibility options 0x4 are invalid");
    assert_error(&report, "barrier stages 0x0->0x2000000 are invalid");

    let report = errors_for(
        &mut capture,
        vec![md::Command::SetArgumentTableState {
            table: id(24),
            state: md::ArgumentTableState {
                buffers: Vec::new(),
                textures: vec![(0, Some(id(999)))],
                samplers: Vec::new(),
            },
        }],
    );
    assert_error(&report, "argument table texture references resource 999");
}

#[test]
fn metal_replay_validation_accepts_indirect_command_buffer_argument_binding() {
    let dir = TempDir::new("metal4-icb");
    let mut capture = load(&dir);
    capture.resources.insert(
        id(25),
        file::Resource {
            id: id(25),
            created: 1,
            resource: md::ResourceDesc {
                name: "icb".to_owned(),
                kind: md::ResourceKind::IndirectCommandBuffer(md::IndirectCommandBufferDesc {
                    command_types: 1,
                    inherit_pipeline_state: false,
                    inherit_buffers: false,
                    inherit_depth_stencil_state: false,
                    inherit_depth_bias: false,
                    inherit_depth_clip_mode: false,
                    inherit_cull_mode: false,
                    inherit_front_facing_winding: false,
                    inherit_triangle_fill_mode: false,
                    max_command_count: 4,
                    max_vertex_buffer_bind_count: 1,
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
                }),
            },
        },
    );
    let report = errors_for(
        &mut capture,
        vec![
            md::Command::BeginCompute,
            md::Command::SetComputePipelineState(Some(id(13))),
            md::Command::SetComputeArgumentTable(Some(id(24))),
            md::Command::SetArgumentTableState {
                table: id(24),
                state: md::ArgumentTableState {
                    buffers: vec![(0, md::ArgumentBufferBinding::Resource { resource: id(25) })],
                    textures: Vec::new(),
                    samplers: Vec::new(),
                },
            },
            md::Command::DispatchThreadgroups {
                groups: [1, 1, 1],
                threads_per_threadgroup: [1, 1, 1],
            },
            md::Command::EndEncoding,
        ],
    );
    assert_eq!(report.errors, 0, "{report:?}");
}

#[test]
fn metal_replay_validation_checks_classic_memory_barriers_fences_and_events() {
    let dir = TempDir::new("classic-sync");
    let mut capture = load(&dir);
    capture.resources.insert(
        id(90),
        file::Resource {
            id: id(90),
            created: 1,
            resource: md::ResourceDesc {
                name: "fence".to_owned(),
                kind: md::ResourceKind::Fence,
            },
        },
    );
    capture.resources.insert(
        id(91),
        file::Resource {
            id: id(91),
            created: 1,
            resource: md::ResourceDesc {
                name: "event".to_owned(),
                kind: md::ResourceKind::Event(md::EventDesc { shared: true }),
            },
        },
    );
    let report = errors_for(
        &mut capture,
        vec![
            md::Command::BeginRenderPass(render_pass()),
            md::Command::MemoryBarrier(md::MemoryBarrier {
                scope: md::BARRIER_SCOPE_BUFFERS | md::BARRIER_SCOPE_TEXTURES,
                after_stages: 2,
                before_stages: 1,
                resources: Vec::new(),
            }),
            md::Command::MemoryBarrier(md::MemoryBarrier {
                scope: 0,
                after_stages: 1,
                before_stages: 2,
                resources: vec![id(1)],
            }),
            md::Command::UpdateFence {
                fence: id(90),
                stages: Some(1),
            },
            md::Command::WaitForFence {
                fence: id(90),
                stages: Some(2),
            },
            md::Command::EndEncoding,
            md::Command::SignalEvent {
                event: id(91),
                value: 3,
            },
            md::Command::WaitEvent {
                event: id(91),
                value: 4,
            },
            md::Command::BeginCompute,
            md::Command::MemoryBarrier(md::MemoryBarrier {
                scope: md::BARRIER_SCOPE_BUFFERS,
                after_stages: 0,
                before_stages: 0,
                resources: Vec::new(),
            }),
            md::Command::UpdateFence {
                fence: id(90),
                stages: None,
            },
            md::Command::WaitForFence {
                fence: id(90),
                stages: None,
            },
            md::Command::EndEncoding,
            md::Command::BeginBlit,
            md::Command::UpdateFence {
                fence: id(90),
                stages: None,
            },
            md::Command::WaitForFence {
                fence: id(90),
                stages: None,
            },
            md::Command::EndEncoding,
        ],
    );
    assert_eq!(report.errors, 0, "{report:?}");

    let report = errors_for(
        &mut capture,
        vec![
            md::Command::MemoryBarrier(md::MemoryBarrier {
                scope: md::BARRIER_SCOPE_BUFFERS,
                after_stages: 1,
                before_stages: 1,
                resources: Vec::new(),
            }),
            md::Command::UpdateFence {
                fence: id(1),
                stages: Some(1),
            },
            md::Command::SignalEvent {
                event: id(1),
                value: 1,
            },
        ],
    );
    assert_error(
        &report,
        "memory barrier is not valid outside a render or compute encoder",
    );
    assert_error(
        &report,
        "fence command is not valid outside a command encoder",
    );
    assert_error(&report, "fence 1 is not a fence resource");
    assert_error(&report, "event 1 is not an event resource");

    let report = errors_for(
        &mut capture,
        vec![
            md::Command::BeginCompute,
            md::Command::MemoryBarrier(md::MemoryBarrier {
                scope: md::BARRIER_SCOPE_BUFFERS,
                after_stages: 1,
                before_stages: 1,
                resources: Vec::new(),
            }),
            md::Command::UpdateFence {
                fence: id(90),
                stages: Some(1),
            },
            md::Command::SignalEvent {
                event: id(91),
                value: 1,
            },
            md::Command::EndEncoding,
        ],
    );
    assert_error(
        &report,
        "compute memory barrier must not carry render stages",
    );
    assert_error(
        &report,
        "compute or blit fence command must not carry render stages",
    );
    assert_error(
        &report,
        "command buffer event command is not valid inside an encoder",
    );
}
