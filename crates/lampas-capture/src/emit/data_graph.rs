use lampas_core::ObjectId;
use lampas_model::vulkan::command::{put_object, tag};

use crate::emit::emit_command;
use crate::state::tables;

pub fn dispatch(entry: &crate::state::RecordingEntry, session: ObjectId, flags: u64) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::DATA_GRAPH_DISPATCH);
        put_object(writer, session);
        writer.u64(flags);
        state.use_resource(session);
    });
}
