use lampas_model::vulkan::GeneratedCommandsInfo;
use lampas_model::vulkan::Object;
use lampas_model::vulkan::command::tag;

use crate::emit::emit_command;
use crate::state::{self, tables};

pub fn execute_generated_commands(
    entry: &crate::state::RecordingEntry,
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
    emit_command(entry, |state, writer| {
        writer.u8(tag::EXECUTE_GENERATED_COMMANDS);
        info.encode(writer)
            .expect("lampas generated commands info fits the capture format");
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
        state.shader_writes = action.is_some();
    });
}
