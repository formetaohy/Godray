use godray_model::vulkan::command::tag;
use godray_model::vulkan::video::{VideoBeginCoding, VideoCodingControl, VideoDecode, VideoEncode};

use crate::layer::emit::{emit_command, image_of_view_shared};
use crate::layer::state::{self, tables};

fn use_picture_resource(state: &mut state::RecordingState, view: godray_core::ObjectId) {
    if let Some(image) = image_of_view_shared(view) {
        state.use_resource(image);
    }
}

fn write_picture_resource(state: &mut state::RecordingState, view: godray_core::ObjectId) {
    if let Some(image) = image_of_view_shared(view) {
        state.use_resource(image);
        state
            .transfer_writes
            .push(state::WriteNote::whole_image(image));
    }
}

fn use_reference_slot(
    state: &mut state::RecordingState,
    slot: &godray_model::vulkan::VideoReferenceSlot,
) {
    if let Some(picture) = &slot.picture {
        use_picture_resource(state, picture.image_view);
    }
}

fn use_inline_query(
    state: &mut state::RecordingState,
    query: Option<godray_model::vulkan::VideoInlineQuery>,
) {
    let Some(query) = query else {
        return;
    };
    if query.query_pool.is_none() || query.query_count == 0 {
        return;
    }
    state.use_resource(query.query_pool);
    state.queries.note(
        query.query_pool,
        query.first_query..query.first_query.saturating_add(query.query_count),
    );
}

pub fn begin(entry: &state::RecordingEntry, info: &VideoBeginCoding) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::BEGIN_VIDEO_CODING);
        info.encode_body(writer)
            .expect("godray video begin coding fits the capture format");
        for slot in &info.reference_slots {
            use_reference_slot(state, slot);
        }
    });
}

pub fn control(entry: &state::RecordingEntry, info: &VideoCodingControl) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |_, writer| {
        writer.u8(tag::CONTROL_VIDEO_CODING);
        info.encode_body(writer)
            .expect("godray video control coding fits the capture format");
    });
}

pub fn decode(entry: &state::RecordingEntry, info: &VideoDecode) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::DECODE_VIDEO);
        info.encode_body(writer)
            .expect("godray video decode fits the capture format");
        state.use_resource(info.src_buffer);
        write_picture_resource(state, info.dst_picture.image_view);
        if let Some(slot) = &info.setup_reference_slot {
            if let Some(picture) = &slot.picture {
                write_picture_resource(state, picture.image_view);
            }
            use_reference_slot(state, slot);
        }
        for slot in &info.reference_slots {
            use_reference_slot(state, slot);
        }
        use_inline_query(state, info.inline_query);
    });
}

pub fn encode(entry: &state::RecordingEntry, info: &VideoEncode) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::ENCODE_VIDEO);
        info.encode_body(writer)
            .expect("godray video encode fits the capture format");
        state.use_resource(info.dst_buffer);
        if !info.dst_buffer.is_none() && info.dst_buffer_range > 0 {
            state.transfer_writes.push(state::WriteNote::bytes(
                info.dst_buffer,
                info.dst_buffer_offset,
                info.dst_buffer_offset.saturating_add(info.dst_buffer_range),
            ));
        }
        use_picture_resource(state, info.src_picture.image_view);
        if let Some(slot) = &info.setup_reference_slot {
            if let Some(picture) = &slot.picture {
                write_picture_resource(state, picture.image_view);
            }
            use_reference_slot(state, slot);
        }
        for slot in &info.reference_slots {
            use_reference_slot(state, slot);
        }
        if let Some(map) = &info.quantization_map {
            use_picture_resource(state, map.view);
        }
        if let Some(downsampled) = &info.downsampled {
            for picture in &downsampled.pictures {
                use_picture_resource(state, picture.image_view);
            }
        }
        use_inline_query(state, info.inline_query);
    });
}

pub fn end(entry: &state::RecordingEntry, flags: u32) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |_, writer| {
        writer.u8(tag::END_VIDEO_CODING);
        writer.u32(flags);
    });
}
