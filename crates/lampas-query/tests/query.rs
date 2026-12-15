use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_image::{ImageAspect, PixelFormat};
use lampas_query::geometry::{Attribute, Binding, IndexBinding, IndexFormat, Input, Selection};
use lampas_query::{
    Access, DrawParameters, Event, EventKind, Frame, HistoryRequest, PixelInfo, QueryError,
    ResourceAccess, ResourceInfo,
};

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn texture_frame() -> Frame {
    let target = id(4);
    let mut resources = BTreeMap::new();
    resources.insert(
        target,
        ResourceInfo::texture(
            target,
            "texture2d",
            "target".to_owned(),
            PixelInfo {
                format: PixelFormat::R8G8B8A8Unorm,
                format_name: PixelFormat::R8G8B8A8Unorm.name().to_owned(),
                extent: [2, 2, 1],
                mip_levels: 1,
                layers: 1,
                samples: 1,
            },
        ),
    );
    resources.insert(id(1), ResourceInfo::buffer(id(1), "buffer".to_owned()));
    let events = vec![
        Event::new(1, EventKind::Copy, "copy upload".to_owned()).with_accesses(vec![
            ResourceAccess {
                resource: target,
                access: Access::Read,
            },
            ResourceAccess {
                resource: id(1),
                access: Access::Write,
            },
        ]),
        Event::new(2, EventKind::Clear, "clear target".to_owned()).with_accesses(vec![
            ResourceAccess {
                resource: target,
                access: Access::Write,
            },
        ]),
        Event::new(3, EventKind::ResolveRegion, "resolve region".to_owned()).with_accesses(vec![
            ResourceAccess {
                resource: target,
                access: Access::ReadWrite,
            },
        ]),
        Event::new(4, EventKind::Barrier, "barrier".to_owned()).with_accesses(vec![
            ResourceAccess {
                resource: target,
                access: Access::State,
            },
        ]),
    ];
    Frame {
        frame: 1,
        events,
        resources,
        presented: Some(target),
    }
}

#[test]
fn usage_and_history_follow_neutral_accesses() {
    let frame = texture_frame();
    assert_eq!(frame.written_image(1), None);
    assert_eq!(frame.written_image(2), Some(id(4)));
    assert_eq!(frame.written_image(3), Some(id(4)));
    assert_eq!(frame.written_image(4), None);
    let usage = lampas_query::usage(&frame, id(4)).unwrap();
    assert_eq!(usage.resource.kind, "texture2d");
    assert_eq!(usage.rows.len(), 4);
    assert_eq!(usage.rows[0].event, 1);
    assert_eq!(usage.rows[0].access, Access::Read);
    assert_eq!(usage.rows[3].access, Access::State);
    assert_eq!(
        lampas_query::usage(&frame, id(99)).unwrap_err(),
        QueryError::MissingResource(id(99))
    );
    let request = HistoryRequest {
        image: id(4),
        x: 1,
        y: 1,
        mip_level: 0,
        array_layer: 0,
        aspect: ImageAspect::Color,
    };
    let history = lampas_query::history(&frame, request, Some([0.0; 4]), Some([1.0; 4])).unwrap();
    assert_eq!(history.extent, [2, 2, 1]);
    assert_eq!(history.initial, Some([0.0; 4]));
    assert_eq!(history.end, Some([1.0; 4]));
    let events: Vec<u32> = history.writers.iter().map(|writer| writer.event).collect();
    assert_eq!(events, vec![2, 3]);
    assert_eq!(history.writers[0].kind, "clear");
    assert_eq!(history.writers[1].kind, "resolve-region");
    let outside = lampas_query::history(&frame, HistoryRequest { x: 2, ..request }, None, None);
    assert_eq!(
        outside.unwrap_err(),
        QueryError::PixelOutside {
            image: id(4),
            extent: [2, 2, 1],
            mip: 0,
            x: 2,
            y: 1,
        }
    );
    let subresource = lampas_query::history(
        &frame,
        HistoryRequest {
            mip_level: 1,
            ..request
        },
        None,
        None,
    );
    assert_eq!(
        subresource.unwrap_err(),
        QueryError::MissingSubresource {
            image: id(4),
            mip: 1,
            layer: 0,
        }
    );
    let buffer = lampas_query::history(
        &frame,
        HistoryRequest {
            image: id(1),
            ..request
        },
        None,
        None,
    );
    assert_eq!(buffer.unwrap_err(), QueryError::NotImage(id(1)));
    let mut unknown = frame.clone();
    unknown.resources.get_mut(&id(4)).unwrap().pixel = None;
    unknown.resources.get_mut(&id(4)).unwrap().unreadable_format = Some("0x1234".to_owned());
    let unreadable = lampas_query::history(&unknown, request, None, None);
    assert_eq!(
        unreadable.unwrap_err(),
        QueryError::UnreadableFormat {
            image: id(4),
            format: "0x1234".to_owned(),
        }
    );
}

