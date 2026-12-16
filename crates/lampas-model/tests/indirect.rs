use std::mem::{offset_of, size_of};

use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};
use lampas_model::Error;
use lampas_model::vulkan::indirect::{
    EXECUTION_SET_PIPELINES, EXECUTION_SET_SHADERS, ExtGeneratedCommandsInfo,
    ExtIndirectCommandsLayout, ExtIndirectCommandsToken, ExtIndirectTokenData, GeneratedAction,
    GeneratedCommandsInfo, GeneratedCommandsInfoExt, GeneratedCommandsInfoNv,
    GeneratedCommandsShaderInfo, IndirectCommandsLayoutCreateInfo,
    IndirectCommandsLayoutCreateInfoNv, IndirectCommandsLayoutToken, IndirectCommandsLayoutTokenNv,
    IndirectCommandsStreamNv, IndirectExecutionSet, IndirectExecutionSetCreateInfo,
    IndirectExecutionSetPipelineInfo, LAYOUT_EXPLICIT_PREPROCESS, LAYOUT_NV_EXPLICIT_PREPROCESS,
    NvGeneratedCommandsInfo, NvIndirectCommandsLayout, NvIndirectCommandsToken,
    NvPushConstantToken, TOKEN_DISPATCH, TOKEN_DRAW, TOKEN_DRAW_COUNT, TOKEN_DRAW_INDEXED,
    TOKEN_DRAW_INDEXED_COUNT, TOKEN_DRAW_MESH_TASKS, TOKEN_DRAW_MESH_TASKS_COUNT,
    TOKEN_DRAW_MESH_TASKS_COUNT_NV, TOKEN_DRAW_MESH_TASKS_NV, TOKEN_EXECUTION_SET, TOKEN_NV_DRAW,
    TOKEN_NV_PUSH_CONSTANT, TOKEN_PUSH_CONSTANT, TOKEN_TRACE_RAYS2,
    WriteIndirectExecutionSetPipeline,
};
use lampas_model::vulkan::{BufferSlice, PushConstantRange};

fn token(kind: u32) -> ExtIndirectCommandsToken {
    ExtIndirectCommandsToken {
        kind,
        offset: 0,
        data: ExtIndirectTokenData::None,
    }
}

