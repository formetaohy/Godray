use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::{GraphicsApi, ObjectId};
use lampas_direct3d::file::{Capture, Error, frame_resources, write};
use lampas_format::reader::Verification;
use lampas_model::ContentStage;
use lampas_model::direct3d::{
    BufferHeap, BufferResource, CaptureInfo, Command, DeviceInfo, Record, Submission,
};

struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lampas-direct3d-file-{name}-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.lcap"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn resource(id: u32, name: &str, heap: BufferHeap) -> Record {
    Record::Resource {
        id: ObjectId::from_raw(id),
        name: name.to_owned(),
        buffer: BufferResource {
            size: 64,
            heap,
            initial_state: 0,
        },
    }
}

fn sample_records() -> Vec<Record> {
    vec![
        Record::CaptureInfo(CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        Record::Device(DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        resource(1, "upload", BufferHeap::Upload),
        resource(2, "output", BufferHeap::Default),
        Record::FrameBegin(1),
        Record::Submission {
            frame: 1,
            submission: Submission {
                queue: 0,
                commands: vec![
                    Command::BufferBarrier {
                        buffer: ObjectId::from_raw(2),
                        before: 0,
                        after: 8,
                    },
                    Command::CopyBufferRegion {
                        destination: ObjectId::from_raw(2),
                        destination_offset: 0,
                        source: ObjectId::from_raw(1),
                        source_offset: 0,
                        size: 64,
                    },
                ],
            },
        },
        Record::FrameEnd(1),
        Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: ObjectId::from_raw(1),
            data: vec![7; 64],
        },
        Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: ObjectId::from_raw(2),
            data: vec![8; 64],
        },
        Record::Warning("note".to_owned()),
    ]
}

fn load_records(dir: &Path, name: &str, records: &[Record]) -> Result<Capture, Error> {
    let path = dir.join(format!("{name}.lcap"));
    write(&path, records)?;
    Capture::load(&path, Verification::Complete)
}

#[test]
fn capture_file_round_trips_records_and_exposes_queries() {
    let scratch = Scratch::new("roundtrip");
    let capture = load_records(&scratch.dir, "capture", &sample_records()).unwrap();
    assert_eq!(capture.info.as_ref().unwrap().feature_level, 0xc000);
    assert_eq!(capture.info.as_ref().unwrap().executable, "probe.exe");
    assert_eq!(capture.device.as_ref().unwrap().name, "adapter");
    assert_eq!(capture.device.as_ref().unwrap().adapter_luid, 3);
    assert_eq!(capture.resources.len(), 2);
    let upload = capture.resource(ObjectId::from_raw(1)).unwrap();
    assert_eq!(upload.name, "upload");
    assert_eq!(upload.buffer.heap, BufferHeap::Upload);
    assert_eq!(upload.buffer.size, 64);
    assert!(matches!(
        capture.resource(ObjectId::from_raw(99)),
        Err(Error::MissingResource { resource: 99 })
    ));
    assert_eq!(capture.frames.len(), 1);
    assert_eq!(capture.frame_indices(), vec![1]);
    assert_eq!(capture.select_frame(Some(1)).unwrap(), 1);
    assert_eq!(capture.select_frame(None).unwrap(), 1);
    assert!(matches!(
        capture.select_frame(Some(9)),
        Err(Error::MissingFrame { frame: 9 })
    ));
    assert_eq!(
        capture
            .content(1, ObjectId::from_raw(1), ContentStage::Start)
            .unwrap(),
        &vec![7; 64][..]
    );
    assert_eq!(
        capture
            .content(1, ObjectId::from_raw(2), ContentStage::End)
            .unwrap(),
        &vec![8; 64][..]
    );
    assert!(
        capture
            .content(1, ObjectId::from_raw(1), ContentStage::End)
            .is_none()
    );
    assert_eq!(capture.warnings, vec!["note".to_owned()]);
    assert!(capture.blockers.is_empty());
    assert_eq!(frame_resources(&capture, 1), vec![ObjectId::from_raw(2)]);
    assert!(frame_resources(&capture, 2).is_empty());
    let submission = capture.check_replayable(1).unwrap();
    assert_eq!(submission.queue, 0);
    assert_eq!(submission.commands.len(), 2);
    assert!(matches!(
        capture.check_replayable(9),
        Err(Error::MissingFrame { frame: 9 })
    ));
}

