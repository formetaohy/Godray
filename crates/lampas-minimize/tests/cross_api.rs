use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::ObjectId;
use lampas_direct3d::d3d11;
use lampas_direct3d::file as direct3d_file;
use lampas_format::Verification;
use lampas_metal::file as metal_file;
use lampas_minimize::scan::Selection;
use lampas_minimize::{Oracle, Verdict, load_plan, minimize};
use lampas_model::ContentStage;
use lampas_model::direct3d as d3d12;
use lampas_model::direct3d11 as d3d11_model;
use lampas_model::metal;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-minimize-cross-{name}-{}-{sequence}",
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

struct PredicateOracle<F>(F);

impl<F: FnMut(&Path) -> bool> Oracle for PredicateOracle<F> {
    fn test(&mut self, candidate: &Path) -> Verdict {
        if (self.0)(candidate) {
            Verdict::Holds
        } else {
            Verdict::Fails
        }
    }
}

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn d3d12_buffer(name: &str, size: u64) -> d3d12::ResourceDesc {
    d3d12::ResourceDesc {
        name: name.to_owned(),
        heap: d3d12::HeapType::Default,
        heap_flags: 0,
        alignment: 0,
        flags: 0,
        initial_state: 0,
        initial_layout: None,
        castable_formats: Vec::new(),
        clear: None,
        kind: d3d12::ResourceKind::Buffer { size },
        placement: d3d12::ResourcePlacement::Committed,
    }
}

fn copy12(destination: ObjectId, source: ObjectId) -> d3d12::Command {
    d3d12::Command::CopyBufferRegion {
        destination,
        destination_offset: 0,
        source,
        source_offset: 0,
        size: 32,
    }
}

fn write_d3d12_capture(path: &Path) {
    let source = id(1);
    let second = id(2);
    let third = id(3);
    let queue = id(10);
    let queue_desc = d3d12::QueueDesc {
        queue_type: 0,
        priority: 0,
        flags: 0,
        node_mask: 0,
    };
    let records = vec![
        d3d12::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        d3d12::Record::Device(d3d12::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 1,
        }),
        d3d12::Record::Resource {
            id: source,
            created: 1,
            resource: d3d12_buffer("source", 32),
        },
        d3d12::Record::Resource {
            id: second,
            created: 1,
            resource: d3d12_buffer("second", 32),
        },
        d3d12::Record::Resource {
            id: third,
            created: 1,
            resource: d3d12_buffer("third", 32),
        },
        d3d12::Record::Queue {
            id: queue,
            queue: queue_desc,
            timestamp_frequency: 1,
        },
        d3d12::Record::FrameBegin(1),
        d3d12::Record::Submission {
            frame: 1,
            submission: d3d12::Submission::Execute {
                queue,
                commands: vec![copy12(second, source), copy12(third, source)],
            },
        },
        d3d12::Record::FrameEnd(1),
        d3d12::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: source,
            data: vec![1; 32],
        },
        d3d12::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: second,
            data: vec![2; 32],
        },
        d3d12::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: third,
            data: vec![3; 32],
        },
        d3d12::Record::ContentReuse(lampas_model::ContentReuse {
            frame: 1,
            stage: ContentStage::End,
            resource: source,
            source: lampas_model::ContentSource::new(1, ContentStage::Start),
        }),
        d3d12::Record::ContentStats {
            frame: 1,
            stats: lampas_model::ContentCaptureStats {
                captured: 2,
                captured_bytes: 64,
                skipped: 0,
                skipped_bytes: 0,
                reused: 1,
                reused_bytes: 32,
            },
        },
        d3d12::Record::FrameBegin(2),
        d3d12::Record::Submission {
            frame: 2,
            submission: d3d12::Submission::Execute {
                queue,
                commands: vec![copy12(second, source)],
            },
        },
        d3d12::Record::FrameEnd(2),
        d3d12::Record::Content {
            frame: 2,
            stage: ContentStage::Start,
            resource: source,
            data: vec![4; 32],
        },
        d3d12::Record::Content {
            frame: 2,
            stage: ContentStage::End,
            resource: second,
            data: vec![5; 32],
        },
        d3d12::Record::ContentReuse(lampas_model::ContentReuse {
            frame: 2,
            stage: ContentStage::End,
            resource: source,
            source: lampas_model::ContentSource::new(2, ContentStage::Start),
        }),
        d3d12::Record::ContentStats {
            frame: 2,
            stats: lampas_model::ContentCaptureStats {
                captured: 1,
                captured_bytes: 32,
                skipped: 0,
                skipped_bytes: 0,
                reused: 1,
                reused_bytes: 32,
            },
        },
        d3d12::Record::Fault(d3d12::D3dFaultReport {
            frame: Some(2),
            operation: "GetDeviceRemovedReason".to_owned(),
            reason: 0x887A_0005_u32 as i32,
            call_stack: lampas_core::CallStack {
                frames: vec![lampas_core::StackFrame {
                    module: "probe.exe".to_owned(),
                    offset: 0xaa00,
                }],
            },
            ..Default::default()
        }),
        d3d12::Record::EventStacks {
            frame: 1,
            first: 1,
            stacks: vec![11, 22],
        },
        d3d12::Record::EventStacks {
            frame: 2,
            first: 1,
            stacks: vec![33],
        },
    ];
    direct3d_file::write(path, &records).unwrap();
}

