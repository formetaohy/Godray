use lampas_core::ObjectId;
use lampas_model::vulkan::command::{put_object, tag};

use crate::emit::emit_command;
use crate::state::tables;

pub fn dispatch(
    entry: &crate::state::RecordingEntry,
    session: ObjectId,
    flags: u64,
    optical_flow: Option<lampas_model::vulkan::DataGraphOpticalFlowDispatch>,
) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::DATA_GRAPH_DISPATCH);
        put_object(writer, session);
        writer.u64(flags);
        match optical_flow {
            Some(flow) => {
                writer.bool(true);
                flow.encode(writer);
            }
            None => writer.bool(false),
        }
        state.use_resource(session);
    });
}
