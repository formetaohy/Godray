use std::io::{self, BufRead, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_cli::session::{END_SENTINEL, Session, run_session};
use lampas_core::GraphicsApi;
use lampas_format::{Category, ChunkSpool, Section, SectionKind, SpoolTarget, ids};
use lampas_model::Record;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-session-test-{name}-{}-{sequence}",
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

fn write_vulkan_capture(path: &Path) {
    let target = SpoolTarget::beside(path);
    let mut objects = ChunkSpool::new(&target);
    let environment =
        lampas_model::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current());
    objects
        .push(
            environment.chunk_id(),
            environment.category(),
            &environment.encode().unwrap(),
        )
        .unwrap();
    let contents = ChunkSpool::new(&target);
    let recordings = ChunkSpool::new(&target);
    let mut frames = ChunkSpool::new(&target);
    frames
        .push(
            ids::FRAME_BEGIN,
            Category::Metadata,
            &Record::FrameBegin(1).encode().unwrap(),
        )
        .unwrap();
    frames
        .push(
            ids::FRAME_END,
            Category::Metadata,
            &Record::FrameEnd(1).encode().unwrap(),
        )
        .unwrap();
    lampas_format::write(
        path,
        GraphicsApi::Vulkan,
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

fn write_frameless_capture(path: &Path) {
    let target = SpoolTarget::beside(path);
    let mut objects = ChunkSpool::new(&target);
    let environment =
        lampas_model::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current());
    objects
        .push(
            environment.chunk_id(),
            environment.category(),
            &environment.encode().unwrap(),
        )
        .unwrap();
    objects
        .push(
            ids::WARNING,
            Category::Metadata,
            &Record::Warning("frameless".to_owned()).encode().unwrap(),
        )
        .unwrap();
    lampas_format::write(
        path,
        GraphicsApi::Vulkan,
        &[Section {
            kind: SectionKind::Objects,
            spool: &objects,
        }],
    )
    .unwrap();
}

struct Reply {
    text: String,
    code: i32,
}

fn run_lines(lines: &[String]) -> Vec<Reply> {
    let mut input = lines.join("\n");
    input.push('\n');
    let mut output = Vec::new();
    run_session(Cursor::new(input.into_bytes()), &mut output, false).unwrap();
    let text = String::from_utf8(output).unwrap();
    let prefix = format!("{END_SENTINEL} ");
    let mut replies = Vec::new();
    let mut current = String::new();
    for line in text.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix(&prefix) {
            let code = rest.trim().parse().unwrap();
            replies.push(Reply {
                text: std::mem::take(&mut current),
                code,
            });
        } else {
            current.push_str(line);
        }
    }
    replies
}

struct FailingWriter {
    attempt: usize,
}

impl Write for FailingWriter {
    fn write(&mut self, _buffer: &[u8]) -> io::Result<usize> {
        self.attempt += 1;
        Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "stub write failure",
        ))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct FailingReader;

impl Read for FailingReader {
    fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "stub read failure",
        ))
    }
}

impl BufRead for FailingReader {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "stub read failure",
        ))
    }

    fn consume(&mut self, _amount: usize) {}
}

#[test]
fn session_caches_canonical_capture_and_frames_and_unload_removes_both() {
    let dir = TempDir::new("cache");
    let capture = dir.path().join("capture.lcap");
    write_vulkan_capture(&capture);
    let mut session = Session::default();
    let first = session.load(&capture).unwrap();
    let second = session.load(&capture).unwrap();
    assert!(Rc::ptr_eq(&first, &second));
    let canonical = std::fs::canonicalize(&capture).unwrap();
    assert_eq!(session.loaded(), vec![canonical]);
    let frame = session.frame(&capture, 1).unwrap();
    let frame_again = session.frame(&capture, 1).unwrap();
    assert!(Rc::ptr_eq(&frame, &frame_again));
    assert!(session.unload(&capture));
    assert!(session.loaded().is_empty());
    assert!(!session.unload(&capture));
    assert!(!session.unload(Path::new("absent.lcap")));
    let reloaded = session.load(&capture).unwrap();
    assert!(!Rc::ptr_eq(&first, &reloaded));
    let rebuilt = session.frame(&capture, 1).unwrap();
    assert!(!Rc::ptr_eq(&frame, &rebuilt));
}

#[test]
fn session_reloads_captures_and_frames_when_the_capture_file_changes() {
    let dir = TempDir::new("mtime-cache");
    let capture = dir.path().join("capture.lcap");
    write_vulkan_capture(&capture);
    let mut session = Session::default();
    let first = session.load(&capture).unwrap();
    let frame = session.frame(&capture, 1).unwrap();
    assert!(first.borrow().warnings.is_empty());
    let warning = Record::Warning("changed on disk".to_owned());
    lampas_format::append_record(
        &capture,
        SectionKind::Objects,
        warning.chunk_id(),
        warning.category(),
        &warning.encode().unwrap(),
    )
    .unwrap();
    let second = session.load(&capture).unwrap();
    assert!(!Rc::ptr_eq(&first, &second));
    assert_eq!(second.borrow().warnings, vec!["changed on disk"]);
    let rebuilt = session.frame(&capture, 1).unwrap();
    assert!(!Rc::ptr_eq(&frame, &rebuilt));
    assert_eq!(session.load(&capture).unwrap().borrow().warnings.len(), 1);
}

