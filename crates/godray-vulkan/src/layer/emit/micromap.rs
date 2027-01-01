use ash::vk;
use godray_core::{ObjectId, ObjectKind};
use godray_model::vulkan::command::{put_buffer_slice, put_micromap_build, put_object, tag};
use godray_model::vulkan::{BufferSlice, MicromapBuild, MicromapUsageCount};

use crate::layer::emit::{emit_command, handle_of, note_query};
use crate::layer::state;

fn address_slice(address: vk::DeviceOrHostAddressConstKHR, subject: &str) -> BufferSlice {
    crate::layer::emit::rt::buffer_slice(unsafe { address.device_address }, subject).unwrap_or(
        BufferSlice {
            buffer: ObjectId::NONE,
            offset: 0,
        },
    )
}

fn usage_counts(info: &vk::MicromapBuildInfoEXT<'_>) -> Vec<MicromapUsageCount> {
    micromap_usages(
        info.usage_counts_count,
        info.p_usage_counts,
        info.pp_usage_counts,
    )
}

pub fn build_info(info: &vk::MicromapBuildInfoEXT<'_>) -> MicromapBuild {
    if info.ty != vk::MicromapTypeEXT::OPACITY_MICROMAP {
        state::blocker_now(format!(
            "a micromap build used type {}, which godray does not model",
            info.ty.as_raw()
        ));
    }
    if !info.p_next.is_null() {
        state::blocker_now(
            "a micromap build carried pNext structures, which godray does not model".to_owned(),
        );
    }
    MicromapBuild {
        destination: state::object_id_of(ObjectKind::Micromap, handle_of(info.dst_micromap)),
        kind: info.ty.as_raw() as u32,
        flags: info.flags.as_raw(),
        mode: info.mode.as_raw() as u32,
        usage_counts: usage_counts(info),
        data: address_slice(info.data, "micromap build data"),
        scratch: crate::layer::emit::rt::buffer_slice(
            unsafe { info.scratch_data.device_address },
            "micromap build scratch memory",
        )
        .unwrap_or(BufferSlice {
            buffer: ObjectId::NONE,
            offset: 0,
        }),
        triangle_array: address_slice(info.triangle_array, "micromap build triangle array"),
        triangle_stride: info.triangle_array_stride,
    }
}

fn note_build_resources(state: &mut crate::layer::state::RecordingState, build: &MicromapBuild) {
    if !build.destination.is_none() {
        state.use_resource(build.destination);
    }
    for slice in [build.data, build.scratch, build.triangle_array] {
        if !slice.buffer.is_none() {
            state.use_resource(slice.buffer);
        }
    }
    if !build.scratch.buffer.is_none() {
        state
            .transfer_writes
            .push(crate::layer::state::WriteNote::bytes(
                build.scratch.buffer,
                0,
                u64::MAX,
            ));
    }
    if let Some((backing, backing_offset)) =
        crate::layer::state::micromap_backing(build.destination)
    {
        state
            .transfer_writes
            .push(crate::layer::state::WriteNote::bytes(
                backing,
                backing_offset,
                u64::MAX,
            ));
    }
}

pub fn emit_build_micromaps(entry: &crate::layer::state::RecordingEntry, builds: &[MicromapBuild]) {
    emit_command(entry, |state, writer| {
        writer.u8(tag::BUILD_MICROMAPS);
        writer
            .count(builds.len())
            .expect("godray micromap build count fits the capture format");
        for build in builds {
            put_micromap_build(writer, build)
                .expect("godray micromap build fits the capture format");
        }
        for build in builds {
            note_build_resources(state, build);
        }
    });
}

