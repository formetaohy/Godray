use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_cli::session::{END_SENTINEL, run_session};
use lampas_core::ObjectId;
use lampas_direct3d::d3d11;
use lampas_model::ContentStage;
use lampas_model::direct3d11 as md;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-cli-views-{name}-{}-{sequence}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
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

fn quoted(path: &Path) -> String {
    format!("\"{}\"", path.display())
}

struct Reply {
    text: String,
    code: i32,
}

fn run_command(line: String) -> Reply {
    let mut input = line;
    input.push('\n');
    let mut output = Vec::new();
    run_session(Cursor::new(input.into_bytes()), &mut output, false).unwrap();
    let text = String::from_utf8(output).unwrap();
    let prefix = format!("{END_SENTINEL} ");
    let start = text.find(&prefix).expect("missing sentinel");
    let end = text[start + prefix.len()..]
        .find('\n')
        .map(|offset| start + prefix.len() + offset)
        .unwrap_or(text.len());
    let code = text[start + prefix.len()..end].trim().parse().unwrap();
    Reply {
        text: text[..start].to_owned(),
        code,
    }
}

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn write_capture(path: &Path) {
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 64,
                    usage: 0,
                    bind_flags: 0,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
        md::Record::View {
            id: id(10),
            view: md::View {
                resource: id(1),
                kind: md::ViewKind::RenderTarget,
                desc: md::ViewDesc::default(),
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::SetRenderTargets {
                    render_targets: vec![Some(id(10))],
                    depth_stencil: None,
                },
                md::Command::DrawInstanced {
                    vertex_count_per_instance: 3,
                    instance_count: 2,
                    start_vertex: 0,
                    start_instance: 0,
                },
            ],
        },
        md::Record::FrameEnd(1),
        md::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(1),
            data: vec![7; 64],
        },
        md::Record::ContentReuse(lampas_model::ContentReuse {
            frame: 1,
            stage: ContentStage::End,
            resource: id(1),
            source: lampas_model::ContentSource::new(1, ContentStage::Start),
        }),
        md::Record::ContentStats {
            frame: 1,
            stats: lampas_model::ContentCaptureStats {
                captured: 1,
                captured_bytes: 64,
                skipped: 1,
                skipped_bytes: 8,
                reused: 1,
                reused_bytes: 64,
            },
        },
        md::Record::Diagnostic(lampas_model::DiagnosticMessage {
            frame: Some(1),
            event: Some(2),
            recording: None,
            command: None,
            severity: lampas_model::DiagnosticSeverity::Warning,
            category: "state-getting".to_owned(),
            id: "42".to_owned(),
            message: "debug probe warning".to_owned(),
        }),
        md::Record::Fault(lampas_model::direct3d::D3dFaultReport {
            frame: Some(1),
            event: Some(2),
            operation: "DeviceRemovedEvent".to_owned(),
            reason: 0x887A_0005_u32 as i32,
            device_state: 0,
            breadcrumbs: Vec::new(),
            page_fault: None,
            debug_messages: vec![lampas_model::direct3d::D3dDebugMessage {
                frame: Some(1),
                event: Some(2),
                severity: 2,
                category: 7,
                id: 43,
                description: "fault probe warning".to_owned(),
            }],
            call_stack: lampas_core::CallStack::default(),
        }),
    ];
    d3d11::write(path, &records).unwrap();
}

#[test]
fn direct3d11_cli_exposes_unified_event_frame_and_pass_views() {
    let directory = TempDir::new("views");
    let capture = directory.path().join("capture.lcap");
    write_capture(&capture);
    let path = quoted(&capture);

    let frames = run_command(format!("frames {path}"));
    assert_eq!(frames.code, 0, "{}", frames.text);
    assert!(
        frames
            .text
            .contains("frame events passes draws dispatches submissions presents presented"),
        "{}",
        frames.text
    );
    assert!(frames.text.contains("1 2 1 1 0 1 0 -"), "{}", frames.text);

    let unused = run_command(format!("unused {path}"));
    assert_eq!(unused.code, 0, "{}", unused.text);
    assert!(
        unused.text.contains("unused frame=1 targets=1"),
        "{}",
        unused.text
    );
    assert!(
        unused
            .text
            .contains("unused resource=1 kind=buffer name=- event=2 access=write pass=2"),
        "{}",
        unused.text
    );
}

