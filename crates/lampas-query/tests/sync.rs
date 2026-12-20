use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::{GraphicsApi, ObjectId};
use lampas_direct3d::d3d11;
use lampas_direct3d::file as d3d12_file;
use lampas_format::Verification;
use lampas_frame::access::{bits, stage};
use lampas_frame::capture::FrameOp;
use lampas_frame::{Capture as VkCapture, Frame as VkFrame};
use lampas_metal::file as metal_file;
use lampas_model::direct3d as md12;
use lampas_model::direct3d11 as md11;
use lampas_model::metal as mdmetal;
use lampas_model::vulkan::{
    Buffer, BufferBarrier, Command, EventDependency, EventStates, Image, ImageBarrier,
    MemoryBarrier, MemoryBinding, Object, QueueInfo, Recording, SemaphoreSignal, Submission,
    SubmissionKind, SubresourceRange,
};

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lampas-query-sync-{name}-{}-{sequence}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn buffer_object() -> Object {
    Object::Buffer(Buffer {
        size: 128,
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
    })
}

fn vulkan_capture() -> VkCapture {
    let mut capture = VkCapture::blank(GraphicsApi::Vulkan);
    capture.queues.insert(
        0,
        QueueInfo {
            id: 0,
            device: 0,
            family: 0,
            index: 0,
        },
    );
    capture
        .objects
        .insert(id(21), Some(0), "constants".to_owned(), buffer_object());
    let commands = vec![Command::Barrier {
        dependency_flags: 0,
        memory_barriers: vec![MemoryBarrier {
            source_stage: stage::TRANSFER,
            source_access: bits::TRANSFER_WRITE,
            source_access_3: 0,
            destination_stage: stage::VERTEX_SHADER,
            destination_access: bits::UNIFORM_READ,
            destination_access_3: 0,
        }],
        buffer_barriers: vec![BufferBarrier {
            buffer: Some(id(21)),
            offset: 16,
            size: 32,
            source_stage: stage::TRANSFER,
            source_access: bits::TRANSFER_WRITE,
            source_access_3: 0,
            destination_stage: stage::VERTEX_SHADER,
            destination_access: bits::UNIFORM_READ,
            destination_access_3: 0,
            source_queue_family: u32::MAX,
            destination_queue_family: u32::MAX,
        }],
        image_barriers: Vec::new(),
        tensor_barriers: Vec::new(),
        sync2: true,
    }];
    capture.seed_commands(1, id(101), commands);
    capture.frame_ops.push(FrameOp::Submit(Submission {
        sequence: 1,
        queue: 0,
        frame_index: 0,
        descriptor_sequence: 0,
        kind: SubmissionKind::Submit,
        command_buffer_device_masks: Vec::new(),
        command_buffers: vec![Recording {
            buffer: id(101),
            recording: 1,
        }],
        waits: Vec::<SemaphoreSignal>::new(),
        signals: Vec::<SemaphoreSignal>::new(),
        fence: ObjectId::NONE,
        counter_pass_index: None,
    }));
    capture
}

#[test]
fn vulkan_ownership_transfer_stage_mask_requires_use_all_stages_flag() {
    for (flag, expected) in [(0, "ALL_COMMANDS"), (0x20, "TRANSFER")] {
        let mut capture = VkCapture::blank(GraphicsApi::Vulkan);
        capture.queues.insert(
            0,
            QueueInfo {
                id: 0,
                device: 0,
                family: 0,
                index: 0,
            },
        );
        capture.queues.insert(
            1,
            QueueInfo {
                id: 1,
                device: 0,
                family: 1,
                index: 0,
            },
        );
        capture
            .objects
            .insert(id(21), Some(0), "constants".to_owned(), buffer_object());
        capture.seed_commands(
            1,
            id(101),
            vec![Command::Barrier {
                dependency_flags: flag,
                memory_barriers: Vec::new(),
                buffer_barriers: vec![BufferBarrier {
                    buffer: Some(id(21)),
                    offset: 0,
                    size: 128,
                    source_stage: stage::TRANSFER,
                    source_access: bits::TRANSFER_WRITE,
                    source_access_3: 0x11,
                    destination_stage: stage::TRANSFER,
                    destination_access: bits::TRANSFER_WRITE,
                    destination_access_3: 0x22,
                    source_queue_family: 0,
                    destination_queue_family: 1,
                }],
                image_barriers: Vec::new(),
                tensor_barriers: Vec::new(),
                sync2: true,
            }],
        );
        capture.frame_ops.push(FrameOp::Submit(Submission {
            sequence: 1,
            queue: 0,
            frame_index: 0,
            descriptor_sequence: 0,
            kind: SubmissionKind::Submit,
            command_buffer_device_masks: Vec::new(),
            command_buffers: vec![Recording {
                buffer: id(101),
                recording: 1,
            }],
            waits: Vec::<SemaphoreSignal>::new(),
            signals: Vec::<SemaphoreSignal>::new(),
            fence: ObjectId::NONE,
            counter_pass_index: None,
        }));
        let frame = VkFrame::build(&capture, 0).unwrap();
        let report = lampas_query::adapter::vulkan::sync_report(&capture, &frame);
        assert_eq!(report.operations.len(), 1);
        let operation = &report.operations[0];
        assert_eq!(operation.kind, "ownership");
        assert_eq!(operation.source_stage.as_deref(), Some(expected));
        assert_eq!(operation.destination_stage.as_deref(), Some(expected));
        assert_eq!(operation.source_access_3.as_deref(), Some("0x11"));
        assert_eq!(operation.destination_access_3.as_deref(), Some("0x22"));
        if flag == 0x20 {
            assert!(
                operation.flags.as_deref().is_some_and(
                    |flags| flags.contains("QUEUE_FAMILY_OWNERSHIP_TRANSFER_USE_ALL_STAGES")
                ),
                "{operation:?}"
            );
        }
    }
}