#[test]
fn direct3d_plan_prunes_frames_actions_and_dead_content() {
    let dir = TempDir::new("d3d12");
    let input = dir.path().join("input.lcap");
    write_d3d12_capture(&input);
    let default_plan = load_plan(&input, None).unwrap();
    assert_eq!(default_plan.frame(), 2);
    assert_eq!(default_plan.roots(), &[0]);
    assert_eq!(default_plan.units().len(), 1);
    let plan = load_plan(&input, Some(1)).unwrap();
    assert_eq!(plan.frame(), 1);
    assert_eq!(plan.roots(), &[0]);
    assert_eq!(plan.units().len(), 2);
    assert_eq!(plan.units()[0].key, (0, 0));
    assert_eq!(plan.units()[1].key, (0, 1));
    let output = dir.path().join("minimal.lcap");
    lampas_minimize::rewrite(
        &input,
        &output,
        plan.as_ref(),
        &Selection {
            roots: BTreeSet::from([0]),
            actions: BTreeSet::from([(0, 1)]),
        },
        true,
        None,
    )
    .unwrap();
    let capture =
        direct3d_file::Capture::load(&output, Verification::Complete).expect("minimized capture");
    assert_eq!(capture.frames.keys().copied().collect::<Vec<_>>(), vec![1]);
    let commands: Vec<&d3d12::Command> = capture.frames[&1].commands().collect();
    assert_eq!(commands.len(), 1);
    assert!(matches!(
        commands[0],
        d3d12::Command::CopyBufferRegion { destination, .. } if *destination == id(3)
    ));
    assert!(
        capture
            .contents
            .keys()
            .all(|(frame, resource, _)| *frame == 1 && *resource != id(2))
    );
    assert_eq!(
        capture.content(1, id(1), ContentStage::End),
        Some(&[1u8; 32][..])
    );
    assert_eq!(capture.content_reuses_start, BTreeSet::from([(1, id(1))]));
    assert_eq!(
        capture.content_stats.keys().copied().collect::<Vec<_>>(),
        vec![1]
    );
    assert_eq!(capture.faults.len(), 1);
    assert_eq!(capture.faults[0].operation, "GetDeviceRemovedReason");
    assert_eq!(capture.faults[0].call_stack.frames.len(), 1);
    assert_eq!(capture.faults[0].call_stack.frames[0].offset, 0xaa00);
    assert_eq!(
        capture.frames[&1].event_stacks,
        std::collections::BTreeMap::from([(1, 22)])
    );
    let output2 = dir.path().join("minimized.lcap");
    let mut oracle = PredicateOracle(|candidate: &Path| {
        let Ok(capture) = direct3d_file::Capture::load(candidate, Verification::Complete) else {
            return false;
        };
        let Some(frame) = capture.frames.get(&1) else {
            return false;
        };
        let commands: Vec<&d3d12::Command> = frame.commands().collect();
        commands.iter().any(|command| {
            matches!(
                command,
                d3d12::Command::CopyBufferRegion { destination, .. } if *destination == id(3)
            )
        })
    });
    let outcome = minimize(plan.as_ref(), &input, &output2, &mut oracle).unwrap();
    assert_eq!(outcome.progress.units_kept, 1);
    assert_eq!(outcome.progress.units_total, 2);
    assert!(output2.exists());
    let minimized =
        direct3d_file::Capture::load(&output2, Verification::Complete).expect("minimized capture");
    assert_eq!(minimized.faults.len(), 1);
    assert_eq!(minimized.faults[0].call_stack.frames[0].offset, 0xaa00);
    assert_eq!(
        minimized.frames[&1].event_stacks,
        std::collections::BTreeMap::from([(1, 22)])
    );
}

