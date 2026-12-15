use lampas_core::ObjectId;
use lampas_model::vulkan::Rect;
use lampas_model::vulkan::command::{put_object, put_rect, tag};

use crate::emit::{emit_command, image_of_view_shared};
use crate::state::{self, tables};

pub fn execute(
    entry: &crate::state::RecordingEntry,
    session: ObjectId,
    flags: u32,
    regions: Vec<Rect>,
) {
    if !tables().capturing() {
        return;
    }
    let bindings = state::optical_flow_bindings(session);
    emit_command(entry, |state, writer| {
        writer.u8(tag::OPTICAL_FLOW_EXECUTE);
        put_object(writer, session);
        writer.u32(flags);
        writer
            .count(regions.len())
            .expect("lampas optical flow region count fits the capture format");
        for region in &regions {
            put_rect(writer, region);
        }
        for (index, binding) in bindings.iter().enumerate() {
            let Some((view, _)) = binding else {
                continue;
            };
            let Some(image) = image_of_view_shared(*view) else {
                continue;
            };
            state.use_resource(image);
            if matches!(index, 4..=8) {
                state
                    .transfer_writes
                    .push(crate::state::WriteNote::whole_image(image));
            }
        }
    });
}
