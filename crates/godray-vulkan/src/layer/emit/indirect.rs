use godray_core::ObjectId;
use godray_model::vulkan::GeneratedCommandsInfo;
use godray_model::vulkan::Object;
use godray_model::vulkan::command::tag;

use crate::layer::emit::emit_command;
use crate::layer::state::{self, DGC_TOKEN_BIND, DGC_TOKEN_COUNT, DgcTokenRange, tables};

pub fn execute_generated_commands(
    entry: &crate::layer::state::RecordingEntry,
    info: &GeneratedCommandsInfo,
) {
    if !tables().capturing() {
        return;
    }
    let action = state::object_clone_of(info.layout()).and_then(|object| match object {
        Object::IndirectCommandsLayoutExt(layout) => layout.action(),
        Object::IndirectCommandsLayoutNv(layout) => layout.action(),
        _ => None,
    });
    let dgc_tokens = match info {
        GeneratedCommandsInfo::Ext(info) => {
            let mut ranges = Vec::new();
            if let Some(Object::IndirectCommandsLayoutExt(layout)) =
                state::object_clone_of(info.layout)
                && !info.indirect.buffer.is_none()
                && info.max_sequence_count != 0
            {
                for token in &layout.tokens {
                    let kind = match token.kind {
                        godray_model::vulkan::indirect::TOKEN_INDEX_BUFFER
                        | godray_model::vulkan::indirect::TOKEN_VERTEX_BUFFER => DGC_TOKEN_BIND,
                        godray_model::vulkan::indirect::TOKEN_DRAW_COUNT
                        | godray_model::vulkan::indirect::TOKEN_DRAW_INDEXED_COUNT => {
                            DGC_TOKEN_COUNT
                        }
                        _ => continue,
                    };
                    ranges.push(DgcTokenRange {
                        stream: info.indirect.buffer,
                        base: info.indirect.offset,
                        stride: u64::from(layout.stride),
                        sequences: info.max_sequence_count,
                        token_offset: token.offset,
                        count_buffer: info
                            .sequence_count
                            .map_or(ObjectId::NONE, |slice| slice.buffer),
                        count_offset: info.sequence_count.map_or(0, |slice| slice.offset),
                        index_buffer: ObjectId::NONE,
                        index_offset: 0,
                        kind,
                    });
                }
            }
            ranges
        }
        GeneratedCommandsInfo::Nv(info) => {
            let mut ranges = Vec::new();
            if let Some(Object::IndirectCommandsLayoutNv(layout)) =
                state::object_clone_of(info.layout)
            {
                for (index, stream) in info.streams.iter().enumerate() {
                    if stream.buffer.is_none() || info.sequences_count == 0 {
                        continue;
                    }
                    let Some(stride) = layout.stream_strides.get(index).copied() else {
                        continue;
                    };
                    let indexed_sequences = layout.flags
                        & godray_model::vulkan::indirect::LAYOUT_NV_INDEXED_SEQUENCES
                        != 0;
                    for token in layout
                        .tokens
                        .iter()
                        .filter(|token| token.stream as usize == index)
                        .filter(|token| {
                            matches!(
                                token.kind,
                                godray_model::vulkan::indirect::TOKEN_NV_INDEX_BUFFER
                                    | godray_model::vulkan::indirect::TOKEN_NV_VERTEX_BUFFER
                            )
                        })
                    {
                        let index_buffer = if indexed_sequences {
                            info.index_buffer
                                .unwrap_or(godray_model::vulkan::BufferSlice {
                                    buffer: ObjectId::NONE,
                                    offset: 0,
                                })
                        } else {
                            godray_model::vulkan::BufferSlice {
                                buffer: ObjectId::NONE,
                                offset: 0,
                            }
                        };
                        ranges.push(DgcTokenRange {
                            stream: stream.buffer,
                            base: stream.offset,
                            stride: u64::from(stride),
                            sequences: info.sequences_count,
                            token_offset: token.offset,
                            count_buffer: info
                                .count_buffer
                                .map_or(ObjectId::NONE, |slice| slice.buffer),
                            count_offset: info.count_buffer.map_or(0, |slice| slice.offset),
                            index_buffer: index_buffer.buffer,
                            index_offset: index_buffer.offset,
                            kind: DGC_TOKEN_BIND,
                        });
                    }
                }
            }
            ranges
        }
    };
    emit_command(entry, |state, writer| {
        writer.u8(tag::EXECUTE_GENERATED_COMMANDS);
        info.encode(writer)
            .expect("godray generated commands info fits the capture format");
        for range in &dgc_tokens {
            state.dgc_tokens.push(*range);
        }
        match info {
            GeneratedCommandsInfo::Ext(info) => {
                if !info.indirect.buffer.is_none() {
                    state.use_resource(info.indirect.buffer);
                }
                if let Some(sequence_count) = info.sequence_count
                    && !sequence_count.buffer.is_none()
                {
                    state.use_resource(sequence_count.buffer);
                }
                for shader in info.shaders.iter().copied().filter(|id| !id.is_none()) {
                    state.use_resource(shader);
                }
            }
            GeneratedCommandsInfo::Nv(info) => {
                for stream in &info.streams {
                    if !stream.buffer.is_none() {
                        state.use_resource(stream.buffer);
                    }
                }
                for buffer in [info.count_buffer, info.index_buffer].into_iter().flatten() {
                    if !buffer.buffer.is_none() {
                        state.use_resource(buffer.buffer);
                    }
                }
            }
        }
        if let Some((preprocess, _)) = info.preprocess()
            && !preprocess.buffer.is_none()
        {
            state.use_resource(preprocess.buffer);
        }
        if action.is_some() {
            state.note_conservative_shader_writes();
        }
    });
}