#[test]
fn vulkan_sync_lists_memory_and_buffer_barriers() {
    let capture = vulkan_capture();
    let frame = VkFrame::build(&capture, 0).unwrap();
    let report = lampas_query::adapter::vulkan::sync_report(&capture, &frame);
    assert_eq!(report.frame, 0);
    assert_eq!(report.operations.len(), 2);
    let global = &report.operations[0];
    assert_eq!(global.kind, "global-barrier");
    assert!(global.resource.is_none());
    assert_eq!(global.range.as_deref(), Some("*"));
    assert_eq!(global.source_stage.as_deref(), Some("TRANSFER"));
    assert_eq!(global.source_access.as_deref(), Some("TRANSFER_WRITE"));
    assert_eq!(global.destination_stage.as_deref(), Some("VERTEX_SHADER"));
    assert_eq!(global.destination_access.as_deref(), Some("UNIFORM_READ"));
    let buffer = &report.operations[1];
    assert_eq!(buffer.kind, "barrier");
    assert_eq!(buffer.resource, Some(id(21)));
    assert_eq!(buffer.resource_kind.as_deref(), Some("buffer"));
    assert_eq!(buffer.resource_name.as_deref(), Some("constants"));
    assert_eq!(buffer.range.as_deref(), Some("16+32"));
    assert_eq!(buffer.source_stage.as_deref(), Some("TRANSFER"));
    assert_eq!(buffer.destination_stage.as_deref(), Some("VERTEX_SHADER"));

    let by_resource = lampas_query::SyncFilter {
        resource: Some(21),
        ..Default::default()
    };
    let filtered = report.clone().filtered(&by_resource);
    assert_eq!(filtered.operations.len(), 1);
    assert_eq!(filtered.operations[0].resource, Some(id(21)));
    let by_event = lampas_query::SyncFilter {
        event: Some(0),
        ..Default::default()
    };
    let by_event = report.clone().filtered(&by_event);
    assert!(by_event.operations.is_empty());
    let text = report.text();
    assert!(text.contains("sync frame=0 operations=2"), "{text}");
    assert!(
        text.contains("kind=barrier resource=21 resource_kind=buffer name=constants range=16+32"),
        "{text}"
    );
}

