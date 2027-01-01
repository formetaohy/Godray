use godray_core::ObjectId;
use godray_model::vulkan::command::{put_object, tag};

use crate::layer::emit::emit_command;
use crate::layer::state;

pub fn begin(entry: &state::RecordingEntry, instrumentation: ObjectId) {
    if !state::tables().capturing() {
        return;
    }
    emit_command(entry, |_, writer| {
        writer.u8(tag::BEGIN_SHADER_INSTRUMENTATION);
        put_object(writer, instrumentation);
    });
}

pub fn end(entry: &state::RecordingEntry) {
    if !state::tables().capturing() {
        return;
    }
    emit_command(entry, |_, writer| {
        writer.u8(tag::END_SHADER_INSTRUMENTATION);
    });
}