fn d3d11_buffer(size: u32) -> d3d11_model::ResourceDesc {
    d3d11_model::ResourceDesc {
        kind: d3d11_model::ResourceKind::Buffer(d3d11_model::BufferDesc {
            byte_width: size,
            usage: 0,
            bind_flags: 0,
            cpu_access_flags: 0,
            misc_flags: 0,
            structure_byte_stride: 0,
        }),
        initial: None,
    }
}

fn write_d3d11_capture(path: &Path) {
    let records = vec![
        d3d11_model::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        d3d11_model::Record::Device(d3d11_model::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 1,
            feature_level: 0xb000,
        }),
        d3d11_model::Record::Resource {
            id: id(1),
            resource: d3d11_buffer(32),
        },
        d3d11_model::Record::Resource {
            id: id(2),
            resource: d3d11_buffer(32),
        },
        d3d11_model::Record::Resource {
            id: id(3),
            resource: d3d11_buffer(32),
        },
        d3d11_model::Record::FrameBegin(1),
        d3d11_model::Record::Commands {
            frame: 1,
            commands: vec![
                d3d11_model::Command::CopyResource {
                    destination: id(2),
                    source: id(1),
                },
                d3d11_model::Command::CopyResource {
                    destination: id(3),
                    source: id(1),
                },
            ],
        },
        d3d11_model::Record::FrameEnd(1),
        d3d11_model::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(1),
            data: vec![1; 32],
        },
        d3d11_model::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(2),
            data: vec![2; 32],
        },
        d3d11_model::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(3),
            data: vec![3; 32],
        },
        d3d11_model::Record::ContentReuse(lampas_model::ContentReuse {
            frame: 1,
            stage: ContentStage::End,
            resource: id(1),
            source: lampas_model::ContentSource::new(1, ContentStage::Start),
        }),
        d3d11_model::Record::ContentStats {
            frame: 1,
            stats: lampas_model::ContentCaptureStats {
                captured: 3,
                captured_bytes: 96,
                skipped: 0,
                skipped_bytes: 0,
                reused: 1,
                reused_bytes: 32,
            },
        },
        d3d11_model::Record::FrameBegin(2),
        d3d11_model::Record::Commands {
            frame: 2,
            commands: vec![d3d11_model::Command::CopyResource {
                destination: id(2),
                source: id(1),
            }],
        },
        d3d11_model::Record::FrameEnd(2),
        d3d11_model::Record::Content {
            frame: 2,
            stage: ContentStage::Start,
            resource: id(1),
            data: vec![5; 32],
        },
        d3d11_model::Record::Content {
            frame: 2,
            stage: ContentStage::End,
            resource: id(2),
            data: vec![4; 32],
        },
        d3d11_model::Record::ContentReuse(lampas_model::ContentReuse {
            frame: 2,
            stage: ContentStage::End,
            resource: id(1),
            source: lampas_model::ContentSource::new(2, ContentStage::Start),
        }),
        d3d11_model::Record::ContentStats {
            frame: 2,
            stats: lampas_model::ContentCaptureStats {
                captured: 1,
                captured_bytes: 32,
                skipped: 0,
                skipped_bytes: 0,
                reused: 1,
                reused_bytes: 32,
            },
        },
        d3d11_model::Record::EventStacks {
            frame: 1,
            first: 1,
            stacks: vec![11, 22],
        },
        d3d11_model::Record::EventStacks {
            frame: 2,
            first: 1,
            stacks: vec![33],
        },
    ];
    d3d11::write(path, &records).unwrap();
}