fn direct3d12_records(commands: Vec<md12::Command>) -> Vec<md12::Record> {
    vec![
        md12::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md12::Record::CaptureInfo(md12::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md12::Record::Device(md12::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        md12::Record::Resource {
            id: id(1),
            created: 1,
            resource: md12::ResourceDesc {
                name: "target".to_owned(),
                heap: md12::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md12::ResourceKind::Buffer { size: 64 },
                placement: md12::ResourcePlacement::Committed,
            },
        },
        md12::Record::Queue {
            id: id(20),
            queue: md12::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md12::Record::FrameBegin(1),
        md12::Record::Submission {
            frame: 1,
            submission: md12::Submission::Execute {
                queue: id(20),
                commands,
            },
        },
        md12::Record::FrameEnd(1),
    ]
}

#[test]
fn direct3d12_sync_lists_classic_and_enhanced_barriers() {
    let scratch = Scratch::new("d3d12");
    let path = scratch.0.join("capture.lcap");
    let records = direct3d12_records(vec![
        md12::Command::Barrier(md12::ResourceBarrier::Transition {
            resource: id(1),
            subresource: u32::MAX,
            before: 0x40 | 0x80,
            after: 0x4,
            flags: 0,
        }),
        md12::Command::Barrier(md12::ResourceBarrier::Uav {
            resource: Some(id(1)),
        }),
        md12::Command::EnhancedBarriers {
            barriers: vec![
                md12::EnhancedBarrier::Texture {
                    resource: id(1),
                    range: md12::BarrierSubresourceRange {
                        index_or_first_mip: 0,
                        num_mip_levels: 1,
                        first_array_slice: 0,
                        num_array_slices: 1,
                        first_plane: 0,
                        num_planes: 1,
                    },
                    sync_before: 0x200,
                    sync_after: 0x40,
                    access_before: 0x800,
                    access_after: 0x4,
                    layout_before: 7,
                    layout_after: 2,
                    flags: 1,
                },
                md12::EnhancedBarrier::Buffer {
                    resource: id(1),
                    offset: 16,
                    size: 32,
                    sync_before: 0x80,
                    sync_after: 0x10,
                    access_before: 0x10,
                    access_after: 0x80,
                },
                md12::EnhancedBarrier::Global {
                    sync_before: 0x1,
                    sync_after: 0x1,
                    access_before: 0,
                    access_after: 0,
                },
            ],
        },
        md12::Command::Barrier(md12::ResourceBarrier::Aliasing {
            before: Some(id(1)),
            after: None,
        }),
    ]);
    d3d12_file::write(&path, &records).unwrap();
    let capture = d3d12_file::Capture::load(&path, Verification::Complete).unwrap();
    let report = lampas_query::adapter::direct3d::sync_report(&capture, 1);
    assert_eq!(report.frame, 1);
    assert_eq!(report.operations.len(), 6);
    let transition = &report.operations[0];
    assert_eq!(transition.event, 1);
    assert_eq!(transition.kind, "transition");
    assert_eq!(transition.resource, Some(id(1)));
    assert_eq!(transition.resource_kind.as_deref(), Some("buffer"));
    assert_eq!(transition.resource_name.as_deref(), Some("target"));
    assert_eq!(transition.range.as_deref(), Some("all"));
    assert_eq!(transition.before.as_deref(), Some("ALL_SHADER_RESOURCE"));
    assert_eq!(transition.after.as_deref(), Some("RENDER_TARGET"));
    assert_eq!(report.operations[1].kind, "uav-barrier");
    assert_eq!(report.operations[2].kind, "enhanced-texture");
    assert_eq!(report.operations[2].before.as_deref(), Some("COPY_SOURCE"));
    assert_eq!(report.operations[2].after.as_deref(), Some("RENDER_TARGET"));
    assert_eq!(report.operations[2].source_stage.as_deref(), Some("COPY"));
    assert_eq!(
        report.operations[2].destination_stage.as_deref(),
        Some("RENDER_TARGET")
    );
    assert_eq!(
        report.operations[2].source_access.as_deref(),
        Some("COPY_SOURCE")
    );
    assert_eq!(report.operations[2].flags.as_deref(), Some("DISCARD"));
    assert_eq!(report.operations[3].kind, "enhanced-buffer");
    assert_eq!(report.operations[3].range.as_deref(), Some("offset=16+32"));
    assert_eq!(report.operations[4].kind, "global-barrier");
    assert!(report.operations[4].resource.is_none());
    assert_eq!(report.operations[5].kind, "aliasing-barrier");
    assert_eq!(
        report.operations[5].detail.as_deref(),
        Some("before=1 after=global")
    );
    assert_eq!(report.diagnostics.len(), 1);
    let diagnostic = &report.diagnostics[0];
    assert_eq!(diagnostic.event, 1);
    assert_eq!(diagnostic.kind, "state-mismatch");
    assert_eq!(diagnostic.resource, Some(id(1)));
    assert_eq!(diagnostic.resource_kind.as_deref(), Some("buffer"));
    assert_eq!(diagnostic.resource_name.as_deref(), Some("target"));
    assert_eq!(diagnostic.expected.as_deref(), Some("COMMON"));
    assert_eq!(diagnostic.declared.as_deref(), Some("ALL_SHADER_RESOURCE"));
    let filtered = report.text();
    assert!(
        filtered.contains("sync frame=1 operations=6 diagnostics=1"),
        "{filtered}"
    );
    assert!(
        filtered.contains(
            "diagnostic event=1 kind=state-mismatch resource=1 resource_kind=buffer name=target"
        ),
        "{filtered}"
    );
    assert!(
        filtered.contains(
            "op event=1 kind=transition resource=1 resource_kind=buffer name=target range=all"
        ),
        "{filtered}"
    );
    assert!(
        filtered.contains("source_stage=COPY source_access=COPY_SOURCE"),
        "{filtered}"
    );
}

#[test]
fn vulkan_sync_diagnoses_layout_mismatches_and_filters_timeline() {
    let mut capture = VkCapture::blank(GraphicsApi::Vulkan);
    capture.queues.insert(
        0,
        QueueInfo {
            id: 0,
            device: 0,
            family: 0,
            index: 0,
        },
    );
    capture.objects.insert(
        id(22),
        Some(0),
        "color".to_owned(),
        Object::Image(Image {
            extent: [64, 64, 1],
            format: 37,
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
        }),
    );
    let range = SubresourceRange {
        aspect: 1,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };
    let barrier = |old_layout, new_layout| Command::Barrier {
        dependency_flags: 0,
        memory_barriers: Vec::new(),
        buffer_barriers: Vec::new(),
        image_barriers: vec![ImageBarrier {
            image: Some(id(22)),
            old_layout,
            new_layout,
            range,
            source_stage: stage::TRANSFER,
            source_access: bits::TRANSFER_WRITE,
            source_access_3: 0,
            destination_stage: stage::FRAGMENT_SHADER,
            destination_access: bits::SHADER_READ,
            destination_access_3: 0,
            source_queue_family: u32::MAX,
            destination_queue_family: u32::MAX,
        }],
        tensor_barriers: Vec::new(),
        sync2: true,
    };
    capture.seed_commands(1, id(101), vec![barrier(0, 5), barrier(7, 6)]);
    capture.frame_ops.push(FrameOp::Submit(Submission {
        sequence: 1,
        queue: 0,
        frame_index: 0,
        descriptor_sequence: 0,
        kind: SubmissionKind::Submit,
        command_buffer_device_masks: Vec::new(),
        command_buffers: vec![Recording {
            buffer: id(101),
            recording: 1,
        }],
        waits: Vec::<SemaphoreSignal>::new(),
        signals: Vec::<SemaphoreSignal>::new(),
        fence: ObjectId::NONE,
        counter_pass_index: None,
    }));
    let frame = VkFrame::build(&capture, 0).unwrap();
    let report = lampas_query::adapter::vulkan::sync_report(&capture, &frame);
    assert_eq!(report.operations.len(), 2);
    assert_eq!(report.operations[0].before.as_deref(), Some("UNDEFINED"));
    assert_eq!(
        report.operations[0].after.as_deref(),
        Some("SHADER_READ_ONLY_OPTIMAL")
    );
    assert_eq!(
        report.operations[1].before.as_deref(),
        Some("TRANSFER_DST_OPTIMAL")
    );
    assert_eq!(
        report.operations[1].after.as_deref(),
        Some("TRANSFER_SRC_OPTIMAL")
    );
    assert_eq!(report.diagnostics.len(), 1);
    let diagnostic = &report.diagnostics[0];
    assert_eq!(diagnostic.event, report.operations[1].event);
    assert_eq!(diagnostic.kind, "layout-mismatch");
    assert_eq!(diagnostic.resource, Some(id(22)));
    assert_eq!(diagnostic.resource_kind.as_deref(), Some("image"));
    assert_eq!(diagnostic.resource_name.as_deref(), Some("color"));
    assert_eq!(
        diagnostic.expected.as_deref(),
        Some("SHADER_READ_ONLY_OPTIMAL")
    );
    assert_eq!(diagnostic.declared.as_deref(), Some("TRANSFER_DST_OPTIMAL"));
    assert!(
        diagnostic
            .message
            .contains("tracked layout is SHADER_READ_ONLY_OPTIMAL")
    );
    let text = report.text();
    assert!(
        text.contains("sync frame=0 operations=2 diagnostics=1"),
        "{text}"
    );
    assert!(text.contains("diagnostic event="), "{text}");
    assert!(
        text.contains("expected=SHADER_READ_ONLY_OPTIMAL declared=TRANSFER_DST_OPTIMAL"),
        "{text}"
    );

    let transition = report.clone().filtered(&lampas_query::SyncFilter {
        kinds: vec!["barrier".to_owned()],
        ..Default::default()
    });
    assert_eq!(transition.operations.len(), 2);
    assert_eq!(transition.diagnostics.len(), 1);
    let read_only = report.clone().filtered(&lampas_query::SyncFilter {
        layout: Some("shader_read_only_optimal".to_owned()),
        ..Default::default()
    });
    assert_eq!(read_only.operations.len(), 1);
    assert_eq!(read_only.diagnostics.len(), 1);
    let event = report.diagnostics[0].event;
    let by_range = report.clone().filtered(&lampas_query::SyncFilter {
        from: Some(event),
        to: Some(event),
        ..Default::default()
    });
    assert_eq!(by_range.operations.len(), 1);
    assert_eq!(by_range.diagnostics.len(), 1);
    let empty = report.clone().filtered(&lampas_query::SyncFilter {
        kinds: vec!["global-barrier".to_owned()],
        ..Default::default()
    });
    assert!(empty.operations.is_empty());
    assert_eq!(empty.diagnostics.len(), 1);
}

#[test]
fn direct3d12_split_barriers_diagnose_closure_mismatches_and_queues() {
    let scratch = Scratch::new("d3d12-split");
    let path = scratch.0.join("capture.lcap");
    let transition = |before, after, flags| {
        md12::Command::Barrier(md12::ResourceBarrier::Transition {
            resource: id(1),
            subresource: u32::MAX,
            before,
            after,
            flags,
        })
    };
    let records = vec![
        md12::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md12::Record::CaptureInfo(md12::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md12::Record::Device(md12::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        md12::Record::Resource {
            id: id(1),
            created: 1,
            resource: md12::ResourceDesc {
                name: "target".to_owned(),
                heap: md12::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md12::ResourceKind::Buffer { size: 64 },
                placement: md12::ResourcePlacement::Committed,
            },
        },
        md12::Record::Queue {
            id: id(20),
            queue: md12::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md12::Record::Queue {
            id: id(21),
            queue: md12::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md12::Record::FrameBegin(1),
        md12::Record::Submission {
            frame: 1,
            submission: md12::Submission::Execute {
                queue: id(20),
                commands: vec![
                    transition(0, 4, 1),
                    transition(0, 4, 2),
                    transition(4, 0, 2),
                    transition(0, 8, 1),
                    transition(0, 8, 1),
                ],
            },
        },
        md12::Record::Submission {
            frame: 1,
            submission: md12::Submission::Execute {
                queue: id(21),
                commands: vec![transition(0, 8, 2)],
            },
        },
        md12::Record::Submission {
            frame: 1,
            submission: md12::Submission::Execute {
                queue: id(20),
                commands: vec![
                    transition(8, 0, 1),
                    transition(8, 0x40, 2),
                    transition(0x40, 0, 1),
                ],
            },
        },
        md12::Record::FrameEnd(1),
    ];
    d3d12_file::write(&path, &records).unwrap();
    let capture = d3d12_file::Capture::load(&path, Verification::Complete).unwrap();
    let report = lampas_query::adapter::direct3d::sync_report(&capture, 1);
    assert_eq!(report.operations.len(), 9);
    assert_eq!(report.operations[0].flags.as_deref(), Some("BEGIN_ONLY"));
    assert_eq!(report.operations[1].flags.as_deref(), Some("END_ONLY"));
    let kinds: Vec<(u32, &str)> = report
        .diagnostics
        .iter()
        .map(|diagnostic| (diagnostic.event, diagnostic.kind))
        .collect();
    assert_eq!(
        kinds,
        vec![
            (3, "split-unmatched"),
            (5, "split-conflict"),
            (6, "split-queue-mismatch"),
            (8, "split-state-mismatch"),
            (9, "split-unclosed"),
        ],
        "{:?}",
        report.diagnostics
    );
    let queue = report
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.kind == "split-queue-mismatch")
        .unwrap();
    assert_eq!(queue.expected.as_deref(), Some("queue=20"));
    assert_eq!(queue.declared.as_deref(), Some("queue=21"));
    let state = report
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.kind == "split-state-mismatch")
        .unwrap();
    assert_eq!(state.expected.as_deref(), Some("UNORDERED_ACCESS->COMMON"));
    assert_eq!(
        state.declared.as_deref(),
        Some("UNORDERED_ACCESS->NON_PIXEL_SHADER_RESOURCE")
    );
    let unclosed = report
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.kind == "split-unclosed")
        .unwrap();
    assert_eq!(unclosed.resource, Some(id(1)));
    assert_eq!(unclosed.expected.as_deref(), Some("COMMON"));
    assert_eq!(unclosed.declared.as_deref(), Some("pending"));
    let text = report.text();
    assert!(text.contains("kind=split-unclosed"), "{text}");
    assert!(text.contains("kind=split-queue-mismatch"), "{text}");
}

#[test]
fn direct3d12_enhanced_split_barriers_diagnose_texture_and_buffer_closure() {
    let scratch = Scratch::new("d3d12-enhanced-split");
    let path = scratch.0.join("capture.lcap");
    let records = vec![
        md12::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md12::Record::CaptureInfo(md12::CaptureInfo {
            tool_version: "0.1.0".to_owned(),
            feature_level: 0xc000,
            executable: "probe.exe".to_owned(),
            started_unix_seconds: 1,
            process_id: 2,
        }),
        md12::Record::Device(md12::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
        }),
        md12::Record::Resource {
            id: id(1),
            created: 1,
            resource: md12::ResourceDesc {
                name: "texture".to_owned(),
                heap: md12::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: Some(0),
                castable_formats: Vec::new(),
                clear: None,
                kind: md12::ResourceKind::Texture(md12::TextureDesc {
                    dimension: md12::TextureDimension::Texture2D,
                    width: 8,
                    height: 8,
                    depth_or_array_size: 1,
                    mip_levels: 1,
                    format: 28,
                    sample_count: 1,
                    sample_quality: 0,
                    layout: 0,
                    layout_guid: None,
                    sampler_feedback_mip_region: [0; 3],
                }),
                placement: md12::ResourcePlacement::Committed,
            },
        },
        md12::Record::Resource {
            id: id(2),
            created: 1,
            resource: md12::ResourceDesc {
                name: "buffer".to_owned(),
                heap: md12::HeapType::Default,
                heap_flags: 0,
                alignment: 0,
                flags: 0,
                initial_state: 0,
                initial_layout: None,
                castable_formats: Vec::new(),
                clear: None,
                kind: md12::ResourceKind::Buffer { size: 64 },
                placement: md12::ResourcePlacement::Committed,
            },
        },
        md12::Record::Queue {
            id: id(20),
            queue: md12::QueueDesc {
                queue_type: 0,
                priority: 0,
                flags: 0,
                node_mask: 0,
            },
            timestamp_frequency: 1,
        },
        md12::Record::FrameBegin(1),
        md12::Record::Submission {
            frame: 1,
            submission: md12::Submission::Execute {
                queue: id(20),
                commands: vec![
                    md12::Command::EnhancedBarriers {
                        barriers: vec![md12::EnhancedBarrier::Texture {
                            resource: id(1),
                            range: md12::BarrierSubresourceRange {
                                index_or_first_mip: 0,
                                num_mip_levels: 1,
                                first_array_slice: 0,
                                num_array_slices: 1,
                                first_plane: 0,
                                num_planes: 1,
                            },
                            sync_before: 0x80,
                            sync_after: 0x8000_0000,
                            access_before: 0x10,
                            access_after: 0x80,
                            layout_before: 0,
                            layout_after: 3,
                            flags: 0,
                        }],
                    },
                    md12::Command::EnhancedBarriers {
                        barriers: vec![md12::EnhancedBarrier::Texture {
                            resource: id(1),
                            range: md12::BarrierSubresourceRange {
                                index_or_first_mip: 0,
                                num_mip_levels: 1,
                                first_array_slice: 0,
                                num_array_slices: 1,
                                first_plane: 0,
                                num_planes: 1,
                            },
                            sync_before: 0x8000_0000,
                            sync_after: 0x10,
                            access_before: 0x10,
                            access_after: 0x80,
                            layout_before: 0,
                            layout_after: 2,
                            flags: 0,
                        }],
                    },
                    md12::Command::EnhancedBarriers {
                        barriers: vec![md12::EnhancedBarrier::Texture {
                            resource: id(1),
                            range: md12::BarrierSubresourceRange {
                                index_or_first_mip: 0,
                                num_mip_levels: 1,
                                first_array_slice: 0,
                                num_array_slices: 1,
                                first_plane: 0,
                                num_planes: 1,
                            },
                            sync_before: 0x10,
                            sync_after: 0x8000_0000,
                            access_before: 0x4,
                            access_after: 0x8,
                            layout_before: 2,
                            layout_after: 4,
                            flags: 0,
                        }],
                    },
                    md12::Command::EnhancedBarriers {
                        barriers: vec![md12::EnhancedBarrier::Buffer {
                            resource: id(2),
                            offset: 0,
                            size: 64,
                            sync_before: 0x80,
                            sync_after: 0x8000_0000,
                            access_before: 0x10,
                            access_after: 0x80,
                        }],
                    },
                    md12::Command::EnhancedBarriers {
                        barriers: vec![md12::EnhancedBarrier::Buffer {
                            resource: id(2),
                            offset: 0,
                            size: 64,
                            sync_before: 0x10,
                            sync_after: 0x8000_0000,
                            access_before: 0x80,
                            access_after: 0x80,
                        }],
                    },
                ],
            },
        },
        md12::Record::FrameEnd(1),
    ];
    d3d12_file::write(&path, &records).unwrap();
    let capture = d3d12_file::Capture::load(&path, Verification::Complete).unwrap();
    let report = lampas_query::adapter::direct3d::sync_report(&capture, 1);
    let kinds: Vec<(u32, &str)> = report
        .diagnostics
        .iter()
        .map(|diagnostic| (diagnostic.event, diagnostic.kind))
        .collect();
    assert!(
        kinds.contains(&(2, "split-state-mismatch")),
        "{:?}",
        report.diagnostics
    );
    assert!(
        kinds.contains(&(3, "split-unclosed")),
        "{:?}",
        report.diagnostics
    );
    assert!(
        kinds.contains(&(5, "split-conflict")),
        "{:?}",
        report.diagnostics
    );
    assert!(
        report.operations[0]
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("split=begin")),
        "{:?}",
        report.operations
    );
    let text = report.text();
    assert!(text.contains("split=end"), "{text}");
}

#[test]
fn vulkan_event_split_barriers_diagnose_signaling_queues_and_closure() {
    let mut capture = VkCapture::blank(GraphicsApi::Vulkan);
    for queue in 0..=1 {
        capture.queues.insert(
            queue,
            QueueInfo {
                id: queue,
                device: 0,
                family: 0,
                index: queue,
            },
        );
    }
    capture.objects.insert(
        id(31),
        Some(0),
        "split".to_owned(),
        Object::Event(lampas_model::vulkan::query::EventObject { flags: 0 }),
    );
    capture.objects.insert(
        id(32),
        Some(0),
        "presignaled".to_owned(),
        Object::Event(lampas_model::vulkan::query::EventObject { flags: 0 }),
    );
    capture.objects.insert(
        id(36),
        Some(0),
        "cross".to_owned(),
        Object::Event(lampas_model::vulkan::query::EventObject { flags: 0 }),
    );
    let dependency = |destination_stage| EventDependency {
        dependency_flags: 0,
        source_stage: stage::COMPUTE_SHADER,
        destination_stage,
        memory_barriers: Vec::new(),
        buffer_barriers: Vec::new(),
        image_barriers: Vec::new(),
        tensor_barriers: Vec::new(),
    };
    let wait = |events: Vec<ObjectId>, destination_stage| Command::WaitEvents {
        events,
        dependencies: vec![dependency(destination_stage)],
        sync2: true,
    };
    capture.seed_commands(
        1,
        id(101),
        vec![
            Command::SetEvent {
                event: id(31),
                dependency: Some(dependency(stage::COMPUTE_SHADER)),
                sync2: true,
            },
            wait(vec![id(31)], stage::TRANSFER),
            wait(vec![id(32)], stage::TRANSFER),
            Command::SetEvent {
                event: id(33),
                dependency: Some(dependency(stage::COMPUTE_SHADER)),
                sync2: true,
            },
            Command::ResetEvent {
                event: id(33),
                stage: stage::COMPUTE_SHADER,
                sync2: true,
            },
            Command::SetEvent {
                event: id(36),
                dependency: Some(dependency(stage::COMPUTE_SHADER)),
                sync2: true,
            },
        ],
    );
    capture.seed_commands(
        2,
        id(102),
        vec![
            Command::SetEvent {
                event: id(34),
                dependency: Some(dependency(stage::COMPUTE_SHADER)),
                sync2: true,
            },
            wait(vec![id(36), id(35)], stage::TRANSFER),
        ],
    );
    capture.frame_ops.push(FrameOp::EventStates(EventStates {
        sequence: 0,
        frame_index: 0,
        states: vec![(id(32), true)],
    }));
    for (sequence, queue, recording, buffer) in [(1, 0, 1, 101), (2, 1, 2, 102)] {
        capture.frame_ops.push(FrameOp::Submit(Submission {
            sequence,
            queue,
            frame_index: 0,
            descriptor_sequence: 0,
            kind: SubmissionKind::Submit,
            command_buffer_device_masks: Vec::new(),
            command_buffers: vec![Recording {
                buffer: id(buffer),
                recording,
            }],
            waits: Vec::<SemaphoreSignal>::new(),
            signals: Vec::<SemaphoreSignal>::new(),
            fence: ObjectId::NONE,
            counter_pass_index: None,
        }));
    }
    let frame = VkFrame::build(&capture, 0).unwrap();
    let report = lampas_query::adapter::vulkan::sync_report(&capture, &frame);
    assert!(
        report
            .operations
            .iter()
            .any(|row| row.kind == "event-set" && row.resource == Some(id(31))),
        "{:?}",
        report.operations
    );
    assert!(
        report
            .operations
            .iter()
            .any(|row| row.kind == "event-wait" && row.detail.as_deref() == Some("events=32")),
        "{:?}",
        report.operations
    );
    let kinds: Vec<&str> = report
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.kind)
        .collect();
    assert!(
        kinds.contains(&"event-unsignaled"),
        "{:?}",
        report.diagnostics
    );
    assert!(
        kinds.contains(&"split-unclosed"),
        "{:?}",
        report.diagnostics
    );
    assert!(
        kinds.contains(&"split-queue-mismatch"),
        "{:?}",
        report.diagnostics
    );
    let queue = report
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.kind == "split-queue-mismatch")
        .unwrap();
    assert_eq!(queue.resource, Some(id(36)));
    assert_eq!(queue.expected.as_deref(), Some("queue=0"));
    assert_eq!(queue.declared.as_deref(), Some("queue=1"));
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.kind == "event-unsignaled"
                && diagnostic.resource == Some(id(32))),
        "{:?}",
        report.diagnostics
    );
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.resource == Some(id(33))),
        "reset closes the event split without diagnostics: {:?}",
        report.diagnostics
    );
    let unclosed = report
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.kind == "split-unclosed")
        .unwrap();
    assert_eq!(unclosed.resource, Some(id(34)));
}

