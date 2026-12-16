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
    let objects = ChunkSpool::new(&target);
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
                command_buffers: vec![Recording {
                    buffer: lampas_core::ObjectId::from_raw(2),
                    recording: 2,
                }],
                waits: Vec::new(),
                signals: Vec::new(),
                fence: lampas_core::ObjectId::NONE,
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
