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

#[test]
fn an_export_and_its_import_share_one_anchor() {
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    insert(
        &mut capture,
        1,
        memory(Some(ExternalMemory {
            export_handle_types: 1,
            import: None,
            export: Some(ExternalHandle {
                kind: ExternalHandleKind::Win32,
                handle_type: 1,
                value: 7,
            }),
            origin: None,
        })),
    );
    insert(
        &mut capture,
        2,
        memory(Some(ExternalMemory {
            export_handle_types: 0,
            import: Some(ExternalHandle {
                kind: ExternalHandleKind::Win32,
                handle_type: 1,
                value: 7,
            }),
            export: None,
            origin: Some(ObjectId::from_raw(1)),
        })),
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
}

#[test]
fn multiple_imports_without_an_export_get_a_synthetic_anchor() {
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    for raw in [4, 5] {
        insert(
            &mut capture,
            raw,
            memory(Some(ExternalMemory {
                export_handle_types: 0,
                import: Some(ExternalHandle {
                    kind: ExternalHandleKind::Fd,
                    handle_type: 2,
                    value: 3,
                }),
                export: None,
                origin: None,
            })),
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
}

#[test]
fn a_single_import_needs_no_export() {
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    insert(
        &mut capture,
        1,
        memory(Some(ExternalMemory {
            export_handle_types: 0,
            import: Some(ExternalHandle {
                kind: ExternalHandleKind::Fd,
                handle_type: 2,
                value: 3,
            }),
            export: None,
            origin: None,
        })),
    );
    assert!(plan_external_memory(&capture).required.is_empty());
    assert!(plan_external_memory(&capture).anchors.is_empty());
}

#[test]
fn ordinary_memory_never_needs_an_export() {
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    insert(&mut capture, 1, memory(None));
    assert!(plan_external_memory(&capture).required.is_empty());
}

#[test]
fn host_pointer_imports_share_one_replay_allocation_without_export() {
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    for raw in [4, 5] {
        let mut allocation = memory(Some(ExternalMemory {
            export_handle_types: 0,
            import: Some(ExternalHandle {
                kind: ExternalHandleKind::HostPointer,
                handle_type: 0x80,
                value: 0xfeed_0000,
            }),
            export: None,
            origin: None,
        }));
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

#[test]
fn a_single_host_pointer_import_uses_internal_memory() {
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    insert(
        &mut capture,
        1,
        memory(Some(ExternalMemory {
            export_handle_types: 0,
            import: Some(ExternalHandle {
                kind: ExternalHandleKind::HostPointer,
                handle_type: 0x80,
                value: 0xfeed_0000,
            }),
            export: None,
            origin: None,
        })),
    );
    let plan = plan_external_memory(&capture);
    assert!(plan.required.is_empty());
    assert!(plan.anchors.is_empty());
    assert!(plan.host_imports.is_empty());
}
