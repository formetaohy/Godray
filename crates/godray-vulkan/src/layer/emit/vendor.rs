use ash::vk;
use godray_core::{ObjectId, ObjectKind};
use godray_model::codec::put_option_u32;
use godray_model::vulkan::command::{put_object, tag};

use crate::layer::emit::{emit_command, handle_of};
use crate::layer::state::{self, tables};

pub fn set_checkpoint(entry: &crate::layer::state::RecordingEntry, marker: u64) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |_state, writer| {
        writer.u8(tag::SET_CHECKPOINT);
        writer.u64(marker);
    });
}

pub fn bind_invocation_mask(
    entry: &crate::layer::state::RecordingEntry,
    view: ObjectId,
    layout: u32,
) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::BIND_INVOCATION_MASK);
        put_object(writer, view);
        writer.u32(layout);
        if let Some(image) = crate::layer::emit::image_of_view_shared(view) {
            state.use_resource(image);
        }
    });
}

pub fn draw_cluster(entry: &crate::layer::state::RecordingEntry, group_count: [u32; 3]) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::DRAW_CLUSTER);
        for value in group_count {
            writer.u32(value);
        }
        state.note_conservative_shader_writes();
    });
}

pub fn draw_cluster_indirect(
    entry: &crate::layer::state::RecordingEntry,
    buffer: vk::Buffer,
    offset: u64,
) {
    if !tables().capturing() {
        return;
    }
    let buffer = state::object_id_of(ObjectKind::Buffer, handle_of(buffer));
    emit_command(entry, |state, writer| {
        writer.u8(tag::DRAW_CLUSTER_INDIRECT);
        put_object(writer, buffer);
        writer.u64(offset);
        state.use_resource(buffer);
        state.note_conservative_shader_writes();
    });
}

pub fn subpass_shading(entry: &crate::layer::state::RecordingEntry) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::SUBPASS_SHADING);
        state.note_conservative_shader_writes();
    });
}

pub fn begin_per_tile_execution(entry: &crate::layer::state::RecordingEntry) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |_state, writer| {
        writer.u8(tag::BEGIN_PER_TILE_EXECUTION);
    });
}

pub fn end_per_tile_execution(entry: &crate::layer::state::RecordingEntry) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |_state, writer| {
        writer.u8(tag::END_PER_TILE_EXECUTION);
    });
}

pub fn dispatch_tile(entry: &crate::layer::state::RecordingEntry) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::DISPATCH_TILE);
        state.note_conservative_shader_writes();
    });
}

pub fn bind_tile_memory(entry: &crate::layer::state::RecordingEntry, memory: Option<ObjectId>) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |_state, writer| {
        writer.u8(tag::BIND_TILE_MEMORY);
        put_option_u32(writer, memory.map(|id| id.raw()));
    });
}