#[test]
fn indirect_layout_models_round_trip_and_map_action_tokens() {
    let cases = [
        (TOKEN_DRAW, GeneratedAction::Draw),
        (TOKEN_DRAW_INDEXED, GeneratedAction::DrawIndexed),
        (TOKEN_DRAW_COUNT, GeneratedAction::DrawCount),
        (TOKEN_DRAW_INDEXED_COUNT, GeneratedAction::DrawIndexedCount),
        (TOKEN_DISPATCH, GeneratedAction::Dispatch),
        (TOKEN_DRAW_MESH_TASKS, GeneratedAction::MeshTasks),
        (TOKEN_DRAW_MESH_TASKS_NV, GeneratedAction::MeshTasks),
        (TOKEN_DRAW_MESH_TASKS_COUNT, GeneratedAction::MeshTasksCount),
        (
            TOKEN_DRAW_MESH_TASKS_COUNT_NV,
            GeneratedAction::MeshTasksCountNv,
        ),
        (TOKEN_TRACE_RAYS2, GeneratedAction::TraceRays),
    ];
    for (kind, action) in cases {
        let layout = ExtIndirectCommandsLayout {
            flags: 0,
            shader_stages: 0,
            stride: 16,
            pipeline_layout: ObjectId::NONE,
            tokens: vec![token(TOKEN_PUSH_CONSTANT), token(kind)],
        };
        assert_eq!(layout.action(), Some(action));
    }
    let no_action = ExtIndirectCommandsLayout {
        flags: 0,
        shader_stages: 0,
        stride: 16,
        pipeline_layout: ObjectId::NONE,
        tokens: vec![token(TOKEN_PUSH_CONSTANT), token(TOKEN_EXECUTION_SET)],
    };
    assert_eq!(no_action.action(), None);

    let layout = ExtIndirectCommandsLayout {
        flags: LAYOUT_EXPLICIT_PREPROCESS,
        shader_stages: 0x20,
        stride: 32,
        pipeline_layout: ObjectId::from_raw(7),
        tokens: vec![
            ExtIndirectCommandsToken {
                kind: TOKEN_EXECUTION_SET,
                offset: 0,
                data: ExtIndirectTokenData::ExecutionSet {
                    set_type: EXECUTION_SET_PIPELINES,
                    stages: 0x20,
                },
            },
            ExtIndirectCommandsToken {
                kind: TOKEN_PUSH_CONSTANT,
                offset: 8,
                data: ExtIndirectTokenData::PushConstant {
                    stages: 0x20,
                    offset: 0,
                    size: 8,
                    bank: 2,
                },
            },
            token(TOKEN_DISPATCH),
        ],
    };
    let mut writer = Writer::new();
    layout.encode(&mut writer).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let decoded = ExtIndirectCommandsLayout::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    assert_eq!(decoded.flags, layout.flags);
    assert_eq!(decoded.shader_stages, layout.shader_stages);
    assert_eq!(decoded.stride, layout.stride);
    assert_eq!(decoded.pipeline_layout, layout.pipeline_layout);
    assert_eq!(decoded.tokens.len(), 3);
    assert_eq!(decoded.action(), Some(GeneratedAction::Dispatch));
    assert_eq!(
        decoded.execution_set(),
        Some((EXECUTION_SET_PIPELINES, 0x20))
    );
    assert!(decoded.token(TOKEN_DISPATCH).is_some());

    let mut writer = Writer::new();
    writer.u32(0);
    writer.u32(0);
    writer.u32(16);
    writer.u32(0);
    writer.u32(1);
    writer.u32(TOKEN_DISPATCH);
    writer.u32(0);
    writer.u8(9);
    let bytes = writer.finish();
    assert!(matches!(
        ExtIndirectCommandsLayout::decode(&mut Reader::new(&bytes)),
        Err(Error::UnknownTag {
            kind: "indirect commands token",
            value: 9
        })
    ));

    let layout = NvIndirectCommandsLayout {
        flags: LAYOUT_NV_EXPLICIT_PREPROCESS,
        bind_point: 0,
        stream_strides: vec![4, 16],
        tokens: vec![
            NvIndirectCommandsToken {
                kind: TOKEN_NV_PUSH_CONSTANT,
                stream: 0,
                offset: 0,
                vertex_binding_unit: 0,
                vertex_dynamic_stride: false,
                push_constant: Some(NvPushConstantToken {
                    pipeline_layout: ObjectId::from_raw(7),
                    stages: 0x10,
                    offset: 0,
                    size: 4,
                }),
                indirect_state_flags: 0,
                index_types: Vec::new(),
                index_type_values: Vec::new(),
            },
            NvIndirectCommandsToken {
                kind: TOKEN_NV_DRAW,
                stream: 1,
                offset: 0,
                vertex_binding_unit: 0,
                vertex_dynamic_stride: false,
                push_constant: None,
                indirect_state_flags: 0,
                index_types: vec![1],
                index_type_values: vec![2],
            },
        ],
    };
    let mut writer = Writer::new();
    layout.encode(&mut writer).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let decoded = NvIndirectCommandsLayout::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    assert_eq!(decoded.flags, layout.flags);
    assert_eq!(decoded.bind_point, 0);
    assert_eq!(decoded.stream_strides, vec![4, 16]);
    assert_eq!(decoded.tokens.len(), 2);
    assert_eq!(decoded.action(), Some(GeneratedAction::Draw));
    assert_eq!(
        decoded
            .token(TOKEN_NV_PUSH_CONSTANT)
            .unwrap()
            .push_constant
            .unwrap()
            .size,
        4
    );
    assert_eq!(decoded.token(TOKEN_NV_DRAW).unwrap().index_types, vec![1]);

    let set = IndirectExecutionSet {
        kind: EXECUTION_SET_SHADERS,
        initial: 2,
        max_count: 4,
        pipelines: vec![ObjectId::from_raw(5)],
        shaders: vec![ObjectId::from_raw(3), ObjectId::from_raw(4)],
        shader_layouts: vec![vec![ObjectId::from_raw(8)], vec![ObjectId::from_raw(9)]],
        push_ranges: vec![PushConstantRange {
            stages: 0x20,
            offset: 0,
            size: 8,
        }],
    };
    let mut writer = Writer::new();
    set.encode(&mut writer).unwrap();
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    let decoded = IndirectExecutionSet::decode(&mut reader).unwrap();
    reader.finish().unwrap();
    assert_eq!(decoded.kind, EXECUTION_SET_SHADERS);
    assert_eq!(decoded.initial, 2);
    assert_eq!(decoded.max_count, 4);
    assert_eq!(decoded.pipeline(0), Some(ObjectId::from_raw(5)));
    assert_eq!(decoded.shader(1), Some(ObjectId::from_raw(4)));
    assert_eq!(decoded.shader(5), None);
    assert_eq!(decoded.shaders, set.shaders);
    assert_eq!(decoded.shader_layouts, set.shader_layouts);
    assert_eq!(decoded.push_ranges.len(), 1);

    let ext = GeneratedCommandsInfo::Ext(ExtGeneratedCommandsInfo {
        shader_stages: 0x10,
        execution_set: ObjectId::NONE,
        layout: ObjectId::from_raw(3),
        indirect: BufferSlice {
            buffer: ObjectId::from_raw(4),
            offset: 8,
        },
        indirect_size: 64,
        preprocess: BufferSlice {
            buffer: ObjectId::from_raw(5),
            offset: 16,
        },
        preprocess_size: 128,
        max_sequence_count: 2,
        sequence_count: None,
        max_draw_count: 2,
        shaders: vec![ObjectId::from_raw(6)],
        is_preprocessed: true,
    });
    let nv = GeneratedCommandsInfo::Nv(NvGeneratedCommandsInfo {
        bind_point: 0,
        pipeline: ObjectId::from_raw(9),
        layout: ObjectId::from_raw(10),
        streams: vec![BufferSlice {
            buffer: ObjectId::from_raw(11),
            offset: 4,
        }],
        sequences_count: 1,
        preprocess: BufferSlice {
            buffer: ObjectId::from_raw(12),
            offset: 0,
        },
        preprocess_size: 32,
        count_buffer: Some(BufferSlice {
            buffer: ObjectId::from_raw(13),
            offset: 8,
        }),
        index_buffer: None,
        is_preprocessed: false,
    });
    for info in [ext, nv] {
        let mut writer = Writer::new();
        info.encode(&mut writer).unwrap();
        let bytes = writer.finish();
        let mut reader = Reader::new(&bytes);
        let decoded = GeneratedCommandsInfo::decode(&mut reader).unwrap();
        reader.finish().unwrap();
        assert_eq!(decoded.layout(), info.layout());
        assert_eq!(decoded.preprocess(), info.preprocess());
        assert_eq!(decoded.is_preprocessed(), info.is_preprocessed());
        assert_eq!(decoded.pipeline(), info.pipeline());
        let mut writer = Writer::new();
        decoded.encode(&mut writer).unwrap();
        assert_eq!(writer.finish(), bytes);
    }
}