#[test]
fn session_caches_direct3d_and_metal_captures_and_unload_removes_them() {
    let dir = TempDir::new("direct3d-metal-cache");
    let environment = lampas_core::CaptureEnvironment::current();
    let direct3d_path = dir.path().join("direct3d.lcap");
    lampas_direct3d::file::write(
        &direct3d_path,
        &[lampas_model::direct3d::Record::CaptureEnvironment(
            environment.clone(),
        )],
    )
    .unwrap();
    let direct3d11_path = dir.path().join("direct3d11.lcap");
    lampas_direct3d::d3d11::write(
        &direct3d11_path,
        &[lampas_model::direct3d11::Record::CaptureEnvironment(
            environment.clone(),
        )],
    )
    .unwrap();
    let metal_path = dir.path().join("metal.lcap");
    lampas_metal::file::write(
        &metal_path,
        &[lampas_model::metal::Record::CaptureEnvironment(environment)],
    )
    .unwrap();
    let mut session = Session::default();
    let direct3d = session.direct3d(&direct3d_path).unwrap();
    let direct3d_again = session.direct3d(&direct3d_path).unwrap();
    assert!(Rc::ptr_eq(&direct3d, &direct3d_again));
    let direct3d11 = session.direct3d11(&direct3d11_path).unwrap();
    let direct3d11_again = session.direct3d11(&direct3d11_path).unwrap();
    assert!(Rc::ptr_eq(&direct3d11, &direct3d11_again));
    let metal = session.metal(&metal_path).unwrap();
    let metal_again = session.metal(&metal_path).unwrap();
    assert!(Rc::ptr_eq(&metal, &metal_again));
    let mut expected = vec![
        std::fs::canonicalize(&direct3d_path).unwrap(),
        std::fs::canonicalize(&direct3d11_path).unwrap(),
        std::fs::canonicalize(&metal_path).unwrap(),
    ];
    expected.sort();
    assert_eq!(session.loaded(), expected);
    assert!(session.unload(&direct3d_path));
    assert!(session.unload(&direct3d11_path));
    assert!(session.unload(&metal_path));
    assert!(session.loaded().is_empty());
    assert!(!session.unload(&metal_path));
}

#[test]
fn session_streams_commands_recovers_from_errors_and_stops_on_exit_or_quit() {
    let dir = TempDir::new("stream");
    let spaced = dir.path().join("space capture.lcap");
    write_vulkan_capture(&spaced);
    let plain = dir.path().join("plain.lcap");
    write_vulkan_capture(&plain);
    let frameless = dir.path().join("frameless.lcap");
    write_frameless_capture(&frameless);
    let canonical_spaced = std::fs::canonicalize(&spaced).unwrap();
    let canonical_plain = std::fs::canonicalize(&plain).unwrap();
    let lines = vec![
        "# comment".to_owned(),
        String::new(),
        "loaded".to_owned(),
        format!("summary \"{}\"", spaced.display()),
        "loaded".to_owned(),
        format!("summary \"{}\"", plain.display()),
        format!("unload {}", plain.display()),
        "loaded".to_owned(),
        format!("validate \"{}\"", frameless.display()),
        "bogus-command".to_owned(),
        "summary \"unterminated".to_owned(),
        format!("unload {}", plain.display()),
        "loaded".to_owned(),
        "exit".to_owned(),
        "loaded".to_owned(),
    ];
    let replies = run_lines(&lines);
    assert_eq!(replies.len(), 11);
    assert_eq!(replies[0].code, 0);
    assert!(replies[0].text.is_empty());
    assert_eq!(replies[1].code, 0);
    assert!(
        replies[1].text.contains("api Vulkan"),
        "{}",
        replies[1].text
    );
    assert_eq!(replies[2].code, 0);
    assert!(
        replies[2]
            .text
            .contains(&canonical_spaced.display().to_string()),
        "{}",
        replies[2].text
    );
    assert_eq!(replies[3].code, 0);
    assert_eq!(replies[4].code, 0);
    assert!(replies[4].text.contains("dropped"), "{}", replies[4].text);
    assert_eq!(replies[5].code, 0);
    assert!(
        replies[5]
            .text
            .contains(&canonical_spaced.display().to_string()),
        "{}",
        replies[5].text
    );
    assert!(
        !replies[5]
            .text
            .contains(&canonical_plain.display().to_string()),
        "{}",
        replies[5].text
    );
    assert_eq!(replies[6].code, 1);
    assert!(
        replies[6].text.contains("carries no frame"),
        "{}",
        replies[6].text
    );
    assert_eq!(replies[7].code, 2);
    assert_eq!(replies[8].code, 2);
    assert!(
        replies[8].text.contains("unterminated quote"),
        "{}",
        replies[8].text
    );
    assert_eq!(replies[9].code, 0);
    assert!(replies[9].text.contains("absent"), "{}", replies[9].text);
    assert_eq!(replies[10].code, 0);
    assert!(
        replies[10]
            .text
            .contains(&canonical_spaced.display().to_string()),
        "{}",
        replies[10].text
    );
    let quit = run_lines(&["loaded".to_owned(), "quit".to_owned(), "loaded".to_owned()]);
    assert_eq!(quit.len(), 1);
}

#[test]
fn session_io_errors_stop_processing() {
    let mut writer = FailingWriter { attempt: 0 };
    let reader = Cursor::new(b"loaded\nloaded\n".to_vec());
    let result = run_session(reader, &mut writer, false);
    assert_eq!(writer.attempt, 1);
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    let mut output = Vec::new();
    let result = run_session(FailingReader, &mut output, false);
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    assert!(output.is_empty());
}

