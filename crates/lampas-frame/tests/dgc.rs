use std::collections::{BTreeMap, BTreeSet};

use lampas_core::{GraphicsApi, ObjectId};
use lampas_frame::Capture;
use lampas_frame::dgc::{GeneratedIndexFormat, GeneratedInvocation, GeneratedVertexBinding};
use lampas_model::vulkan::indirect::{
    EXECUTION_SET_PIPELINES, ExtIndirectCommandsLayout, ExtIndirectCommandsToken,
    ExtIndirectTokenData, IndirectExecutionSet, LAYOUT_NV_INDEXED_SEQUENCES,
    NvIndirectCommandsLayout, NvIndirectCommandsToken, TOKEN_DRAW, TOKEN_DRAW_COUNT,
    TOKEN_DRAW_INDEXED_COUNT, TOKEN_EXECUTION_SET, TOKEN_INDEX_BUFFER, TOKEN_NV_DRAW_INDEXED,
    TOKEN_NV_INDEX_BUFFER, TOKEN_NV_PUSH_CONSTANT, TOKEN_VERTEX_BUFFER,
};
use lampas_model::vulkan::{Buffer, BufferSlice, MemoryBinding, Object, PushConstantRange};

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn add_buffer(capture: &mut Capture, raw: u32, size: u64, address: u64) {
    capture.objects.insert(
        id(raw),
        Some(0),
        format!("buffer{raw}"),
        Object::Buffer(Buffer {
            size,
            usage: 0,
            usage_flags2: false,
            flags: 0,
            sharing_mode: 0,
            queue_families: Vec::new(),
            external_handle_types: 0,
            device_address_alignment: None,
            memory: MemoryBinding::default(),
            memory_group: None,
            video_profiles: Vec::new(),
        }),
    );
    if address != 0 {
        capture.buffer_addresses.insert(id(raw), address);
    }
}