#[test]
fn direct3d11_plan_prunes_frames_actions_and_dead_content() {
    let dir = TempDir::new("d3d11");
    let input = dir.path().join("input.lcap");
    write_d3d11_capture(&input);
    let plan = load_plan(&input, Some(1)).unwrap();
    assert_eq!(plan.frame(), 1);
    assert_eq!(plan.roots(), &[0]);
    assert_eq!(plan.units().len(), 2);
    let output = dir.path().join("minimal.lcap");
    lampas_minimize::rewrite(
        &input,
        &output,
        plan.as_ref(),
        &Selection {
            roots: BTreeSet::from([0]),
            actions: BTreeSet::from([(0, 1)]),
        },
        true,
        None,
    )
    .unwrap();
    let capture = d3d11::Capture::load(&output, Verification::Complete).expect("minimized capture");
    assert_eq!(capture.frames.len(), 1);
    assert_eq!(capture.frames[&1].commands.len(), 1);
    assert!(matches!(
        capture.frames[&1].commands[0],
        d3d11_model::Command::CopyResource { destination, .. } if destination == id(3)
    ));
    assert!(
        capture
            .contents
            .keys()
            .all(|(frame, resource, _)| *frame == 1 && *resource != id(2))
    );
    assert_eq!(capture.content_reuses_start, BTreeSet::from([(1, id(1))]));
    assert_eq!(
        capture.content_stats.keys().copied().collect::<Vec<_>>(),
        vec![1]
    );
    assert_eq!(
        capture.frames[&1].event_stacks,
        std::collections::BTreeMap::from([(1, 22)])
    );
    let output2 = dir.path().join("minimized.lcap");
    let mut oracle = PredicateOracle(|candidate: &Path| {
        let Ok(capture) = d3d11::Capture::load(candidate, Verification::Complete) else {
            return false;
        };
        let Some(frame) = capture.frames.get(&1) else {
            return false;
        };
        frame.commands.iter().any(|command| {
            matches!(
                command,
                d3d11_model::Command::CopyResource { destination, .. } if *destination == id(3)
            )
        })
    });
    let outcome = minimize(plan.as_ref(), &input, &output2, &mut oracle).unwrap();
    assert_eq!(outcome.progress.units_kept, 1);
    assert_eq!(outcome.progress.units_total, 2);
}

fn metal_buffer(name: &str, length: u64) -> metal::ResourceDesc {
    metal::ResourceDesc {
        name: name.to_owned(),
        kind: metal::ResourceKind::Buffer(metal::BufferDesc { length, options: 0 }),
    }
}

fn write_metal_capture(path: &Path) {
    let copy = |destination: ObjectId| metal::Command::CopyBufferToBuffer {
        source: id(1),
        source_offset: 0,
        destination,
        destination_offset: 0,
        size: 8,
    };
    let records = vec![
        metal::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        metal::Record::Device(metal::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 1,
        }),
        metal::Record::Resource {
            id: id(1),
            created: 1,
            resource: metal_buffer("source", 8),
        },
        metal::Record::Resource {
            id: id(2),
            created: 1,
            resource: metal_buffer("second", 8),
        },
        metal::Record::Resource {
            id: id(3),
            created: 1,
            resource: metal_buffer("third", 8),
        },
        metal::Record::FrameBegin(1),
        metal::Record::Commands {
            frame: 1,
            commands: vec![copy(id(2)), copy(id(3))],
        },
        metal::Record::FrameEnd(1),
        metal::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: id(1),
            data: vec![1; 8],
        },
        metal::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(2),
            data: vec![2; 8],
        },
        metal::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: id(3),
            data: vec![3; 8],
        },
        metal::Record::ContentReuse(lampas_model::ContentReuse {
            frame: 1,
            stage: ContentStage::End,
            resource: id(1),
            source: lampas_model::ContentSource::new(1, ContentStage::Start),
        }),
        metal::Record::ContentStats {
            frame: 1,
            stats: lampas_model::ContentCaptureStats {
                captured: 3,
                captured_bytes: 24,
                skipped: 0,
                skipped_bytes: 0,
                reused: 1,
                reused_bytes: 8,
            },
        },
        metal::Record::FrameBegin(2),
        metal::Record::Commands {
            frame: 2,
            commands: vec![copy(id(2))],
        },
        metal::Record::FrameEnd(2),
        metal::Record::Content {
            frame: 2,
            stage: ContentStage::Start,
            resource: id(1),
            data: vec![5; 8],
        },
        metal::Record::Content {
            frame: 2,
            stage: ContentStage::End,
            resource: id(2),
            data: vec![4; 8],
        },
        metal::Record::ContentReuse(lampas_model::ContentReuse {
            frame: 2,
            stage: ContentStage::End,
            resource: id(1),
            source: lampas_model::ContentSource::new(2, ContentStage::Start),
        }),
        metal::Record::ContentStats {
            frame: 2,
            stats: lampas_model::ContentCaptureStats {
                captured: 1,
                captured_bytes: 8,
                skipped: 0,
                skipped_bytes: 0,
                reused: 1,
                reused_bytes: 8,
            },
        },
        metal::Record::EventStacks {
            frame: 1,
            first: 1,
            stacks: vec![11, 22],
        },
        metal::Record::EventStacks {
            frame: 2,
            first: 1,
            stacks: vec![33],
        },
    ];
    metal_file::write(path, &records).unwrap();
}