fn geometry_input() -> Input {
    let draws = vec![DrawParameters::direct(0, 3, 1, 0, 0, 0, 0)];
    Input {
        event: 7,
        label: "draw indexed".to_owned(),
        indexed: true,
        indirect: false,
        draws,
        attributes: vec![
            Attribute {
                location: 0,
                binding: 0,
                offset: 0,
                format: PixelFormat::R32G32Sfloat,
            },
            Attribute {
                location: 1,
                binding: 1,
                offset: 0,
                format: PixelFormat::R32Sfloat,
            },
        ],
        bindings: vec![
            Binding {
                binding: 0,
                buffer: id(1),
                offset: 0,
                stride: 8,
                per_instance: false,
                divisor: 1,
            },
            Binding {
                binding: 1,
                buffer: id(2),
                offset: 0,
                stride: 4,
                per_instance: true,
                divisor: 1,
            },
        ],
        index: Some(IndexBinding {
            buffer: id(3),
            offset: 0,
            format: IndexFormat::U16,
        }),
        restart: Some(0xffff),
        draw_states: BTreeMap::new(),
    }
}

fn geometry_contents() -> BTreeMap<ObjectId, Vec<u8>> {
    let mut contents = BTreeMap::new();
    let mut vertices = Vec::new();
    for vertex in [[1.0f32, 2.0], [3.0, 4.0], [5.0, 6.0]] {
        for component in vertex {
            vertices.extend_from_slice(&component.to_le_bytes());
        }
    }
    contents.insert(id(1), vertices);
    contents.insert(id(2), 10.0f32.to_le_bytes().to_vec());
    contents.insert(
        id(3),
        [2u16, 0xffff, 0]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect(),
    );
    contents
}

#[test]
fn geometry_decodes_indices_instances_restart_and_rejects_out_of_range() {
    let input = geometry_input();
    assert_eq!(input.ranges(), vec![id(1), id(2), id(3)]);
    let geometry = input
        .decode(
            &geometry_contents(),
            Selection {
                instance: 0,
                sub: 0,
                first: 0,
                count: None,
            },
        )
        .unwrap();
    assert_eq!(geometry.columns.len(), 2);
    assert_eq!(geometry.columns[0].format, "R32G32_SFLOAT");
    assert_eq!(geometry.columns[1].components, 1);
    assert_eq!(geometry.rows.len(), 3);
    assert_eq!(geometry.rows[0].index, Some(2));
    assert_eq!(geometry.rows[0].vertex, Some(2));
    assert_eq!(geometry.rows[0].values[0][..2], [5.0, 6.0]);
    assert_eq!(geometry.rows[0].values[1][0], 10.0);
    assert!(geometry.rows[1].restart);
    assert_eq!(geometry.rows[1].index, Some(0xffff));
    assert_eq!(geometry.rows[2].index, Some(0));
    assert_eq!(geometry.rows[2].vertex, Some(0));
    let limited = input
        .decode(
            &geometry_contents(),
            Selection {
                instance: 0,
                sub: 0,
                first: 1,
                count: Some(1),
            },
        )
        .unwrap();
    assert_eq!(limited.rows.len(), 1);
    assert!(limited.rows[0].restart);
    assert_eq!(limited.skipped, 2);
    let sub = input
        .decode(
            &geometry_contents(),
            Selection {
                instance: 0,
                sub: 1,
                first: 0,
                count: None,
            },
        )
        .unwrap_err();
    assert_eq!(
        sub,
        lampas_query::geometry::Error::SubDrawOutOfRange { event: 7, count: 1 }
    );
    let instance = input
        .decode(
            &geometry_contents(),
            Selection {
                instance: 1,
                sub: 0,
                first: 0,
                count: None,
            },
        )
        .unwrap_err();
    assert_eq!(
        instance,
        lampas_query::geometry::Error::InstanceOutOfRange { event: 7, count: 1 }
    );
    let missing = input
        .decode(
            &BTreeMap::new(),
            Selection {
                instance: 0,
                sub: 0,
                first: 0,
                count: None,
            },
        )
        .unwrap_err();
    assert_eq!(
        missing,
        lampas_query::geometry::Error::MissingBufferContent { buffer: id(3) }
    );
    let mut no_vertex = geometry_contents();
    no_vertex.remove(&id(1));
    let missing_vertex = input
        .decode(
            &no_vertex,
            Selection {
                instance: 0,
                sub: 0,
                first: 0,
                count: None,
            },
        )
        .unwrap_err();
    assert_eq!(
        missing_vertex,
        lampas_query::geometry::Error::MissingBufferContent { buffer: id(1) }
    );
    let mut truncated = geometry_contents();
    truncated.insert(id(1), vec![0; 8]);
    let overrun = input
        .decode(
            &truncated,
            Selection {
                instance: 0,
                sub: 0,
                first: 0,
                count: None,
            },
        )
        .unwrap_err();
    assert!(matches!(
        overrun,
        lampas_query::geometry::Error::BufferOverrun {
            buffer: 1,
            vertex: 2,
            location: 0,
            ..
        }
    ));
}

