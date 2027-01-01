use godray_core::ObjectId;
use godray_model::vulkan::TensorCopy;
use godray_model::vulkan::command::{put_object, put_tensor_copy, tag};

use crate::layer::emit::emit_command;
use crate::layer::state::tables;

pub fn copy(
    entry: &crate::layer::state::RecordingEntry,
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
            .expect("godray tensor region count fits the capture format");
        for region in regions {
            put_tensor_copy(writer, region)
                .expect("godray tensor copy region fits the capture format");
        }
        state.use_resource(source);
        state.use_resource(destination);
    });
}