#[test]
fn direct3d11_sync_lists_tiled_resource_barriers() {
    let scratch = Scratch::new("d3d11");
    let path = scratch.0.join("capture.lcap");
    let resource = |size: u64| md11::ResourceDesc {
        kind: md11::ResourceKind::Buffer(md11::BufferDesc {
            byte_width: size as u32,
            usage: 0,
            bind_flags: 0,
            cpu_access_flags: 0,
            misc_flags: 0,
            structure_byte_stride: 0,
        }),
        initial: None,
    };
    let records = vec![
        md11::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        md11::Record::Device(md11::DeviceInfo {
            name: "adapter".to_owned(),
            adapter_luid: 3,
            feature_level: 0xb000,
        }),
        md11::Record::Resource {
            id: id(1),
            resource: resource(64),
        },
        md11::Record::FrameBegin(1),
        md11::Record::Commands {
            frame: 1,
            commands: vec![md11::Command::TiledResourceBarrier {
                before: Some(id(1)),
                after: None,
            }],
        },
        md11::Record::FrameEnd(1),
    ];
    d3d11::write(&path, &records).unwrap();
    let capture = d3d11::Capture::load(&path, Verification::Complete).unwrap();
    let report = lampas_query::adapter::direct3d11::sync_report(&capture, 1);
    assert_eq!(report.operations.len(), 1);
    let row = &report.operations[0];
    assert_eq!(row.event, 1);
    assert_eq!(row.kind, "tiled-resource-barrier");
    assert_eq!(row.resource, Some(id(1)));
    assert_eq!(row.resource_kind.as_deref(), Some("buffer"));
    assert_eq!(row.detail.as_deref(), Some("before=1 after=none"));
}