#[test]
fn direct3d11_fault_output_includes_debug_messages_and_context() {
    let directory = TempDir::new("fault");
    let capture = directory.path().join("capture.lcap");
    write_capture(&capture);
    let reply = run_command(format!("fault {}", quoted(&capture)));
    assert_eq!(reply.code, 0, "{}", reply.text);
    assert!(
        reply
            .text
            .contains("fault index=0 frame=1 operation=DeviceRemovedEvent reason=0x887a0005 description=dxgi-error-device-removed deviceState=unknown breadcrumbs=0 pageFault=false event=2"),
        "{}",
        reply.text
    );
    assert!(
        reply
            .text
            .contains("fault-debug fault=0 index=0 frame=1 event=2 severity=warning category=7 id=43 message=\"fault probe warning\""),
        "{}",
        reply.text
    );
    let diagnostics = run_command(format!("diagnostics {}", quoted(&capture)));
    assert_eq!(diagnostics.code, 0, "{}", diagnostics.text);
    assert!(
        diagnostics.text.contains(
            "diagnostic index=0 frame=1 event=2 severity=warning category=state-getting id=42 fault=0 message=\"debug probe warning\""
        ),
        "{}",
        diagnostics.text
    );
    assert!(
        diagnostics
            .text
            .contains("diagnostic-fault index=0 frame=1 event=2 operation=DeviceRemovedEvent"),
        "{}",
        diagnostics.text
    );

    let bad_severity = run_command(format!("diagnostics {} --severity loud", quoted(&capture)));
    assert_eq!(bad_severity.code, 1);
    assert!(
        bad_severity.text.contains("unknown severity \"loud\""),
        "{}",
        bad_severity.text
    );
    assert!(
        reply
            .text
            .contains("fault-context fault=0 frame=1 event=2 command=\"draw-instanced vertices 3 instances 2 first 0 first-instance 0\" renderTargets=1 depth=-"),
        "{}",
        reply.text
    );
}

fn write_flow_capture(path: &Path) {
    let buffer = || md::ResourceDesc {
        kind: md::ResourceKind::Buffer(md::BufferDesc {
            byte_width: 64,
            usage: 0,
            bind_flags: 0,
            cpu_access_flags: 0,
            misc_flags: 0,
            structure_byte_stride: 0,
        }),
        initial: None,
    };
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: buffer(),
        },
        md::Record::Resource {
            id: id(2),
            resource: buffer(),
        },
        md::Record::View {
            id: id(10),
            view: md::View {
                resource: id(1),
                kind: md::ViewKind::RenderTarget,
                desc: md::ViewDesc::default(),
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::ClearRenderTargetView {
                    view: id(10),
                    color: [0.0; 4],
                },
                md::Command::CopyResource {
                    destination: id(2),
                    source: id(1),
                },
                md::Command::CopyResource {
                    destination: id(1),
                    source: id(2),
                },
            ],
        },
        md::Record::FrameEnd(1),
    ];
    d3d11::write(path, &records).unwrap();
}

