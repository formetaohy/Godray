use lampas_core::ObjectId;
use lampas_format::ChunkId;
use lampas_format::chunk::ids;
use lampas_format::policy::Category;
use lampas_model::record::CommandRun;
use lampas_model::vulkan::{
    CaptureInfo, ContentSamples, ContentStage, CustomBorderColorEvent, CustomBorderColorOp,
    HostDescriptorRange, HostDescriptorWrite, InstanceInfo, PhysicalDeviceInfo, QueryPoolReset,
    QueueInfo, RecordingBegin, ResourceDescriptor, Sampler, SamplerCustomBorderColor,
    SubresourceRange,
};
use lampas_model::{Error, Record};

fn round_trip(record: &Record) -> Record {
    let bytes = record.encode().unwrap();
    Record::decode(record.chunk_id(), &bytes).unwrap()
}

#[test]
fn frame_begin_round_trip_and_identity() {
    let record = Record::FrameBegin(17);
    let decoded = round_trip(&record);
    assert!(matches!(decoded, Record::FrameBegin(17)));
    assert_eq!(record.chunk_id(), ids::FRAME_BEGIN);
    assert_eq!(record.category(), Category::Metadata);
    assert_eq!(record.encode().unwrap(), 17_u32.to_le_bytes());
}

#[test]
fn frame_end_round_trip_and_identity() {
    let record = Record::FrameEnd(3);
    let decoded = round_trip(&record);
    assert!(matches!(decoded, Record::FrameEnd(3)));
    assert_eq!(record.chunk_id(), ids::FRAME_END);
}

#[test]
fn frame_semaphores_round_trip_preserves_state() {
    let record = Record::FrameSemaphores {
        frame: 9,
        signaled: vec![ObjectId::from_raw(11), ObjectId::from_raw(12)],
    };
    let decoded = round_trip(&record);
    let Record::FrameSemaphores { frame, signaled } = decoded else {
        panic!("frame semaphores decode as frame semaphores");
    };
    assert_eq!(frame, 9);
    assert_eq!(
        signaled,
        vec![ObjectId::from_raw(11), ObjectId::from_raw(12)]
    );
    assert_eq!(record.chunk_id(), ids::FRAME_SEMAPHORES);
    assert_eq!(record.category(), Category::Metadata);
}

#[test]
fn frame_timeline_round_trip_preserves_counters() {
    let record = Record::FrameTimeline {
        frame: 4,
        values: vec![
            (ObjectId::from_raw(21), 7),
            (ObjectId::from_raw(22), 0x1_0000_0001),
        ],
    };
    let decoded = round_trip(&record);
    let Record::FrameTimeline { frame, values } = decoded else {
        panic!("frame timeline decodes as frame timeline");
    };
    assert_eq!(frame, 4);
    assert_eq!(
        values,
        vec![
            (ObjectId::from_raw(21), 7),
            (ObjectId::from_raw(22), 0x1_0000_0001)
        ]
    );
    assert_eq!(record.chunk_id(), ids::FRAME_TIMELINE);
    assert_eq!(record.category(), Category::Metadata);
}

#[test]
fn semaphore_external_round_trip_preserves_lineage() {
    let exported = lampas_model::vulkan::SemaphoreExternal {
        exported: ObjectId::from_raw(31),
        imported: None,
        handle_kind: 0,
        handle: 0x1234,
    };
    assert!(
        matches!(round_trip(&Record::SemaphoreExternal(exported)), Record::SemaphoreExternal(value) if value == exported)
    );
    assert_eq!(
        Record::SemaphoreExternal(exported).chunk_id(),
        ids::SEMAPHORE_EXTERNAL
    );
    let imported = lampas_model::vulkan::SemaphoreExternal {
        exported: ObjectId::from_raw(31),
        imported: Some(ObjectId::from_raw(32)),
        handle_kind: 1,
        handle: 9,
    };
    assert!(
        matches!(round_trip(&Record::SemaphoreExternal(imported)), Record::SemaphoreExternal(value) if value == imported)
    );
}