#[test]
fn metal_sync_lists_barrier_stages_and_visibility() {
    let scratch = Scratch::new("metal");
    let path = scratch.0.join("capture.lcap");
    let records = vec![
        mdmetal::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        mdmetal::Record::Device(mdmetal::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 1,
        }),
        mdmetal::Record::FrameBegin(1),
        mdmetal::Record::Commands {
            frame: 1,
            commands: vec![mdmetal::Command::Barrier(mdmetal::Barrier {
                kind: mdmetal::BARRIER_CONSUMER,
                after_stages: 1,
                before_stages: 1 << 27,
                visibility: 3,
            })],
        },
        mdmetal::Record::FrameEnd(1),
    ];
    metal_file::write(&path, &records).unwrap();
    let capture = metal_file::Capture::load(&path, Verification::Complete).unwrap();
    let report = lampas_query::adapter::metal::sync_report(&capture, 1);
    assert_eq!(report.operations.len(), 1);
    let row = &report.operations[0];
    assert_eq!(row.event, 1);
    assert_eq!(row.kind, "metal-consumer-barrier");
    assert!(row.resource.is_none());
    assert_eq!(row.source_stage.as_deref(), Some("0x1"));
    assert_eq!(row.destination_stage.as_deref(), Some("0x8000000"));
    assert_eq!(row.flags.as_deref(), Some("visibility=0x3"));
}