#[test]
fn direct3d11_flow_traces_producers_and_consumers() {
    let directory = TempDir::new("flow");
    let capture = directory.path().join("capture.lcap");
    write_flow_capture(&capture);
    let path = quoted(&capture);

    let text = run_command(format!("flow {path} 3"));
    assert_eq!(text.code, 0, "{}", text.text);
    assert!(
        text.text.contains("flow frame=1 event=3 kind=copy"),
        "{}",
        text.text
    );
    assert!(text.text.contains("upstream 2"), "{}", text.text);
    assert!(
        text.text
            .contains("edge from=2 to=3 depth=1 resource=2 kind=buffer name=- access=read"),
        "{}",
        text.text
    );
    assert!(
        text.text
            .contains("edge from=1 to=2 depth=2 resource=1 kind=buffer name=- access=read"),
        "{}",
        text.text
    );
    assert!(text.text.contains("downstream 0"), "{}", text.text);

    let missing = run_command(format!("flow {path} 99"));
    assert_eq!(missing.code, 1);
    assert!(missing.text.contains("has no event 99"), "{}", missing.text);

    let unknown = run_command(format!("flow {path} --resource 99"));
    assert_eq!(unknown.code, 1);
    assert!(
        unknown.text.contains("has no resource 99"),
        "{}",
        unknown.text
    );
    let dynamic_flow = run_command(format!("flow {path} 3 --dynamic"));
    assert_eq!(dynamic_flow.code, 0, "{}", dynamic_flow.text);
    assert_eq!(dynamic_flow.text, text.text);
    let dynamic_usage = run_command(format!("usage {path} 1 --dynamic"));
    assert_eq!(dynamic_usage.code, 0, "{}", dynamic_usage.text);
    assert!(
        dynamic_usage
            .text
            .lines()
            .any(|line| line.starts_with("3 write")),
        "{}",
        dynamic_usage.text
    );
}

fn write_sync_capture(path: &Path) {
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 64,
                    usage: 0,
                    bind_flags: 0,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: vec![
                md::Command::TiledResourceBarrier {
                    before: Some(id(1)),
                    after: None,
                },
                md::Command::DrawInstanced {
                    vertex_count_per_instance: 3,
                    instance_count: 1,
                    start_vertex: 0,
                    start_instance: 0,
                },
            ],
        },
        md::Record::FrameEnd(1),
    ];
    d3d11::write(path, &records).unwrap();
}

#[test]
fn direct3d11_sync_reports_tiled_barriers_with_filters() {
    let directory = TempDir::new("sync");
    let capture = directory.path().join("capture.lcap");
    write_sync_capture(&capture);
    let path = quoted(&capture);

    let text = run_command(format!("sync {path}"));
    assert_eq!(text.code, 0, "{}", text.text);
    assert!(
        text.text.contains("sync frame=1 operations=1"),
        "{}",
        text.text
    );
    assert!(
        text.text
            .contains("op event=1 kind=tiled-resource-barrier resource=1"),
        "{}",
        text.text
    );
    assert!(
        text.text.contains("detail=\"before=1 after=none\""),
        "{}",
        text.text
    );

    let bad_range = run_command(format!("sync {path} --from 3 --to 1"));
    assert_eq!(bad_range.code, 1);
    assert!(
        bad_range
            .text
            .contains("event range start 3 is after end 1"),
        "{}",
        bad_range.text
    );
}

#[test]
fn direct3d11_memory_cli_reports_footprints_and_limits() {
    let directory = TempDir::new("memory");
    let capture = directory.path().join("capture.lcap");
    let records = vec![
        md::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md::Record::Device(md::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
            feature_level: 0xb000,
        }),
        md::Record::Resource {
            id: id(1),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Buffer(md::BufferDesc {
                    byte_width: 64,
                    usage: 0,
                    bind_flags: 0,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    structure_byte_stride: 0,
                }),
                initial: None,
            },
        },
        md::Record::Resource {
            id: id(2),
            resource: md::ResourceDesc {
                kind: md::ResourceKind::Texture2D(md::Texture2DDesc {
                    width: 4,
                    height: 4,
                    mip_levels: 1,
                    array_size: 1,
                    format: 28,
                    sample_count: 1,
                    sample_quality: 0,
                    usage: 0,
                    bind_flags: 0,
                    cpu_access_flags: 0,
                    misc_flags: 0,
                    layout: 0,
                }),
                initial: None,
            },
        },
        md::Record::FrameBegin(1),
        md::Record::Commands {
            frame: 1,
            commands: Vec::new(),
        },
        md::Record::FrameEnd(1),
    ];
    d3d11::write(&capture, &records).unwrap();
    let path = quoted(&capture);

    let text = run_command(format!("memory {path}"));
    assert_eq!(text.code, 0, "{}", text.text);
    assert!(
        text.text.contains("memory frame=1 resources=2 bytes=128B"),
        "{}",
        text.text
    );
    assert!(
        text.text
            .contains("resource 1 kind=buffer name=- bytes=64B placement=committed"),
        "{}",
        text.text
    );
    assert!(
        text.text.contains(
            "resource 2 kind=texture name=- bytes=64B format=R8G8B8A8_UNORM extent=4x4x1 placement=committed"
        ),
        "{}",
        text.text
    );

    let missing = run_command(format!("memory {path} --frame 9"));
    assert_eq!(missing.code, 1);
    assert!(
        missing.text.contains("frame 9 is missing"),
        "{}",
        missing.text
    );
}