#[test]
fn object_destroyed_round_trip_preserves_id() {
    let record = Record::ObjectDestroyed(ObjectId::from_raw(991));
    let decoded = round_trip(&record);
    assert!(matches!(
        decoded,
        Record::ObjectDestroyed(id) if id == ObjectId::from_raw(991)
    ));
    assert_eq!(record.chunk_id(), ids::OBJECT_DESTROYED);
    assert_eq!(record.encode().unwrap(), 991_u32.to_le_bytes());
}

#[test]
fn object_named_round_trip_preserves_id_and_name() {
    let record = Record::ObjectNamed {
        id: ObjectId::from_raw(5),
        name: "main buffer".to_owned(),
    };
    let decoded = round_trip(&record);
    assert!(matches!(
        decoded,
        Record::ObjectNamed { id, ref name }
            if id == ObjectId::from_raw(5) && name == "main buffer"
    ));
    assert_eq!(record.chunk_id(), ids::OBJECT_NAMED);
}

#[test]
fn buffer_address_round_trip_preserves_fields() {
    let record = Record::BufferAddress {
        buffer: ObjectId::from_raw(9),
        address: 0x0000_7F00_0000_1000,
    };
    let decoded = round_trip(&record);
    assert!(matches!(
        decoded,
        Record::BufferAddress { buffer, address }
            if buffer == ObjectId::from_raw(9) && address == 0x0000_7F00_0000_1000
    ));
    assert_eq!(record.chunk_id(), ids::BUFFER_ADDRESS);
}

#[test]
fn warning_round_trip_preserves_message() {
    let record = Record::Warning("capture gap detected".to_owned());
    let decoded = round_trip(&record);
    assert!(matches!(
        decoded,
        Record::Warning(ref message) if message == "capture gap detected"
    ));
    assert_eq!(record.chunk_id(), ids::WARNING);
}

#[test]
fn replay_blocker_round_trip_preserves_reason() {
    let record = Record::ReplayBlocker("unsupported extension".to_owned());
    let decoded = round_trip(&record);
    assert!(matches!(
        decoded,
        Record::ReplayBlocker(ref reason) if reason == "unsupported extension"
    ));
    assert_eq!(record.chunk_id(), ids::REPLAY_BLOCKER);
}

#[test]
fn command_index_round_trip_preserves_runs() {
    let record = Record::CommandIndex {
        runs: vec![
            CommandRun {
                recording: 1,
                offset: 0,
                commands: 12,
            },
            CommandRun {
                recording: 2,
                offset: 4096,
                commands: 0,
            },
        ],
    };
    let decoded = round_trip(&record);
    assert!(matches!(
        decoded,
        Record::CommandIndex { ref runs }
            if runs.len() == 2
                && runs[0].recording == 1
                && runs[0].offset == 0
                && runs[0].commands == 12
                && runs[1].recording == 2
                && runs[1].offset == 4096
                && runs[1].commands == 0
    ));
    assert_eq!(record.chunk_id(), ids::COMMAND_INDEX);
    assert_eq!(record.category(), Category::Command);
}

#[test]
fn command_index_round_trip_of_empty_runs() {
    let record = Record::CommandIndex { runs: Vec::new() };
    let decoded = round_trip(&record);
    assert!(matches!(decoded, Record::CommandIndex { ref runs } if runs.is_empty()));
}

#[test]
fn content_header_round_trip_preserves_fields() {
    let record = Record::ContentHeader {
        resource: ObjectId::from_raw(23),
        stage: ContentStage::End,
        frame: 41,
    };
    let decoded = round_trip(&record);
    assert!(matches!(
        decoded,
        Record::ContentHeader { resource, stage, frame }
            if resource == ObjectId::from_raw(23) && stage == ContentStage::End && frame == 41
    ));
    assert_eq!(record.chunk_id(), ids::CONTENT_HEADER);
}

#[test]
fn content_summary_single_round_trip_preserves_fields() {
    let record = Record::ContentSummary {
        resource: ObjectId::from_raw(4),
        stage: ContentStage::Start,
        frame: 9,
        bytes: 2048,
        source_samples: 1,
        samples: ContentSamples::Single,
    };
    let decoded = round_trip(&record);
    assert!(matches!(
        decoded,
        Record::ContentSummary {
            resource,
            stage,
            frame,
            bytes,
            source_samples,
            samples
        } if resource == ObjectId::from_raw(4)
            && stage == ContentStage::Start
            && frame == 9
            && bytes == 2048
            && source_samples == 1
            && samples == ContentSamples::Single
    ));
    assert_eq!(record.chunk_id(), ids::CONTENT_SUMMARY);
}

