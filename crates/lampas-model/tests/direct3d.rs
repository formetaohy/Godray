use lampas_core::ObjectId;
use lampas_core::binary::Writer;
use lampas_model::ContentStage;
use lampas_model::Error;
use lampas_model::direct3d::{
    BufferHeap, BufferResource, CaptureInfo, Command, DeviceInfo, Record, Submission,
};

fn round_trip(record: Record) {
    let encoded = record.encode().unwrap();
    let decoded = Record::decode(record.chunk_id(), &encoded).unwrap();
    assert_eq!(decoded, record);
}

#[test]
fn direct3d_records_round_trip() {
    round_trip(Record::CaptureInfo(CaptureInfo {
        tool_version: "0.1.0".to_owned(),
        feature_level: 0xc000,
        executable: "probe.exe".to_owned(),
        started_unix_seconds: 7,
        process_id: 42,
    }));
    round_trip(Record::Device(DeviceInfo {
        name: "adapter".to_owned(),
        adapter_luid: 0x1234_5678_9abc_def0,
    }));
    for heap in [
        BufferHeap::Default,
        BufferHeap::Upload,
        BufferHeap::Readback,
    ] {
        round_trip(Record::Resource {
            id: ObjectId::from_raw(3),
            name: "buffer".to_owned(),
            buffer: BufferResource {
                size: 4096,
                heap,
                initial_state: 0,
            },
        });
    }
    round_trip(Record::Submission {
        frame: 1,
        submission: Submission {
            queue: 0,
            commands: vec![
                Command::BufferBarrier {
                    buffer: ObjectId::from_raw(3),
                    before: 0,
                    after: 4,
                },
                Command::CopyBufferRegion {
                    destination: ObjectId::from_raw(3),
                    destination_offset: 16,
                    source: ObjectId::from_raw(4),
                    source_offset: 32,
                    size: 64,
                },
            ],
        },
    });
    round_trip(Record::FrameBegin(1));
    round_trip(Record::FrameEnd(1));
    round_trip(Record::Content {
        frame: 1,
        stage: ContentStage::Start,
        resource: ObjectId::from_raw(3),
        data: vec![1, 2, 3, 4],
    });
    round_trip(Record::Blocker("blocked".to_owned()));
    round_trip(Record::Warning("warning".to_owned()));
}

#[test]
fn direct3d_records_reject_unknown_chunk_and_discriminant_tags() {
    let mut content = Vec::new();
    content.extend_from_slice(&1u32.to_le_bytes());
    content.push(9);
    content.extend_from_slice(&3u32.to_le_bytes());
    content.extend_from_slice(&0u32.to_le_bytes());
    assert!(matches!(
        Record::decode(lampas_format::ids::D3D_CONTENT, &content),
        Err(Error::UnknownTag {
            kind: "content stage",
            value: 9
        })
    ));

    let resource = Record::Resource {
        id: ObjectId::from_raw(1),
        name: String::new(),
        buffer: BufferResource {
            size: 16,
            heap: BufferHeap::Upload,
            initial_state: 0,
        },
    };
    let mut encoded = resource.encode().unwrap();
    encoded[16] = 9;
    assert!(matches!(
        Record::decode(lampas_format::ids::D3D_RESOURCE, &encoded),
        Err(Error::UnknownTag {
            kind: "direct3d buffer heap",
            value: 9
        })
    ));

    let mut writer = Writer::new();
    writer.u32(1);
    writer.u32(0);
    writer.count(1).unwrap();
    writer.u8(9);
    let bytes = writer.finish();
    assert!(matches!(
        Record::decode(lampas_format::ids::D3D_SUBMISSION, &bytes),
        Err(Error::UnknownTag {
            kind: "direct3d command",
            value: 9
        })
    ));
    assert!(matches!(
        Record::decode(lampas_format::ids::D3D_WARNING, &[1, 0, 0]),
        Err(Error::Binary(_))
    ));
    assert!(matches!(
        Record::decode(lampas_format::ids::CAPTURE_INFO, &[]),
        Err(Error::UnknownChunk(_))
    ));
}