fn metal_sync_capture(commands: Vec<mdmetal::Command>) -> Vec<mdmetal::Record> {
    vec![
        mdmetal::Record::CaptureEnvironment(lampas_core::CaptureEnvironment::current()),
        mdmetal::Record::Device(mdmetal::DeviceInfo {
            name: "Apple GPU".to_owned(),
            registry_id: 1,
        }),
        mdmetal::Record::Resource {
            id: id(1),
            created: 1,
            resource: mdmetal::ResourceDesc {
                name: "data".to_owned(),
                kind: mdmetal::ResourceKind::Buffer(mdmetal::BufferDesc {
                    length: 16,
                    options: 0,
                }),
            },
        },
        mdmetal::Record::Resource {
            id: id(2),
            created: 1,
            resource: mdmetal::ResourceDesc {
                name: "fence".to_owned(),
                kind: mdmetal::ResourceKind::Fence,
            },
        },
        mdmetal::Record::Resource {
            id: id(3),
            created: 1,
            resource: mdmetal::ResourceDesc {
                name: "event".to_owned(),
                kind: mdmetal::ResourceKind::Event(mdmetal::EventDesc { shared: true }),
            },
        },
        mdmetal::Record::FrameBegin(1),
        mdmetal::Record::Commands { frame: 1, commands },
        mdmetal::Record::FrameEnd(1),
    ]
}