#[test]
fn content_summary_sampled_round_trip_preserves_fields() {
    let record = Record::ContentSummary {
        resource: ObjectId::from_raw(6),
        stage: ContentStage::End,
        frame: 2,
        bytes: 8192,
        source_samples: 4,
        samples: ContentSamples::Sampled { samples: 2 },
    };
    let decoded = round_trip(&record);
    assert!(matches!(
        decoded,
        Record::ContentSummary { samples, .. }
            if samples == ContentSamples::Sampled { samples: 2 }
    ));
}

#[test]
fn shader_group_handles_round_trip_preserves_payload() {
    let record = Record::ShaderGroupHandles {
        pipeline: ObjectId::from_raw(31),
        first: 2,
        groups: 3,
        data: vec![0xDE, 0xAD, 0xBE, 0xEF],
    };
    let decoded = round_trip(&record);
    assert!(matches!(
        decoded,
        Record::ShaderGroupHandles { pipeline, first, groups, ref data }
            if pipeline == ObjectId::from_raw(31)
                && first == 2
                && groups == 3
                && data == &vec![0xDE, 0xAD, 0xBE, 0xEF]
    ));
    assert_eq!(record.chunk_id(), ids::SHADER_GROUP_HANDLES);
}

#[test]
fn query_pool_reset_round_trip_preserves_fields() {
    let record = Record::QueryPoolReset(QueryPoolReset {
        sequence: 77,
        pool: ObjectId::from_raw(12),
        frame_index: 5,
        first: 3,
        count: 8,
    });
    let decoded = round_trip(&record);
    assert!(matches!(
        decoded,
        Record::QueryPoolReset(reset)
            if reset.sequence == 77
                && reset.pool == ObjectId::from_raw(12)
                && reset.frame_index == 5
                && reset.first == 3
                && reset.count == 8
    ));
    assert_eq!(record.chunk_id(), ids::QUERY_POOL_RESET);
}

#[test]
fn capture_info_round_trip_preserves_fields() {
    let record = Record::CaptureInfo(CaptureInfo {
        tool_version: "0.1.0".to_owned(),
        api_version: 0x0042_0000,
        app_name: "sample app".to_owned(),
        app_version: 7,
        engine_name: "sample engine".to_owned(),
        engine_version: 9,
        started_unix_seconds: 1_700_000_000,
        process_id: 4242,
        executable: "/bin/sample".to_owned(),
    });
    let decoded = round_trip(&record);
    assert!(matches!(
        decoded,
        Record::CaptureInfo(ref info)
            if info.tool_version == "0.1.0"
                && info.api_version == 0x0042_0000
                && info.app_name == "sample app"
                && info.app_version == 7
                && info.engine_name == "sample engine"
                && info.engine_version == 9
                && info.started_unix_seconds == 1_700_000_000
                && info.process_id == 4242
                && info.executable == "/bin/sample"
    ));
    assert!(!record.encode().unwrap().is_empty());
    assert_eq!(record.chunk_id(), ids::CAPTURE_INFO);
}

#[test]
fn instance_round_trip_preserves_layers_and_extensions() {
    let record = Record::Instance(InstanceInfo {
        api_version: 0x0042_0000,
        enabled_layers: vec!["VK_LAYER_KHRONOS_validation".to_owned()],
        enabled_extensions: vec![
            "VK_KHR_swapchain".to_owned(),
            "VK_EXT_debug_utils".to_owned(),
        ],
    });
    let decoded = round_trip(&record);
    assert!(matches!(
        decoded,
        Record::Instance(ref info)
            if info.api_version == 0x0042_0000
                && info.enabled_layers == vec!["VK_LAYER_KHRONOS_validation".to_owned()]
                && info.enabled_extensions.len() == 2
    ));
    assert_eq!(record.chunk_id(), ids::INSTANCE);
}