#[test]
fn vulkan_stack_reports_command_and_resource_module_offsets() {
    use lampas_core::{CallStack, StackFrame};
    use lampas_model::vulkan::command::tag;
    use lampas_model::vulkan::{
        Buffer, MemoryBinding, Object, QueueInfo, Recording, RecordingBegin, Submission,
        SubmissionKind,
    };
    use lampas_model::{CommandBlockEncoder, CommandRun};

    let dir = TempDir::new("stack");
    let capture = dir.path().join("capture.lcap");
    let target = SpoolTarget::beside(&capture);
    let mut objects = ChunkSpool::new(&target);
    let environment =
        lampas_model::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current());
    objects
        .push(
            environment.chunk_id(),
            environment.category(),
            &environment.encode().unwrap(),
        )
        .unwrap();
    objects
        .push(
            ids::OBJECT_CREATED,
            Category::Metadata,
            &Record::ObjectCreated {
                id: lampas_core::ObjectId::from_raw(1),
                device: None,
                name: "buffer".to_owned(),
                object: Box::new(Object::Buffer(Buffer {
                    size: 16,
                    usage: 0,
                    usage_flags2: false,
                    flags: 0,
                    sharing_mode: 0,
                    queue_families: Vec::new(),
                    external_handle_types: 0,
                    device_address_alignment: None,
                    memory: MemoryBinding::default(),
                    memory_group: None,
                    video_profiles: Vec::new(),
                })),
            }
            .encode()
            .unwrap(),
        )
        .unwrap();
    objects
        .push(
            ids::QUEUE,
            Category::Metadata,
            &Record::Queue(QueueInfo {
                id: 0,
                device: 0,
                family: 0,
                index: 0,
            })
            .encode()
            .unwrap(),
        )
        .unwrap();
    objects
        .push(
            ids::CALL_STACK,
            Category::Metadata,
            &Record::CallStack {
                id: 1,
                stack: CallStack {
                    frames: vec![StackFrame {
                        module: "vk-app".to_owned(),
                        offset: 0x100,
                    }],
                },
            }
            .encode()
            .unwrap(),
        )
        .unwrap();
    objects
        .push(
            ids::CALL_STACK,
            Category::Metadata,
            &Record::CallStack {
                id: 2,
                stack: CallStack {
                    frames: vec![StackFrame {
                        module: "vk-app".to_owned(),
                        offset: 0x240,
                    }],
                },
            }
            .encode()
            .unwrap(),
        )
        .unwrap();
    objects
        .push(
            ids::RESOURCE_STACK,
            Category::Metadata,
            &Record::ResourceStack {
                resource: lampas_core::ObjectId::from_raw(1),
                stack: 1,
            }
            .encode()
            .unwrap(),
        )
        .unwrap();
    objects
        .push(
            ids::COMMAND_STACK,
            Category::Metadata,
            &Record::CommandStack {
                recording: 2,
                command: 0,
                stack: 2,
            }
            .encode()
            .unwrap(),
        )
        .unwrap();
    let contents = ChunkSpool::new(&target);
    let mut recordings = ChunkSpool::new(&target);
    recordings
        .push(
            ids::COMMAND_BUFFER,
            Category::Command,
            &Record::CommandBuffer {
                id: lampas_core::ObjectId::from_raw(2),
                recording: 2,
                level: 0,
                begin: RecordingBegin::default(),
            }
            .encode()
            .unwrap(),
        )
        .unwrap();
    let mut encoder = CommandBlockEncoder::new(2);
    encoder.emit(|writer| {
        writer.u8(tag::DISPATCH);
        writer.u32(1);
        writer.u32(1);
        writer.u32(1);
    });
    recordings
        .push(ids::COMMAND, Category::Command, &encoder.finish())
        .unwrap();
    recordings
        .push(
            ids::COMMAND_INDEX,
            Category::Command,
            &Record::CommandIndex {
                runs: vec![CommandRun {
                    recording: 2,
                    offset: 0,
                    commands: 1,
                }],
            }
            .encode()
            .unwrap(),
        )
        .unwrap();
    let mut frames = ChunkSpool::new(&target);
    frames
        .push(
            ids::FRAME_BEGIN,
            Category::Metadata,
            &Record::FrameBegin(1).encode().unwrap(),
        )
        .unwrap();
    frames
        .push(
            ids::SUBMIT,
            Category::Metadata,
            &Record::Submit(Submission {
                sequence: 1,
                queue: 0,
                frame_index: 1,
                descriptor_sequence: 0,
                kind: SubmissionKind::Submit,
                command_buffer_device_masks: Vec::new(),
                command_buffers: vec![Recording {
                    buffer: lampas_core::ObjectId::from_raw(2),
                    recording: 2,
                }],
                waits: Vec::new(),
                signals: Vec::new(),
                fence: lampas_core::ObjectId::NONE,
                counter_pass_index: None,
            })
            .encode()
            .unwrap(),
        )
        .unwrap();
    frames
        .push(
            ids::FRAME_END,
            Category::Metadata,
            &Record::FrameEnd(1).encode().unwrap(),
        )
        .unwrap();
    lampas_format::write(
        &capture,
        GraphicsApi::Vulkan,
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
    let quoted = format!("\"{}\"", capture.display());
    let replies = run_lines(&[format!("stack {quoted} --event 1")]);
    assert_eq!(replies[0].code, 0, "{}", replies[0].text);
    assert!(
        replies[0].text.contains("vk-app+0x240"),
        "{}",
        replies[0].text
    );
    let replies = run_lines(&[format!("stack {quoted} --resource 1")]);
    assert_eq!(replies[0].code, 0, "{}", replies[0].text);
    assert!(
        replies[0].text.contains("vk-app+0x100"),
        "{}",
        replies[0].text
    );
}