#[test]
fn metal_sync_lists_memory_barriers_fences_and_events() {
    let scratch = Scratch::new("metal-sync");
    let path = scratch.0.join("capture.lcap");
    let records = metal_sync_capture(vec![
        mdmetal::Command::MemoryBarrier(mdmetal::MemoryBarrier {
            scope: mdmetal::BARRIER_SCOPE_BUFFERS | mdmetal::BARRIER_SCOPE_TEXTURES,
            after_stages: 2,
            before_stages: 1,
            resources: Vec::new(),
        }),
        mdmetal::Command::MemoryBarrier(mdmetal::MemoryBarrier {
            scope: 0,
            after_stages: 0,
            before_stages: 0,
            resources: vec![id(1)],
        }),
        mdmetal::Command::UpdateFence {
            fence: id(2),
            stages: Some(1),
        },
        mdmetal::Command::WaitForFence {
            fence: id(2),
            stages: Some(2),
        },
        mdmetal::Command::SignalEvent {
            event: id(3),
            value: 4,
        },
        mdmetal::Command::WaitEvent {
            event: id(3),
            value: 5,
        },
    ]);
    metal_file::write(&path, &records).unwrap();
    let capture = metal_file::Capture::load(&path, Verification::Complete).unwrap();
    let report = lampas_query::adapter::metal::sync_report(&capture, 1);
    assert_eq!(report.operations.len(), 6);
    let scope = &report.operations[0];
    assert_eq!(scope.kind, "metal-memory-barrier");
    assert!(scope.resource.is_none());
    assert_eq!(scope.source_stage.as_deref(), Some("0x2"));
    assert_eq!(scope.destination_stage.as_deref(), Some("0x1"));
    assert_eq!(scope.flags.as_deref(), Some("scope=0x3"));
    let resource = &report.operations[1];
    assert_eq!(resource.kind, "metal-memory-barrier");
    assert_eq!(resource.resource, Some(id(1)));
    assert_eq!(resource.flags.as_deref(), Some("scope=resource"));
    let update = &report.operations[2];
    assert_eq!(update.kind, "metal-fence-update");
    assert_eq!(update.resource, Some(id(2)));
    assert_eq!(update.source_stage.as_deref(), Some("0x1"));
    assert!(update.destination_stage.is_none());
    assert_eq!(update.flags.as_deref(), Some("stages=0x1"));
    let wait = &report.operations[3];
    assert_eq!(wait.kind, "metal-fence-wait");
    assert_eq!(wait.resource, Some(id(2)));
    assert!(wait.source_stage.is_none());
    assert_eq!(wait.destination_stage.as_deref(), Some("0x2"));
    let signal = &report.operations[4];
    assert_eq!(signal.kind, "metal-event-signal");
    assert_eq!(signal.resource, Some(id(3)));
    assert_eq!(signal.flags.as_deref(), Some("value=4"));
    let event_wait = &report.operations[5];
    assert_eq!(event_wait.kind, "metal-event-wait");
    assert_eq!(event_wait.resource, Some(id(3)));
    assert_eq!(event_wait.flags.as_deref(), Some("value=5"));
}

