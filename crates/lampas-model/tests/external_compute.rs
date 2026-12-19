use lampas_core::ObjectId;
use lampas_core::ObjectKind;
use lampas_core::binary::{Reader, Writer};
use lampas_model::vulkan::command::tag;
use lampas_model::vulkan::external_compute::{
    ExternalComputeQueueCreateInfoNv, ExternalComputeQueueDataParamsNv,
    ExternalComputeQueueDeviceCreateInfoNv, ExternalComputeQueueNv, ExternalComputeQueueProperties,
    MAX_EXTERNAL_COMPUTE_QUEUE_DATA_BYTES, PhysicalDeviceExternalComputeQueuePropertiesNv,
};
use lampas_model::vulkan::{
    AccelerationStructureBuild, BuildRanges, Command, ExternalComputeQueue, HostEvent,
    HostEventKind, Object,
    acceleration::{
        ACCELERATION_STRUCTURE_TYPE_MID_LEVEL_AMDX,
        PIPELINE_CREATE_2_RAY_TRACING_ALLOW_MULTI_LEVEL_ACCELERATION_STRUCTURES_BIT_AMDX,
        STRUCTURE_TYPE_PHYSICAL_DEVICE_MULTI_LEVEL_ACCELERATION_STRUCTURE_FEATURES_AMDX,
    },
};

#[test]
fn external_compute_queue_model_round_trips() {
    assert_eq!(
        std::mem::size_of::<ExternalComputeQueueDeviceCreateInfoNv>(),
        24
    );
    assert_eq!(std::mem::size_of::<ExternalComputeQueueCreateInfoNv>(), 24);
    assert_eq!(std::mem::size_of::<ExternalComputeQueueDataParamsNv>(), 24);
    assert_eq!(
        std::mem::size_of::<PhysicalDeviceExternalComputeQueuePropertiesNv>(),
        24
    );
    assert_eq!(std::mem::size_of::<ExternalComputeQueueNv>(), 8);
    assert_eq!(ACCELERATION_STRUCTURE_TYPE_MID_LEVEL_AMDX, 1_000_648_000);
    assert_eq!(
        STRUCTURE_TYPE_PHYSICAL_DEVICE_MULTI_LEVEL_ACCELERATION_STRUCTURE_FEATURES_AMDX,
        1_000_648_000
    );
    assert_eq!(
        PIPELINE_CREATE_2_RAY_TRACING_ALLOW_MULTI_LEVEL_ACCELERATION_STRUCTURES_BIT_AMDX,
        0x8000_0000_0000
    );
    let object = Object::ExternalComputeQueue(ExternalComputeQueue { preferred_queue: 7 });
    assert_eq!(object.kind(), ObjectKind::ExternalComputeQueue);
    let mut writer = Writer::new();
    object.encode(&mut writer).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let decoded = Object::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    let Object::ExternalComputeQueue(queue) = decoded else {
        panic!("expected external compute queue");
    };
    assert_eq!(queue.preferred_queue, 7);

    let properties = ExternalComputeQueueProperties {
        external_data_size: 32,
        max_external_queues: 1,
    };
    let mut writer = Writer::new();
    properties.encode(&mut writer);
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    assert_eq!(
        ExternalComputeQueueProperties::decode(&mut reader).unwrap(),
        properties
    );
}

#[test]
fn external_compute_queue_host_events_round_trip_and_bound_payloads() {
    let kind = HostEventKind::ExternalComputeQueueData {
        queue: ObjectId::from_raw(5),
        device_index: 1,
        data: vec![1, 2, 3, 4],
    };
    let event = HostEvent {
        sequence: 9,
        frame_index: 2,
        kind,
    };
    let mut writer = Writer::new();
    event.encode(&mut writer).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    assert_eq!(HostEvent::decode(&mut reader).unwrap(), event);
    reader.finish().unwrap();

    let oversized = HostEvent {
        sequence: 1,
        frame_index: 0,
        kind: HostEventKind::ExternalComputeQueueData {
            queue: ObjectId::from_raw(5),
            device_index: 0,
            data: vec![0; MAX_EXTERNAL_COMPUTE_QUEUE_DATA_BYTES + 1],
        },
    };
    let mut writer = Writer::new();
    assert!(oversized.encode(&mut writer).is_err());
}

#[test]
fn acceleration_structure_build_carries_mid_level_build_type() {
    let build = AccelerationStructureBuild {
        destination: ObjectId::from_raw(1),
        source: None,
        ty: ACCELERATION_STRUCTURE_TYPE_MID_LEVEL_AMDX,
        flags: 1,
        mode: 0,
        geometries: Vec::new(),
        ranges: BuildRanges::Direct(Vec::new()),
        scratch: lampas_model::vulkan::BufferSlice {
            buffer: ObjectId::NONE,
            offset: 0,
        },
    };
    let mut writer = Writer::new();
    writer.u8(tag::BUILD_ACCELERATION_STRUCTURES);
    writer.count(1).unwrap();
    writer.u32(build.destination.raw());
    writer.bool(false);
    writer.u32(build.ty);
    writer.u32(build.flags);
    writer.u32(build.mode);
    writer.count(0).unwrap();
    lampas_model::vulkan::command::put_buffer_slice(&mut writer, &build.scratch);
    lampas_model::vulkan::command::put_build_ranges(&mut writer, &build.ranges).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let decoded = Command::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    let Command::BuildAccelerationStructures { builds } = decoded else {
        panic!("expected acceleration structure build");
    };
    assert_eq!(builds[0].ty, ACCELERATION_STRUCTURE_TYPE_MID_LEVEL_AMDX);
}
