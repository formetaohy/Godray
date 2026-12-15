use lampas_core::{EventId, ObjectAllocator, ObjectId};

#[test]
fn object_and_event_ids_expose_raw_index_none_ordering_and_display() {
    assert_eq!(ObjectId::NONE.raw(), 0);
    assert!(ObjectId::NONE.is_none());
    assert_eq!(ObjectId::NONE.to_string(), "0");
    for raw in [1_u32, 2, 65_535, u32::MAX] {
        let id = ObjectId::from_raw(raw);
        assert_eq!(id.raw(), raw);
        assert_eq!(id.index(), raw as usize);
        assert!(!id.is_none());
        assert_eq!(id.to_string(), raw.to_string());
    }
    assert!(ObjectId::from_raw(1) < ObjectId::from_raw(2));
    assert_eq!(ObjectId::from_raw(7), ObjectId::from_raw(7));
    assert_ne!(ObjectId::from_raw(7), ObjectId::from_raw(8));

    let event = EventId::from_raw(9);
    assert_eq!(event.raw(), 9);
    assert_eq!(event.index(), 9);
    assert_eq!(event.to_string(), "9");
    assert!(EventId::from_raw(0) < event);
}

#[test]
fn object_allocator_assigns_consecutive_distinct_non_none_ids() {
    let mut allocator = ObjectAllocator::default();
    let mut previous = ObjectId::NONE;
    for expected in 1_u32..=1_000 {
        let id = allocator.allocate();
        assert_eq!(id, ObjectId::from_raw(expected));
        assert!(!id.is_none());
        assert!(previous < id);
        previous = id;
    }
}