#[test]
fn queue_round_trip_preserves_fields() {
    let record = Record::Queue(QueueInfo {
        id: 3,
        device: 1,
        family: 2,
        index: 5,
    });
    let decoded = round_trip(&record);
    assert!(matches!(
        decoded,
        Record::Queue(ref info)
            if info.id == 3 && info.device == 1 && info.family == 2 && info.index == 5
    ));
    assert_eq!(record.chunk_id(), ids::QUEUE);
}

#[test]
fn physical_device_round_trip_preserves_fields() {
    let record = Record::PhysicalDevice(PhysicalDeviceInfo {
        index: 0,
        name: "Test GPU".to_owned(),
        vendor_id: 0x10DE,
        device_id: 0x1234,
        driver_version: 55,
        device_type: 2,
        api_version: 0x0042_0000,
        driver_name: "test driver".to_owned(),
        driver_info: "1.0".to_owned(),
        memory_heaps: Vec::new(),
        memory_types: Vec::new(),
        queue_families: Vec::new(),
        noncoherent_atom: 256,
        timestamp_period: 1.5,
        device_uuid: [7_u8; 16],
        driver_uuid: [9_u8; 16],
    });
    let decoded = round_trip(&record);
    assert!(matches!(
        decoded,
        Record::PhysicalDevice(ref info)
            if info.name == "Test GPU"
                && info.vendor_id == 0x10DE
                && info.device_uuid == [7_u8; 16]
                && info.driver_uuid == [9_u8; 16]
                && info.timestamp_period == 1.5
    ));
}

#[test]
fn command_buffer_round_trip_preserves_begin() {
    let record = Record::CommandBuffer {
        id: ObjectId::from_raw(8),
        recording: 14,
        level: 1,
        begin: RecordingBegin {
            usage: 2,
            inheritance: None,
        },
    };
    let decoded = round_trip(&record);
    assert!(matches!(
        decoded,
        Record::CommandBuffer { id, recording, level, ref begin }
            if id == ObjectId::from_raw(8)
                && recording == 14
                && level == 1
                && begin.usage == 2
                && begin.inheritance.is_none()
    ));
    assert_eq!(record.chunk_id(), ids::COMMAND_BUFFER);
    assert_eq!(record.category(), Category::Command);
}

#[test]
fn capture_overhead_round_trip_preserves_fields() {
    let record = Record::CaptureOverhead(lampas_model::vulkan::CaptureOverhead {
        session_nanos: 100,
        content_nanos: 200,
        content_snapshots: 3,
        readback_bytes: 4096,
        copied_bytes: 1024,
        copy_full_bytes: 512,
        stitch_bytes: 64,
        record_nanos: 300,
        record_commands: 40,
        drain_nanos: 50,
        gate_nanos: 60,
        join_nanos: 70,
        finalize_nanos: 80,
        watch_scans: 9,
        watch_fast_pages: 10,
        watch_slow_pages: 11,
        watch_fast_bytes: 12,
        watch_slow_bytes: 13,
        watch_nanos: 14,
    });
    let decoded = round_trip(&record);
    assert!(matches!(
        decoded,
        Record::CaptureOverhead(ref overhead)
            if overhead.session_nanos == 100
                && overhead.content_snapshots == 3
                && overhead.readback_bytes == 4096
                && overhead.record_commands == 40
                && overhead.finalize_nanos == 80
                && overhead.watch_slow_pages == 11
                && overhead.watch_nanos == 14
    ));
    assert_eq!(record.chunk_id(), ids::CAPTURE_OVERHEAD);
}

#[test]
fn decode_rejects_unknown_chunk_id() {
    let error = Record::decode(ChunkId::from_raw(0xFFFF_FFFF), &[0_u8; 4]).unwrap_err();
    assert!(matches!(error, Error::UnknownChunk(_)));
}

#[test]
fn decode_rejects_truncated_payload() {
    assert!(Record::decode(ids::FRAME_BEGIN, &[1_u8, 2]).is_err());
    assert!(Record::decode(ids::OBJECT_NAMED, &[1_u8; 4]).is_err());
}

