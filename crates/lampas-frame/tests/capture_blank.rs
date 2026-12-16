use lampas_core::{GraphicsApi, ObjectId, ObjectKind};
use lampas_format::{Category, ChunkSpool, Section, SectionKind, SpoolTarget, ids};
use lampas_frame::Capture;
use lampas_frame::capture::{ContentSummary, ObjectTable, ResourceContent};
use lampas_model::Record;
use lampas_model::vulkan::{
    AccelerationStructure, Buffer, Completeness, Content, ContentSamples, ContentSnapshot,
    ContentStage, DriverState, MemoryBinding, Object,
};

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn buffer_snapshot(stage: ContentStage, buffer: ObjectId, data: &[u8]) -> ContentSnapshot {
    ContentSnapshot {
        stage,
        layouts: Vec::new(),
        content: Content::Buffer {
            buffer,
            data: data.to_vec(),
        },
        completeness: Completeness::complete(),
    }
}

#[test]
fn capture_loads_application_driver_state_records() {
    let directory =
        std::env::temp_dir().join(format!("lampas-frame-driver-state-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("capture.lcap");
    let target = SpoolTarget::beside(&path);
    let mut objects = ChunkSpool::new(&target);
    let state = DriverState {
        physical_device: 0,
        compat_uuid: [0xab; 16],
        data: vec![1, 2, 3, 4],
    };
    objects
        .push(
            ids::DRIVER_STATE,
            Category::Metadata,
            &Record::DriverState(state.clone()).encode().unwrap(),
        )
        .unwrap();
    lampas_format::write(
        &path,
        GraphicsApi::Vulkan,
        &[Section {
            kind: SectionKind::Objects,
            spool: &objects,
        }],
    )
    .unwrap();
    let capture = Capture::load_metadata(&path).unwrap();
    assert_eq!(capture.driver_states.get(&0), Some(&state));
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn capture_loads_internal_handle_records() {
    use lampas_model::vulkan::{InternalHandle, InternalHandleTarget};
    let directory = std::env::temp_dir().join(format!(
        "lampas-frame-internal-handle-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("capture.lcap");
    let target = SpoolTarget::beside(&path);
    let mut objects = ChunkSpool::new(&target);
    let handles = [
        InternalHandle {
            target: InternalHandleTarget::PhysicalDevice(0),
            handle: 0x1000,
        },
        InternalHandle {
            target: InternalHandleTarget::Device(0),
            handle: 0x2000,
        },
        InternalHandle {
            target: InternalHandleTarget::Queue(1),
            handle: 0x3000,
        },
        InternalHandle {
            target: InternalHandleTarget::CommandBuffer(id(4)),
            handle: 0x4000,
        },
    ];
    for handle in handles {
        let record = Record::InternalHandle(handle);
        objects
            .push(
                record.chunk_id(),
                Category::Metadata,
                &record.encode().unwrap(),
            )
            .unwrap();
    }
    lampas_format::write(
        &path,
        GraphicsApi::Vulkan,
        &[Section {
            kind: SectionKind::Objects,
            spool: &objects,
        }],
    )
    .unwrap();
    let capture = Capture::load_metadata(&path).unwrap();
    for handle in handles {
        assert_eq!(
            capture.internal_handles.get(&handle.target),
            Some(&handle.handle)
        );
    }
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn capture_loads_nvx_image_view_handle_records() {
    use lampas_model::vulkan::{
        CombinedImageSamplerIndex, ImageViewAddress, ImageViewHandle, ImageViewHandleKey,
    };
    let directory = std::env::temp_dir().join(format!("lampas-frame-nvx-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("capture.lcap");
    let target = SpoolTarget::beside(&path);
    let mut objects = ChunkSpool::new(&target);
    let handle = ImageViewHandle {
        key: ImageViewHandleKey {
            view: id(5),
            descriptor_type: 2,
            sampler: None,
            wide: false,
        },
        value: 8,
    };
    let address = ImageViewAddress {
        view: id(5),
        address: 0x700_0000,
        size: 1024,
    };
    let combined = CombinedImageSamplerIndex {
        device: 0,
        image_view_index: 1,
        sampler_index: 2,
        index: 0x0000_0002_0000_0001,
    };
    for record in [
        Record::ImageViewHandle(handle),
        Record::ImageViewAddress(address),
        Record::CombinedImageSamplerIndex(combined),
    ] {
        objects
            .push(
                record.chunk_id(),
                Category::Metadata,
                &record.encode().unwrap(),
            )
            .unwrap();
    }
    lampas_format::write(
        &path,
        GraphicsApi::Vulkan,
        &[Section {
            kind: SectionKind::Objects,
            spool: &objects,
        }],
    )
    .unwrap();
    let capture = Capture::load_metadata(&path).unwrap();
    assert_eq!(capture.image_view_handles.get(&handle.key), Some(&8));
    assert_eq!(capture.image_view_addresses.get(&id(5)), Some(&address));
    assert_eq!(
        capture.combined_image_sampler_indices.get(&(0, 1, 2)),
        Some(&0x0000_0002_0000_0001)
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn capture_table_tracks_content_objects_and_lossy_summary() {
    let capture = Capture::blank(GraphicsApi::Vulkan);
    assert!(capture.frames.is_empty());
    assert_eq!(capture.selected_frame(None), None);
    assert_eq!(capture.selected_frame(Some(0)), None);
    assert!(capture.objects.is_empty());
    assert!(capture.content_at(0, id(1), ContentStage::Start).is_none());
    assert!(capture.resource_content(0, id(1)).is_none());
    assert!(capture.content(0, id(1)).is_none());
    assert_eq!(capture.presented_image(0), None);

    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    let mut content = ResourceContent::default();
    assert!(content.preferred().is_none());
    content.insert(buffer_snapshot(ContentStage::Start, id(7), b"first"));
    content.insert(buffer_snapshot(ContentStage::Start, id(7), b"second"));
    let Content::Buffer { data, .. } = &content.at(ContentStage::Start).unwrap().content else {
        panic!("expected buffer content");
    };
    assert_eq!(data, b"second");
    content.insert(buffer_snapshot(ContentStage::End, id(7), b"final"));
    let preferred = content.preferred().unwrap();
    assert_eq!(preferred.stage, ContentStage::End);
    let Content::Buffer { data, .. } = &preferred.content else {
        panic!("expected buffer content");
    };
    assert_eq!(data, b"final");
    capture.contents.insert((3, id(7)), content);
    let snapshot = capture.content_at(3, id(7), ContentStage::Start).unwrap();
    let Content::Buffer { buffer, data } = &snapshot.content else {
        panic!("expected buffer content");
    };
    assert_eq!(*buffer, id(7));
    assert_eq!(data, b"second");
    assert!(capture.content_at(4, id(7), ContentStage::Start).is_none());
    let preferred = capture.content(3, id(7)).unwrap();
    let Content::Buffer { data, .. } = preferred else {
        panic!("expected buffer content");
    };
    assert_eq!(data, b"final");

    let mut content = ResourceContent::default();
    content.insert(buffer_snapshot(ContentStage::Start, id(7), b"stable"));
    content.insert(ContentSnapshot {
        stage: ContentStage::End,
        layouts: Vec::new(),
        content: Content::Alias {
            resource: id(7),
            source: ContentStage::Start,
            bytes: 6,
        },
        completeness: Completeness::complete(),
    });
    assert!(content.end.is_none());
    assert!(content.end_reuses_start);
    let end = content.at(ContentStage::End).unwrap();
    assert_eq!(end.stage, ContentStage::Start);
    let Content::Buffer { data, .. } = &end.content else {
        panic!("expected buffer content");
    };
    assert_eq!(data, b"stable");
    assert_eq!(content.preferred().unwrap().stage, ContentStage::Start);
    content.insert(buffer_snapshot(ContentStage::End, id(7), b"final"));
    assert!(!content.end_reuses_start);
    let Content::Buffer { data, .. } = &content.at(ContentStage::End).unwrap().content else {
        panic!("expected buffer content");
    };
    assert_eq!(data, b"final");

    let mut table = ObjectTable::default();
    table.insert(
        id(11),
        None,
        "mesh".to_owned(),
        Object::AccelerationStructure(AccelerationStructure {
            device_address: 0x1000,
            ..Default::default()
        }),
    );
    table.insert(
        id(12),
        Some(2),
        String::new(),
        Object::Buffer(Buffer {
            size: 64,
            usage: 0,
            usage_flags2: false,
            flags: 0,
            sharing_mode: 0,
            queue_families: Vec::new(),
            external_handle_types: 0,
            device_address_alignment: None,

            memory: MemoryBinding::default(),
            video_profiles: Vec::new(),
        }),
    );
    assert_eq!(table.len(), 2);
    assert_eq!(table.name_of(id(11)), Some("mesh"));
    assert_eq!(table.name_of(id(99)), None);
    assert_eq!(table.count_of(ObjectKind::AccelerationStructure), 1);
    assert_eq!(table.count_of(ObjectKind::Buffer), 1);
    assert_eq!(table.count_of(ObjectKind::Image), 0);
    table.rename(id(11), "renamed".to_owned());
    assert_eq!(table.name_of(id(11)), Some("renamed"));
    table.rename(id(99), "ghost".to_owned());
    assert_eq!(table.name_of(id(99)), None);
    table.mark_destroyed(id(12));
    assert!(table.get(id(12)).unwrap().destroyed);
    assert_eq!(table.get(id(12)).unwrap().device, Some(2));
    table.mark_destroyed(id(99));
    let binding = MemoryBinding {
        memory: Some(id(5)),
        offset: 128,
        size: 64,
    };
    table.set_memory(id(12), binding);
    let stored = table.get(id(12)).unwrap().object.memory().unwrap();
    assert_eq!(stored.memory, Some(id(5)));
    assert_eq!(stored.offset, 128);
    assert_eq!(stored.size, 64);
    table.set_memory(id(11), binding);
    assert!(table.get(id(11)).unwrap().object.memory().is_none());

    let single = ContentSummary {
        bytes: 16,
        source_samples: 1,
        samples: ContentSamples::Single,
    };
    assert!(!single.lossy());
    let reduced = ContentSummary {
        bytes: 16,
        source_samples: 4,
        samples: ContentSamples::Sampled { samples: 2 },
    };
    assert!(reduced.lossy());
    let kept = ContentSummary {
        bytes: 16,
        source_samples: 4,
        samples: ContentSamples::Sampled { samples: 4 },
    };
    assert!(!kept.lossy());
}

#[test]
fn capture_loads_device_fault_records() {
    use lampas_model::vulkan::fault::{DeviceFaultEvent, FaultAddress, QUERY_EXT_INFO};
    let directory =
        std::env::temp_dir().join(format!("lampas-frame-device-fault-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("capture.lcap");
    let target = SpoolTarget::beside(&path);
    let mut objects = ChunkSpool::new(&target);
    let fault = DeviceFaultEvent {
        query: QUERY_EXT_INFO,
        result: 0,
        timeout: 0,
        description: "gpu fault".to_owned(),
        address_infos: vec![FaultAddress {
            address_type: 1,
            reported_address: 0x1000,
            address_precision: 0x100,
        }],
        vendor_infos: Vec::new(),
        reports: Vec::new(),
        vendor_binary: vec![7, 8],
        abort_message: Vec::new(),
    };
    let record = Record::DeviceFault(fault.clone());
    objects
        .push(
            record.chunk_id(),
            Category::Metadata,
            &record.encode().unwrap(),
        )
        .unwrap();
    lampas_format::write(
        &path,
        GraphicsApi::Vulkan,
        &[Section {
            kind: SectionKind::Objects,
            spool: &objects,
        }],
    )
    .unwrap();
    let capture = Capture::load_metadata(&path).unwrap();
    assert_eq!(capture.device_faults, vec![fault]);
    let _ = std::fs::remove_dir_all(&directory);
}