#[test]
fn capture_rejects_non_direct3d_api() {
    let scratch = Scratch::new("wrong-api");
    let path = scratch.file("vulkan");
    let target = lampas_format::SpoolTarget::temporary();
    let objects = lampas_format::ChunkSpool::new(&target);
    let contents = lampas_format::ChunkSpool::new(&target);
    let recordings = lampas_format::ChunkSpool::new(&target);
    let frames = lampas_format::ChunkSpool::new(&target);
    let sections = [
        lampas_format::Section {
            kind: lampas_format::SectionKind::Objects,
            spool: &objects,
        },
        lampas_format::Section {
            kind: lampas_format::SectionKind::Contents,
            spool: &contents,
        },
        lampas_format::Section {
            kind: lampas_format::SectionKind::Recordings,
            spool: &recordings,
        },
        lampas_format::Section {
            kind: lampas_format::SectionKind::Frames,
            spool: &frames,
        },
    ];
    lampas_format::write(&path, GraphicsApi::Vulkan, &sections).unwrap();
    assert!(matches!(
        Capture::load(&path, Verification::Structural),
        Err(Error::WrongApi(GraphicsApi::Vulkan))
    ));
}

#[test]
fn capture_rejects_duplicate_and_incomplete_record_graphs() {
    let scratch = Scratch::new("malformed");
    let duplicate_resource = vec![
        resource(1, "first", BufferHeap::Default),
        resource(1, "second", BufferHeap::Upload),
    ];
    assert!(matches!(
        load_records(&scratch.dir, "duplicate-resource", &duplicate_resource),
        Err(Error::DuplicateResource { resource: 1 })
    ));
    let submission = Record::Submission {
        frame: 1,
        submission: Submission {
            queue: 0,
            commands: Vec::new(),
        },
    };
    let duplicate_submission = vec![
        Record::FrameBegin(1),
        submission.clone(),
        submission.clone(),
        Record::FrameEnd(1),
    ];
    assert!(matches!(
        load_records(&scratch.dir, "duplicate-submission", &duplicate_submission),
        Err(Error::DuplicateFrame { frame: 1 })
    ));
    let duplicate_begin = vec![
        Record::FrameBegin(1),
        Record::FrameBegin(1),
        submission.clone(),
        Record::FrameEnd(1),
    ];
    assert!(matches!(
        load_records(&scratch.dir, "duplicate-begin", &duplicate_begin),
        Err(Error::DuplicateFrame { frame: 1 })
    ));
    assert!(matches!(
        load_records(&scratch.dir, "frame-zero", &[Record::FrameBegin(0)]),
        Err(Error::DuplicateFrame { frame: 0 })
    ));
    let missing_begin = vec![submission.clone(), Record::FrameEnd(1)];
    assert!(matches!(
        load_records(&scratch.dir, "missing-begin", &missing_begin),
        Err(Error::IncompleteFrame {
            frame: 1,
            part: "begin marker"
        })
    ));
    let missing_end = vec![Record::FrameBegin(1), submission];
    assert!(matches!(
        load_records(&scratch.dir, "missing-end", &missing_end),
        Err(Error::IncompleteFrame {
            frame: 1,
            part: "end marker"
        })
    ));
    let missing_submission = vec![Record::FrameBegin(1), Record::FrameEnd(1)];
    assert!(matches!(
        load_records(&scratch.dir, "missing-submission", &missing_submission),
        Err(Error::IncompleteFrame {
            frame: 1,
            part: "submission"
        })
    ));
}

#[test]
fn capture_records_blockers_and_reports_missing_selection() {
    let scratch = Scratch::new("blocker");
    let records = vec![
        Record::FrameBegin(2),
        Record::Submission {
            frame: 2,
            submission: Submission {
                queue: 0,
                commands: Vec::new(),
            },
        },
        Record::FrameEnd(2),
        Record::Blocker("unsupported command".to_owned()),
        Record::Warning("note".to_owned()),
    ];
    let capture = load_records(&scratch.dir, "capture", &records).unwrap();
    assert_eq!(capture.blockers, vec!["unsupported command".to_owned()]);
    assert_eq!(capture.warnings, vec!["note".to_owned()]);
    assert_eq!(capture.frame_indices(), vec![2]);
    assert_eq!(capture.select_frame(None).unwrap(), 2);
    assert!(matches!(
        capture.check_replayable(2),
        Err(Error::Blocker(reason)) if reason == "unsupported command"
    ));
    assert!(frame_resources(&capture, 2).is_empty());
    assert!(capture.chunks > 0);
    assert!(capture.file_bytes > 0);
    assert!(capture.stored_bytes > 0);
}
