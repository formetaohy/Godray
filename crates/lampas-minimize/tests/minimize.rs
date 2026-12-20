use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::{GraphicsApi, ObjectId};
use lampas_format::raw::{RawChunk, RawFile};
use lampas_format::{Category, ChunkSpool, Section, SectionKind, SpoolTarget, ids};
use lampas_frame::Capture;
use lampas_minimize::scan::{CapturePlan, Unit};
use lampas_minimize::{Oracle, Selection, Verdict, minimize, rewrite};
use lampas_model::vulkan::command::tag;
use lampas_model::vulkan::{Recording, RecordingBegin, Submission, SubmissionKind};
use lampas_model::{CommandBlockEncoder, CommandBlockScanner, CommandRun, Record};

fn unique_path(name: &str) -> PathBuf {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "lampas-minimize-e2e-{name}-{}-{sequence}.lcap",
        std::process::id()
    ))
}

fn scratch_path(output: &Path) -> PathBuf {
    let mut base = output.as_os_str().to_owned();
    base.push(format!(".{}.scratch", std::process::id()));
    PathBuf::from(base)
}

fn payload_of(file: &mut RawFile, chunk: &RawChunk) -> Option<Vec<u8>> {
    if chunk.fragmented {
        return None;
    }
    file.chunk_payload(chunk).ok()
}

#[derive(Default)]
struct Observation {
    recordings: BTreeSet<u32>,
    bodies: Vec<Vec<u8>>,
}

fn observe(path: &Path) -> Option<Observation> {
    let mut file = RawFile::open(path).ok()?;
    let mut observation = Observation::default();
    if let Some(section) = file.directory.find(SectionKind::Frames) {
        for chunk in file.scan(section).ok()? {
            if chunk.id == ids::SUBMIT
                && let Some(payload) = payload_of(&mut file, &chunk)
                && let Ok(Record::Submit(submission)) = Record::decode(chunk.id, &payload)
            {
                observation
                    .recordings
                    .extend(submission.command_buffers.iter().map(|item| item.recording));
            }
        }
    }
    if let Some(section) = file.directory.find(SectionKind::Recordings) {
        for chunk in file.scan(section).ok()? {
            if chunk.id == ids::COMMAND
                && let Some(payload) = payload_of(&mut file, &chunk)
                && let Ok((scanner, _recording)) = CommandBlockScanner::new(&payload)
            {
                for entry in scanner {
                    let Ok(entry) = entry else {
                        continue;
                    };
                    observation.bodies.push(entry[4..].to_vec());
                }
            }
        }
    }
    Some(observation)
}

struct MarkerOracle {
    calls: usize,
}

impl Oracle for MarkerOracle {
    fn test(&mut self, candidate: &Path) -> Verdict {
        self.calls += 1;
        let Some(observation) = observe(candidate) else {
            return Verdict::Unknown;
        };
        if observation.recordings.contains(&2)
            && observation.bodies.iter().any(|body| body == b"cmd-needle")
        {
            Verdict::Holds
        } else {
            Verdict::Fails
        }
    }
}

struct AlwaysOracle {
    calls: usize,
}

impl Oracle for AlwaysOracle {
    fn test(&mut self, _candidate: &Path) -> Verdict {
        self.calls += 1;
        Verdict::Holds
    }
}

struct RejectAfterCalibration {
    calls: usize,
}

impl Oracle for RejectAfterCalibration {
    fn test(&mut self, _candidate: &Path) -> Verdict {
        self.calls += 1;
        if self.calls == 1 {
            Verdict::Holds
        } else {
            Verdict::Fails
        }
    }
}

struct RejectFinalCapture;

impl Oracle for RejectFinalCapture {
    fn test(&mut self, candidate: &Path) -> Verdict {
        if candidate
            .file_name()
            .is_some_and(|name| name == "final.lcap")
        {
            Verdict::Fails
        } else {
            Verdict::Holds
        }
    }
}

fn build_input(path: &Path) {
    build_input_with(path, 0, true);
}

