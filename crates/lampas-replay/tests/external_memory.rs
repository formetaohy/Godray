use lampas_core::{GraphicsApi, ObjectId};
use lampas_frame::Capture;
use lampas_model::vulkan::{ExternalHandle, ExternalHandleKind, ExternalMemory, Memory, Object};
use lampas_replay::object::plan_external_memory;

fn memory(external: Option<ExternalMemory>) -> Memory {
    Memory {
        allocation_size: 16,
        memory_type_index: 0,
        dedicated: None,
        external,
        device_address_alignment: None,
        allocation_flags: 0,
        device_mask: 0,
    }
}

fn insert(capture: &mut Capture, raw: u32, memory: Memory) {
    capture.objects.insert(
        ObjectId::from_raw(raw),
        Some(0),
        String::new(),
        Object::Memory(memory),
    );
}

fn external(
    export_handle_types: u32,
    import: Option<ExternalHandle>,
    export: Option<ExternalHandle>,
    origin: Option<u32>,
) -> ExternalMemory {
    ExternalMemory {
        export_handle_types,
        import,
        export,
        origin: origin.map(ObjectId::from_raw),
    }
}

fn handle(kind: ExternalHandleKind, handle_type: u32, value: u64) -> ExternalHandle {
    ExternalHandle {
        kind,
        handle_type,
        value,
    }
}

#[test]
fn external_memory_plan_links_exports_imports_and_host_pointer_allocations() {
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    insert(&mut capture, 1, memory(None));
    let plan = plan_external_memory(&capture);
    assert!(plan.required.is_empty());

    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    insert(
        &mut capture,
        1,
        memory(Some(external(
            0,
            Some(handle(ExternalHandleKind::Fd, 2, 3)),
            None,
            None,
        ))),
    );
    let plan = plan_external_memory(&capture);
    assert!(plan.required.is_empty());
    assert!(plan.anchors.is_empty());
    assert!(plan.host_imports.is_empty());

    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    for raw in [4, 5] {
        insert(
            &mut capture,
            raw,
            memory(Some(external(
                0,
                Some(handle(ExternalHandleKind::Fd, 2, 3)),
                None,
                None,
            ))),
        );
    }
    let plan = plan_external_memory(&capture);
    assert_eq!(
        plan.required,
        std::collections::BTreeSet::from([ObjectId::from_raw(4)])
    );
    assert_eq!(
        plan.anchors[&(ExternalHandleKind::Fd.code(), 3)],
        ObjectId::from_raw(4)
    );

    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    insert(
        &mut capture,
        1,
        memory(Some(external(
            1,
            None,
            Some(handle(ExternalHandleKind::Win32, 1, 7)),
            None,
        ))),
    );
    insert(
        &mut capture,
        2,
        memory(Some(external(
            0,
            Some(handle(ExternalHandleKind::Win32, 1, 7)),
            None,
            Some(1),
        ))),
    );
    let plan = plan_external_memory(&capture);
    assert_eq!(
        plan.required,
        std::collections::BTreeSet::from([ObjectId::from_raw(1)])
    );
    assert_eq!(
        plan.anchors[&(ExternalHandleKind::Win32.code(), 7)],
        ObjectId::from_raw(1)
    );

    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    insert(
        &mut capture,
        1,
        memory(Some(external(
            0,
            Some(handle(ExternalHandleKind::HostPointer, 0x80, 0xfeed_0000)),
            None,
            None,
        ))),
    );
    let plan = plan_external_memory(&capture);
    assert!(plan.required.is_empty());
    assert!(plan.anchors.is_empty());
    assert!(plan.host_imports.is_empty());

    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    for raw in [4, 5] {
        insert(
            &mut capture,
            raw,
            memory(Some(external(
                0,
                Some(handle(
                    ExternalHandleKind::AndroidHardwareBuffer,
                    0x400,
                    0xfeed_0000,
                )),
                None,
                None,
            ))),
        );
    }
    let plan = plan_external_memory(&capture);
    assert!(plan.required.is_empty());
    assert!(plan.anchors.is_empty());
    assert!(plan.host_imports.is_empty());

    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    for raw in [4, 5] {
        let mut allocation = memory(Some(external(
            0,
            Some(handle(ExternalHandleKind::HostPointer, 0x80, 0xfeed_0000)),
            None,
            None,
        )));
        allocation.allocation_size = if raw == 4 { 16 } else { 64 };
        insert(&mut capture, raw, allocation);
    }
    let plan = plan_external_memory(&capture);
    assert!(plan.required.is_empty());
    assert_eq!(
        plan.anchors[&(ExternalHandleKind::HostPointer.code(), 0xfeed_0000)],
        ObjectId::from_raw(4)
    );
    assert_eq!(
        plan.host_imports[&(ExternalHandleKind::HostPointer.code(), 0xfeed_0000)],
        64
    );
}
