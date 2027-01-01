use godray_core::ObjectId;
use godray_model::vulkan::command::{BufferSlice, tag};
use godray_model::vulkan::{ClusterBuild, ClusterInput, PartitionedBuild, SbtRegion};

use crate::layer::address::{
    BuildPartitionedAccelerationStructureInfoNv, ClusterAccelerationStructureCommandsInfoNv,
    PartitionedAccelerationStructureFlagsNv, PartitionedAccelerationStructureInstancesInputNv,
    STRUCTURE_TYPE_PARTITIONED_ACCELERATION_STRUCTURE_FLAGS_NV,
};
use crate::layer::emit::emit_command;
use crate::layer::state::{self, StructuredIndirectRequest, tables};

fn cluster_region(
    region: &crate::layer::address::StridedDeviceAddressRegion,
    subject: &str,
) -> SbtRegion {
    let slice = crate::layer::emit::rt::buffer_slice(region.device_address, subject);
    let (buffer, offset) = match slice {
        Some(slice) => (slice.buffer, slice.offset),
        None => (ObjectId::NONE, 0),
    };
    SbtRegion {
        buffer,
        offset,
        stride: region.stride,
        size: region.size,
    }
}

fn use_object(state: &mut crate::layer::state::RecordingState, object: ObjectId) {
    if !object.is_none() {
        state.use_resource(object);
    }
}

fn note_write(
    state: &mut crate::layer::state::RecordingState,
    buffer: ObjectId,
    offset: u64,
    size: u64,
) {
    if buffer.is_none() {
        return;
    }
    let end = if size == 0 {
        u64::MAX
    } else {
        offset.saturating_add(size)
    };
    state
        .transfer_writes
        .push(state::WriteNote::bytes(buffer, offset, end));
}

fn range_array(
    state: &mut crate::layer::state::RecordingState,
    buffer: ObjectId,
    offset: u64,
    size: u64,
) {
    if buffer.is_none() {
        return;
    }
    let size = if size == 0 { u64::MAX } else { size };
    state.range_arrays.push((buffer, offset, size));
}

fn cluster_input(
    input: &crate::layer::address::ClusterAccelerationStructureInputInfoNv,
) -> Option<ClusterInput> {
    if !input.p_next.is_null() {
        state::blocker_now(
            "a VkClusterAccelerationStructureInputInfoNV carried pNext structures, which godray does not model"
                .to_owned(),
        );
        return None;
    }
    let op_type = input.op_type as u32;
    match op_type {
        godray_model::vulkan::acceleration::CLUSTER_OP_MOVE_OBJECTS => {
            let Some(pointer) = (unsafe { input.op_input.p_move_objects.as_ref() }) else {
                state::blocker_now(
                    "vkCmdBuildClusterAccelerationStructureIndirectNV carried no move objects input, so the build cannot be replayed"
                        .to_owned(),
                );
                return None;
            };
            if !pointer.p_next.is_null() {
                state::blocker_now(
                    "VkClusterAccelerationStructureMoveObjectsInputNV carried pNext structures, which godray does not model"
                        .to_owned(),
                );
                return None;
            }
            Some(ClusterInput::MoveObjects {
                kind: pointer.ty as u32,
                no_move_overlap: pointer.no_move_overlap != 0,
                max_moved_bytes: pointer.max_moved_bytes,
            })
        }
        godray_model::vulkan::acceleration::CLUSTER_OP_BUILD_CLUSTERS_BOTTOM_LEVEL => {
            let Some(pointer) = (unsafe { input.op_input.p_clusters_bottom_level.as_ref() }) else {
                state::blocker_now(
                    "vkCmdBuildClusterAccelerationStructureIndirectNV carried no clusters bottom level input, so the build cannot be replayed"
                        .to_owned(),
                );
                return None;
            };
            if !pointer.p_next.is_null() {
                state::blocker_now(
                    "VkClusterAccelerationStructureClustersBottomLevelInputNV carried pNext structures, which godray does not model"
                        .to_owned(),
                );
                return None;
            }
            Some(ClusterInput::ClustersBottomLevel {
                max_total_cluster_count: pointer.max_total_cluster_count,
                max_cluster_count_per_acceleration_structure: pointer
                    .max_cluster_count_per_acceleration_structure,
            })
        }
        godray_model::vulkan::acceleration::CLUSTER_OP_BUILD_TRIANGLE_CLUSTER
        | godray_model::vulkan::acceleration::CLUSTER_OP_BUILD_TRIANGLE_CLUSTER_TEMPLATE
        | godray_model::vulkan::acceleration::CLUSTER_OP_INSTANTIATE_TRIANGLE_CLUSTER
        | godray_model::vulkan::acceleration::CLUSTER_OP_GET_CLUSTER_TEMPLATE_INDICES => {
            let Some(pointer) = (unsafe { input.op_input.p_triangle_clusters.as_ref() }) else {
                state::blocker_now(
                    "vkCmdBuildClusterAccelerationStructureIndirectNV carried no triangle cluster input, so the build cannot be replayed"
                        .to_owned(),
                );
                return None;
            };
            if !pointer.p_next.is_null() {
                state::blocker_now(
                    "VkClusterAccelerationStructureTriangleClusterInputNV carried pNext structures, which godray does not model"
                        .to_owned(),
                );
                return None;
            }
            Some(ClusterInput::TriangleCluster {
                vertex_format: pointer.vertex_format as u32,
                max_geometry_index_value: pointer.max_geometry_index_value,
                max_cluster_unique_geometry_count: pointer.max_cluster_unique_geometry_count,
                max_cluster_triangle_count: pointer.max_cluster_triangle_count,
                max_cluster_vertex_count: pointer.max_cluster_vertex_count,
                max_total_triangle_count: pointer.max_total_triangle_count,
                max_total_vertex_count: pointer.max_total_vertex_count,
                min_position_truncate_bit_count: pointer.min_position_truncate_bit_count,
            })
        }
        _ => {
            state::blocker_now(format!(
                "vkCmdBuildClusterAccelerationStructureIndirectNV used operation type {op_type}, which godray does not model"
            ));
            None
        }
    }
}