#[test]
fn metal_plan_prunes_frames_actions_and_dead_content() {
    let dir = TempDir::new("metal");
    let input = dir.path().join("input.lcap");
    write_metal_capture(&input);
    let plan = load_plan(&input, Some(1)).unwrap();
    assert_eq!(plan.frame(), 1);
    assert_eq!(plan.roots(), &[0]);
    assert_eq!(plan.units().len(), 2);
    let output = dir.path().join("minimal.lcap");
    lampas_minimize::rewrite(
        &input,
        &output,
        plan.as_ref(),
        &Selection {
            roots: BTreeSet::from([0]),
            actions: BTreeSet::from([(0, 1)]),
        },
        true,
        None,
    )
    .unwrap();
    let capture = metal_file::Capture::load(&output, Verification::Complete).expect("minimized");
    assert_eq!(capture.frames.len(), 1);
    assert_eq!(capture.frames[&1].commands.len(), 1);
    assert!(matches!(
        capture.frames[&1].commands[0],
        metal::Command::CopyBufferToBuffer { destination, .. } if destination == id(3)
    ));
    assert!(
        capture
            .contents
            .keys()
            .all(|(frame, resource, _)| *frame == 1 && *resource != id(2))
    );
    assert_eq!(capture.content_reuses_start, BTreeSet::from([(1, id(1))]));
    assert_eq!(
        capture.content_stats.keys().copied().collect::<Vec<_>>(),
        vec![1]
    );
    assert_eq!(
        capture.frames[&1].event_stacks,
        std::collections::BTreeMap::from([(1, 22)])
    );
    let output2 = dir.path().join("minimized.lcap");
    let mut oracle = PredicateOracle(|candidate: &Path| {
        let Ok(capture) = metal_file::Capture::load(candidate, Verification::Complete) else {
            return false;
        };
        let Some(frame) = capture.frames.get(&1) else {
            return false;
        };
        frame.commands.iter().any(|command| {
            matches!(
                command,
                metal::Command::CopyBufferToBuffer { destination, .. } if *destination == id(3)
            )
        })
    });
    let outcome = minimize(plan.as_ref(), &input, &output2, &mut oracle).unwrap();
    assert_eq!(outcome.progress.units_kept, 1);
    assert_eq!(outcome.progress.units_total, 2);
}