#[test]
fn vulkan_memory_cli_reports_allocations_placements() {
    use lampas_format::{ChunkSpool, Section, SectionKind, SpoolTarget};
    use lampas_model::Record as VkRecord;
    use lampas_model::vulkan::{Buffer, Memory, MemoryBinding, Object as VkObject};

    let directory = TempDir::new("memory-vulkan");
    let capture = directory.path().join("capture.lcap");
    let target = SpoolTarget::beside(&capture);
    let mut objects = ChunkSpool::new(&target);
    let environment = VkRecord::CaptureEnvironment(lampas_core::CaptureEnvironment::current());
    objects
        .push(
            environment.chunk_id(),
            environment.category(),
            &environment.encode().unwrap(),
        )
        .unwrap();
    for record in [
        VkRecord::ObjectCreated {
            id: id(10),
            device: None,
            name: "main".to_owned(),
            object: Box::new(VkObject::Memory(Memory {
                allocation_size: 4096,
                memory_type_index: 0,
                dedicated: None,
                external: None,
                device_address_alignment: None,
                allocation_flags: 0,
                device_mask: 0,
            })),
        },
        VkRecord::ObjectCreated {
            id: id(20),
            device: None,
            name: "vbo".to_owned(),
            object: Box::new(VkObject::Buffer(Buffer {
                size: 256,
                usage: 0,
                usage_flags2: false,
                flags: 0,
                sharing_mode: 0,
                queue_families: Vec::new(),
                external_handle_types: 0,
                device_address_alignment: None,
                memory: MemoryBinding {
                    memory: Some(id(10)),
                    offset: 64,
                    size: 512,
                },
                memory_group: None,
                video_profiles: Vec::new(),
            })),
        },
    ] {
        objects
            .push(
                record.chunk_id(),
                record.category(),
                &record.encode().unwrap(),
            )
            .unwrap();
    }
    let contents = ChunkSpool::new(&target);
    let recordings = ChunkSpool::new(&target);
    let mut frames = ChunkSpool::new(&target);
    for record in [VkRecord::FrameBegin(1), VkRecord::FrameEnd(1)] {
        frames
            .push(
                record.chunk_id(),
                record.category(),
                &record.encode().unwrap(),
            )
            .unwrap();
    }
    lampas_format::write(
        &capture,
        lampas_core::GraphicsApi::Vulkan,
        &[
            Section {
                kind: SectionKind::Objects,
                spool: &objects,
            },
            Section {
                kind: SectionKind::Contents,
                spool: &contents,
            },
            Section {
                kind: SectionKind::Recordings,
                spool: &recordings,
            },
            Section {
                kind: SectionKind::Frames,
                spool: &frames,
            },
        ],
    )
    .unwrap();
    let path = quoted(&capture);

    let text = run_command(format!("memory {path}"));
    assert_eq!(text.code, 0, "{}", text.text);
    assert!(
        text.text.contains(
            "memory frame=1 resources=1 bytes=512B allocations=1 allocated=4KiB occupied=512B aliased=0B"
        ),
        "{}",
        text.text
    );
    assert!(
        text.text.contains(
            "allocation 10 kind=memory name=main bytes=4KiB memoryType=0 placed=1 assigned=512B occupied=512B aliased=0B unlocated=0 unlocated_bytes=0B"
        ),
        "{}",
        text.text
    );
    assert!(
        text.text.contains(
            "resource 20 kind=buffer name=vbo bytes=512B placement=allocated heap=10 offset=64"
        ),
        "{}",
        text.text
    );
}