pub fn build_cluster_acceleration_structure(
    entry: &crate::layer::state::RecordingEntry,
    info: &ClusterAccelerationStructureCommandsInfoNv,
) {
    if !tables().capturing() {
        return;
    }
    if !info.p_next.is_null() {
        state::blocker_now(
            "vkCmdBuildClusterAccelerationStructureIndirectNV carried pNext structures, which godray does not model"
                .to_owned(),
        );
        return;
    }
    if info.address_resolution_flags != 0 {
        state::blocker_now(format!(
            "vkCmdBuildClusterAccelerationStructureIndirectNV used address resolution flags {:#x}, whose indirect address indirection godray does not model",
            info.address_resolution_flags
        ));
        return;
    }
    let Some(input) = cluster_input(&info.input) else {
        return;
    };
    let dst_implicit = crate::layer::emit::rt::buffer_slice(
        info.dst_implicit_data,
        "vkCmdBuildClusterAccelerationStructureIndirectNV dstImplicitData",
    );
    let scratch = crate::layer::emit::rt::buffer_slice(
        info.scratch_data,
        "vkCmdBuildClusterAccelerationStructureIndirectNV scratchData",
    )
    .unwrap_or(BufferSlice {
        buffer: ObjectId::NONE,
        offset: 0,
    });
    let dst_addresses = cluster_region(
        &info.dst_addresses_array,
        "vkCmdBuildClusterAccelerationStructureIndirectNV dstAddressesArray",
    );
    let dst_sizes = cluster_region(
        &info.dst_sizes_array,
        "vkCmdBuildClusterAccelerationStructureIndirectNV dstSizesArray",
    );
    let src_infos = cluster_region(
        &info.src_infos_array,
        "vkCmdBuildClusterAccelerationStructureIndirectNV srcInfosArray",
    );
    let src_infos_count = crate::layer::emit::rt::buffer_slice(
        info.src_infos_count,
        "vkCmdBuildClusterAccelerationStructureIndirectNV srcInfosCount",
    );
    let op_type = info.input.op_type as u32;
    let op_mode = info.input.op_mode as u32;
    let build = ClusterBuild {
        max_acceleration_structure_count: info.input.max_acceleration_structure_count,
        flags: info.input.flags,
        op_type,
        op_mode,
        input,
        dst_implicit,
        scratch,
        dst_addresses,
        dst_sizes,
        src_infos,
        src_infos_count,
        address_resolution_flags: info.address_resolution_flags,
    };
    emit_command(entry, |state, writer| {
        writer.u8(tag::BUILD_CLUSTER_ACCELERATION_STRUCTURE);
        build
            .encode(writer)
            .expect("godray cluster acceleration structure build fits the capture format");
        use_object(state, build.src_infos.buffer);
        range_array(
            state,
            build.src_infos.buffer,
            build.src_infos.offset,
            build.src_infos.size,
        );
        if let Some(count) = build.src_infos_count {
            use_object(state, count.buffer);
            range_array(state, count.buffer, count.offset, 4);
        }
        use_object(state, build.scratch.buffer);
        note_write(state, build.scratch.buffer, build.scratch.offset, 0);
        if let Some(destination) = build.dst_implicit {
            use_object(state, destination.buffer);
            if build.op_mode
                == godray_model::vulkan::acceleration::CLUSTER_OP_MODE_IMPLICIT_DESTINATIONS
            {
                note_write(state, destination.buffer, destination.offset, 0);
            }
        }
        use_object(state, build.dst_addresses.buffer);
        use_object(state, build.dst_sizes.buffer);
        match build.op_mode {
            godray_model::vulkan::acceleration::CLUSTER_OP_MODE_IMPLICIT_DESTINATIONS => {
                note_write(
                    state,
                    build.dst_addresses.buffer,
                    build.dst_addresses.offset,
                    build.dst_addresses.size,
                );
                note_write(
                    state,
                    build.dst_sizes.buffer,
                    build.dst_sizes.offset,
                    build.dst_sizes.size,
                );
            }
            godray_model::vulkan::acceleration::CLUSTER_OP_MODE_EXPLICIT_DESTINATIONS => {
                range_array(
                    state,
                    build.dst_addresses.buffer,
                    build.dst_addresses.offset,
                    build.dst_addresses.size,
                );
                range_array(
                    state,
                    build.dst_sizes.buffer,
                    build.dst_sizes.offset,
                    build.dst_sizes.size,
                );
            }
            godray_model::vulkan::acceleration::CLUSTER_OP_MODE_COMPUTE_SIZES => {
                note_write(
                    state,
                    build.dst_sizes.buffer,
                    build.dst_sizes.offset,
                    build.dst_sizes.size,
                );
            }
            _ => {}
        }
        let ordinal = state.commands;
        state
            .structured_indirect
            .push(StructuredIndirectRequest::Cluster {
                ordinal,
                build: build.clone(),
            });
    });
}