#[test]
fn direct3d12_minimize_keeps_cross_frame_content_reuse_sources() {
    let dir = TempDir::new("d3d12-cross");
    let input = dir.path().join("input.lcap");
    let source = id(1);
    let second = id(2);
    let queue = id(10);
    let records = vec![
        d3d12::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        d3d12::Record::Device(d3d12::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 1,
        }),
        d3d12::Record::Resource {
            id: source,
            created: 1,
            resource: d3d12_buffer("source", 32),
        },
        d3d12::Record::Resource {
            id: second,
            created: 1,
            resource: d3d12_buffer("second", 32),
        },
        d3d12::Record::Queue {
            id: queue,
            queue: d3d12::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        d3d12::Record::FrameBegin(1),
        d3d12::Record::Submission {
            frame: 1,
            submission: d3d12::Submission::Execute {
                queue,
                commands: vec![copy12(second, source)],
            },
        },
        d3d12::Record::FrameEnd(1),
        d3d12::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: source,
            data: vec![1; 32],
        },
        d3d12::Record::Content {
            frame: 1,
            stage: ContentStage::End,
            resource: second,
            data: vec![2; 32],
        },
        d3d12::Record::FrameBegin(2),
        d3d12::Record::Submission {
            frame: 2,
            submission: d3d12::Submission::Execute {
                queue,
                commands: vec![copy12(second, source)],
            },
        },
        d3d12::Record::FrameEnd(2),
        d3d12::Record::ContentReuse(lampas_model::ContentReuse {
            frame: 2,
            stage: ContentStage::Start,
            resource: source,
            source: lampas_model::ContentSource::new(1, ContentStage::Start),
        }),
        d3d12::Record::ContentReuse(lampas_model::ContentReuse {
            frame: 2,
            stage: ContentStage::End,
            resource: source,
            source: lampas_model::ContentSource::new(2, ContentStage::Start),
        }),
        d3d12::Record::Content {
            frame: 2,
            stage: ContentStage::End,
            resource: second,
            data: vec![3; 32],
        },
    ];
    direct3d_file::write(&input, &records).unwrap();
    let plan = load_plan(&input, Some(2)).unwrap();
    assert_eq!(plan.frame(), 2);
    let output = dir.path().join("minimal.lcap");
    lampas_minimize::rewrite(
        &input,
        &output,
        plan.as_ref(),
        &Selection {
            roots: BTreeSet::from([0]),
            actions: BTreeSet::from([(0, 0)]),
        },
        true,
        None,
    )
    .unwrap();
    let capture =
        direct3d_file::Capture::load(&output, Verification::Complete).expect("minimized capture");
    assert_eq!(capture.frames.keys().copied().collect::<Vec<_>>(), vec![2]);
    assert_eq!(
        capture.content(2, source, ContentStage::End),
        Some(&[1u8; 32][..])
    );
    assert!(
        capture
            .contents
            .contains_key(&(1, source, ContentStage::Start))
    );
    assert!(capture.content_reuses_start.contains(&(2, source)));
    assert_eq!(
        capture.content(2, second, ContentStage::End),
        Some(&[3u8; 32][..])
    );
}

#[test]
fn direct3d11_minimize_keeps_subresource_fragment_reuse_sources() {
    let dir = TempDir::new("d3d11-fragments");
    let input = dir.path().join("input.lcap");
    let source = id(1);
    let second = id(2);
    let records = vec![
        d3d11_model::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        d3d11_model::Record::Device(d3d11_model::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 1,
            feature_level: 0xb000,
        }),
        d3d11_model::Record::Resource {
            id: source,
            resource: d3d11_buffer(32),
        },
        d3d11_model::Record::Resource {
            id: second,
            resource: d3d11_buffer(32),
        },
        d3d11_model::Record::FrameBegin(1),
        d3d11_model::Record::Commands {
            frame: 1,
            commands: Vec::new(),
        },
        d3d11_model::Record::FrameEnd(1),
        d3d11_model::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: source,
            data: vec![1; 32],
        },
        d3d11_model::Record::FrameBegin(2),
        d3d11_model::Record::Commands {
            frame: 2,
            commands: vec![d3d11_model::Command::CopyResource {
                destination: second,
                source,
            }],
        },
        d3d11_model::Record::FrameEnd(2),
        d3d11_model::Record::ContentPartReuse(lampas_model::ContentPartReuse {
            frame: 2,
            stage: ContentStage::Start,
            resource: source,
            offset: 0,
            len: 16,
            total: 32,
            source: lampas_model::ContentSource::new(1, ContentStage::Start),
        }),
        d3d11_model::Record::ContentPart {
            frame: 2,
            stage: ContentStage::Start,
            resource: source,
            offset: 16,
            total: 32,
            data: vec![2; 16],
        },
        d3d11_model::Record::ContentPartReuse(lampas_model::ContentPartReuse {
            frame: 2,
            stage: ContentStage::End,
            resource: source,
            offset: 0,
            len: 16,
            total: 32,
            source: lampas_model::ContentSource::new(2, ContentStage::Start),
        }),
        d3d11_model::Record::ContentPart {
            frame: 2,
            stage: ContentStage::End,
            resource: source,
            offset: 16,
            total: 32,
            data: vec![3; 16],
        },
        d3d11_model::Record::Content {
            frame: 2,
            stage: ContentStage::End,
            resource: second,
            data: vec![4; 32],
        },
    ];
    d3d11::write(&input, &records).unwrap();
    let plan = load_plan(&input, Some(2)).unwrap();
    let output = dir.path().join("minimal.lcap");
    lampas_minimize::rewrite(
        &input,
        &output,
        plan.as_ref(),
        &Selection {
            roots: BTreeSet::from([0]),
            actions: BTreeSet::from([(0, 0)]),
        },
        true,
        None,
    )
    .unwrap();
    let capture = d3d11::Capture::load(&output, Verification::Complete).expect("minimized capture");
    assert_eq!(capture.frames.keys().copied().collect::<Vec<_>>(), vec![2]);
    let mut expected = vec![1u8; 16];
    expected.extend_from_slice(&[3u8; 16]);
    assert_eq!(
        capture.content(2, source, ContentStage::End),
        Some(expected.as_slice())
    );
    assert!(
        capture
            .contents
            .contains_key(&(1, source, ContentStage::Start))
    );
    assert!(
        capture
            .content_part_reuses
            .contains_key(&(2, source, ContentStage::End))
    );
    assert_eq!(
        capture.content(2, second, ContentStage::End),
        Some(&[4u8; 32][..])
    );
}