#[test]
fn metal_sync_rejects_invalid_barriers_and_sync_objects() {
    let scratch = Scratch::new("metal-invalid");
    let cases = [
        (
            vec![mdmetal::Command::MemoryBarrier(mdmetal::MemoryBarrier {
                scope: 0,
                after_stages: 1,
                before_stages: 1,
                resources: Vec::new(),
            })],
            "memory barrier scope 0x0 is invalid",
        ),
        (
            vec![mdmetal::Command::MemoryBarrier(mdmetal::MemoryBarrier {
                scope: 0,
                after_stages: 0,
                before_stages: 0,
                resources: vec![id(2)],
            })],
            "is not a buffer or texture",
        ),
        (
            vec![mdmetal::Command::UpdateFence {
                fence: id(1),
                stages: Some(1),
            }],
            "is not a fence",
        ),
        (
            vec![mdmetal::Command::SignalEvent {
                event: id(2),
                value: 1,
            }],
            "is not an event",
        ),
        (
            vec![mdmetal::Command::MemoryBarrier(mdmetal::MemoryBarrier {
                scope: mdmetal::BARRIER_SCOPE_BUFFERS,
                after_stages: 0x20,
                before_stages: 1,
                resources: Vec::new(),
            })],
            "memory barrier stages",
        ),
    ];
    for (index, (commands, expected)) in cases.into_iter().enumerate() {
        let path = scratch.0.join(format!("capture-{index}.lcap"));
        metal_file::write(&path, &metal_sync_capture(commands)).unwrap();
        let error = metal_file::Capture::load(&path, Verification::Complete)
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{error}");
    }
}