fn partition_input_flags(input: &PartitionedAccelerationStructureInstancesInputNv) -> Option<bool> {
    if input.p_next.is_null() {
        return Some(false);
    }
    #[repr(C)]
    struct Header {
        s_type: i32,
        p_next: *const std::ffi::c_void,
    }
    let mut supported = true;
    let mut translation = false;
    let mut node = input.p_next;
    while !node.is_null() {
        let header = unsafe { &*node.cast::<Header>() };
        if header.s_type == STRUCTURE_TYPE_PARTITIONED_ACCELERATION_STRUCTURE_FLAGS_NV {
            let flags = unsafe { &*node.cast::<PartitionedAccelerationStructureFlagsNv>() };
            translation |= flags.enable_partition_translation != 0;
        } else {
            supported = false;
        }
        node = header.p_next;
    }
    if !supported {
        state::blocker_now(
            "a VkPartitionedAccelerationStructureInstancesInputNV carried pNext structures, which godray does not model"
                .to_owned(),
        );
        return None;
    }
    Some(translation)
}

pub fn build_partitioned_acceleration_structures(
    entry: &crate::layer::state::RecordingEntry,
    info: &BuildPartitionedAccelerationStructureInfoNv,
) {
    if !tables().capturing() {
        return;
    }
    if !info.p_next.is_null() {
        state::blocker_now(
            "vkCmdBuildPartitionedAccelerationStructuresNV carried pNext structures, which godray does not model"
                .to_owned(),
        );
        return;
    }
    let Some(enable_partition_translation) = partition_input_flags(&info.input) else {
        return;
    };
    let source = if info.src_acceleration_structure_data == 0 {
        None
    } else {
        crate::layer::emit::rt::buffer_slice(
            info.src_acceleration_structure_data,
            "vkCmdBuildPartitionedAccelerationStructuresNV srcAccelerationStructureData",
        )
    };
    let required = |address: u64, subject: &str| {
        crate::layer::emit::rt::buffer_slice(address, subject).unwrap_or_else(|| {
            state::blocker_now(format!(
                "{subject} is zero, so the partitioned acceleration structure build cannot be replayed"
            ));
            BufferSlice {
                buffer: ObjectId::NONE,
                offset: 0,
            }
        })
    };
    let destination = required(
        info.dst_acceleration_structure_data,
        "vkCmdBuildPartitionedAccelerationStructuresNV dstAccelerationStructureData",
    );
    let scratch = required(
        info.scratch_data,
        "vkCmdBuildPartitionedAccelerationStructuresNV scratchData",
    );
    let src_infos = required(
        info.src_infos,
        "vkCmdBuildPartitionedAccelerationStructuresNV srcInfos",
    );
    let src_infos_count = required(
        info.src_infos_count,
        "vkCmdBuildPartitionedAccelerationStructuresNV srcInfosCount",
    );
    let build = PartitionedBuild {
        flags: info.input.flags,
        instance_count: info.input.instance_count,
        max_instance_per_partition_count: info.input.max_instance_per_partition_count,
        partition_count: info.input.partition_count,
        max_instance_in_global_partition_count: info.input.max_instance_in_global_partition_count,
        enable_partition_translation,
        source,
        destination,
        scratch,
        src_infos,
        src_infos_count,
    };
    emit_command(entry, |state, writer| {
        writer.u8(tag::BUILD_PARTITIONED_ACCELERATION_STRUCTURES);
        build
            .encode(writer)
            .expect("godray partitioned acceleration structure build fits the capture format");
        if let Some(source) = build.source {
            use_object(state, source.buffer);
        }
        use_object(state, build.destination.buffer);
        use_object(state, build.scratch.buffer);
        use_object(state, build.src_infos.buffer);
        use_object(state, build.src_infos_count.buffer);
        note_write(state, build.scratch.buffer, build.scratch.offset, 0);
        note_write(state, build.destination.buffer, build.destination.offset, 0);
        range_array(state, build.src_infos.buffer, build.src_infos.offset, 0);
        range_array(
            state,
            build.src_infos_count.buffer,
            build.src_infos_count.offset,
            4,
        );
        let ordinal = state.commands;
        state
            .structured_indirect
            .push(StructuredIndirectRequest::Partitioned {
                ordinal,
                build: build.clone(),
            });
    });
}
