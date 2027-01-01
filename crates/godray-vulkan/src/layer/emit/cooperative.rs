use godray_model::vulkan::CooperativeVectorConversion;
use godray_model::vulkan::command::{put_cooperative_vector_conversion, tag};

use crate::layer::emit::emit_command;
use crate::layer::state::tables;

pub fn convert_cooperative_vector_matrix(
    entry: &crate::layer::state::RecordingEntry,
    conversions: Vec<CooperativeVectorConversion>,
) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::CONVERT_COOPERATIVE_VECTOR_MATRIX);
        writer
            .count(conversions.len())
            .expect("godray cooperative vector conversion count fits the capture format");
        for conversion in &conversions {
            put_cooperative_vector_conversion(writer, conversion);
            if !conversion.destination.buffer.is_none() {
                state
                    .transfer_writes
                    .push(crate::layer::state::WriteNote::bytes(
                        conversion.destination.buffer,
                        conversion.destination.offset,
                        conversion
                            .destination
                            .offset
                            .saturating_add(conversion.destination_size),
                    ));
            }
        }
        for conversion in &conversions {
            state.use_resource(conversion.source.buffer);
            state.use_resource(conversion.destination.buffer);
        }
    });
}
