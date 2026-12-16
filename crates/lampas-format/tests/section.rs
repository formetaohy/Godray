use lampas_core::binary::{Reader, Writer};
use lampas_format::Error;
use lampas_format::section::{SectionDirectory, SectionEntry, SectionKind};

fn entry(kind: SectionKind, offset: u64, length: u64, chunks: u64) -> SectionEntry {
    SectionEntry {
        kind,
        offset,
        length,
        chunks,
    }
}

#[test]
fn section_directory_round_trips_and_locates_entries() {
    let section = entry(SectionKind::Objects, 100, 50, 3);
    assert_eq!(section.end(), 150);
    assert!(section.contains(100));
    assert!(section.contains(149));
    assert!(!section.contains(150));
    assert!(!section.contains(99));
    let huge = entry(SectionKind::Objects, u64::MAX - 1, 10, 0);
    assert_eq!(huge.end(), u64::MAX);

    let directory = SectionDirectory::new(vec![
        entry(SectionKind::Frames, 200, 30, 1),
        entry(SectionKind::Objects, 100, 100, 2),
    ])
    .unwrap();
    assert_eq!(directory.entries()[0].kind, SectionKind::Objects);
    assert_eq!(directory.find(SectionKind::Frames).unwrap().offset, 200);
    assert_eq!(directory.find(SectionKind::Contents), None);
    assert_eq!(directory.end(), 230);
    assert_eq!(
        directory.section_of(150).unwrap().kind,
        SectionKind::Objects
    );
    assert_eq!(directory.section_of(200).unwrap().kind, SectionKind::Frames);
    assert_eq!(directory.section_of(99), None);
    directory.require_layout(100).unwrap();

    let directory = SectionDirectory::new(vec![
        entry(SectionKind::Objects, 80, 120, 7),
        entry(SectionKind::Contents, 200, 40, 1),
        entry(SectionKind::Frames, 240, 0, 0),
    ])
    .unwrap();
    let mut writer = Writer::new();
    directory.encode(&mut writer).unwrap();
    let payload = writer.finish();
    assert_eq!(payload.len(), SectionDirectory::encoded_len(3));
    let mut reader = Reader::new(&payload);
    let decoded = SectionDirectory::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    assert_eq!(decoded.entries(), directory.entries());
}

#[test]
fn section_directory_orders_empty_sections_before_shared_offset_neighbors() {
    let directory = SectionDirectory::new(vec![
        entry(SectionKind::Objects, 100, 50, 2),
        entry(SectionKind::Contents, 100, 0, 0),
        entry(SectionKind::Recordings, 150, 20, 1),
    ])
    .unwrap();
    assert_eq!(directory.entries()[0].kind, SectionKind::Contents);
    assert_eq!(directory.entries()[1].kind, SectionKind::Objects);
    directory.require_layout(100).unwrap();
}

#[test]
fn section_directory_rejects_duplicates_overlaps_gaps_and_malformed_encoding() {
    assert!(matches!(
        SectionDirectory::new(vec![
            entry(SectionKind::Objects, 0, 10, 1),
            entry(SectionKind::Objects, 10, 10, 1),
        ]),
        Err(Error::DuplicateSection("objects"))
    ));
    assert!(matches!(
        SectionDirectory::new(vec![
            entry(SectionKind::Objects, 0, 20, 1),
            entry(SectionKind::Contents, 10, 20, 1),
        ]),
        Err(Error::SectionOverlap)
    ));

    let directory = SectionDirectory::new(vec![
        entry(SectionKind::Objects, 100, 50, 1),
        entry(SectionKind::Contents, 200, 50, 1),
    ])
    .unwrap();
    assert!(matches!(
        directory.require_layout(100),
        Err(Error::SectionGap("contents"))
    ));
    assert!(matches!(
        directory.require_layout(90),
        Err(Error::SectionGap("objects"))
    ));
    let empty = SectionDirectory::new(vec![]).unwrap();
    assert!(matches!(
        empty.require_layout(0),
        Err(Error::EmptyDirectory)
    ));

    let mut writer = Writer::new();
    writer.count(1).unwrap();
    writer.u8(SectionKind::Objects.code());
    writer.bytes(&[1, 0, 0]);
    writer.u64(0);
    writer.u64(0);
    writer.u64(0);
    let payload = writer.finish();
    assert!(matches!(
        SectionDirectory::decode(&mut Reader::new(&payload)),
        Err(Error::SectionPadding)
    ));

    let mut writer = Writer::new();
    writer.count(1).unwrap();
    writer.u8(9);
    writer.bytes(&[0, 0, 0]);
    writer.u64(0);
    writer.u64(0);
    writer.u64(0);
    let payload = writer.finish();
    assert!(matches!(
        SectionDirectory::decode(&mut Reader::new(&payload)),
        Err(Error::UnknownSection(9))
    ));

    let mut writer = Writer::new();
    writer.count(5).unwrap();
    let payload = writer.finish();
    assert!(matches!(
        SectionDirectory::decode(&mut Reader::new(&payload)),
        Err(Error::SectionCount(5))
    ));
}
