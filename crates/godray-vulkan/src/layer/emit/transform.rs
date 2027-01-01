use ash::vk;
use godray_core::{ObjectId, ObjectKind};
use godray_model::codec::put_option_u64;
use godray_model::vulkan::command::{put_object, tag};
use godray_model::vulkan::{TransformFeedbackBuffer, TransformFeedbackCounter};

use crate::layer::emit::{emit_command, handle_of};
use crate::layer::state::{self, tables};

pub fn bind_transform_feedback_buffers(
    entry: &crate::layer::state::RecordingEntry,
    first_binding: u32,
    binding_count: u32,
    buffers: *const vk::Buffer,
    offsets: *const vk::DeviceSize,
    sizes: *const vk::DeviceSize,
    address_flags: &[u32],
) {
    if !tables().capturing() || binding_count == 0 || buffers.is_null() {
        return;
    }
    let count = binding_count as usize;
    let buffers = unsafe { std::slice::from_raw_parts(buffers, count) };
    let slice_of = |pointer: *const vk::DeviceSize| -> Option<&[vk::DeviceSize]> {
        if pointer.is_null() {
            None
        } else {
            Some(unsafe { std::slice::from_raw_parts(pointer, count) })
        }
    };
    let offsets = slice_of(offsets);
    let sizes = slice_of(sizes);
    emit_command(entry, |state, writer| {
        writer.u8(tag::BIND_TRANSFORM_FEEDBACK_BUFFERS);
        writer.u32(first_binding);
        writer
            .count(buffers.len())
            .expect("godray transform feedback binding count fits the capture format");
        for (index, buffer) in buffers.iter().enumerate() {
            let binding = TransformFeedbackBuffer {
                buffer: state::object_id_of(ObjectKind::Buffer, handle_of(*buffer)),
                offset: offsets
                    .and_then(|slice| slice.get(index))
                    .copied()
                    .unwrap_or(0),
                size: sizes
                    .and_then(|slice| slice.get(index))
                    .copied()
                    .filter(|size| *size != u64::MAX),
                address_flags: address_flags.get(index).copied().unwrap_or(0),
            };
            put_object(writer, binding.buffer);
            writer.u64(binding.offset);
            put_option_u64(writer, binding.size);
            writer.u32(binding.address_flags);
            state.use_resource(binding.buffer);
            state
                .transfer_writes
                .push(crate::layer::state::WriteNote::bytes(
                    binding.buffer,
                    binding.offset,
                    binding_end(binding.buffer, binding.offset, binding.size),
                ));
        }
    });
}

fn binding_end(buffer: ObjectId, offset: u64, size: Option<u64>) -> u64 {
    match size {
        Some(size) => offset.saturating_add(size),
        None => tables()
            .resources_read()
            .get(&buffer)
            .and_then(|entry| match entry {
                crate::layer::state::ResourceEntry::Buffer { size, .. } => Some(*size),
                _ => None,
            })
            .unwrap_or(u64::MAX),
    }
}

fn counters(
    counter_buffer_count: u32,
    buffers: *const vk::Buffer,
    offsets: *const vk::DeviceSize,
    address_flags: &[u32],
) -> Vec<TransformFeedbackCounter> {
    if counter_buffer_count == 0 || buffers.is_null() {
        return Vec::new();
    }
    let count = counter_buffer_count as usize;
    let buffers = unsafe { std::slice::from_raw_parts(buffers, count) };
    let offsets: Option<&[vk::DeviceSize]> = match offsets.is_null() {
        true => None,
        false => Some(unsafe { std::slice::from_raw_parts(offsets, count) }),
    };
    buffers
        .iter()
        .enumerate()
        .map(|(index, buffer)| TransformFeedbackCounter {
            buffer: state::object_id_of(ObjectKind::Buffer, handle_of(*buffer)),
            offset: offsets
                .and_then(|slice| slice.get(index))
                .copied()
                .unwrap_or(0),
            address_flags: address_flags.get(index).copied().unwrap_or(0),
        })
        .collect()
}

fn emit_counters(
    entry: &crate::layer::state::RecordingEntry,
    tag: u8,
    first_counter: u32,
    counters: Vec<TransformFeedbackCounter>,
    write: bool,
) {
    emit_command(entry, |state, writer| {
        writer.u8(tag);
        writer.u32(first_counter);
        writer
            .count(counters.len())
            .expect("godray transform feedback counter count fits the capture format");
        for counter in &counters {
            put_object(writer, counter.buffer);
            writer.u64(counter.offset);
            writer.u32(counter.address_flags);
            if !counter.buffer.is_none() {
                state.use_resource(counter.buffer);
                if write {
                    state
                        .transfer_writes
                        .push(crate::layer::state::WriteNote::bytes(
                            counter.buffer,
                            counter.offset,
                            counter.offset.saturating_add(4),
                        ));
                }
            }
        }
    });
}

pub fn begin_transform_feedback(
    entry: &crate::layer::state::RecordingEntry,
    first_counter: u32,
    counter_buffer_count: u32,
    buffers: *const vk::Buffer,
    offsets: *const vk::DeviceSize,
    address_flags: &[u32],
) {
    if !tables().capturing() {
        return;
    }
    let counters = counters(counter_buffer_count, buffers, offsets, address_flags);
    emit_counters(
        entry,
        tag::BEGIN_TRANSFORM_FEEDBACK,
        first_counter,
        counters,
        false,
    );
}

pub fn end_transform_feedback(
    entry: &crate::layer::state::RecordingEntry,
    first_counter: u32,
    counter_buffer_count: u32,
    buffers: *const vk::Buffer,
    offsets: *const vk::DeviceSize,
    address_flags: &[u32],
) {
    if !tables().capturing() {
        return;
    }
    let counters = counters(counter_buffer_count, buffers, offsets, address_flags);
    emit_counters(
        entry,
        tag::END_TRANSFORM_FEEDBACK,
        first_counter,
        counters,
        true,
    );
}

pub fn draw_indirect_byte_count(
    entry: &crate::layer::state::RecordingEntry,
    instance_count: u32,
    first_instance: u32,
    counter_buffer: vk::Buffer,
    counter_buffer_offset: vk::DeviceSize,
    counter_offset: u32,
    vertex_stride: u32,
    address_flags: u32,
) {
    if !tables().capturing() {
        return;
    }
    let counter = state::object_id_of(ObjectKind::Buffer, handle_of(counter_buffer));
    emit_command(entry, |state, writer| {
        writer.u8(tag::DRAW_INDIRECT_BYTE_COUNT);
        writer.u32(instance_count);
        writer.u32(first_instance);
        put_object(writer, counter);
        writer.u64(counter_buffer_offset);
        writer.u32(counter_offset);
        writer.u32(vertex_stride);
        writer.u32(address_flags);
        state.use_resource(counter);
        state.note_conservative_shader_writes();
    });
}
