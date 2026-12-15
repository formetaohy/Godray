use lampas_core::ObjectId;
use lampas_model::vulkan::TensorCopy;
use lampas_model::vulkan::command::{put_object, put_tensor_copy, tag};

use crate::emit::emit_command;
use crate::state::tables;

pub fn copy(
    entry: &crate::state::RecordingEntry,
    source: ObjectId,
    destination: ObjectId,
    regions: &[TensorCopy],
) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::COPY_TENSOR);
        put_object(writer, source);
        put_object(writer, destination);
        writer
            .count(regions.len())
            .expect("lampas tensor region count fits the capture format");
        for region in regions {
            put_tensor_copy(writer, region)
                .expect("lampas tensor copy region fits the capture format");
        }
        state.use_resource(source);
        state.use_resource(destination);
    });
}
