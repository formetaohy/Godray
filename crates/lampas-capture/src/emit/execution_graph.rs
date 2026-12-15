use lampas_core::ObjectId;
use lampas_model::vulkan::BufferSlice;
use lampas_model::vulkan::command::{put_buffer_slice, put_object, tag};

use crate::emit::emit_command;
use crate::state::tables;

pub fn initialize_scratch(
    entry: &crate::state::RecordingEntry,
    pipeline: ObjectId,
    scratch: BufferSlice,
    scratch_size: u64,
) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::INITIALIZE_GRAPH_SCRATCH_MEMORY);
        put_object(writer, pipeline);
        put_buffer_slice(writer, &scratch);
        writer.u64(scratch_size);
        state.use_resource(scratch.buffer);
    });
}

pub fn dispatch_graph(
    entry: &crate::state::RecordingEntry,
    scratch: BufferSlice,
    scratch_size: u64,
    infos: &[lampas_model::vulkan::GraphDispatchInfo],
) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::DISPATCH_GRAPH);
        put_buffer_slice(writer, &scratch);
        writer.u64(scratch_size);
        writer
            .count(infos.len())
            .expect("lampas command writer bounds");
        for info in infos {
            info.encode(writer).expect("lampas command writer bounds");
        }
        state.use_resource(scratch.buffer);
    });
}

pub fn dispatch_graph_indirect(
    entry: &crate::state::RecordingEntry,
    scratch: BufferSlice,
    scratch_size: u64,
    count: u32,
    infos: BufferSlice,
    stride: u64,
) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::DISPATCH_GRAPH_INDIRECT);
        put_buffer_slice(writer, &scratch);
        writer.u64(scratch_size);
        writer.u32(count);
        put_buffer_slice(writer, &infos);
        writer.u64(stride);
        state.use_resource(scratch.buffer);
        state.use_resource(infos.buffer);
    });
}

pub fn dispatch_graph_indirect_count(
    entry: &crate::state::RecordingEntry,
    scratch: BufferSlice,
    scratch_size: u64,
    count_info: BufferSlice,
) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::DISPATCH_GRAPH_INDIRECT_COUNT);
        put_buffer_slice(writer, &scratch);
        writer.u64(scratch_size);
        put_buffer_slice(writer, &count_info);
        state.use_resource(scratch.buffer);
        state.use_resource(count_info.buffer);
    });
}
