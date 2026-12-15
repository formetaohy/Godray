use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};
use lampas_format::policy::Category;
use lampas_image::{ImageAspect, PixelFormat};
use lampas_model::vulkan::{
    Completeness, Content, ContentGap, ContentLayer, ContentSamples, ContentSnapshot, ContentStage,
    ContentVerifier, LayoutRange, MemoryContentRange, SparseRange, SubresourceRange,
};

fn round_trip_snapshot(snapshot: &ContentSnapshot) -> ContentSnapshot {
    let bytes = snapshot.encode().unwrap();
    let mut reader = Reader::new(&bytes);
    let decoded = ContentSnapshot::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    assert_eq!(decoded.encode().unwrap(), bytes);
    decoded
}

fn buffer_snapshot() -> ContentSnapshot {
    ContentSnapshot {
        stage: ContentStage::Start,
        layouts: vec![LayoutRange {
            range: SubresourceRange {
                aspect: 1,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            },
            layout: 5,
        }],
        content: Content::Buffer {
            buffer: ObjectId::from_raw(15),
            data: vec![1, 2, 3, 4, 5],
        },
        completeness: Completeness::complete(),
    }
}

fn alias_snapshot() -> ContentSnapshot {
    ContentSnapshot {
        stage: ContentStage::End,
        layouts: Vec::new(),
        content: Content::Alias {
            resource: ObjectId::from_raw(15),
            source: ContentStage::Start,
            bytes: 5,
        },
        completeness: Completeness::complete(),
    }
}

fn sparse_snapshot() -> ContentSnapshot {
    ContentSnapshot {
        stage: ContentStage::End,
        layouts: Vec::new(),
        content: Content::Sparse {
            resource: ObjectId::from_raw(15),
            source: ContentStage::Start,
            bytes: 8,
            ranges: vec![
                SparseRange {
                    offset: 0,
                    len: 2,
                    data: vec![1, 2],
                },
                SparseRange {
                    offset: 6,
                    len: 2,
                    data: vec![3, 4],
                },
            ],
        },
        completeness: Completeness::complete(),
    }
}

#[test]
fn content_primitives_round_trip_and_reject_invalid_codes() {
    for stage in [ContentStage::Start, ContentStage::End] {
        let mut writer = Writer::new();
        stage.encode(&mut writer);
        let bytes = writer.finish();
        let mut reader = Reader::new(&bytes);
        assert_eq!(ContentStage::decode(&mut reader).unwrap(), stage);
        reader.finish().unwrap();
        assert_eq!(ContentStage::from_code(stage.code()), Some(stage));
    }
    assert_eq!(ContentStage::from_code(2), None);
    assert_eq!(ContentStage::from_code(u8::MAX), None);
    assert!(ContentStage::decode(&mut Reader::new(&[7_u8])).is_err());

    let mut writer = Writer::new();
    ContentSamples::Single.encode(&mut writer);
    ContentSamples::Sampled { samples: 2 }.encode(&mut writer);
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    assert_eq!(
        ContentSamples::decode(&mut reader, 4).unwrap(),
        ContentSamples::Single
    );
    assert_eq!(
        ContentSamples::decode(&mut reader, 4).unwrap(),
        ContentSamples::Sampled { samples: 2 }
    );
    reader.finish().unwrap();
    for payload in [vec![1_u8, 0, 0, 0, 0], vec![1_u8, 5, 0, 0, 0]] {
        assert!(ContentSamples::decode(&mut Reader::new(&payload), 4).is_err());
    }
    assert!(ContentSamples::decode(&mut Reader::new(&[9_u8]), 4).is_err());

    for (index, gap) in ContentGap::ALL.iter().enumerate() {
        assert_eq!(gap.code(), index as u8);
        assert_eq!(ContentGap::from_code(gap.code()), Some(*gap));
        assert!(!gap.describe().is_empty());
    }
    assert_eq!(ContentGap::from_code(10), None);
    assert_eq!(ContentGap::from_code(u8::MAX), None);

    for completeness in [
        Completeness::complete(),
        Completeness {
            gaps: vec![ContentGap::UnsampledMsaa, ContentGap::Unexplained],
        },
    ] {
        assert_eq!(completeness.is_complete(), completeness.gaps.is_empty());
        let mut writer = Writer::new();
        completeness.encode(&mut writer).unwrap();
        let bytes = writer.finish();
        let mut reader = Reader::new(&bytes);
        assert_eq!(Completeness::decode(&mut reader).unwrap(), completeness);
        reader.finish().unwrap();
    }
    let mut writer = Writer::new();
    writer.u32(1);
    writer.u8(99);
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    assert!(Completeness::decode(&mut reader).is_err());
}

