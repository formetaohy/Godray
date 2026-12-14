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
    let action = state::object_clone_of(info.layout).and_then(|object| match object {
        Object::IndirectCommandsLayout(layout) => layout.action(),
        _ => None,
    });
    emit_command(entry, |state, writer| {
        writer.u8(tag::EXECUTE_GENERATED_COMMANDS);
        info.encode(writer);
        if !info.indirect.buffer.is_none() {
            state.use_resource(info.indirect.buffer);
        }
        if let Some(sequence_count) = info.sequence_count
            && !sequence_count.buffer.is_none()
        {
            state.use_resource(sequence_count.buffer);
        }
        state.shader_writes = action.is_some();
    });
}