#[test]
fn audit_command_reports_faults_diagnostics_and_unused_targets() {
    let directory = TempDir::new("audit");
    let capture = directory.path().join("capture.lcap");
    write_capture(&capture);
    let path = quoted(&capture);

    let errors = run_command(format!("audit {path} --severity error"));
    assert_eq!(errors.code, 0, "{}", errors.text);
    assert!(
        errors
            .text
            .starts_with("audit frame=1 findings=1 critical=1 error=0 warning=0 info=0\n"),
        "{}",
        errors.text
    );
    assert!(
        !errors.text.contains("category=diagnostic"),
        "{}",
        errors.text
    );

    let failed = run_command(format!("audit {path} --fail-on warning"));
    assert_eq!(failed.code, 3, "{}", failed.text);
    assert!(
        failed.text.contains("audit frame=1 findings=3"),
        "{}",
        failed.text
    );
    assert!(
        failed
            .text
            .contains("error: audit found 3 finding(s) at or above warning"),
        "{}",
        failed.text
    );
    let narrowed = run_command(format!(
        "audit {path} --severity critical --fail-on warning"
    ));
    assert_eq!(narrowed.code, 3, "{}", narrowed.text);
    assert!(
        narrowed
            .text
            .starts_with("audit frame=1 findings=1 critical=1"),
        "{}",
        narrowed.text
    );
    assert!(
        narrowed
            .text
            .contains("error: audit found 3 finding(s) at or above warning"),
        "{}",
        narrowed.text
    );
}

