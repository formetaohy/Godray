use lampas_core::ObjectId;
use lampas_core::ObjectKind;
use lampas_core::binary::{Reader, Writer};
use lampas_model::vulkan::command::tag;
use lampas_model::vulkan::gpa::{
    GpaClockModeInfo, GpaDeviceClockInfo, GpaPerfCounter, GpaSampleBeginInfo, GpaSession,
    MAX_GPA_RESULT_BYTES,
};
use lampas_model::vulkan::{Command, HostEvent, HostEventKind, Object};

fn command_bytes(tag: u8, write: impl FnOnce(&mut Writer)) -> Vec<u8> {
    let mut writer = Writer::new();
    writer.u8(tag);
    write(&mut writer);
    writer.finish()
}

#[test]
fn gpa_commands_decode_and_describe_all_fields() {
    let info = GpaSampleBeginInfo {
        sample_type: 0,
        sample_internal_operations: true,
        cache_flush_on_counter_collection: true,
        sq_shader_mask_enable: true,
        sq_shader_mask: 0x42,
        perf_counters: vec![GpaPerfCounter {
            block_type: 22,
            block_instance: 1,
            event_id: 7,
        }],
        streaming_perf_trace_sample_interval: 512,
        perf_counter_device_memory_limit: 4096,
        sq_thread_trace_enable: false,
        sq_thread_trace_suppress_instruction_tokens: true,
        sq_thread_trace_device_memory_limit: 8192,
        timing_pre_sample: 0x100,
        timing_post_sample: 0x200,
    };
    let cases: Vec<(Vec<u8>, Command, &str)> = vec![
        (
            command_bytes(tag::BEGIN_GPA_SESSION, |writer| {
                writer.u32(11);
            }),
            Command::BeginGpaSession {
                session: ObjectId::from_raw(11),
            },
            "BeginGpaSession(#11)",
        ),
        (
            command_bytes(tag::END_GPA_SESSION, |writer| {
                writer.u32(11);
            }),
            Command::EndGpaSession {
                session: ObjectId::from_raw(11),
            },
            "EndGpaSession(#11)",
        ),
        (
            command_bytes(tag::BEGIN_GPA_SAMPLE, |writer| {
                writer.u32(11);
                info.encode(writer).unwrap();
                writer.u32(5);
            }),
            Command::BeginGpaSample {
                session: ObjectId::from_raw(11),
                info: info.clone(),
                sample_id: 5,
            },
            "BeginGpaSample(#11, sample 5, cumulative, 1 counters)",
        ),
        (
            command_bytes(tag::END_GPA_SAMPLE, |writer| {
                writer.u32(11);
                writer.u32(5);
            }),
            Command::EndGpaSample {
                session: ObjectId::from_raw(11),
                sample_id: 5,
            },
            "EndGpaSample(#11, sample 5)",
        ),
        (
            command_bytes(tag::COPY_GPA_SESSION_RESULTS, |writer| {
                writer.u32(11);
            }),
            Command::CopyGpaSessionResults {
                session: ObjectId::from_raw(11),
            },
            "CopyGpaSessionResults(#11)",
        ),
    ];
    for (bytes, expected, text) in cases {
        let mut reader = Reader::new(&bytes);
        let decoded = Command::decode(&mut reader).unwrap();
        reader.finish().unwrap();
        assert_eq!(format!("{decoded:?}"), format!("{expected:?}"));
        assert_eq!(decoded.to_string(), text);
        assert!(!decoded.is_action());
    }
}

#[test]
fn gpa_session_object_round_trips() {
    let object = Object::GpaSession(GpaSession {
        secondary_copy_source: Some(ObjectId::from_raw(3)),
    });
    assert_eq!(object.kind(), ObjectKind::GpaSession);
    let mut writer = Writer::new();
    object.encode(&mut writer).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let decoded = Object::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    let Object::GpaSession(session) = decoded else {
        panic!("expected GPA session");
    };
    assert_eq!(session.secondary_copy_source, Some(ObjectId::from_raw(3)));
    let mut writer = Writer::new();
    Object::GpaSession(GpaSession {
        secondary_copy_source: None,
    })
    .encode(&mut writer)
    .expect("encode session without secondary copy source");
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let decoded = Object::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    let Object::GpaSession(session) = decoded else {
        panic!("expected GPA session");
    };
    assert_eq!(session.secondary_copy_source, None);
}

#[test]
fn gpa_host_events_round_trip_and_bound_result_payloads() {
    let events = vec![
        HostEventKind::GpaClockMode {
            device: 1,
            info: GpaClockModeInfo {
                clock_mode: 2,
                memory_clock_ratio_to_peak: 0.5,
                engine_clock_ratio_to_peak: 0.75,
            },
        },
        HostEventKind::GpaDeviceClockInfo {
            device: 1,
            info: GpaDeviceClockInfo {
                memory_clock_ratio_to_peak: 0.5,
                engine_clock_ratio_to_peak: 0.75,
                memory_clock_frequency: 1200,
                engine_clock_frequency: 2400,
            },
        },
        HostEventKind::GpaSessionReset {
            session: ObjectId::from_raw(11),
        },
        HostEventKind::GpaSessionStatus {
            session: ObjectId::from_raw(11),
            status: 1,
        },
        HostEventKind::GpaSessionResults {
            session: ObjectId::from_raw(11),
            sample_id: 5,
            size: 16,
            data: vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
        },
    ];
    for kind in events {
        let event = HostEvent {
            sequence: 42,
            frame_index: 3,
            kind,
        };
        let mut writer = Writer::new();
        event.encode(&mut writer).unwrap();
        let bytes = writer.finish();
        let mut reader = Reader::new(&bytes);
        let decoded = HostEvent::decode(&mut reader).unwrap();
        reader.finish().unwrap();
        assert_eq!(decoded, event);
    }

    let oversized = HostEvent {
        sequence: 1,
        frame_index: 1,
        kind: HostEventKind::GpaSessionResults {
            session: ObjectId::from_raw(11),
            sample_id: 0,
            size: MAX_GPA_RESULT_BYTES as u64 + 1,
            data: vec![0; MAX_GPA_RESULT_BYTES + 1],
        },
    };
    let mut writer = Writer::new();
    assert!(oversized.encode(&mut writer).is_err());
}