#[test]
fn decode_rejects_trailing_bytes() {
    let mut payload = 7_u32.to_le_bytes().to_vec();
    payload.push(1);
    assert!(Record::decode(ids::FRAME_BEGIN, &payload).is_err());
}

#[test]
fn simple_records_carry_metadata_category() {
    assert_eq!(Record::FrameBegin(0).category(), Category::Metadata);
    assert_eq!(
        Record::Warning(String::new()).category(),
        Category::Metadata
    );
    assert_eq!(
        Record::ObjectDestroyed(ObjectId::NONE).category(),
        Category::Metadata
    );
}

#[test]
fn host_descriptor_write_round_trips() {
    let record = Record::HostDescriptor(HostDescriptorWrite {
        sequence: 9,
        frame_index: 0,
        samplers: Vec::new(),
        resources: vec![ResourceDescriptor::Buffer {
            buffer: ObjectId::from_raw(7),
            offset: 16,
            size: 4096,
            descriptor_type: 7,
            format: 0,
        }],
        ranges: vec![HostDescriptorRange {
            memory: ObjectId::from_raw(8),
            offset: 128,
            size: 16,
        }],
    });
    match round_trip(&record) {
        Record::HostDescriptor(write) => {
            assert_eq!(write.sequence, 9);
            assert_eq!(write.frame_index, 0);
            assert_eq!(write.resources.len(), 1);
            match &write.resources[0] {
                ResourceDescriptor::Buffer {
                    buffer,
                    offset,
                    size,
                    descriptor_type,
                    format,
                } => {
                    assert_eq!(*buffer, ObjectId::from_raw(7));
                    assert_eq!(*offset, 16);
                    assert_eq!(*size, 4096);
                    assert_eq!(*descriptor_type, 7);
                    assert_eq!(*format, 0);
                }
                resource => panic!("unexpected resource {resource:?}"),
            }
            assert_eq!(write.ranges[0].memory, ObjectId::from_raw(8));
            assert_eq!(write.ranges[0].offset, 128);
            assert_eq!(write.ranges[0].size, 16);
        }
        record => panic!("unexpected record {record:?}"),
    }
}

#[test]
fn host_descriptor_image_round_trips() {
    let record = Record::HostDescriptor(HostDescriptorWrite {
        sequence: 10,
        frame_index: 2,
        samplers: Vec::new(),
        resources: vec![ResourceDescriptor::Image {
            image: ObjectId::from_raw(11),
            descriptor_type: 2,
            flags: 1,
            view_type: 0,
            format: 37,
            components: [0, 1, 2, 3],
            subresource: SubresourceRange {
                aspect: 1,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            },
            usage: 4,
            min_lod: Some(0.5f32.to_bits()),
            slice: Some((1, 2)),
            ycbcr_conversion: Some(ObjectId::from_raw(13)),
            astc_decode: Some(37),
            sample_weight: Some((1, 2, 3, 4, 5)),
            layout: 1,
        }],
        ranges: vec![HostDescriptorRange {
            memory: ObjectId::from_raw(12),
            offset: 64,
            size: 24,
        }],
    });
    match round_trip(&record) {
        Record::HostDescriptor(write) => match &write.resources[0] {
            ResourceDescriptor::Image {
                image,
                descriptor_type,
                flags,
                view_type,
                format,
                components,
                subresource,
                usage,
                min_lod,
                slice,
                ycbcr_conversion,
                astc_decode,
                sample_weight,
                layout,
            } => {
                assert_eq!(write.sequence, 10);
                assert_eq!(write.frame_index, 2);
                assert_eq!(*image, ObjectId::from_raw(11));
                assert_eq!(*descriptor_type, 2);
                assert_eq!(*flags, 1);
                assert_eq!(*view_type, 0);
                assert_eq!(*format, 37);
                assert_eq!(*components, [0, 1, 2, 3]);
                assert_eq!(subresource.aspect, 1);
                assert_eq!(subresource.level_count, 1);
                assert_eq!(*usage, 4);
                assert_eq!(*min_lod, Some(0.5f32.to_bits()));
                assert_eq!(*slice, Some((1, 2)));
                assert_eq!(*ycbcr_conversion, Some(ObjectId::from_raw(13)));
                assert_eq!(*astc_decode, Some(37));
                assert_eq!(*sample_weight, Some((1, 2, 3, 4, 5)));
                assert_eq!(*layout, 1);
            }
            resource => panic!("unexpected resource {resource:?}"),
        },
        record => panic!("unexpected record {record:?}"),
    }
}