fn write_vulkan_state_capture(path: &Path, base: u32, dispatch_x: u32) {
    use lampas_format::{ChunkSpool, Section, SectionKind, SpoolTarget, ids};
    use lampas_model::Record as VkRecord;
    use lampas_model::vulkan::command::tag;
    use lampas_model::vulkan::{
        ComputePipeline, Object as VkObject, PipelineStage, Recording, RecordingBegin, Shader,
        Specialization, Submission, SubmissionKind,
    };
    use lampas_model::{CommandBlockEncoder, CommandRun};

    let target = SpoolTarget::beside(path);
    let mut objects = ChunkSpool::new(&target);
    let environment = VkRecord::CaptureEnvironment(lampas_core::CaptureEnvironment::current());
    objects
        .push(
            environment.chunk_id(),
            environment.category(),
            &environment.encode().unwrap(),
        )
        .unwrap();
    let pipeline = id(base + 10);
    let module = id(base + 11);
    for record in [
        VkRecord::Queue(lampas_model::vulkan::QueueInfo {
            id: 0,
            device: 0,
            family: 0,
            index: 0,
        }),
        VkRecord::ObjectCreated {
            id: module,
            device: None,
            name: "shadow".to_owned(),
            object: Box::new(VkObject::Shader(Shader { code: vec![0; 4] })),
        },
        VkRecord::ObjectCreated {
            id: pipeline,
            device: None,
            name: "shadow-pipeline".to_owned(),
            object: Box::new(VkObject::ComputePipeline(ComputePipeline {
                layout: lampas_core::ObjectId::NONE,
                stage: PipelineStage {
                    stage: 20,
                    module,
                    entry_point: "main".to_owned(),
                    specialization: Specialization::default(),
                    mappings: Vec::new(),
                    node: None,
                },
                flags: 0,
                flags2: 0,
                indirect: None,
                subpass_shading: None,
                binaries: Vec::new(),
            })),
        },
    ] {
        objects
            .push(
                record.chunk_id(),
                record.category(),
                &record.encode().unwrap(),
            )
            .unwrap();
    }
    let contents = ChunkSpool::new(&target);
    let recording = base + 2;
    let mut recordings = ChunkSpool::new(&target);
    recordings
        .push(
            ids::COMMAND_BUFFER,
            lampas_format::Category::Command,
            &VkRecord::CommandBuffer {
                id: id(2),
                recording,
                level: 0,
                begin: RecordingBegin::default(),
            }
            .encode()
            .unwrap(),
        )
        .unwrap();
    let mut encoder = CommandBlockEncoder::new(recording);
    encoder.emit(|writer| {
        writer.u8(tag::BIND_PIPELINE);
        writer.u32(1);
        writer.u32(pipeline.raw());
    });
    encoder.emit(|writer| {
        writer.u8(tag::DISPATCH);
        writer.u32(dispatch_x);
        writer.u32(1);
        writer.u32(1);
    });
    recordings
        .push(
            ids::COMMAND,
            lampas_format::Category::Command,
            &encoder.finish(),
        )
        .unwrap();
    recordings
        .push(
            ids::COMMAND_INDEX,
            lampas_format::Category::Command,
            &VkRecord::CommandIndex {
                runs: vec![CommandRun {
                    recording,
                    offset: 0,
                    commands: 2,
                }],
            }
            .encode()
            .unwrap(),
        )
        .unwrap();
    let mut frames = ChunkSpool::new(&target);
    for record in [
        VkRecord::FrameBegin(1),
        VkRecord::Submit(Submission {
            sequence: 1,
            queue: 0,
            frame_index: 1,
            descriptor_sequence: 0,
            kind: SubmissionKind::Submit,
            command_buffer_device_masks: Vec::new(),
            command_buffers: vec![Recording {
                buffer: id(2),
                recording,
            }],
            waits: Vec::new(),
            signals: Vec::new(),
            fence: lampas_core::ObjectId::NONE,
            counter_pass_index: None,
        }),
        VkRecord::FrameEnd(1),
    ] {
        frames
            .push(
                record.chunk_id(),
                record.category(),
                &record.encode().unwrap(),
            )
            .unwrap();
    }
    lampas_format::write(
        path,
        lampas_core::GraphicsApi::Vulkan,
        &[
            Section {
                kind: SectionKind::Objects,
                spool: &objects,
            },
            Section {
                kind: SectionKind::Contents,
                spool: &contents,
            },
            Section {
                kind: SectionKind::Recordings,
                spool: &recordings,
            },
            Section {
                kind: SectionKind::Frames,
                spool: &frames,
            },
        ],
    )
    .unwrap();
}

#[test]
fn vulkan_state_diff_normalizes_independent_capture_identity() {
    let directory = TempDir::new("state-diff-vulkan");
    let left = directory.path().join("left.lcap");
    let right = directory.path().join("right.lcap");
    let other = directory.path().join("other.lcap");
    write_vulkan_state_capture(&left, 0, 1);
    write_vulkan_state_capture(&right, 100, 1);
    write_vulkan_state_capture(&other, 0, 2);
    let left = quoted(&left);
    let other = quoted(&other);

    let events = run_command(format!("events {left}"));
    assert_eq!(events.code, 0, "{}", events.text);
    let event = events
        .text
        .lines()
        .filter(|line| line.contains(" dispatch "))
        .filter_map(|line| line.split_whitespace().next()?.parse::<u32>().ok())
        .next()
        .unwrap_or_else(|| panic!("dispatch event in {}", events.text));

    let different = run_command(format!(
        "state-diff {left} {event} {event} --right-capture {other}"
    ));
    assert_eq!(different.code, 0, "{}", different.text);
    assert!(
        different.text.starts_with("state-diff identical=0"),
        "{}",
        different.text
    );
    assert!(
        different
            .text
            .contains("difference category=state field=command"),
        "{}",
        different.text
    );

    let failed = run_command(format!(
        "state-diff {left} {event} {event} --right-capture {other} --fail-on-difference"
    ));
    assert_eq!(failed.code, 3, "{}", failed.text);
}