fn write_u64(data: &mut [u8], offset: usize, value: u64) {
    data[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn write_u32(data: &mut [u8], offset: usize, value: u32) {
    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn write_i32(data: &mut [u8], offset: usize, value: i32) {
    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

#[test]
fn ext_generated_draw_count_decodes_states_and_references() {
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    add_buffer(&mut capture, 1, 256, 0x100);
    add_buffer(&mut capture, 2, 64, 0x1000);
    add_buffer(&mut capture, 3, 32, 0x2000);
    add_buffer(&mut capture, 4, 64, 0x3000);
    add_buffer(&mut capture, 5, 4, 0x4000);
    let layout = ExtIndirectCommandsLayout {
        flags: 0,
        shader_stages: 0x1,
        stride: 64,
        pipeline_layout: ObjectId::NONE,
        tokens: vec![
            ExtIndirectCommandsToken {
                kind: TOKEN_VERTEX_BUFFER,
                offset: 0,
                data: ExtIndirectTokenData::VertexBuffer { binding: 0 },
            },
            ExtIndirectCommandsToken {
                kind: TOKEN_INDEX_BUFFER,
                offset: 16,
                data: ExtIndirectTokenData::IndexBuffer { mode: 1 },
            },
            ExtIndirectCommandsToken {
                kind: TOKEN_DRAW_INDEXED_COUNT,
                offset: 32,
                data: ExtIndirectTokenData::None,
            },
        ],
    };
    capture.objects.insert(
        id(10),
        Some(0),
        "layout".to_owned(),
        Object::IndirectCommandsLayoutExt(layout),
    );
    let mut indirect = vec![0u8; 256];
    write_u64(&mut indirect, 0, 0x1000);
    write_u32(&mut indirect, 8, 48);
    write_u32(&mut indirect, 12, 16);
    write_u64(&mut indirect, 16, 0x2000);
    write_u32(&mut indirect, 24, 16);
    write_u32(&mut indirect, 28, 0);
    write_u64(&mut indirect, 32, 0x3000);
    write_u32(&mut indirect, 40, 20);
    write_u32(&mut indirect, 44, 3);
    let mut draws = vec![0u8; 64];
    write_u32(&mut draws, 0, 3);
    write_u32(&mut draws, 4, 1);
    write_u32(&mut draws, 8, 0);
    write_i32(&mut draws, 12, 2);
    write_u32(&mut draws, 16, 0);
    write_u32(&mut draws, 20, 6);
    write_u32(&mut draws, 24, 2);
    write_u32(&mut draws, 28, 4);
    write_i32(&mut draws, 32, -1);
    write_u32(&mut draws, 36, 1);
    let mut contents = BTreeMap::new();
    contents.insert(id(1), indirect);
    contents.insert(id(5), 1u32.to_le_bytes().to_vec());
    let invocation = GeneratedInvocation::Ext {
        layout: id(10),
        execution_set: ObjectId::NONE,
        indirect: BufferSlice {
            buffer: id(1),
            offset: 0,
        },
        indirect_size: 256,
        max_sequence_count: 2,
        sequence_count: Some(BufferSlice {
            buffer: id(5),
            offset: 0,
        }),
        max_draw_count: 2,
    };
    assert_eq!(invocation.primary_buffers(), vec![id(1), id(5)]);
    assert_eq!(
        invocation.referenced_buffers(&capture, &contents).unwrap(),
        BTreeSet::from([id(2), id(3), id(4)])
    );
    contents.insert(id(4), draws);
    let decoded = invocation.decode(&capture, &contents).unwrap();
    assert_eq!(decoded.len(), 2);
    assert_eq!(decoded[0].sub, 0);
    assert_eq!(decoded[0].index_count, 3);
    assert_eq!(decoded[0].first_index, 0);
    assert_eq!(decoded[0].vertex_offset, 2);
    assert!(decoded[0].indexed);
    let index = decoded[0].index.unwrap();
    assert_eq!(index.buffer, id(3));
    assert_eq!(index.offset, 0);
    assert_eq!(index.format, GeneratedIndexFormat::U16);
    assert_eq!(
        decoded[0].bindings.get(&0),
        Some(&GeneratedVertexBinding {
            buffer: id(2),
            offset: 0,
            size: Some(48),
            stride: Some(16),
        })
    );
    assert_eq!(decoded[1].sub, 1);
    assert_eq!(decoded[1].index_count, 6);
    assert_eq!(decoded[1].vertex_offset, -1);
    assert_eq!(decoded[1].first_instance, 1);
}

#[test]
fn ext_generated_pipeline_execution_set_resets_per_sequence() {
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    add_buffer(&mut capture, 1, 128, 0x100);
    add_buffer(&mut capture, 2, 16, 0x200);
    let layout = ExtIndirectCommandsLayout {
        flags: 0,
        shader_stages: 0x1,
        stride: 32,
        pipeline_layout: ObjectId::NONE,
        tokens: vec![
            ExtIndirectCommandsToken {
                kind: TOKEN_EXECUTION_SET,
                offset: 0,
                data: ExtIndirectTokenData::ExecutionSet {
                    set_type: EXECUTION_SET_PIPELINES,
                    stages: 0x1,
                },
            },
            ExtIndirectCommandsToken {
                kind: TOKEN_DRAW,
                offset: 16,
                data: ExtIndirectTokenData::None,
            },
        ],
    };
    capture.objects.insert(
        id(10),
        Some(0),
        "layout".to_owned(),
        Object::IndirectCommandsLayoutExt(layout),
    );
    capture.objects.insert(
        id(11),
        Some(0),
        "set".to_owned(),
        Object::IndirectExecutionSet(IndirectExecutionSet {
            kind: EXECUTION_SET_PIPELINES,
            initial: 2,
            max_count: 2,
            pipelines: vec![id(12), id(13)],
            shaders: Vec::new(),
            shader_layouts: Vec::new(),
            push_ranges: vec![PushConstantRange {
                stages: 0x1,
                offset: 0,
                size: 4,
            }],
        }),
    );
    let mut indirect = vec![0u8; 128];
    write_u32(&mut indirect, 0, 1);
    write_u32(&mut indirect, 16, 3);
    write_u32(&mut indirect, 20, 1);
    write_u32(&mut indirect, 24, 0);
    write_u32(&mut indirect, 28, 0);
    write_u32(&mut indirect, 32, 0);
    write_u32(&mut indirect, 48, 6);
    write_u32(&mut indirect, 52, 1);
    write_u32(&mut indirect, 56, 3);
    write_u32(&mut indirect, 60, 0);
    let mut contents = BTreeMap::new();
    contents.insert(id(1), indirect);
    let invocation = GeneratedInvocation::Ext {
        layout: id(10),
        execution_set: id(11),
        indirect: BufferSlice {
            buffer: id(1),
            offset: 0,
        },
        indirect_size: 128,
        max_sequence_count: 2,
        sequence_count: None,
        max_draw_count: 0,
    };
    let decoded = invocation.decode(&capture, &contents).unwrap();
    assert_eq!(decoded.len(), 2);
    assert_eq!(decoded[0].pipeline, Some(id(13)));
    assert_eq!(decoded[0].vertex_count, 3);
    assert_eq!(decoded[1].pipeline, Some(id(12)));
    assert_eq!(decoded[1].vertex_count, 6);
    assert_eq!(decoded[1].first_vertex, 3);
    assert!(decoded[1].index.is_none());
    let _ = id(2);
}

#[test]
fn nv_generated_indexed_sequences_and_custom_index_type() {
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    add_buffer(&mut capture, 20, 256, 0x100);
    add_buffer(&mut capture, 21, 32, 0x4000);
    add_buffer(&mut capture, 22, 16, 0x5000);
    add_buffer(&mut capture, 23, 4, 0x6000);
    let layout = NvIndirectCommandsLayout {
        flags: LAYOUT_NV_INDEXED_SEQUENCES,
        bind_point: 0,
        stream_strides: vec![64],
        tokens: vec![
            NvIndirectCommandsToken {
                kind: TOKEN_NV_INDEX_BUFFER,
                stream: 0,
                offset: 0,
                vertex_binding_unit: 0,
                vertex_dynamic_stride: false,
                push_constant: None,
                indirect_state_flags: 0,
                index_types: vec![1],
                index_type_values: vec![7],
            },
            NvIndirectCommandsToken {
                kind: TOKEN_NV_PUSH_CONSTANT,
                stream: 0,
                offset: 48,
                vertex_binding_unit: 0,
                vertex_dynamic_stride: false,
                push_constant: None,
                indirect_state_flags: 0,
                index_types: Vec::new(),
                index_type_values: Vec::new(),
            },
            NvIndirectCommandsToken {
                kind: TOKEN_NV_DRAW_INDEXED,
                stream: 0,
                offset: 16,
                vertex_binding_unit: 0,
                vertex_dynamic_stride: false,
                push_constant: None,
                indirect_state_flags: 0,
                index_types: Vec::new(),
                index_type_values: Vec::new(),
            },
        ],
    };
    capture.objects.insert(
        id(30),
        Some(0),
        "nvlayout".to_owned(),
        Object::IndirectCommandsLayoutNv(layout),
    );
    let mut stream = vec![0u8; 256];
    for (base, first_index) in [(0usize, 3u32), (64usize, 9u32)] {
        write_u64(&mut stream, base, 0x4000);
        write_u32(&mut stream, base + 8, 32);
        write_u32(&mut stream, base + 12, 7);
        write_u32(&mut stream, base + 16, 3);
        write_u32(&mut stream, base + 20, 1);
        write_u32(&mut stream, base + 24, first_index);
        write_u32(&mut stream, base + 28, 0);
        write_u32(&mut stream, base + 32, 0);
        write_u32(&mut stream, base + 48, 0);
    }
    let mut contents = BTreeMap::new();
    contents.insert(id(20), stream);
    contents.insert(id(22), {
        let mut bytes = vec![0u8; 16];
        write_u32(&mut bytes, 0, 1);
        write_u32(&mut bytes, 4, 0);
        bytes
    });
    contents.insert(id(23), 1u32.to_le_bytes().to_vec());
    let invocation = GeneratedInvocation::Nv {
        layout: id(30),
        streams: vec![BufferSlice {
            buffer: id(20),
            offset: 0,
        }],
        sequences_count: 2,
        count_buffer: Some(BufferSlice {
            buffer: id(23),
            offset: 0,
        }),
        index_buffer: Some(BufferSlice {
            buffer: id(22),
            offset: 0,
        }),
    };
    assert_eq!(invocation.primary_buffers(), vec![id(20), id(23), id(22)]);
    assert_eq!(
        invocation.referenced_buffers(&capture, &contents).unwrap(),
        BTreeSet::from([id(21)])
    );
    let decoded = invocation.decode(&capture, &contents).unwrap();
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].first_index, 9);
    let index = decoded[0].index.unwrap();
    assert_eq!(index.buffer, id(21));
    assert_eq!(index.format, GeneratedIndexFormat::U32);
}

#[test]
fn ext_generated_draw_count_token_rejects_unresolved_address() {
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    add_buffer(&mut capture, 1, 64, 0x100);
    let layout = ExtIndirectCommandsLayout {
        flags: 0,
        shader_stages: 0x1,
        stride: 32,
        pipeline_layout: ObjectId::NONE,
        tokens: vec![ExtIndirectCommandsToken {
            kind: TOKEN_DRAW_COUNT,
            offset: 0,
            data: ExtIndirectTokenData::None,
        }],
    };
    capture.objects.insert(
        id(10),
        Some(0),
        "layout".to_owned(),
        Object::IndirectCommandsLayoutExt(layout),
    );
    let mut indirect = vec![0u8; 64];
    write_u64(&mut indirect, 0, 0x9999);
    write_u32(&mut indirect, 8, 16);
    write_u32(&mut indirect, 12, 1);
    let mut contents = BTreeMap::new();
    contents.insert(id(1), indirect);
    let invocation = GeneratedInvocation::Ext {
        layout: id(10),
        execution_set: ObjectId::NONE,
        indirect: BufferSlice {
            buffer: id(1),
            offset: 0,
        },
        indirect_size: 64,
        max_sequence_count: 1,
        sequence_count: None,
        max_draw_count: 1,
    };
    let error = invocation.decode(&capture, &contents).unwrap_err();
    assert!(error.to_string().contains("device address"));
}