#[test]
fn content_snapshots_round_trip_every_content_kind() {
    let decoded = round_trip_snapshot(&buffer_snapshot());
    assert_eq!(decoded.stage, ContentStage::Start);
    assert_eq!(decoded.resource(), ObjectId::from_raw(15));
    assert_eq!(decoded.byte_len(), 5);
    assert!(decoded.is_complete());
    assert_eq!(decoded.layouts.len(), 1);
    assert_eq!(decoded.layouts[0].layout, 5);
    assert!(matches!(
        decoded.content,
        Content::Buffer { buffer, ref data }
            if buffer == ObjectId::from_raw(15) && data == &vec![1, 2, 3, 4, 5]
    ));

    let decoded = round_trip_snapshot(&alias_snapshot());
    assert_eq!(decoded.stage, ContentStage::End);
    assert_eq!(decoded.resource(), ObjectId::from_raw(15));
    assert_eq!(decoded.byte_len(), 5);
    assert!(matches!(
        decoded.content,
        Content::Alias {
            resource,
            source,
            bytes
        } if resource == ObjectId::from_raw(15)
            && source == ContentStage::Start
            && bytes == 5
    ));

    let decoded = round_trip_snapshot(&sparse_snapshot());
    assert_eq!(decoded.byte_len(), 8);
    assert_eq!(decoded.resource(), ObjectId::from_raw(15));
    let Content::Sparse { source, ranges, .. } = &decoded.content else {
        panic!("expected sparse content");
    };
    assert_eq!(*source, ContentStage::Start);
    assert_eq!(ranges.len(), 2);
    assert_eq!((ranges[0].offset, ranges[0].len), (0, 2));
    assert_eq!(ranges[0].data, [1, 2]);
    assert_eq!((ranges[1].offset, ranges[1].len), (6, 2));
    assert_eq!(ranges[1].data, [3, 4]);

    let memory = ContentSnapshot {
        stage: ContentStage::Start,
        layouts: Vec::new(),
        content: Content::Memory {
            memory: ObjectId::from_raw(30),
            ranges: vec![
                MemoryContentRange {
                    offset: 128,
                    data: vec![1, 2],
                },
                MemoryContentRange {
                    offset: 1024,
                    data: vec![3],
                },
            ],
        },
        completeness: Completeness::complete(),
    };
    let decoded = round_trip_snapshot(&memory);
    assert_eq!(decoded.byte_len(), 3);
    assert_eq!(decoded.resource(), ObjectId::from_raw(30));
    assert!(matches!(
        decoded.content,
        Content::Memory { ref ranges, .. }
            if ranges.len() == 2 && ranges[0].offset == 128 && ranges[1].offset == 1024
    ));

    let image = ContentSnapshot {
        stage: ContentStage::End,
        layouts: Vec::new(),
        content: Content::Image {
            image: ObjectId::from_raw(21),
            format: PixelFormat::R8G8B8A8Unorm,
            extent: [4, 2, 1],
            source_samples: 1,
            samples: ContentSamples::Single,
            layers: vec![ContentLayer {
                mip_level: 0,
                array_layer: 0,
                sample: 0,
                aspect: ImageAspect::Color,
                row_pitch: 16,
                data: vec![9_u8; 32],
            }],
        },
        completeness: Completeness {
            gaps: vec![ContentGap::ExtractorUnavailable],
        },
    };
    let decoded = round_trip_snapshot(&image);
    assert_eq!(decoded.stage, ContentStage::End);
    assert!(!decoded.is_complete());
    assert_eq!(decoded.byte_len(), 32);
    let layer = decoded.content.layer(0, 0).expect("layer zero exists");
    assert_eq!(layer.aspect, ImageAspect::Color);
    assert_eq!(layer.row_pitch, 16);
    assert_eq!(layer.data.len(), 32);
    assert!(matches!(
        decoded.content,
        Content::Image { format, extent, .. }
            if format == PixelFormat::R8G8B8A8Unorm && extent == [4, 2, 1]
    ));
}