pub fn emit_copy_micromap(
    entry: &crate::layer::state::RecordingEntry,
    source: ObjectId,
    destination: ObjectId,
    mode: u32,
) {
    emit_command(entry, |state, writer| {
        writer.u8(tag::COPY_MICROMAP);
        put_object(writer, source);
        put_object(writer, destination);
        writer.u32(mode);
        state.use_resource(source);
        state.use_resource(destination);
        if let Some((backing, backing_offset)) = crate::layer::state::micromap_backing(destination)
        {
            state
                .transfer_writes
                .push(crate::layer::state::WriteNote::bytes(
                    backing,
                    backing_offset,
                    u64::MAX,
                ));
        }
    });
}

pub fn emit_copy_micromap_to_memory(
    entry: &crate::layer::state::RecordingEntry,
    source: ObjectId,
    destination: BufferSlice,
    mode: u32,
) {
    emit_command(entry, |state, writer| {
        writer.u8(tag::COPY_MICROMAP_TO_MEMORY);
        put_object(writer, source);
        put_buffer_slice(writer, &destination);
        writer.u32(mode);
        state.use_resource(source);
        if !destination.buffer.is_none() {
            state.use_resource(destination.buffer);
            state
                .transfer_writes
                .push(crate::layer::state::WriteNote::bytes(
                    destination.buffer,
                    0,
                    u64::MAX,
                ));
        }
    });
}

pub fn emit_copy_memory_to_micromap(
    entry: &crate::layer::state::RecordingEntry,
    source: BufferSlice,
    destination: ObjectId,
    mode: u32,
) {
    emit_command(entry, |state, writer| {
        writer.u8(tag::COPY_MEMORY_TO_MICROMAP);
        put_buffer_slice(writer, &source);
        put_object(writer, destination);
        writer.u32(mode);
        if !source.buffer.is_none() {
            state.use_resource(source.buffer);
        }
        state.use_resource(destination);
        if let Some((backing, backing_offset)) = crate::layer::state::micromap_backing(destination)
        {
            state
                .transfer_writes
                .push(crate::layer::state::WriteNote::bytes(
                    backing,
                    backing_offset,
                    u64::MAX,
                ));
        }
    });
}

pub fn emit_write_micromaps_properties(
    entry: &crate::layer::state::RecordingEntry,
    micromaps: &[ObjectId],
    query_type: u32,
    pool: ObjectId,
    first: u32,
) {
    emit_command(entry, |state, writer| {
        writer.u8(tag::WRITE_MICROMAPS_PROPERTIES);
        writer
            .count(micromaps.len())
            .expect("godray micromap property count fits the capture format");
        for micromap in micromaps {
            writer.u32(micromap.raw());
        }
        writer.u32(query_type);
        put_object(writer, pool);
        writer.u32(first);
        for micromap in micromaps.iter().copied().filter(|id| !id.is_none()) {
            state.use_resource(micromap);
        }
        state.use_resource(pool);
        let end = first.saturating_add(micromaps.len() as u32);
        note_query(state, pool, first..end);
    });
}

pub fn micromap_slice(
    address: vk::DeviceOrHostAddressConstKHR,
    subject: &str,
) -> Option<BufferSlice> {
    crate::layer::emit::rt::buffer_slice(unsafe { address.device_address }, subject)
}

pub fn micromap_usages(
    count: u32,
    usages: *const vk::MicromapUsageEXT,
    usage_pointers: *const *const vk::MicromapUsageEXT,
) -> Vec<MicromapUsageCount> {
    let mut counts = Vec::new();
    if !usages.is_null() {
        counts.extend(
            unsafe { std::slice::from_raw_parts(usages, count as usize) }
                .iter()
                .map(|usage| MicromapUsageCount {
                    format: usage.format,
                    count: usage.count,
                    subdivision_level: usage.subdivision_level,
                }),
        );
    } else if !usage_pointers.is_null() {
        counts.extend(
            unsafe { std::slice::from_raw_parts(usage_pointers, count as usize) }
                .iter()
                .filter_map(|usage| unsafe { usage.as_ref() })
                .map(|usage| MicromapUsageCount {
                    format: usage.format,
                    count: usage.count,
                    subdivision_level: usage.subdivision_level,
                }),
        );
    }
    counts
}
