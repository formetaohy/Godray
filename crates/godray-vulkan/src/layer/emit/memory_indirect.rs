use godray_core::ObjectId;
use godray_model::vulkan::command::{
    put_buffer_slice, put_layers, put_memory_decompression_region, put_object, put_optional_u32,
    put_optional_u64, tag,
};
use godray_model::vulkan::{
    BufferSlice, MemoryDecompressionRegion, SubresourceLayers, SubresourceRange,
};

use crate::layer::emit::emit_command;
use crate::layer::state::{
    self, MEMORY_INDIRECT_COPY_IMAGE, MEMORY_INDIRECT_COPY_MEMORY, MEMORY_INDIRECT_DECOMPRESS_EXT,
    MEMORY_INDIRECT_DECOMPRESS_NV, MemoryIndirectRequest, tables,
};

pub fn copy_memory_indirect(
    entry: &crate::layer::state::RecordingEntry,
    commands: BufferSlice,
    copy_count: u32,
    stride: u64,
    source_flags: u32,
    destination_flags: u32,
    range_size: Option<u64>,
) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::COPY_MEMORY_INDIRECT);
        put_buffer_slice(writer, &commands);
        writer.u32(copy_count);
        writer.u64(stride);
        writer.u32(source_flags);
        writer.u32(destination_flags);
        put_optional_u64(writer, range_size);
        let commands_size = u64::from(copy_count).saturating_mul(stride);
        state.memory_indirect.push(MemoryIndirectRequest {
            ordinal: state.commands,
            kind: MEMORY_INDIRECT_COPY_MEMORY,
            commands,
            count: None,
            copy_count,
            commands_size,
            stride,
            max_count: None,
        });
        state.use_resource(commands.buffer);
    });
}

pub fn copy_memory_to_image_indirect(
    entry: &crate::layer::state::RecordingEntry,
    commands: BufferSlice,
    copy_count: u32,
    stride: u64,
    source_flags: u32,
    range_size: Option<u64>,
    image: ObjectId,
    image_layout: u32,
    subresources: &[SubresourceLayers],
) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::COPY_MEMORY_TO_IMAGE_INDIRECT);
        put_buffer_slice(writer, &commands);
        writer.u32(copy_count);
        writer.u64(stride);
        writer.u32(source_flags);
        put_optional_u64(writer, range_size);
        put_object(writer, image);
        writer.u32(image_layout);
        writer
            .count(subresources.len())
            .expect("godray subresource count fits the capture format");
        for subresource in subresources {
            put_layers(writer, subresource);
        }
        let commands_size = u64::from(copy_count).saturating_mul(stride);
        state.memory_indirect.push(MemoryIndirectRequest {
            ordinal: state.commands,
            kind: MEMORY_INDIRECT_COPY_IMAGE,
            commands,
            count: None,
            copy_count,
            commands_size,
            stride,
            max_count: None,
        });
        state.use_resource(commands.buffer);
        state.use_resource(image);
        if !image.is_none() {
            for subresource in subresources {
                state.transfer_writes.push(state::WriteNote::image(
                    image,
                    SubresourceRange::of_layers(*subresource),
                ));
            }
        }
    });
}

pub fn decompress_memory(
    entry: &crate::layer::state::RecordingEntry,
    regions: &[MemoryDecompressionRegion],
) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::DECOMPRESS_MEMORY);
        writer
            .count(regions.len())
            .expect("godray decompression region count fits the capture format");
        for region in regions {
            put_memory_decompression_region(writer, region);
            if !region.destination.buffer.is_none() {
                state.transfer_writes.push(state::WriteNote::bytes(
                    region.destination.buffer,
                    region.destination.offset,
                    region
                        .destination
                        .offset
                        .saturating_add(region.decompressed_size),
                ));
            }
        }
        for region in regions {
            state.use_resource(region.source.buffer);
            state.use_resource(region.destination.buffer);
        }
    });
}

pub fn decompress_memory_indirect(
    entry: &crate::layer::state::RecordingEntry,
    commands: BufferSlice,
    count: BufferSlice,
    stride: u32,
    method: Option<u64>,
    max_count: Option<u32>,
) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(tag::DECOMPRESS_MEMORY_INDIRECT);
        put_buffer_slice(writer, &commands);
        put_buffer_slice(writer, &count);
        writer.u32(stride);
        put_optional_u64(writer, method);
        put_optional_u32(writer, max_count);
        let kind = if method.is_some() {
            MEMORY_INDIRECT_DECOMPRESS_EXT
        } else {
            MEMORY_INDIRECT_DECOMPRESS_NV
        };
        let commands_size = max_count
            .map(|maximum| u64::from(maximum).saturating_mul(u64::from(stride)))
            .unwrap_or(0);
        state.memory_indirect.push(MemoryIndirectRequest {
            ordinal: state.commands,
            kind,
            commands,
            count: Some(count),
            copy_count: 0,
            commands_size,
            stride: u64::from(stride),
            max_count,
        });
        state.use_resource(commands.buffer);
        state.use_resource(count.buffer);
    });
}

pub fn set_performance_marker_intel(entry: &crate::layer::state::RecordingEntry, marker: u64) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |_state, writer| {
        writer.u8(tag::SET_PERFORMANCE_MARKER_INTEL);
        writer.u64(marker);
    });
}

pub fn set_performance_override_intel(
    entry: &crate::layer::state::RecordingEntry,
    ty: u32,
    enable: bool,
    parameter: u64,
) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |_state, writer| {
        writer.u8(tag::SET_PERFORMANCE_OVERRIDE_INTEL);
        writer.u32(ty);
        writer.bool(enable);
        writer.u64(parameter);
    });
}

pub fn set_performance_stream_marker_intel(
    entry: &crate::layer::state::RecordingEntry,
    marker: u32,
) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |_state, writer| {
        writer.u8(tag::SET_PERFORMANCE_STREAM_MARKER_INTEL);
        writer.u32(marker);
    });
}