#[test]
fn content_image_layers_and_accessors_report_aspects_samples_and_loss() {
    let single = Content::Buffer {
        buffer: ObjectId::NONE,
        data: Vec::new(),
    };
    assert_eq!(single.source_samples(), 1);
    assert_eq!(single.samples(), ContentSamples::Single);
    assert!(!single.lossy());
    assert_eq!(single.multi(), None);
    assert_eq!(single.category(), Category::Geometry);

    let multisampled = Content::Image {
        image: ObjectId::NONE,
        format: PixelFormat::R8G8B8A8Unorm,
        extent: [1, 1, 1],
        source_samples: 4,
        samples: ContentSamples::Sampled { samples: 2 },
        layers: Vec::new(),
    };
    assert!(multisampled.lossy());
    assert_eq!(
        multisampled.multi(),
        Some((4, ContentSamples::Sampled { samples: 2 }))
    );
    assert_eq!(multisampled.category(), Category::Texture);
    let full = Content::Image {
        image: ObjectId::NONE,
        format: PixelFormat::R8G8B8A8Unorm,
        extent: [1, 1, 1],
        source_samples: 4,
        samples: ContentSamples::Sampled { samples: 4 },
        layers: Vec::new(),
    };
    assert!(!full.lossy());

    let content = Content::Image {
        image: ObjectId::from_raw(2),
        format: PixelFormat::D24UnormS8Uint,
        extent: [2, 2, 1],
        source_samples: 1,
        samples: ContentSamples::Single,
        layers: vec![
            ContentLayer {
                mip_level: 1,
                array_layer: 0,
                sample: 0,
                aspect: ImageAspect::Depth,
                row_pitch: 8,
                data: vec![1],
            },
            ContentLayer {
                mip_level: 1,
                array_layer: 0,
                sample: 0,
                aspect: ImageAspect::Stencil,
                row_pitch: 2,
                data: vec![2],
            },
        ],
    };
    assert_eq!(
        content
            .layer_with_aspect(1, 0, 0, ImageAspect::Stencil)
            .unwrap()
            .row_pitch,
        2
    );
    assert_eq!(content.aspects(1, 0).len(), 2);
    assert!(content.layer(0, 0).is_none());
    assert!(
        content
            .layer_with_aspect(1, 0, 1, ImageAspect::Depth)
            .is_none()
    );
}

#[test]
fn content_verifier_streams_valid_snapshots_and_rejects_invalid_content() {
    let bytes = buffer_snapshot().encode().unwrap();
    let mut verifier = ContentVerifier::new();
    for byte in &bytes {
        verifier.feed(&[*byte]);
    }
    let (stage, resource) = verifier.finish().unwrap();
    assert_eq!(
        (stage, resource),
        (ContentStage::Start, ObjectId::from_raw(15))
    );

    for snapshot in [alias_snapshot(), sparse_snapshot()] {
        let bytes = snapshot.encode().unwrap();
        let mut verifier = ContentVerifier::new();
        verifier.feed(&bytes);
        assert_eq!(
            verifier.finish().unwrap(),
            (ContentStage::End, ObjectId::from_raw(15))
        );
        let mut backward = bytes;
        backward[14] = ContentStage::End.code();
        let mut verifier = ContentVerifier::new();
        verifier.feed(&backward);
        assert!(verifier.finish().is_err());
    }

    let bytes = buffer_snapshot().encode().unwrap();
    let mut verifier = ContentVerifier::new();
    verifier.feed(&bytes[..bytes.len() - 2]);
    assert!(verifier.finish().is_err());
    let mut trailing = bytes;
    trailing.push(1);
    let mut verifier = ContentVerifier::new();
    verifier.feed(&trailing);
    assert!(verifier.finish().is_err());

    let image = ContentSnapshot {
        stage: ContentStage::Start,
        layouts: Vec::new(),
        content: Content::Image {
            image: ObjectId::from_raw(3),
            format: PixelFormat::R8G8B8A8Unorm,
            extent: [1, 1, 1],
            source_samples: 1,
            samples: ContentSamples::Single,
            layers: Vec::new(),
        },
        completeness: Completeness::complete(),
    };
    let mut bytes = image.encode().unwrap();
    bytes[14..18].copy_from_slice(&0xFFFF_FFFF_u32.to_le_bytes());
    let mut verifier = ContentVerifier::new();
    verifier.feed(&bytes);
    assert!(verifier.finish().is_err());

    let mut writer = Writer::new();
    writer.u8(1);
    writer.u32(5);
    writer.u32(0xFFFF_FFFF);
    let bytes = writer.finish();
    assert!(matches!(
        Content::decode(&mut Reader::new(&bytes)),
        Err(lampas_model::Error::UnknownPixelFormat { .. })
    ));
    assert!(Content::decode(&mut Reader::new(&[9_u8])).is_err());
}
