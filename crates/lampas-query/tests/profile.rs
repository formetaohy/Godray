use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::ObjectId;
use lampas_direct3d::file as d3d12_file;
use lampas_format::Verification;
use lampas_model::ContentStage;
use lampas_model::direct3d as d3d12;
use lampas_model::direct3d11 as d3d11;
use lampas_model::profile::ProfileSample;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!(
            "lampas-query-profile-{name}-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        Self(directory)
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

fn d3d12_buffer(name: &str) -> d3d12::ResourceDesc {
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
        kind: d3d12::ResourceKind::Buffer { size: 64 },
        placement: d3d12::ResourcePlacement::Committed,
    }
}

#[test]
fn direct3d_profile_text_renders_pass_nesting_and_share() {
    let directory = TempDir::new("d3d12");
    let path = directory.0.join("capture.lcap");
    let source = id(1);
    let destination = id(2);
    let records = vec![
        d3d12::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        d3d12::Record::Resource {
            id: source,
            created: 1,
            resource: d3d12_buffer("source"),
        },
        d3d12::Record::Resource {
            id: destination,
            created: 1,
            resource: d3d12_buffer("destination"),
        },
        d3d12::Record::Queue {
            id: id(10),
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
                queue: id(10),
                commands: vec![
                    d3d12::Command::CopyBufferRegion {
                        destination,
                        destination_offset: 0,
                        source,
                        source_offset: 0,
                        size: 64,
                    },
                    d3d12::Command::BeginRenderPass {
                        render_targets: Vec::new(),
                        depth_stencil: None,
                        flags: 0,
                    },
                    d3d12::Command::DrawInstanced {
                        vertex_count_per_instance: 3,
                        instance_count: 1,
                        start_vertex_location: 0,
                        start_instance_location: 0,
                    },
                    d3d12::Command::EndRenderPass,
                    d3d12::Command::DiscardResource {
                        resource: destination,
                        region: None,
                    },
                ],
            },
        },
        d3d12::Record::FrameEnd(1),
    ];
    d3d12_file::write(&path, &records).unwrap();
    let capture = d3d12_file::Capture::load(&path, Verification::Complete).unwrap();
    let profile = lampas_direct3d::windows::Profile {
        frame: 1,
        phases: vec![lampas_direct3d::windows::ProfilePhase {
            name: "replay",
            nanos: 5_000,
        }],
        commands: 5,
        resources: 2,
        submissions: 1,
        total_nanos: 7_000,
        validation: None,
        diagnostics: Vec::new(),
        samples: Some(vec![
            ProfileSample {
                event: 1,
                nanos: Some(10.0),
                counters: Vec::new(),
            },
            ProfileSample {
                event: 2,
                nanos: Some(100.0),
                counters: Vec::new(),
            },
            ProfileSample {
                event: 3,
                nanos: Some(60.0),
                counters: vec![
                    lampas_model::profile::CounterValue::new(
                        lampas_model::profile::PipelineCounter::InputAssemblyVertices,
                        3,
                    ),
                    lampas_model::profile::CounterValue::new(
                        lampas_model::profile::PipelineCounter::FragmentShaderInvocations,
                        128,
                    ),
                ],
            },
            ProfileSample {
                event: 5,
                nanos: Some(20.0),
                counters: Vec::new(),
            },
        ]),
    };
    let text = lampas_query::adapter::direct3d::profile_text(&capture, 1, &profile);
    assert!(text.contains("profile frame 1"), "{text}");
    assert!(text.contains("phase replay 5us"), "{text}");
    assert!(
        text.contains("gpu total=130ns measured=4 spans=4"),
        "{text}"
    );
    assert!(
        text.contains("2 pass 100ns 76.9% - \"begin-render-pass targets 0 depth none flags 0x0\""),
        "{text}"
    );
    assert!(
        text.contains(
            "3 draw 60ns 46.2% 2 \"draw vertices 3 instances 1 first 0 first-instance 0\""
        ),
        "{text}"
    );
    assert!(
        text.contains("5 copy 20ns 15.4% - \"discard #2\" -"),
        "{text}"
    );
    assert!(
        text.contains("event kind gpu share pass label counters"),
        "{text}"
    );
    assert!(
        text.contains("\"input assembly vertices=3,fragment shader invocations=128\""),
        "{text}"
    );
}

#[test]
fn direct3d11_profile_text_renders_action_spans() {
    let directory = TempDir::new("d3d11");
    let path = directory.0.join("capture.lcap");
    let source = id(1);
    let destination = id(2);
    let records = vec![
        d3d11::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        d3d11::Record::Resource {
            id: source,
            resource: d3d11::ResourceDesc {
                kind: d3d11::ResourceKind::Buffer(d3d11::BufferDesc {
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
        d3d11::Record::Resource {
            id: destination,
            resource: d3d11::ResourceDesc {
                kind: d3d11::ResourceKind::Buffer(d3d11::BufferDesc {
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
        d3d11::Record::FrameBegin(1),
        d3d11::Record::Commands {
            frame: 1,
            commands: vec![
                d3d11::Command::CopyResource {
                    destination,
                    source,
                },
                d3d11::Command::Draw {
                    vertex_count: 3,
                    start_vertex: 0,
                },
                d3d11::Command::ClearState,
            ],
        },
        d3d11::Record::FrameEnd(1),
        d3d11::Record::Content {
            frame: 1,
            stage: ContentStage::Start,
            resource: source,
            data: vec![0; 64],
        },
    ];
    lampas_direct3d::d3d11::write(&path, &records).unwrap();
    let capture = lampas_direct3d::d3d11::Capture::load(&path, Verification::Complete).unwrap();
    let profile = lampas_direct3d::windows::Profile {
        frame: 1,
        phases: vec![lampas_direct3d::windows::ProfilePhase {
            name: "commands",
            nanos: 2_000,
        }],
        commands: 3,
        resources: 2,
        submissions: 1,
        total_nanos: 4_000,
        validation: None,
        diagnostics: Vec::new(),
        samples: Some(vec![
            ProfileSample {
                event: 1,
                nanos: Some(40.0),
                counters: Vec::new(),
            },
            ProfileSample {
                event: 2,
                nanos: Some(60.0),
                counters: Vec::new(),
            },
        ]),
    };
    let text = lampas_query::adapter::direct3d11::profile_text(&capture, 1, &profile);
    assert!(text.contains("profile frame 1"), "{text}");
    assert!(text.contains("phase commands 2us"), "{text}");
    assert!(
        text.contains("gpu total=100ns measured=2 spans=2"),
        "{text}"
    );
    assert!(
        text.contains("1 copy 40ns 40% - \"copy-resource #1 -> #2\""),
        "{text}"
    );
    assert!(
        text.contains("2 draw 60ns 60% - \"draw vertices 3 first 0\""),
        "{text}"
    );
    assert!(!text.contains("clear-state"), "{text}");
}