#[test]
fn vulkan_extension_summary_pipelines_and_instrumentation_commands_report_captured_data() {
    use lampas_core::ObjectId;
    use lampas_model::vulkan::{
        ComputePipeline, Object, PhysicalDeviceInfo, PipelineBinary, PipelineBinaryProperties,
        PipelineStage, PushConstantBankProperties, ShaderInstrumentation,
        ShaderInstrumentationMetric, ShaderInstrumentationMetricBlock,
        ShaderInstrumentationProperties, ShaderInstrumentationValues,
    };

    let dir = TempDir::new("extensions");
    let capture = dir.path().join("capture.lcap");
    let target = SpoolTarget::beside(&capture);
    let mut objects = ChunkSpool::new(&target);
    let environment =
        lampas_model::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current());
    objects
        .push(
            environment.chunk_id(),
            environment.category(),
            &environment.encode().unwrap(),
        )
        .unwrap();
    let binary_id = ObjectId::from_raw(10);
    let instrumentation_id = ObjectId::from_raw(11);
    let pipeline_id = ObjectId::from_raw(12);
    for (chunk, record) in [
        (
            ids::PHYSICAL_DEVICE,
            Record::PhysicalDevice(PhysicalDeviceInfo {
                index: 0,
                name: "extension gpu".to_owned(),
                vendor_id: 1,
                device_id: 2,
                driver_version: 3,
                device_type: 2,
                api_version: 0x0042_0000,
                driver_name: "driver".to_owned(),
                driver_info: "info".to_owned(),
                memory_heaps: Vec::new(),
                memory_types: Vec::new(),
                queue_families: Vec::new(),
                noncoherent_atom: 256,
                timestamp_period: 1.0,
                device_uuid: [0; 16],
                driver_uuid: [0; 16],
                push_constant_bank: Some(PushConstantBankProperties {
                    max_graphics_push_constant_banks: 4,
                    max_compute_push_constant_banks: 2,
                    max_graphics_push_data_banks: 3,
                    max_compute_push_data_banks: 1,
                }),
                pipeline_binary: Some(PipelineBinaryProperties {
                    internal_cache: true,
                    internal_cache_control: true,
                    prefers_internal_cache: false,
                    precompiled_internal_cache: true,
                    compressed_data: true,
                }),
                shader_instrumentation: Some(ShaderInstrumentationProperties {
                    num_metrics: 1,
                    per_basic_block_granularity: true,
                }),
                shader_instrumentation_metrics: vec![ShaderInstrumentationMetric {
                    name: "cycles".to_owned(),
                    description: "shader cycles".to_owned(),
                }],
                external_compute_queue: None,
                shader_tile_image: None,
                ray_tracing_invocation_reorder: None,
                shader_split_barrier: None,
                shader_abort: None,
                ycbcr_image_mipmap_formats: Vec::new(),
                ycbcr_image_mipmaps: None,
            }),
        ),
        (
            ids::OBJECT_CREATED,
            Record::ObjectCreated {
                id: binary_id,
                device: Some(0),
                name: "binary".to_owned(),
                object: Box::new(Object::PipelineBinary(PipelineBinary {
                    key: vec![1, 2, 3, 4],
                    data: vec![5, 6, 7, 8],
                })),
            },
        ),
        (
            ids::OBJECT_CREATED,
            Record::ObjectCreated {
                id: instrumentation_id,
                device: Some(0),
                name: "instrumentation".to_owned(),
                object: Box::new(Object::ShaderInstrumentation(ShaderInstrumentation {
                    metric_count: 1,
                    metrics: vec![ShaderInstrumentationMetric {
                        name: "cycles".to_owned(),
                        description: "shader cycles".to_owned(),
                    }],
                })),
            },
        ),
        (
            ids::OBJECT_CREATED,
            Record::ObjectCreated {
                id: pipeline_id,
                device: Some(0),
                name: "pipeline".to_owned(),
                object: Box::new(Object::ComputePipeline(ComputePipeline {
                    layout: ObjectId::NONE,
                    stage: PipelineStage {
                        stage: 0x20,
                        module: ObjectId::NONE,
                        entry_point: "main".to_owned(),
                        specialization: Default::default(),
                        mappings: Vec::new(),
                        node: None,
                    },
                    flags: 0,
                    flags2: 0,
                    indirect: None,
                    subpass_shading: None,
                    binaries: vec![binary_id],
                })),
            },
        ),
        (
            ids::SHADER_INSTRUMENTATION_VALUES,
            Record::ShaderInstrumentationValues(ShaderInstrumentationValues {
                instrumentation: instrumentation_id,
                result: 5,
                flags: 1,
                metric_count: 1,
                blocks: vec![ShaderInstrumentationMetricBlock {
                    result_index: 1,
                    result_sub_index: 2,
                    stages: 0x10,
                    basic_block_index: 3,
                    counters: vec![99],
                }],
            }),
        ),
    ] {
        objects
            .push(chunk, Category::Metadata, &record.encode().unwrap())
            .unwrap();
    }
    let stats_record = Record::ContentStats {
        frame: 1,
        stats: lampas_model::ContentCaptureStats {
            captured: 2,
            captured_bytes: 64,
            skipped: 1,
            skipped_bytes: 8,
            reused: 1,
            reused_bytes: 32,
        },
    };
    objects
        .push(
            stats_record.chunk_id(),
            stats_record.category(),
            &stats_record.encode().unwrap(),
        )
        .unwrap();
    let contents = ChunkSpool::new(&target);
    let recordings = ChunkSpool::new(&target);
    let mut frames = ChunkSpool::new(&target);
    frames
        .push(
            ids::FRAME_BEGIN,
            Category::Metadata,
            &Record::FrameBegin(1).encode().unwrap(),
        )
        .unwrap();
    frames
        .push(
            ids::FRAME_END,
            Category::Metadata,
            &Record::FrameEnd(1).encode().unwrap(),
        )
        .unwrap();
    lampas_format::write(
        &capture,
        GraphicsApi::Vulkan,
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
    let quoted = format!("\"{}\"", capture.display());
    let replies = run_lines(&[
        format!("summary {quoted}"),
        format!("pipelines {quoted}"),
        format!("instrumentation {quoted}"),
        format!("summary {quoted} --json"),
        format!("validate {quoted} --json"),
        format!("instrumentation {quoted} --json"),
        format!("resources {quoted} --json"),
        format!("timing {quoted} --json"),
    ]);
    assert_eq!(replies[0].code, 0, "{}", replies[0].text);
    for expected in [
        "pushConstantBank graphicsConstants=4 computeConstants=2 graphicsData=3 computeData=1",
        "pipelineBinary internalCache=true control=true prefersInternalCache=false precompiledInternalCache=true compressed=true",
        "shaderInstrumentation numMetrics=1 perBasicBlock=true described=1",
        "instrumentationMetric index=0 name=cycles description=\"shader cycles\"",
        "contentCapture captured=2 capturedBytes=64 skipped=1 skippedBytes=8 reused=1 reusedBytes=32",
        "contentDedup blocks=0 references=0 reusedBlocks=0 rawBytes=0 storedBytes=0 savedBytes=0",
    ] {
        assert!(
            replies[0].text.contains(expected),
            "missing {expected:?} in {}",
            replies[0].text
        );
    }
    assert_eq!(replies[1].code, 0, "{}", replies[1].text);
    assert!(
        replies[1].text.contains("10 pipelineBinary key=4 data=4"),
        "{}",
        replies[1].text
    );
    assert!(
        replies[1].text.contains("binaries=binary"),
        "{}",
        replies[1].text
    );
    assert_eq!(replies[2].code, 0, "{}", replies[2].text);
    for expected in [
        "instrumentation 11 metrics=1",
        "metric 11 index=0 name=cycles description=\"shader cycles\"",
        "value index=0 instrumentation=11 result=incomplete flags=0x1 metrics=1 blocks=1",
        "value-block value=0 index=0 result=1/2 stages=FRAGMENT basicBlock=3 counters=99",
    ] {
        assert!(
            replies[2].text.contains(expected),
            "missing {expected:?} in {}",
            replies[2].text
        );
    }
    let summary: serde_json::Value = serde_json::from_str(&replies[3].text).unwrap();
    assert_eq!(replies[3].code, 0, "{}", replies[3].text);
    assert_eq!(summary["api"], "Vulkan");
    assert_eq!(summary["format_version"], 1);
    assert_eq!(summary["frame"], 1);
    assert_eq!(summary["content_capture"]["captured"], 2);
    assert_eq!(summary["content_capture"]["reused_bytes"], 32);
    assert_eq!(summary["content_dedup"]["blocks"], 0);
    let validate: serde_json::Value = serde_json::from_str(&replies[4].text).unwrap();
    assert_eq!(replies[4].code, 0, "{}", replies[4].text);
    assert_eq!(validate["valid"], true);
    assert_eq!(validate["format_version"], 1);
    assert_eq!(validate["content_capture"]["captured"], 2);
    assert_eq!(validate["content_capture"]["skipped_bytes"], 8);
    assert_eq!(validate["content_dedup"]["blocks"], 0);
    assert!(validate["content_dedup"].get("references").is_some());
    assert!(validate["content_dedup"].get("reused_blocks").is_some());

    let instrumentation: serde_json::Value = serde_json::from_str(&replies[5].text).unwrap();
    assert_eq!(replies[5].code, 0, "{}", replies[5].text);
    assert_eq!(instrumentation["frame"], 1);
    assert_eq!(instrumentation["objects"][0]["id"], 11);
    assert_eq!(instrumentation["objects"][0]["metric_count"], 1);
    assert_eq!(
        instrumentation["objects"][0]["metrics"][0]["name"],
        "cycles"
    );
    assert_eq!(instrumentation["values"][0]["instrumentation"], 11);
    assert_eq!(instrumentation["values"][0]["result"], "incomplete");
    assert_eq!(instrumentation["values"][0]["flags"], 1);
    assert_eq!(instrumentation["values"][0]["blocks"][0]["result_index"], 1);
    assert_eq!(
        instrumentation["values"][0]["blocks"][0]["counters"],
        serde_json::json!([99])
    );

    let resources: serde_json::Value = serde_json::from_str(&replies[6].text).unwrap();
    assert_eq!(replies[6].code, 0, "{}", replies[6].text);
    assert_eq!(resources["frame"], 1);
    assert!(
        resources["resources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|resource| resource["id"] == 11 && resource["kind"] == "shader_instrumentation")
    );

    let timing: serde_json::Value = serde_json::from_str(&replies[7].text).unwrap();
    assert_eq!(replies[7].code, 0, "{}", replies[7].text);
    assert_eq!(timing["frame"], 1);
    assert_eq!(timing["timestamp_frequency"], 0);
}

#[test]
fn vulkan_stats_reports_buffer_and_image_channels() {
    use lampas_core::ObjectId;
    use lampas_core::binary::Writer;
    use lampas_format::DedupBlock;
    use lampas_image::PixelFormat;
    use lampas_model::vulkan::{
        Buffer, ContentLayer, ContentSamples, ContentStage, Image, MemoryBinding, Object,
    };

    let dir = TempDir::new("stats");
    let capture = dir.path().join("capture.lcap");
    let target = SpoolTarget::beside(&capture);
    let mut objects = ChunkSpool::new(&target);
    let environment =
        lampas_model::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current());
    objects
        .push(
            environment.chunk_id(),
            environment.category(),
            &environment.encode().unwrap(),
        )
        .unwrap();
    let mut contents = ChunkSpool::new(&target);
    let buffer_id = ObjectId::from_raw(1);
    let image_id = ObjectId::from_raw(2);
    for record in [
        Record::ObjectCreated {
            id: buffer_id,
            device: None,
            name: "constants".to_owned(),
            object: Box::new(Object::Buffer(Buffer {
                size: 4,
                usage: 0,
                usage_flags2: false,
                flags: 0,
                sharing_mode: 0,
                queue_families: Vec::new(),
                external_handle_types: 0,
                device_address_alignment: None,
                memory: MemoryBinding::default(),
                memory_group: None,
                video_profiles: Vec::new(),
            })),
        },
        Record::ObjectCreated {
            id: image_id,
            device: None,
            name: String::new(),
            object: Box::new(Object::Image(Image {
                extent: [2, 2, 1],
                format: PixelFormat::R8G8B8A8Unorm.vulkan_code(),
                external_format: None,
                external_properties: None,
                migration_format: None,
                migration_sampled: false,
                mip_levels: 1,
                array_layers: 1,
                samples: 1,
                usage: 0,
                flags: 0,
                tiling: 0,
                image_type: 0,
                sharing_mode: 0,
                queue_families: Vec::new(),
                view_formats: Vec::new(),
                stencil_usage: None,
                external_handle_types: 0,
                downsample_factors: None,
                optical_flow_usage: None,
                tiling_control: None,
                compression: None,
                initial_layout: 0,
                memory: MemoryBinding::default(),
                memory_group: None,
                video_profiles: Vec::new(),
            })),
        },
    ] {
        objects
            .push(
                ids::OBJECT_CREATED,
                Category::Metadata,
                &record.encode().unwrap(),
            )
            .unwrap();
    }
    let buffer_data = vec![1_u8, 2, 2, 4];
    let buffer_block = DedupBlock::new(&buffer_data);
    let buffer_key = buffer_block.key();
    contents
        .push_dedup_block(Category::Texture, buffer_block)
        .unwrap();
    let mut manifest = Writer::new();
    ContentStage::Start.encode(&mut manifest);
    manifest.u32(0);
    manifest.u32(0);
    manifest.u8(0);
    manifest.u32(buffer_id.raw());
    manifest.u32(buffer_data.len() as u32);
    manifest.u32(1);
    manifest.bytes(&buffer_key);
    let header = Record::ContentHeader {
        resource: buffer_id,
        stage: ContentStage::Start,
        frame: 1,
    }
    .encode()
    .unwrap();
    contents
        .push(ids::CONTENT_HEADER, Category::Metadata, &header)
        .unwrap();
    contents
        .push(ids::CONTENT, Category::Texture, &manifest.finish())
        .unwrap();
    let image_data = vec![0_u8, 0, 0, 0, 255, 0, 0, 0, 0, 128, 0, 128, 0, 0, 255, 255];
    let image_block = DedupBlock::new(&image_data);
    let image_key = image_block.key();
    contents
        .push_dedup_block(Category::Texture, image_block)
        .unwrap();
    let mut manifest = Writer::new();
    ContentStage::End.encode(&mut manifest);
    manifest.u32(0);
    manifest.u32(0);
    manifest.u8(1);
    manifest.u32(image_id.raw());
    manifest.u32(PixelFormat::R8G8B8A8Unorm.vulkan_code());
    for value in [2_u32, 2, 1] {
        manifest.u32(value);
    }
    manifest.u32(1);
    ContentSamples::Single.encode(&mut manifest);
    manifest.u32(1);
    let layer = ContentLayer {
        mip_level: 0,
        array_layer: 0,
        sample: 0,
        aspect: lampas_image::ImageAspect::Color,
        row_pitch: 8,
        data: image_data.clone(),
    };
    layer.encode_header(&mut manifest, image_data.len() as u32);
    manifest.u32(1);
    manifest.bytes(&image_key);
    let header = Record::ContentHeader {
        resource: image_id,
        stage: ContentStage::End,
        frame: 1,
    }
    .encode()
    .unwrap();
    contents
        .push(ids::CONTENT_HEADER, Category::Metadata, &header)
        .unwrap();
    contents
        .push(ids::CONTENT, Category::Texture, &manifest.finish())
        .unwrap();
    let recordings = ChunkSpool::new(&target);
    let mut frames = ChunkSpool::new(&target);
    for record in [Record::FrameBegin(1), Record::FrameEnd(1)] {
        frames
            .push(
                record.chunk_id(),
                Category::Metadata,
                &record.encode().unwrap(),
            )
            .unwrap();
    }
    lampas_format::write(
        &capture,
        GraphicsApi::Vulkan,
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
    let quoted = format!("\"{}\"", capture.display());
    let dds = dir.path().join("image.dds");
    let quoted_dds = format!("\"{}\"", dds.display());
    let replies = run_lines(&[
        format!("stats {quoted} --resource 1 --stage start"),
        format!("stats {quoted} --resource 2"),
        format!("stats {quoted} --resource 1 --stage start --slice 0"),
        format!("content {quoted} --resource 2 --out {quoted_dds}"),
        format!("texel {quoted} --resource 2 --x 1 --y 0 --json"),
        format!("texel {quoted} --resource 2 --region 0 0 2 2"),
        format!("texel {quoted} --resource 1 --stage start --x 0 --y 0"),
    ]);
    assert_eq!(replies[0].code, 0, "{}", replies[0].text);
    assert_eq!(
        replies[0].text,
        "resource 1 buffer constants stage=start bytes=4B\nmin=1 max=4 mean=2.25 nonzero=4 distinct=3\n"
    );
    assert_eq!(replies[1].code, 0, "{}", replies[1].text);
    for expected in [
        "resource 2 image - stage=end format=VK_FORMAT_R8G8B8A8_UNORM aspect=color extent=2x2x1 mip=0 layer=0 sample=0",
        "pixels=4 nonzeroPixels=3 bounds=0,0,0..1,1,0",
        "channel r min=0 max=1 mean=0.25 nonzero=1 nan=0 posInf=0 negInf=0",
        "channel g min=0 max=0.501961 mean=0.12549 nonzero=1 nan=0 posInf=0 negInf=0",
        "channel a min=0 max=1 mean=0.37549 nonzero=2 nan=0 posInf=0 negInf=0",
        "channel b min=0 max=1 mean=0.25 nonzero=1 nan=0 posInf=0 negInf=0",
    ] {
        assert!(
            replies[1].text.contains(expected),
            "missing {expected:?} in {}",
            replies[1].text
        );
    }
    assert_eq!(replies[2].code, 1, "{}", replies[2].text);
    assert!(
        replies[2]
            .text
            .contains("is a buffer and has no subresources"),
        "{}",
        replies[2].text
    );
    assert_eq!(replies[3].code, 0, "{}", replies[3].text);
    assert!(replies[3].text.contains("dds"), "{}", replies[3].text);
    let bytes = std::fs::read(&dds).unwrap();
    assert_eq!(bytes.len(), 148 + 16);
    assert_eq!(&bytes[..4], b"DDS ");
    assert_eq!(u32::from_le_bytes(bytes[128..132].try_into().unwrap()), 28);
    assert_eq!(
        &bytes[148..],
        &[0_u8, 0, 0, 0, 255, 0, 0, 0, 0, 128, 0, 128, 0, 0, 255, 255]
    );
    assert_eq!(replies[4].code, 0, "{}", replies[4].text);
    let parsed: serde_json::Value = serde_json::from_str(&replies[4].text).unwrap();
    assert_eq!(parsed["resource"], 2);
    assert_eq!(parsed["kind"], "image");
    assert_eq!(parsed["samples"][0]["x"], 1);
    assert_eq!(parsed["samples"][0]["y"], 0);
    assert_eq!(parsed["samples"][0]["channels"], 4);
    assert_eq!(parsed["samples"][0]["bytes"], "ff000000");
    assert_eq!(parsed["samples"][0]["value"][0], 1.0);
    assert_eq!(replies[5].code, 0, "{}", replies[5].text);
    assert!(replies[5].text.contains("samples=4"), "{}", replies[5].text);
    assert!(
        replies[5]
            .text
            .contains("sample x=0 y=1 channels=4 value=(0,0.5,0,0.5) bytes=00800080"),
        "{}",
        replies[5].text
    );
    assert_eq!(replies[6].code, 1, "{}", replies[6].text);
    assert!(
        replies[6]
            .text
            .contains("Vulkan resource 1 is not an image and has no texels"),
        "{}",
        replies[6].text
    );
}

fn write_vulkan_texture_capture(path: &Path, format: u32, data: &[u8]) {
    use lampas_core::ObjectId;
    use lampas_core::binary::Writer;
    use lampas_format::DedupBlock;
    use lampas_model::vulkan::{
        ContentLayer, ContentSamples, ContentStage, Image, MemoryBinding, Object,
    };
    let target = SpoolTarget::beside(path);
    let mut objects = ChunkSpool::new(&target);
    let environment = Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current());
    objects
        .push(
            environment.chunk_id(),
            environment.category(),
            &environment.encode().unwrap(),
        )
        .unwrap();
    let image_id = ObjectId::from_raw(1);
    let record = Record::ObjectCreated {
        id: image_id,
        device: None,
        name: "texture".to_owned(),
        object: Box::new(Object::Image(Image {
            extent: [2, 2, 1],
            format,
            external_format: None,
            external_properties: None,
            migration_format: None,
            migration_sampled: false,
            mip_levels: 1,
            array_layers: 1,
            samples: 1,
            usage: 0,
            flags: 0,
            tiling: 0,
            image_type: 0,
            sharing_mode: 0,
            queue_families: Vec::new(),
            view_formats: Vec::new(),
            stencil_usage: None,
            external_handle_types: 0,
            downsample_factors: None,
            optical_flow_usage: None,
            tiling_control: None,
            compression: None,
            initial_layout: 0,
            memory: MemoryBinding::default(),
            memory_group: None,
            video_profiles: Vec::new(),
        })),
    };
    objects
        .push(
            ids::OBJECT_CREATED,
            Category::Metadata,
            &record.encode().unwrap(),
        )
        .unwrap();
    let mut contents = ChunkSpool::new(&target);
    let block = DedupBlock::new(data);
    let key = block.key();
    contents.push_dedup_block(Category::Texture, block).unwrap();
    let mut manifest = Writer::new();
    ContentStage::End.encode(&mut manifest);
    manifest.u32(0);
    manifest.u32(0);
    manifest.u8(1);
    manifest.u32(image_id.raw());
    manifest.u32(format);
    for value in [2_u32, 2, 1] {
        manifest.u32(value);
    }
    manifest.u32(1);
    ContentSamples::Single.encode(&mut manifest);
    manifest.u32(1);
    let layer = ContentLayer {
        mip_level: 0,
        array_layer: 0,
        sample: 0,
        aspect: lampas_image::ImageAspect::Color,
        row_pitch: 8,
        data: data.to_vec(),
    };
    layer.encode_header(&mut manifest, data.len() as u32);
    manifest.u32(1);
    manifest.bytes(&key);
    let header = Record::ContentHeader {
        resource: image_id,
        stage: ContentStage::End,
        frame: 1,
    }
    .encode()
    .unwrap();
    contents
        .push(ids::CONTENT_HEADER, Category::Metadata, &header)
        .unwrap();
    contents
        .push(ids::CONTENT, Category::Texture, &manifest.finish())
        .unwrap();
    let recordings = ChunkSpool::new(&target);
    let mut frames = ChunkSpool::new(&target);
    for record in [Record::FrameBegin(1), Record::FrameEnd(1)] {
        frames
            .push(
                record.chunk_id(),
                Category::Metadata,
                &record.encode().unwrap(),
            )
            .unwrap();
    }
    lampas_format::write(
        path,
        GraphicsApi::Vulkan,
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
fn vulkan_content_diff_reports_image_metrics_and_tolerance() {
    let directory = TempDir::new("content-image");
    let left = directory.path().join("left.lcap");
    let right = directory.path().join("right.lcap");
    let format = lampas_image::PixelFormat::R8G8B8A8Unorm.vulkan_code();
    let left_data = [
        10u8, 20, 30, 255, 40, 50, 60, 255, 0, 0, 0, 255, 0, 0, 0, 255,
    ];
    let right_data = [
        11u8, 20, 30, 255, 40, 50, 60, 255, 0, 0, 0, 255, 0, 0, 0, 255,
    ];
    write_vulkan_texture_capture(&left, format, &left_data);
    write_vulkan_texture_capture(&right, format, &right_data);
    let quoted_left = format!("\"{}\"", left.display());
    let quoted_right = format!("\"{}\"", right.display());
    let json = run_lines(&[format!(
        "diff {quoted_left} {quoted_right} --content --json"
    )]);
    assert_eq!(json[0].code, 0, "{}", json[0].text);
    let parsed: serde_json::Value = serde_json::from_str(&json[0].text).unwrap();
    assert_eq!(parsed["content_count"], 1, "{}", json[0].text);
    let divergence = &parsed["content_divergences"][0];
    assert_eq!(divergence["slot"], "color mip=0 layer=0 sample=0");
    assert_eq!(divergence["image"]["aspect"], "color");
    assert_eq!(divergence["image"]["extent"], serde_json::json!([2, 2, 1]));
    assert_eq!(divergence["image"]["pixels"], 4);
    assert_eq!(divergence["image"]["differing_pixels"], 1);
    assert_eq!(divergence["image"]["within_tolerance"], false);
    assert_eq!(
        divergence["image"]["channel_differences"][0]["differing"],
        1
    );
    let text = run_lines(&[format!("diff {quoted_left} {quoted_right} --content")]);
    assert_eq!(text[0].code, 0, "{}", text[0].text);
    assert!(text[0].text.contains("image "), "{}", text[0].text);
    assert!(
        text[0].text.contains("differingPixels=1"),
        "{}",
        text[0].text
    );
    let tolerant = run_lines(&[format!(
        "diff {quoted_left} {quoted_right} --content --image-tolerance 0.005 --json"
    )]);
    assert_eq!(tolerant[0].code, 0, "{}", tolerant[0].text);
    let parsed: serde_json::Value = serde_json::from_str(&tolerant[0].text).unwrap();
    assert_eq!(parsed["identical"], true, "{}", tolerant[0].text);
    assert_eq!(parsed["content_count"], 0, "{}", tolerant[0].text);
    let failed = run_lines(&[format!(
        "diff {quoted_left} {quoted_right} --content --image-tolerance 0.005 --fail-on-difference"
    )]);
    assert_eq!(failed[0].code, 0, "{}", failed[0].text);
}