#[test]
fn geometry_rejects_unsupported_formats_missing_indices_and_bindings() {
    let mut input = geometry_input();
    input.attributes[0].format = PixelFormat::BC1RgbaUnormBlock;
    let error = input
        .decode(
            &geometry_contents(),
            Selection {
                instance: 0,
                sub: 0,
                first: 0,
                count: None,
            },
        )
        .unwrap_err();
    assert!(matches!(
        error,
        lampas_query::geometry::Error::UnsupportedVertexFormat { location: 0, .. }
    ));
    let mut missing_binding = geometry_input();
    missing_binding
        .bindings
        .retain(|binding| binding.binding != 1);
    let error = missing_binding
        .decode(
            &geometry_contents(),
            Selection {
                instance: 0,
                sub: 0,
                first: 0,
                count: None,
            },
        )
        .unwrap_err();
    assert_eq!(
        error,
        lampas_query::geometry::Error::MissingVertexBinding {
            location: 1,
            binding: 1,
        }
    );
    let mut missing_index = geometry_input();
    missing_index.index = None;
    let error = missing_index
        .decode(
            &geometry_contents(),
            Selection {
                instance: 0,
                sub: 0,
                first: 0,
                count: None,
            },
        )
        .unwrap_err();
    assert_eq!(
        error,
        lampas_query::geometry::Error::MissingIndexBuffer { event: 7 }
    );
    let mut bad_index = geometry_input();
    bad_index.index.as_mut().unwrap().format = IndexFormat::U32;
    bad_index.index.as_mut().unwrap().offset = 100;
    let error = bad_index
        .decode(
            &geometry_contents(),
            Selection {
                instance: 0,
                sub: 0,
                first: 0,
                count: None,
            },
        )
        .unwrap_err();
    assert!(matches!(
        error,
        lampas_query::geometry::Error::IndexOverrun { event: 7, .. }
    ));
}

#[test]
fn geometry_per_draw_states_override_bindings_and_indices() {
    use lampas_query::DrawParameters;
    use lampas_query::geometry::{DrawState, Input};
    let input = Input {
        event: 9,
        label: "execute-indirect".to_owned(),
        indexed: false,
        indirect: true,
        draws: vec![
            DrawParameters {
                sub: 0,
                vertex_count: 1,
                index_count: 0,
                instance_count: 1,
                first_vertex: 0,
                first_index: 0,
                vertex_offset: 0,
                first_instance: 0,
            },
            DrawParameters {
                sub: 1,
                vertex_count: 0,
                index_count: 2,
                instance_count: 1,
                first_vertex: 0,
                first_index: 0,
                vertex_offset: 0,
                first_instance: 0,
            },
        ],
        attributes: vec![Attribute {
            location: 0,
            binding: 0,
            offset: 0,
            format: PixelFormat::R32Sfloat,
        }],
        bindings: vec![Binding {
            binding: 0,
            buffer: id(1),
            offset: 0,
            stride: 4,
            per_instance: false,
            divisor: 1,
        }],
        index: None,
        restart: None,
        draw_states: BTreeMap::from([
            (
                0,
                DrawState {
                    indexed: false,
                    attributes: None,
                    bindings: vec![Binding {
                        binding: 0,
                        buffer: id(2),
                        offset: 0,
                        stride: 4,
                        per_instance: false,
                        divisor: 1,
                    }],
                    index: None,
                    restart: None,
                },
            ),
            (
                1,
                DrawState {
                    indexed: true,
                    attributes: None,
                    bindings: vec![Binding {
                        binding: 0,
                        buffer: id(4),
                        offset: 0,
                        stride: 4,
                        per_instance: false,
                        divisor: 1,
                    }],
                    index: Some(IndexBinding {
                        buffer: id(5),
                        offset: 0,
                        format: IndexFormat::U8,
                    }),
                    restart: Some(0xff),
                },
            ),
        ]),
    };
    assert_eq!(input.ranges(), vec![id(1), id(2), id(4), id(5)]);
    let mut contents = BTreeMap::new();
    contents.insert(id(2), 20.0f32.to_le_bytes().to_vec());
    contents.insert(id(4), 40.0f32.to_le_bytes().to_vec());
    contents.insert(id(5), vec![0, 0xff]);
    let first = input
        .decode(
            &contents,
            Selection {
                instance: 0,
                sub: 0,
                first: 0,
                count: None,
            },
        )
        .unwrap();
    assert!(!first.indexed);
    assert_eq!(first.rows[0].values[0][0], 20.0);
    let second = input
        .decode(
            &contents,
            Selection {
                instance: 0,
                sub: 1,
                first: 0,
                count: None,
            },
        )
        .unwrap();
    assert!(second.indexed);
    assert_eq!(second.rows[0].values[0][0], 40.0);
    assert!(second.rows[1].restart);
}