#[test]
fn metal_minimize_keeps_subresource_fragment_reuse_sources() {
    let dir = TempDir::new("metal-fragments");
    let input = dir.path().join("input.lcap");
    let source = id(1);
    let second = id(2);
    let records = vec![
        metal::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        metal::Record::Device(metal::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 1,
        }),
        metal::Record::Resource {
            id: source,
            created: 1,
            resource: metal_buffer("source", 8),
        },
        metal::Record::Resource {
            id: second,
            created: 1,
            resource: metal_buffer("second", 8),
        },
        metal::Record::FrameBegin(1),
        metal::Record::Commands {
            frame: 1,
            commands: Vec::new(),
        },
        metal::Record::FrameEnd(1),
        metal::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: source,
            data: vec![1; 8],
        },
        metal::Record::FrameBegin(2),
        metal::Record::Commands {
            frame: 2,
            commands: vec![metal::Command::CopyBufferToBuffer {
                source,
                source_offset: 0,
                destination: second,
                destination_offset: 0,
                size: 8,
            }],
        },
        metal::Record::FrameEnd(2),
        metal::Record::ContentPartReuse(lampas_model::ContentPartReuse {
            frame: 2,
            stage: ContentStage::Start,
            resource: source,
            offset: 0,
            len: 4,
            total: 8,
            source: lampas_model::ContentSource::new(1, ContentStage::Start),
        }),
        metal::Record::ContentPart {
            frame: 2,
            stage: ContentStage::Start,
            resource: source,
            offset: 4,
            total: 8,
            data: vec![2; 4],
        },
        metal::Record::ContentPartReuse(lampas_model::ContentPartReuse {
            frame: 2,
            stage: ContentStage::End,
            resource: source,
            offset: 0,
            len: 4,
            total: 8,
            source: lampas_model::ContentSource::new(2, ContentStage::Start),
        }),
        metal::Record::ContentPart {
            frame: 2,
            stage: ContentStage::End,
            resource: source,
            offset: 4,
            total: 8,
            data: vec![3; 4],
        },
        metal::Record::Content {
            frame: 2,
            stage: ContentStage::End,
            resource: second,
            data: vec![4; 8],
        },
    ];
    metal_file::write(&input, &records).unwrap();
    let plan = load_plan(&input, Some(2)).unwrap();
    let output = dir.path().join("minimal.lcap");
    lampas_minimize::rewrite(
        &input,
        &output,
        plan.as_ref(),
        &Selection {
            roots: BTreeSet::from([0]),
            actions: BTreeSet::from([(0, 0)]),
        },
        true,
        None,
    )
    .unwrap();
    let capture =
        metal_file::Capture::load(&output, Verification::Complete).expect("minimized capture");
    assert_eq!(capture.frames.keys().copied().collect::<Vec<_>>(), vec![2]);
    let mut expected = vec![1u8; 4];
    expected.extend_from_slice(&[3u8; 4]);
    assert_eq!(
        capture.content(2, source, ContentStage::End),
        Some(expected.as_slice())
    );
    assert!(
        capture
            .contents
            .contains_key(&(1, source, ContentStage::Start))
    );
    assert!(
        capture
            .content_part_reuses
            .contains_key(&(2, source, ContentStage::End))
    );
    assert_eq!(
        capture.content(2, second, ContentStage::End),
        Some(&[4u8; 8][..])
    );
}