fn build_input_with(path: &Path, run_offset: u64, keep_index: bool) {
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
    let payload = Record::Warning("minimize-fixture".to_owned())
        .encode()
        .unwrap();
    objects
        .push(ids::WARNING, Category::Metadata, &payload)
        .unwrap();
    let fault = Record::DeviceFault(lampas_model::vulkan::DeviceFaultEvent {
        query: lampas_model::vulkan::fault::QUERY_EXT_INFO,
        description: "gpu fault".to_owned(),
        call_stack: lampas_core::CallStack {
            frames: vec![lampas_core::StackFrame {
                module: "probe.exe".to_owned(),
                offset: 0xbb00,
            }],
        },
        ..Default::default()
    });
    objects
        .push(fault.chunk_id(), fault.category(), &fault.encode().unwrap())
        .unwrap();
    let contents = ChunkSpool::new(&target);
    let mut frames = ChunkSpool::new(&target);
    let payload = Record::FrameBegin(0).encode().unwrap();
    frames
        .push(ids::FRAME_BEGIN, Category::Metadata, &payload)
        .unwrap();
    let submission = Submission {
        sequence: 7,
        queue: 0,
        frame_index: 0,
        descriptor_sequence: 0,
        kind: SubmissionKind::Submit,
        command_buffer_device_masks: Vec::new(),
        command_buffers: vec![
            Recording {
                buffer: ObjectId::from_raw(1),
                recording: 1,
            },
            Recording {
                buffer: ObjectId::from_raw(2),
                recording: 2,
            },
            Recording {
                buffer: ObjectId::from_raw(3),
                recording: 3,
            },
        ],
        waits: vec![],
        signals: vec![],
        fence: ObjectId::NONE,
        counter_pass_index: None,
    };
    let payload = Record::Submit(submission).encode().unwrap();
    frames
        .push(ids::SUBMIT, Category::Metadata, &payload)
        .unwrap();
    let payload = Record::FrameEnd(0).encode().unwrap();
    frames
        .push(ids::FRAME_END, Category::Metadata, &payload)
        .unwrap();
    let mut recordings = ChunkSpool::new(&target);
    let mut encoder = CommandBlockEncoder::new(2);
    for body in [
        b"cmd-alpha".as_slice(),
        b"cmd-needle",
        b"cmd-gamma",
        b"cmd-delta",
    ] {
        encoder.emit(|writer| writer.bytes(body));
    }
    recordings
        .push(ids::COMMAND, Category::Command, &encoder.finish())
        .unwrap();
    if keep_index {
        let payload = Record::CommandIndex {
            runs: vec![CommandRun {
                recording: 2,
                offset: run_offset,
                commands: 4,
            }],
        }
        .encode()
        .unwrap();
        recordings
            .push(ids::COMMAND_INDEX, Category::Command, &payload)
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

fn build_stream_input(path: &Path, corrupt_second: bool) {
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
    let mut frames = ChunkSpool::new(&target);
    frames
        .push(
            ids::FRAME_BEGIN,
            Category::Metadata,
            &Record::FrameBegin(0).encode().unwrap(),
        )
        .unwrap();
    let submission = Submission {
        sequence: 7,
        queue: 0,
        frame_index: 0,
        descriptor_sequence: 0,
        kind: SubmissionKind::Submit,
        command_buffer_device_masks: Vec::new(),
        command_buffers: vec![Recording {
            buffer: ObjectId::from_raw(2),
            recording: 2,
        }],
        waits: vec![],
        signals: vec![],
        fence: ObjectId::NONE,
        counter_pass_index: None,
    };
    frames
        .push(
            ids::SUBMIT,
            Category::Metadata,
            &Record::Submit(submission).encode().unwrap(),
        )
        .unwrap();
    frames
        .push(
            ids::FRAME_END,
            Category::Metadata,
            &Record::FrameEnd(0).encode().unwrap(),
        )
        .unwrap();
    let mut recordings = ChunkSpool::new(&target);
    recordings
        .push(
            ids::COMMAND_BUFFER,
            Category::Command,
            &Record::CommandBuffer {
                id: ObjectId::from_raw(2),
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
    encoder.emit(|writer| {
        if corrupt_second {
            writer.u8(250);
        } else {
            writer.u8(tag::DISPATCH);
            writer.u32(2);
        }
        writer.u32(2);
        writer.u32(2);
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
                    commands: 2,
                }],
            }
            .encode()
            .unwrap(),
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

fn build_plan() -> CapturePlan {
    let units = [(1, 0), (2, 0), (2, 1), (2, 2), (2, 3), (3, 0)]
        .into_iter()
        .enumerate()
        .map(|(index, key)| Unit {
            key,
            execution: index as u32,
            reads: Some(BTreeSet::new()),
            writes: Some(BTreeSet::new()),
        })
        .collect();
    CapturePlan {
        capture: Capture::blank(GraphicsApi::Vulkan),
        frame: 0,
        roots: vec![1, 2, 3],
        children: BTreeMap::new(),
        closures: BTreeMap::new(),
        units,
        structural: BTreeSet::new(),
        op_resources: BTreeSet::new(),
        frame_sequences: BTreeSet::from([7]),
    }
}

fn is_subsequence(needle: &[Vec<u8>], haystack: &[Vec<u8>]) -> bool {
    let mut rest = haystack.iter();
    needle
        .iter()
        .all(|wanted| rest.by_ref().any(|candidate| candidate == wanted))
}

#[test]
fn minimize_reduces_to_the_needed_recording_and_command() {
    let input = unique_path("marker-input");
    let output = unique_path("marker-output");
    build_input(&input);
    let plan = build_plan();
    let input_observation = observe(&input).unwrap();
    assert_eq!(input_observation.recordings, BTreeSet::from([1, 2, 3]));
    assert_eq!(input_observation.bodies.len(), 4);
    let original_bytes = std::fs::metadata(&input).unwrap().len();
    let mut oracle = MarkerOracle { calls: 0 };
    let outcome = minimize(&plan, &input, &output, &mut oracle).unwrap();
    assert_eq!(outcome.path, output);
    assert!(output.exists());
    assert!(!scratch_path(&output).exists());
    assert_eq!(oracle.calls, outcome.progress.iterations + 1);
    assert_eq!(outcome.progress.kept, 1);
    assert_eq!(outcome.progress.total, 3);
    assert_eq!(outcome.progress.units_kept, 1);
    assert_eq!(outcome.progress.units_total, 6);
    assert_eq!(outcome.progress.original_bytes, original_bytes);
    assert!(outcome.progress.bytes > 0);
    assert_eq!(
        outcome.progress.log.first().map(String::as_str),
        Some("oracle holds on the full capture")
    );
    assert!(
        outcome
            .progress
            .log
            .last()
            .is_some_and(|line| line.starts_with("minimized to 1 recording(s) of 3")),
        "{:?}",
        outcome.progress.log
    );
    let output_observation = observe(&output).unwrap();
    assert_eq!(output_observation.recordings, BTreeSet::from([2]));
    assert!(
        output_observation
            .recordings
            .is_subset(&input_observation.recordings)
    );
    assert_eq!(output_observation.bodies, vec![b"cmd-needle".to_vec()]);
    assert!(is_subsequence(
        &output_observation.bodies,
        &input_observation.bodies
    ));
    assert_eq!(oracle.test(&output), Verdict::Holds);
    let mut minimized = RawFile::open(&output).unwrap();
    let section = minimized.directory.find(SectionKind::Objects).unwrap();
    let chunks = minimized.scan(section).unwrap();
    let mut fault_found = false;
    for chunk in &chunks {
        if chunk.id != ids::DEVICE_FAULT {
            continue;
        }
        let payload = minimized.chunk_payload(chunk).unwrap();
        let Record::DeviceFault(event) = Record::decode(chunk.id, &payload).unwrap() else {
            panic!("expected device fault");
        };
        assert_eq!(event.description, "gpu fault");
        assert_eq!(event.call_stack.frames[0].offset, 0xbb00);
        fault_found = true;
    }
    assert!(fault_found);
    let without_command = unique_path("minimal-without-command");
    rewrite(
        &input,
        &without_command,
        &plan,
        &Selection {
            roots: BTreeSet::from([2]),
            actions: BTreeSet::new(),
        },
        true,
        None,
    )
    .unwrap();
    assert_eq!(oracle.test(&without_command), Verdict::Fails);
    let without_recording = unique_path("minimal-without-recording");
    rewrite(
        &input,
        &without_recording,
        &plan,
        &Selection {
            roots: BTreeSet::new(),
            actions: BTreeSet::from([(2, 1)]),
        },
        true,
        None,
    )
    .unwrap();
    assert_eq!(oracle.test(&without_recording), Verdict::Fails);
    let kept = unique_path("minimal-kept");
    rewrite(
        &input,
        &kept,
        &plan,
        &Selection {
            roots: BTreeSet::from([2]),
            actions: BTreeSet::from([(2, 1)]),
        },
        true,
        None,
    )
    .unwrap();
    assert_eq!(oracle.test(&kept), Verdict::Holds);
    for path in [&input, &output, &without_command, &without_recording, &kept] {
        let _ = std::fs::remove_file(path);
    }
}

#[test]
fn minimize_with_always_holding_oracle_keeps_one_of_each() {
    let input = unique_path("always-input");
    let output = unique_path("always-output");
    build_input(&input);
    let plan = build_plan();
    let mut oracle = AlwaysOracle { calls: 0 };
    let outcome = minimize(&plan, &input, &output, &mut oracle).unwrap();
    assert_eq!(outcome.progress.kept, 1);
    assert_eq!(outcome.progress.units_kept, 1);
    assert_eq!(oracle.calls, outcome.progress.iterations + 1);
    let observation = observe(&output).unwrap();
    assert_eq!(observation.recordings.len(), 1);
    assert!(observation.recordings.is_subset(&BTreeSet::from([1, 2, 3])));
    for path in [&input, &output] {
        let _ = std::fs::remove_file(path);
    }
}

#[test]
fn minimize_fails_when_the_oracle_rejects_pruned_or_final_captures() {
    let input = unique_path("unsound-input");
    let output = unique_path("unsound-output");
    build_input(&input);
    let plan = build_plan();
    let mut oracle = RejectAfterCalibration { calls: 0 };
    let result = minimize(&plan, &input, &output, &mut oracle);
    assert!(matches!(result, Err(lampas_minimize::Error::PruneUnsound)));
    assert_eq!(oracle.calls, 2);
    assert!(!output.exists());
    assert!(!scratch_path(&output).exists());
    let final_input = unique_path("final-input");
    let final_output = unique_path("final-output");
    build_input(&final_input);
    let mut oracle = RejectFinalCapture;
    let result = minimize(&plan, &final_input, &final_output, &mut oracle);
    assert!(matches!(result, Err(lampas_minimize::Error::FinalOracle)));
    assert!(!final_output.exists());
    assert!(!scratch_path(&final_output).exists());
    for path in [&input, &final_input] {
        let _ = std::fs::remove_file(path);
    }
}

#[test]
fn rewrite_and_plan_load_reject_corrupt_captures_missing_input_and_budget() {
    let plan = build_plan();
    let bogus_input = unique_path("bogus-offset-input");
    let bogus_output = unique_path("bogus-offset-output");
    build_input_with(&bogus_input, 1 << 40, true);
    let result = rewrite(
        &bogus_input,
        &bogus_output,
        &plan,
        &plan.full(),
        false,
        None,
    );
    assert!(matches!(
        result,
        Err(lampas_minimize::oracle::Error::Format(
            lampas_format::Error::OffsetBeyondSection { .. }
        ))
    ));
    assert!(!bogus_output.exists());
    let missing_index_input = unique_path("missing-index-input");
    let missing_index_output = unique_path("missing-index-output");
    build_input_with(&missing_index_input, 0, false);
    let result = rewrite(
        &missing_index_input,
        &missing_index_output,
        &plan,
        &plan.full(),
        false,
        None,
    );
    assert!(matches!(
        result,
        Err(lampas_minimize::oracle::Error::MissingCommandIndex)
    ));
    assert!(!missing_index_output.exists());
    let budget_input = unique_path("budget-input");
    let budget_output = unique_path("budget-output");
    build_input(&budget_input);
    let result = rewrite(
        &budget_input,
        &budget_output,
        &plan,
        &plan.full(),
        false,
        Some(1),
    );
    assert!(matches!(
        result,
        Err(lampas_minimize::Error::Format(
            lampas_format::Error::Io(ref error)
        )) if error.kind() == std::io::ErrorKind::FileTooLarge
    ));
    assert!(!budget_output.exists());
    let missing_input = unique_path("missing-input");
    let missing_output = unique_path("missing-output");
    let result = rewrite(
        &missing_input,
        &missing_output,
        &plan,
        &plan.full(),
        false,
        None,
    );
    assert!(result.is_err());
    assert!(!missing_output.exists());
    let valid_stream = unique_path("valid-stream");
    build_stream_input(&valid_stream, false);
    let loaded = CapturePlan::load(&valid_stream, None).unwrap();
    assert_eq!(loaded.frame(), 0);
    let corrupt_stream = unique_path("corrupt-stream");
    build_stream_input(&corrupt_stream, true);
    let result = CapturePlan::load(&corrupt_stream, None);
    assert!(matches!(
        result,
        Err(lampas_minimize::oracle::Error::Recording { recording: 2, .. })
    ));
    for path in [
        &bogus_input,
        &missing_index_input,
        &budget_input,
        &valid_stream,
        &corrupt_stream,
    ] {
        let _ = std::fs::remove_file(path);
    }
}
