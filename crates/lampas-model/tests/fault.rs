use lampas_model::vulkan::fault::{
    DeviceFaultEvent, FaultAddress, FaultReport, FaultVendorInfo, QUERY_EXT_INFO,
    QUERY_KHR_DEBUG_INFO, QUERY_KHR_REPORTS,
};
use lampas_model::{Error, Record};

fn round_trip(record: &Record) -> Record {
    let bytes = record.encode().unwrap();
    let decoded = Record::decode(record.chunk_id(), &bytes).unwrap();
    assert_eq!(decoded.chunk_id(), record.chunk_id());
    assert_eq!(decoded.encode().unwrap(), bytes);
    decoded
}

#[test]
fn device_fault_records_round_trip_all_fields() {
    let event = DeviceFaultEvent {
        query: QUERY_EXT_INFO,
        result: 0,
        timeout: 0,
        description: "read fault".to_owned(),
        address_infos: vec![FaultAddress {
            address_type: 1,
            reported_address: 0x1000,
            address_precision: 0x200,
        }],
        vendor_infos: vec![FaultVendorInfo {
            description: "vendor fault".to_owned(),
            vendor_fault_code: 7,
            vendor_fault_data: 8,
        }],
        reports: Vec::new(),
        vendor_binary: vec![1, 2, 3, 4],
        abort_message: Vec::new(),
        call_stack: lampas_core::CallStack {
            frames: vec![lampas_core::StackFrame {
                module: "probe.exe".to_owned(),
                offset: 0x5500,
            }],
        },
    };
    let Record::DeviceFault(decoded) = round_trip(&Record::DeviceFault(event.clone())) else {
        panic!("expected device fault record");
    };
    assert_eq!(decoded, event);

    let report_event = DeviceFaultEvent {
        query: QUERY_KHR_REPORTS,
        result: 5,
        timeout: 123,
        reports: vec![FaultReport {
            flags: 0x0f,
            group_id: 9,
            description: "masked fault".to_owned(),
            fault_address: FaultAddress::default(),
            instruction_address: FaultAddress {
                address_type: 5,
                reported_address: 0x80,
                address_precision: 0x10,
            },
            vendor_info: FaultVendorInfo::default(),
        }],
        ..Default::default()
    };
    let Record::DeviceFault(decoded) = round_trip(&Record::DeviceFault(report_event.clone()))
    else {
        panic!("expected device fault record");
    };
    assert_eq!(decoded, report_event);

    let debug_event = DeviceFaultEvent {
        query: QUERY_KHR_DEBUG_INFO,
        result: 0,
        vendor_binary: vec![0xde, 0xad],
        abort_message: {
            let mut bytes = 3u64.to_le_bytes().to_vec();
            bytes.extend_from_slice(b"abc");
            bytes
        },
        ..Default::default()
    };
    let Record::DeviceFault(decoded) = round_trip(&Record::DeviceFault(debug_event.clone())) else {
        panic!("expected device fault record");
    };
    assert_eq!(decoded, debug_event);

    let mut invalid = event;
    invalid.query = 99;
    assert!(matches!(
        Record::DeviceFault(invalid).encode(),
        Err(Error::UnknownTag {
            kind: "device fault query",
            value: 99
        })
    ));
}
