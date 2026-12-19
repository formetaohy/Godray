use lampas_core::ObjectId;
use lampas_core::ObjectKind;
use lampas_core::binary::{Reader, Writer};
use lampas_model::vulkan::{DeferredOperationKind, HostEvent, HostEventKind, Object};

#[test]
fn deferred_operation_object_and_kinds_round_trip() {
    let object = Object::DeferredOperation;
    assert_eq!(object.kind(), ObjectKind::DeferredOperation);
    let mut writer = Writer::new();
    object.encode(&mut writer).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let decoded = Object::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    assert!(matches!(decoded, Object::DeferredOperation));

    let kinds = [
        DeferredOperationKind::BuildAccelerationStructures,
        DeferredOperationKind::CopyAccelerationStructure,
        DeferredOperationKind::CopyAccelerationStructureToMemory,
        DeferredOperationKind::CopyMemoryToAccelerationStructure,
        DeferredOperationKind::BuildMicromaps,
        DeferredOperationKind::CopyMicromap,
        DeferredOperationKind::CopyMicromapToMemory,
        DeferredOperationKind::CopyMemoryToMicromap,
        DeferredOperationKind::CreateRayTracingPipelines,
        DeferredOperationKind::CreateDataGraphPipelines,
    ];
    for (index, kind) in kinds.into_iter().enumerate() {
        let event = HostEvent {
            sequence: index as u64,
            frame_index: 3,
            kind: HostEventKind::DeferredOperationSubmit {
                operation: ObjectId::from_raw(7),
                kind,
                count: index as u32 + 1,
            },
        };
        let mut writer = Writer::new();
        event.encode(&mut writer).unwrap();
        let bytes = writer.finish();
        let mut reader = Reader::new(&bytes);
        let decoded = HostEvent::decode(&mut reader).unwrap();
        reader.finish().unwrap();
        assert_eq!(decoded, event);
    }
}

#[test]
fn deferred_operation_lifecycle_events_round_trip() {
    let operation = ObjectId::from_raw(11);
    let kinds = [
        HostEventKind::DeferredOperationCreate { operation },
        HostEventKind::DeferredOperationDestroy { operation },
        HostEventKind::DeferredOperationMaxConcurrency {
            operation,
            concurrency: 4,
        },
        HostEventKind::DeferredOperationJoin {
            operation,
            result: 1_000_268_000,
        },
        HostEventKind::DeferredOperationResult {
            operation,
            result: 0,
        },
    ];
    for (index, kind) in kinds.into_iter().enumerate() {
        let event = HostEvent {
            sequence: index as u64 + 1,
            frame_index: 1,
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
}

#[test]
fn invalid_deferred_operation_kind_is_rejected() {
    let mut writer = Writer::new();
    writer.u64(1);
    writer.u32(0);
    writer.u8(31);
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    assert!(HostEvent::decode(&mut reader).is_err());
}