#[test]
fn raw_indirect_struct_layouts_match_the_vulkan_abi() {
    assert_eq!(size_of::<GeneratedCommandsInfoExt>(), 96);
    assert_eq!(offset_of!(GeneratedCommandsInfoExt, shader_stages), 16);
    assert_eq!(offset_of!(GeneratedCommandsInfoExt, execution_set), 24);
    assert_eq!(offset_of!(GeneratedCommandsInfoExt, layout), 32);
    assert_eq!(offset_of!(GeneratedCommandsInfoExt, indirect_address), 40);
    assert_eq!(
        offset_of!(GeneratedCommandsInfoExt, indirect_address_size),
        48
    );
    assert_eq!(offset_of!(GeneratedCommandsInfoExt, preprocess_address), 56);
    assert_eq!(offset_of!(GeneratedCommandsInfoExt, preprocess_size), 64);
    assert_eq!(offset_of!(GeneratedCommandsInfoExt, max_sequence_count), 72);
    assert_eq!(
        offset_of!(GeneratedCommandsInfoExt, sequence_count_address),
        80
    );
    assert_eq!(offset_of!(GeneratedCommandsInfoExt, max_draw_count), 88);
    assert_eq!(size_of::<IndirectCommandsLayoutToken>(), 40);
    assert_eq!(offset_of!(IndirectCommandsLayoutToken, kind), 16);
    assert_eq!(offset_of!(IndirectCommandsLayoutToken, offset), 32);
    assert_eq!(size_of::<IndirectCommandsLayoutCreateInfo>(), 56);
    assert_eq!(
        offset_of!(IndirectCommandsLayoutCreateInfo, pipeline_layout),
        32
    );
    assert_eq!(size_of::<IndirectExecutionSetCreateInfo>(), 32);
    assert_eq!(offset_of!(IndirectExecutionSetCreateInfo, kind), 16);
    assert_eq!(size_of::<IndirectExecutionSetPipelineInfo>(), 32);
    assert_eq!(size_of::<WriteIndirectExecutionSetPipeline>(), 32);
    assert_eq!(size_of::<GeneratedCommandsShaderInfo>(), 32);
    assert_eq!(offset_of!(GeneratedCommandsShaderInfo, shader_count), 16);
    assert_eq!(offset_of!(GeneratedCommandsShaderInfo, p_shaders), 24);
    assert_eq!(size_of::<IndirectCommandsStreamNv>(), 16);
    assert_eq!(size_of::<IndirectCommandsLayoutTokenNv>(), 88);
    assert_eq!(offset_of!(IndirectCommandsLayoutTokenNv, token_type), 16);
    assert_eq!(
        offset_of!(IndirectCommandsLayoutTokenNv, pushconstant_pipeline_layout),
        40
    );
    assert_eq!(size_of::<IndirectCommandsLayoutCreateInfoNv>(), 56);
    assert_eq!(
        offset_of!(IndirectCommandsLayoutCreateInfoNv, pipeline_bind_point),
        20
    );
    assert_eq!(size_of::<GeneratedCommandsInfoNv>(), 120);
    assert_eq!(offset_of!(GeneratedCommandsInfoNv, pipeline), 24);
    assert_eq!(
        offset_of!(GeneratedCommandsInfoNv, indirect_commands_layout),
        32
    );
    assert_eq!(offset_of!(GeneratedCommandsInfoNv, p_streams), 48);
    assert_eq!(
        offset_of!(GeneratedCommandsInfoNv, sequences_count_buffer),
        88
    );
}