#[test]
fn direct3d12_minimize_keeps_subresource_fragment_reuse_sources() {
    let dir = TempDir::new("d3d12-fragments");
    let input = dir.path().join("input.lcap");
    let source = id(1);
    let second = id(2);
    let queue = id(10);
    let records = vec![
        d3d12::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        d3d12::Record::Device(d3d12::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 1,
        }),
        d3d12::Record::Resource {
            id: source,
            created: 1,
            resource: d3d12_buffer("source", 32),
        },
        d3d12::Record::Resource {
            id: second,
            created: 1,
            resource: d3d12_buffer("second", 32),
        },
        d3d12::Record::Queue {
            id: queue,
            queue: d3d12::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        d3d12::Record::FrameBegin(1),
        d3d12::Record::Submission {
            frame: 1,
            submission: d3d12::Submission::Execute {
                queue,
                commands: Vec::new(),
            },
        },
        d3d12::Record::FrameEnd(1),
        d3d12::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: source,
            data: vec![1; 32],
        },
        d3d12::Record::FrameBegin(2),
        d3d12::Record::Submission {
            frame: 2,
            submission: d3d12::Submission::Execute {
                queue,
                commands: vec![copy12(second, source)],
            },
        },
        d3d12::Record::FrameEnd(2),
        d3d12::Record::ContentPartReuse(lampas_model::ContentPartReuse {
            frame: 2,
            stage: ContentStage::Start,
            resource: source,
            offset: 0,
            len: 16,
            total: 32,
            source: lampas_model::ContentSource::new(1, ContentStage::Start),
        }),
        d3d12::Record::ContentPart {
            frame: 2,
            stage: ContentStage::Start,
            resource: source,
            offset: 16,
            total: 32,
            data: vec![2; 16],
        },
        d3d12::Record::ContentPartReuse(lampas_model::ContentPartReuse {
            frame: 2,
            stage: ContentStage::End,
            resource: source,
            offset: 0,
            len: 16,
            total: 32,
            source: lampas_model::ContentSource::new(2, ContentStage::Start),
        }),
        d3d12::Record::ContentPart {
            frame: 2,
            stage: ContentStage::End,
            resource: source,
            offset: 16,
            total: 32,
            data: vec![3; 16],
        },
        d3d12::Record::Content {
            frame: 2,
            stage: ContentStage::End,
            resource: second,
            data: vec![4; 32],
        },
    ];
    direct3d_file::write(&input, &records).unwrap();
    let plan = load_plan(&input, Some(2)).unwrap();
    let output = dir.path().join("minimal.lcap");
    lampas_minimize::rewrite(
        &input,
        &output,
        plan.as_ref(),
        &Selection {
            roots: BTreeSet::from([0]),
            actions: BTreeSet::from([(0, 0)]),
        },
        true,
        None,
    )
    .unwrap();
    let capture =
        direct3d_file::Capture::load(&output, Verification::Complete).expect("minimized capture");
    assert_eq!(capture.frames.keys().copied().collect::<Vec<_>>(), vec![2]);
    let mut expected = vec![1u8; 16];
    expected.extend_from_slice(&[3u8; 16]);
    assert_eq!(
        capture.content(2, source, ContentStage::End),
        Some(expected.as_slice())
    );
    assert!(
        capture
            .contents
            .contains_key(&(1, source, ContentStage::Start))
    );
    assert!(
        capture
            .content_part_reuses
            .contains_key(&(2, source, ContentStage::Start))
    );
    assert_eq!(
        capture.content(2, second, ContentStage::End),
        Some(&[4u8; 32][..])
    );
}