#[test]
fn host_descriptor_sampler_round_trips() {
    let sampler = Sampler {
        mag_filter: 0,
        min_filter: 1,
        mipmap_mode: 1,
        address_u: 2,
        address_v: 2,
        address_w: 2,
        anisotropy_enable: true,
        anisotropy: 4.0,
        compare_enable: false,
        compare: 0,
        mip_lod_bias: 0.0,
        min_lod: 0.0,
        max_lod: 64.0,
        border_color: 1_000_287_003,
        unnormalized: false,
        custom_border_color: Some(SamplerCustomBorderColor {
            color: [0x3fc00000, 0xc0100000, 0x40700000, 0x3f000000],
            format: 109,
        }),
        custom_border_color_index: Some(5),
        reduction_mode: Some(2),
        ycbcr_conversion: None,
    };
    let record = Record::HostDescriptor(HostDescriptorWrite {
        sequence: 11,
        frame_index: 3,
        resources: Vec::new(),
        samplers: vec![sampler],
        ranges: vec![HostDescriptorRange {
            memory: ObjectId::from_raw(14),
            offset: 256,
            size: 32,
        }],
    });
    match round_trip(&record) {
        Record::HostDescriptor(write) => {
            assert!(write.resources.is_empty());
            assert_eq!(write.samplers.len(), 1);
            let decoded = &write.samplers[0];
            assert_eq!(decoded.border_color, 1_000_287_003);
            assert_eq!(decoded.custom_border_color_index, Some(5));
            assert_eq!(decoded.reduction_mode, Some(2));
            let custom = decoded.custom_border_color.as_ref().expect("custom color");
            assert_eq!(
                custom.color,
                [0x3fc00000, 0xc0100000, 0x40700000, 0x3f000000]
            );
            assert_eq!(custom.format, 109);
            assert_eq!(write.ranges[0].memory, ObjectId::from_raw(14));
            assert_eq!(write.ranges[0].offset, 256);
            assert_eq!(write.ranges[0].size, 32);
        }
        record => panic!("unexpected record {record:?}"),
    }
}

#[test]
fn custom_border_color_events_round_trip_in_order() {
    let register = Record::HostBorderColor(CustomBorderColorEvent {
        sequence: 21,
        frame_index: 4,
        device: 1,
        op: CustomBorderColorOp::Register {
            index: 7,
            color: SamplerCustomBorderColor {
                color: [0x3f800000, 0, 0xbf800000, 0x3f000000],
                format: 109,
            },
        },
    });
    assert_eq!(register.chunk_id(), ids::HOST_BORDER_COLOR);
    assert_eq!(register.category(), Category::Metadata);
    match round_trip(&register) {
        Record::HostBorderColor(event) => {
            assert_eq!(event.sequence, 21);
            assert_eq!(event.frame_index, 4);
            assert_eq!(event.device, 1);
            assert_eq!(
                event.op,
                CustomBorderColorOp::Register {
                    index: 7,
                    color: SamplerCustomBorderColor {
                        color: [0x3f800000, 0, 0xbf800000, 0x3f000000],
                        format: 109,
                    },
                }
            );
        }
        record => panic!("unexpected record {record:?}"),
    }
    let unregister = Record::HostBorderColor(CustomBorderColorEvent {
        sequence: 22,
        frame_index: 4,
        device: 0,
        op: CustomBorderColorOp::Unregister { index: 7 },
    });
    match round_trip(&unregister) {
        Record::HostBorderColor(event) => {
            assert_eq!(event.sequence, 22);
            assert_eq!(event.frame_index, 4);
            assert_eq!(event.device, 0);
            assert_eq!(event.op, CustomBorderColorOp::Unregister { index: 7 });
        }
        record => panic!("unexpected record {record:?}"),
    }
}
