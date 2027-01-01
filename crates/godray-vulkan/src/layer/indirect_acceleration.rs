use std::collections::BTreeMap;

use ash::vk::{self, Handle};

use godray_core::ObjectId;
use godray_model::vulkan::acceleration::{
    CLUSTER_OP_BUILD_CLUSTERS_BOTTOM_LEVEL, CLUSTER_OP_BUILD_TRIANGLE_CLUSTER,
    CLUSTER_OP_BUILD_TRIANGLE_CLUSTER_TEMPLATE, CLUSTER_OP_GET_CLUSTER_TEMPLATE_INDICES,
    CLUSTER_OP_INSTANTIATE_TRIANGLE_CLUSTER, CLUSTER_OP_MODE_EXPLICIT_DESTINATIONS,
    CLUSTER_OP_MODE_IMPLICIT_DESTINATIONS, CLUSTER_OP_MOVE_OBJECTS,
};
use godray_model::vulkan::{
    BufferSlice, ClusterBuild, ExecutionLayout, PartitionedBuild, ResourceRange,
};

use crate::layer::state::{self, StructuredIndirectRequest, tables};

const ENTRY_CLUSTER_PART: u32 = 10;
const ENTRY_DST_ADDRESSES_PART: u32 = 11;
const ENTRY_PARTITION_INFOS_PART: u32 = 20;
const ENTRY_CLUSTER_REFERENCES_PART: u32 = 1_000;
const ENTRY_PARTITION_ARG_DATA_PART: u32 = 2_000;

struct RangeRequest {
    scan: usize,
    request: usize,
    part: u32,
    slice: BufferSlice,
    size: u64,
}

fn read_ranges(
    requests: &[RangeRequest],
    trigger: vk::Queue,
) -> BTreeMap<(usize, usize, u32), Vec<u8>> {
    let mut grouped: BTreeMap<usize, Vec<&RangeRequest>> = BTreeMap::new();
    for request in requests {
        if request.slice.buffer.is_none() || request.size == 0 {
            continue;
        }
        if let Some(device) = crate::layer::indirect::device_of_slice(&request.slice) {
            grouped.entry(device).or_default().push(request);
        }
    }
    let mut output = BTreeMap::new();
    for (device, group) in grouped {
        let Some(snapshot) = crate::layer::indirect::harness(device, trigger) else {
            continue;
        };
        let mut ranges: Vec<(vk::Buffer, u64, u64)> = Vec::with_capacity(group.len());
        let mut usable: Vec<&RangeRequest> = Vec::with_capacity(group.len());
        for request in group {
            let Some(handle) = tables().handles().handle(request.slice.buffer) else {
                continue;
            };
            usable.push(request);
            ranges.push((
                vk::Buffer::from_raw(handle as u64),
                request.slice.offset,
                request.size,
            ));
        }
        if usable.is_empty() {
            continue;
        }
        let mut warnings = Vec::new();
        let Some(contents) = snapshot.read_ranges(&ranges, &mut warnings) else {
            continue;
        };
        for (request, bytes) in usable.into_iter().zip(contents) {
            output.insert((request.scan, request.request, request.part), bytes);
        }
    }
    output
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    bytes
        .get(offset..offset.checked_add(4)?)
        .map(|slice| u32::from_le_bytes(slice.try_into().expect("four bytes")))
}

fn u64_at(bytes: &[u8], offset: usize) -> Option<u64> {
    bytes
        .get(offset..offset.checked_add(8)?)
        .map(|slice| u64::from_le_bytes(slice.try_into().expect("eight bytes")))
}

fn buffer_span(buffer: ObjectId, offset: u64) -> u64 {
    state::buffer_size(buffer)
        .map(|size| size.saturating_sub(offset).max(1))
        .unwrap_or(1)
}

fn read_span(address: u64, subject: &str, blockers: &mut Vec<String>) -> Option<ResourceRange> {
    if address == 0 {
        return None;
    }
    if let Some((buffer, offset)) = state::buffer_at_address(address) {
        return Some(ResourceRange::read(
            buffer,
            offset,
            buffer_span(buffer, offset),
        ));
    }
    if let Some(structure) = state::acceleration_structure_at_address(address) {
        return Some(ResourceRange::read(structure, 0, 0));
    }
    blockers.push(format!(
        "{subject} references device address {address:#x}, which belongs to no captured buffer or acceleration structure"
    ));
    None
}

fn write_span(address: u64, subject: &str, blockers: &mut Vec<String>) -> Option<ResourceRange> {
    if address == 0 {
        return None;
    }
    if let Some((buffer, offset)) = state::buffer_at_address(address) {
        return Some(ResourceRange::write(
            buffer,
            offset,
            buffer_span(buffer, offset),
        ));
    }
    if let Some(structure) = state::acceleration_structure_at_address(address) {
        return Some(ResourceRange::write(structure, 0, 0));
    }
    blockers.push(format!(
        "{subject} references destination device address {address:#x}, which belongs to no captured buffer or acceleration structure"
    ));
    None
}

fn locate_buffer(
    address: u64,
    subject: &str,
    blockers: &mut Vec<String>,
) -> Option<(ObjectId, u64)> {
    if address == 0 {
        blockers.push(format!("{subject} carries a zero device address"));
        return None;
    }
    match state::buffer_at_address(address) {
        Some((buffer, offset)) => Some((buffer, offset)),
        None => {
            blockers.push(format!(
                "{subject} references device address {address:#x}, which belongs to no captured buffer"
            ));
            None
        }
    }
}

fn push_direct_read(layout: &mut ExecutionLayout, slice: BufferSlice, size: u64) {
    if slice.buffer.is_none() || size == 0 {
        return;
    }
    layout.push_range(ResourceRange::read(slice.buffer, slice.offset, size));
}

fn push_direct_write(layout: &mut ExecutionLayout, slice: BufferSlice, size: Option<u64>) {
    if slice.buffer.is_none() {
        return;
    }
    let size = size.unwrap_or_else(|| buffer_span(slice.buffer, slice.offset));
    layout.push_range(ResourceRange::write(slice.buffer, slice.offset, size));
}

fn region_size(stride: u64, count: u32, entry_size: u64) -> Option<u64> {
    if count == 0 {
        return Some(0);
    }
    let stride = if stride == 0 { entry_size } else { stride };
    if stride < entry_size {
        return None;
    }
    let tail = u64::from(count - 1)
        .checked_mul(stride)?
        .checked_add(entry_size)?;
    Some(tail)
}

fn note_cluster_direct(build: &ClusterBuild, layout: &mut ExecutionLayout) {
    push_direct_write(
        layout,
        build.scratch,
        Some(buffer_span(build.scratch.buffer, build.scratch.offset)),
    );
    match build.op_mode {
        CLUSTER_OP_MODE_IMPLICIT_DESTINATIONS => {
            if let Some(destination) = build.dst_implicit {
                push_direct_write(layout, destination, None);
            }
            push_direct_write(
                layout,
                build.dst_addresses_slice(),
                Some(build.dst_addresses.size.max(1)),
            );
            push_direct_write(
                layout,
                build.dst_sizes_slice(),
                Some(build.dst_sizes.size.max(1)),
            );
        }
        CLUSTER_OP_MODE_EXPLICIT_DESTINATIONS => {
            push_direct_read(
                layout,
                build.dst_addresses_slice(),
                build.dst_addresses.size,
            );
            push_direct_read(layout, build.dst_sizes_slice(), build.dst_sizes.size);
        }
        _ => {
            push_direct_write(
                layout,
                build.dst_sizes_slice(),
                Some(build.dst_sizes.size.max(1)),
            );
        }
    }
}

trait ClusterRegionSlice {
    fn dst_addresses_slice(&self) -> BufferSlice;
    fn dst_sizes_slice(&self) -> BufferSlice;
    fn src_infos_slice(&self) -> BufferSlice;
}

impl ClusterRegionSlice for ClusterBuild {
    fn dst_addresses_slice(&self) -> BufferSlice {
        BufferSlice {
            buffer: self.dst_addresses.buffer,
            offset: self.dst_addresses.offset,
        }
    }

    fn dst_sizes_slice(&self) -> BufferSlice {
        BufferSlice {
            buffer: self.dst_sizes.buffer,
            offset: self.dst_sizes.offset,
        }
    }

    fn src_infos_slice(&self) -> BufferSlice {
        BufferSlice {
            buffer: self.src_infos.buffer,
            offset: self.src_infos.offset,
        }
    }
}

fn note_partition_direct(build: &PartitionedBuild, layout: &mut ExecutionLayout) {
    if let Some(source) = build.source {
        push_direct_read(layout, source, buffer_span(source.buffer, source.offset));
    }
    push_direct_write(layout, build.destination, None);
    push_direct_write(layout, build.scratch, None);
}

struct ClusterReferenceArray {
    scan: usize,
    request: usize,
    part: u32,
    buffer: ObjectId,
    offset: u64,
    count: u32,
    stride: u64,
}

struct PartitionArgArray {
    scan: usize,
    request: usize,
    part: u32,
    count: u32,
    stride: u64,
    op_type: u32,
}

fn add_read_span(
    layout: &mut ExecutionLayout,
    address: u64,
    subject: &str,
    blockers: &mut Vec<String>,
) {
    if address != 0
        && let Some(span) = read_span(address, subject, blockers)
    {
        layout.push_range(span);
    }
}

pub fn read_structured(scans: &mut [crate::layer::indirect::IndirectScan], trigger: vk::Queue) {
    let mut blockers: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
    let mut layouts: BTreeMap<(usize, usize), ExecutionLayout> = BTreeMap::new();
    let mut counts: BTreeMap<(usize, usize), Option<u32>> = BTreeMap::new();
    let mut phase_a = Vec::new();
    for (scan_index, scan) in scans.iter().enumerate() {
        for (request_index, request) in scan.structured.iter().enumerate() {
            let count_slice = match request {
                StructuredIndirectRequest::Cluster { build, .. } => build.src_infos_count,
                StructuredIndirectRequest::Partitioned { build, .. } => Some(build.src_infos_count),
            };
            if let Some(slice) = count_slice {
                phase_a.push(RangeRequest {
                    scan: scan_index,
                    request: request_index,
                    part: 0,
                    slice,
                    size: 4,
                });
            }
        }
    }
    let phase_a = read_ranges(&phase_a, trigger);
    for (scan_index, scan) in scans.iter().enumerate() {
        for (request_index, request) in scan.structured.iter().enumerate() {
            let count_slice = match request {
                StructuredIndirectRequest::Cluster { build, .. } => build.src_infos_count,
                StructuredIndirectRequest::Partitioned { build, .. } => Some(build.src_infos_count),
            };
            let value = count_slice.and_then(|_| {
                phase_a
                    .get(&(scan_index, request_index, 0))
                    .and_then(|bytes| u32_at(bytes, 0))
            });
            let value = match request {
                StructuredIndirectRequest::Cluster { build, .. } => {
                    if build.src_infos_count.is_some() {
                        if value.is_none() {
                            blockers
                                .entry((scan_index, request_index))
                                .or_default()
                                .push(
                                    "cluster acceleration structure srcInfosCount could not be read back"
                                        .to_owned(),
                                );
                        }
                        value.map(|value| value.min(build.max_acceleration_structure_count))
                    } else {
                        Some(build.max_acceleration_structure_count)
                    }
                }
                StructuredIndirectRequest::Partitioned { .. } => {
                    if value.is_none() {
                        blockers
                            .entry((scan_index, request_index))
                            .or_default()
                            .push(
                                "partitioned acceleration structure srcInfosCount could not be read back"
                                    .to_owned(),
                            );
                    }
                    value
                }
            };
            counts.insert((scan_index, request_index), value);
        }
    }

    let mut phase_b = Vec::new();
    let mut cluster_region_requests: BTreeMap<(usize, usize), (u64, u64)> = BTreeMap::new();
    for (scan_index, scan) in scans.iter().enumerate() {
        for (request_index, request) in scan.structured.iter().enumerate() {
            let Some(count) = counts.get(&(scan_index, request_index)).copied().flatten() else {
                continue;
            };
            let entry_blockers = blockers.entry((scan_index, request_index)).or_default();
            match request {
                StructuredIndirectRequest::Cluster { build, .. } => {
                    let Some(entry_size) = ClusterBuild::entry_size(build.op_type) else {
                        entry_blockers.push(format!(
                            "cluster acceleration structure operation type {} has no known source info",
                            build.op_type
                        ));
                        continue;
                    };
                    let stride = if build.src_infos.stride == 0 {
                        entry_size
                    } else {
                        build.src_infos.stride
                    };
                    if stride < entry_size {
                        entry_blockers.push(format!(
                            "cluster acceleration structure srcInfos stride {stride} is smaller than its {entry_size}-byte element"
                        ));
                        continue;
                    }
                    let Some(needed) = region_size(stride, count, entry_size) else {
                        entry_blockers.push(
                            "cluster acceleration structure srcInfos range overflows".to_owned(),
                        );
                        continue;
                    };
                    if needed != 0 && build.src_infos.buffer.is_none() {
                        entry_blockers.push(
                            "cluster acceleration structure srcInfos array has no captured buffer"
                                .to_owned(),
                        );
                        continue;
                    }
                    if build.src_infos.size != 0 && build.src_infos.size < needed {
                        entry_blockers.push(format!(
                            "cluster acceleration structure srcInfos declared {} byte(s) but {count} entries require {needed}",
                            build.src_infos.size
                        ));
                        continue;
                    }
                    if needed != 0 {
                        phase_b.push(RangeRequest {
                            scan: scan_index,
                            request: request_index,
                            part: ENTRY_CLUSTER_PART,
                            slice: build.src_infos_slice(),
                            size: needed,
                        });
                        cluster_region_requests
                            .insert((scan_index, request_index), (needed, stride));
                    }
                    if build.op_mode == CLUSTER_OP_MODE_EXPLICIT_DESTINATIONS && count != 0 {
                        let stride = build.dst_addresses.stride.max(8);
                        let Some(needed) = region_size(stride, count, 8) else {
                            entry_blockers.push(
                                "cluster acceleration structure destination address array overflows"
                                    .to_owned(),
                            );
                            continue;
                        };
                        if build.dst_addresses.buffer.is_none() {
                            entry_blockers.push(
                                "cluster acceleration structure destination address array has no captured buffer"
                                    .to_owned(),
                            );
                            continue;
                        }
                        if build.dst_addresses.size != 0 && build.dst_addresses.size < needed {
                            entry_blockers.push(format!(
                                "cluster acceleration structure destination address array declares {} byte(s) but {count} entries require {needed}",
                                build.dst_addresses.size
                            ));
                            continue;
                        }
                        phase_b.push(RangeRequest {
                            scan: scan_index,
                            request: request_index,
                            part: ENTRY_DST_ADDRESSES_PART,
                            slice: build.dst_addresses_slice(),
                            size: needed,
                        });
                    }
                }
                StructuredIndirectRequest::Partitioned { build, .. } => {
                    if count > 3 {
                        entry_blockers.push(format!(
                            "partitioned acceleration structure srcInfos count {count} exceeds the three operation types"
                        ));
                        continue;
                    }
                    if count != 0 {
                        if build.src_infos.buffer.is_none() {
                            entry_blockers.push(
                                "partitioned acceleration structure srcInfos array has no captured buffer"
                                    .to_owned(),
                            );
                            continue;
                        }
                        phase_b.push(RangeRequest {
                            scan: scan_index,
                            request: request_index,
                            part: ENTRY_PARTITION_INFOS_PART,
                            slice: build.src_infos,
                            size: u64::from(count) * 24,
                        });
                    }
                }
            }
        }
    }
    let phase_b = read_ranges(&phase_b, trigger);

    let mut secondary_requests = Vec::new();
    let mut cluster_arrays: Vec<ClusterReferenceArray> = Vec::new();
    let mut partition_arrays: Vec<PartitionArgArray> = Vec::new();

    for (scan_index, scan) in scans.iter().enumerate() {
        for (request_index, request) in scan.structured.iter().enumerate() {
            let Some(count) = counts.get(&(scan_index, request_index)).copied().flatten() else {
                continue;
            };
            let entry_blockers = blockers.entry((scan_index, request_index)).or_default();
            let mut layout = ExecutionLayout::default();
            match request {
                StructuredIndirectRequest::Cluster { build, .. } => {
                    note_cluster_direct(build, &mut layout);
                    if let Some(count_slice) = build.src_infos_count {
                        push_direct_read(&mut layout, count_slice, 4);
                    }
                    if let Some((needed, _)) = cluster_region_requests
                        .get(&(scan_index, request_index))
                        .copied()
                    {
                        push_direct_read(&mut layout, build.src_infos_slice(), needed);
                        let Some(bytes) =
                            phase_b.get(&(scan_index, request_index, ENTRY_CLUSTER_PART))
                        else {
                            entry_blockers.push(
                                "cluster acceleration structure srcInfos array could not be read back"
                                    .to_owned(),
                            );
                            layouts.insert((scan_index, request_index), layout);
                            continue;
                        };
                        let entry_size = ClusterBuild::entry_size(build.op_type).unwrap_or(8);
                        let stride = if build.src_infos.stride == 0 {
                            entry_size
                        } else {
                            build.src_infos.stride
                        };
                        let src_offset = build.src_infos.offset;
                        for index in 0..count as usize {
                            let base = index as u64 * stride;
                            let Ok(base_usize) = usize::try_from(base) else {
                                entry_blockers.push(
                                    "cluster acceleration structure srcInfos entry offset overflows"
                                        .to_owned(),
                                );
                                break;
                            };
                            let entry = bytes
                                .get(base_usize..base_usize.saturating_add(entry_size as usize));
                            let Some(entry) = entry else {
                                entry_blockers.push(format!(
                                    "cluster acceleration structure srcInfos entry {index} lies beyond the captured bytes"
                                ));
                                break;
                            };
                            match build.op_type {
                                CLUSTER_OP_MOVE_OBJECTS => {
                                    layout.push_patch(
                                        build.src_infos.buffer,
                                        src_offset.saturating_add(base),
                                    );
                                    if let Some(address) = u64_at(entry, 0) {
                                        add_read_span(
                                            &mut layout,
                                            address,
                                            "cluster move objects source",
                                            entry_blockers,
                                        );
                                    }
                                }
                                CLUSTER_OP_BUILD_CLUSTERS_BOTTOM_LEVEL => {
                                    layout.push_patch(
                                        build.src_infos.buffer,
                                        src_offset.saturating_add(base).saturating_add(8),
                                    );
                                    let Some(reference_count) = u32_at(entry, 0) else {
                                        continue;
                                    };
                                    let Some(reference_stride) = u32_at(entry, 4) else {
                                        continue;
                                    };
                                    let Some(address) = u64_at(entry, 8) else {
                                        continue;
                                    };
                                    if reference_count == 0 || address == 0 {
                                        continue;
                                    }
                                    if (reference_stride as u64) < 8 {
                                        entry_blockers.push(format!(
                                            "cluster bottom level entry {index} references stride {reference_stride} is smaller than eight bytes"
                                        ));
                                        continue;
                                    }
                                    let Some((buffer, offset)) = locate_buffer(
                                        address,
                                        "cluster bottom level cluster references",
                                        entry_blockers,
                                    ) else {
                                        continue;
                                    };
                                    let size = u64::from(reference_count - 1)
                                        .saturating_mul(u64::from(reference_stride))
                                        .saturating_add(8);
                                    layout.push_range(ResourceRange::read(buffer, offset, size));
                                    let part =
                                        ENTRY_CLUSTER_REFERENCES_PART + cluster_arrays.len() as u32;
                                    cluster_arrays.push(ClusterReferenceArray {
                                        scan: scan_index,
                                        request: request_index,
                                        part,
                                        buffer,
                                        offset,
                                        count: reference_count,
                                        stride: u64::from(reference_stride),
                                    });
                                    secondary_requests.push(RangeRequest {
                                        scan: scan_index,
                                        request: request_index,
                                        part,
                                        slice: BufferSlice { buffer, offset },
                                        size,
                                    });
                                }
                                CLUSTER_OP_BUILD_TRIANGLE_CLUSTER
                                | CLUSTER_OP_BUILD_TRIANGLE_CLUSTER_TEMPLATE => {
                                    let fields: &[(u64, &str)] = if build.op_type
                                        == CLUSTER_OP_BUILD_TRIANGLE_CLUSTER_TEMPLATE
                                    {
                                        &[
                                            (24, "cluster triangle index buffer"),
                                            (32, "cluster triangle vertex buffer"),
                                            (40, "cluster triangle geometry flags buffer"),
                                            (48, "cluster triangle opacity micromap array"),
                                            (56, "cluster triangle opacity micromap indices"),
                                            (64, "cluster triangle bounding box limit"),
                                        ]
                                    } else {
                                        &[
                                            (24, "cluster triangle index buffer"),
                                            (32, "cluster triangle vertex buffer"),
                                            (40, "cluster triangle geometry flags buffer"),
                                            (48, "cluster triangle opacity micromap array"),
                                            (56, "cluster triangle opacity micromap indices"),
                                        ]
                                    };
                                    for &(offset, subject) in fields {
                                        layout.push_patch(
                                            build.src_infos.buffer,
                                            src_offset.saturating_add(base).saturating_add(offset),
                                        );
                                        if let Some(address) = u64_at(entry, offset as usize) {
                                            add_read_span(
                                                &mut layout,
                                                address,
                                                subject,
                                                entry_blockers,
                                            );
                                        }
                                    }
                                }
                                CLUSTER_OP_INSTANTIATE_TRIANGLE_CLUSTER => {
                                    layout.push_patch(
                                        build.src_infos.buffer,
                                        src_offset.saturating_add(base).saturating_add(8),
                                    );
                                    if let Some(address) = u64_at(entry, 8) {
                                        add_read_span(
                                            &mut layout,
                                            address,
                                            "cluster instantiate template address",
                                            entry_blockers,
                                        );
                                    }
                                    layout.push_patch(
                                        build.src_infos.buffer,
                                        src_offset.saturating_add(base).saturating_add(16),
                                    );
                                    if let Some(address) = u64_at(entry, 16) {
                                        add_read_span(
                                            &mut layout,
                                            address,
                                            "cluster instantiate vertex buffer",
                                            entry_blockers,
                                        );
                                    }
                                }
                                CLUSTER_OP_GET_CLUSTER_TEMPLATE_INDICES => {
                                    layout.push_patch(
                                        build.src_infos.buffer,
                                        src_offset.saturating_add(base),
                                    );
                                    if let Some(address) = u64_at(entry, 0) {
                                        add_read_span(
                                            &mut layout,
                                            address,
                                            "cluster template index address",
                                            entry_blockers,
                                        );
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    if build.op_mode == CLUSTER_OP_MODE_EXPLICIT_DESTINATIONS
                        && let Some(bytes) =
                            phase_b.get(&(scan_index, request_index, ENTRY_DST_ADDRESSES_PART))
                    {
                        let stride = build.dst_addresses.stride.max(8);
                        for index in 0..count as usize {
                            let offset = index as u64 * stride;
                            let Some(address) = usize::try_from(offset)
                                .ok()
                                .and_then(|offset| u64_at(bytes, offset))
                            else {
                                entry_blockers.push(format!(
                                    "cluster destination address entry {index} lies beyond the captured bytes"
                                ));
                                break;
                            };
                            layout.push_patch(
                                build.dst_addresses.buffer,
                                build.dst_addresses.offset.saturating_add(offset),
                            );
                            if let Some(span) =
                                write_span(address, "cluster explicit destination", entry_blockers)
                            {
                                layout.push_range(span);
                            }
                        }
                    }
                }
                StructuredIndirectRequest::Partitioned { build, .. } => {
                    note_partition_direct(build, &mut layout);
                    push_direct_read(&mut layout, build.src_infos_count, 4);
                    if count != 0 {
                        let size = u64::from(count) * 24;
                        push_direct_read(&mut layout, build.src_infos, size);
                        let Some(bytes) =
                            phase_b.get(&(scan_index, request_index, ENTRY_PARTITION_INFOS_PART))
                        else {
                            entry_blockers.push(
                                "partitioned acceleration structure srcInfos array could not be read back"
                                    .to_owned(),
                            );
                            layouts.insert((scan_index, request_index), layout);
                            continue;
                        };
                        for index in 0..count as usize {
                            let base = index * 24;
                            let Some(op_type) = u32_at(bytes, base) else {
                                break;
                            };
                            let struct_size: u64 = match op_type {
                                0 => 104,
                                1 | 2 => 16,
                                _ => {
                                    entry_blockers.push(format!(
                                        "partitioned acceleration structure operation type {op_type} is not modeled"
                                    ));
                                    continue;
                                }
                            };
                            let Some(arg_count) = u32_at(bytes, base + 4) else {
                                continue;
                            };
                            let Some(address) = u64_at(bytes, base + 8) else {
                                continue;
                            };
                            let stride = u64_at(bytes, base + 16).unwrap_or(0);
                            layout.push_patch(
                                build.src_infos.buffer,
                                build.src_infos.offset.saturating_add(base as u64 + 8),
                            );
                            if arg_count == 0 || address == 0 {
                                continue;
                            }
                            if arg_count > 1 && stride < struct_size {
                                entry_blockers.push(format!(
                                    "partitioned acceleration structure argument stride {stride} is smaller than its {struct_size}-byte entry"
                                ));
                                continue;
                            }
                            let stride = if arg_count == 1 { struct_size } else { stride };
                            let Some((buffer, offset)) = locate_buffer(
                                address,
                                "partitioned acceleration structure argument data",
                                entry_blockers,
                            ) else {
                                continue;
                            };
                            let size = u64::from(arg_count - 1)
                                .saturating_mul(stride)
                                .saturating_add(struct_size);
                            layout.push_range(ResourceRange::read(buffer, offset, size));
                            let part =
                                ENTRY_PARTITION_ARG_DATA_PART + partition_arrays.len() as u32;
                            let address_field = match op_type {
                                0 => 96,
                                1 => 8,
                                _ => u64::MAX,
                            };
                            if address_field != u64::MAX {
                                for entry in 0..u64::from(arg_count) {
                                    layout.push_patch(
                                        buffer,
                                        offset
                                            .saturating_add(entry.saturating_mul(stride))
                                            .saturating_add(address_field),
                                    );
                                }
                            }
                            partition_arrays.push(PartitionArgArray {
                                scan: scan_index,
                                request: request_index,
                                part,
                                count: arg_count,
                                stride,
                                op_type,
                            });
                            secondary_requests.push(RangeRequest {
                                scan: scan_index,
                                request: request_index,
                                part,
                                slice: BufferSlice { buffer, offset },
                                size,
                            });
                        }
                    }
                }
            }
            layouts.insert((scan_index, request_index), layout);
        }
    }

    let secondary = read_ranges(&secondary_requests, trigger);
    for array in cluster_arrays {
        let Some(bytes) = secondary.get(&(array.scan, array.request, array.part)) else {
            blockers
                .entry((array.scan, array.request))
                .or_default()
                .push(
                    "cluster bottom level cluster references array could not be read back"
                        .to_owned(),
                );
            continue;
        };
        let layout = layouts
            .get_mut(&(array.scan, array.request))
            .expect("cluster layout exists");
        let mut entry_blockers = Vec::new();
        for index in 0..array.count as usize {
            let offset = index as u64 * array.stride;
            let Some(address) = usize::try_from(offset)
                .ok()
                .and_then(|offset| u64_at(bytes, offset))
            else {
                let message = format!(
                    "cluster bottom level cluster reference entry {index} lies beyond the captured bytes"
                );
                blockers
                    .entry((array.scan, array.request))
                    .or_default()
                    .push(message);
                break;
            };
            layout.push_patch(array.buffer, array.offset.saturating_add(offset));
            if let Some(span) = read_span(
                address,
                "cluster bottom level cluster reference",
                &mut entry_blockers,
            ) {
                layout.push_range(span);
            }
        }
        blockers
            .entry((array.scan, array.request))
            .or_default()
            .extend(entry_blockers);
    }
    for array in partition_arrays {
        let Some(bytes) = secondary.get(&(array.scan, array.request, array.part)) else {
            blockers
                .entry((array.scan, array.request))
                .or_default()
                .push(
                    "partitioned acceleration structure argument data could not be read back"
                        .to_owned(),
                );
            continue;
        };
        let layout = layouts
            .get_mut(&(array.scan, array.request))
            .expect("partitioned layout exists");
        let field = match array.op_type {
            0 => 96,
            1 => 8,
            _ => continue,
        };
        let mut entry_blockers = Vec::new();
        for index in 0..array.count as usize {
            let offset = index as u64 * array.stride;
            let Some(address) = usize::try_from(offset)
                .ok()
                .and_then(|offset| u64_at(bytes, offset + field as usize))
            else {
                let message = format!(
                    "partitioned acceleration structure argument entry {index} lies beyond the captured bytes"
                );
                blockers
                    .entry((array.scan, array.request))
                    .or_default()
                    .push(message);
                break;
            };
            if let Some(span) = read_span(
                address,
                "partitioned acceleration structure instance",
                &mut entry_blockers,
            ) {
                layout.push_range(span);
            }
        }
        blockers
            .entry((array.scan, array.request))
            .or_default()
            .extend(entry_blockers);
    }

    for (scan_index, scan) in scans.iter_mut().enumerate() {
        for (request_index, request) in scan.structured.iter().enumerate() {
            if let Some(layout) = layouts.remove(&(scan_index, request_index)) {
                scan.structured_layouts.insert(request.ordinal(), layout);
            }
            if let Some(messages) = blockers.remove(&(scan_index, request_index)) {
                for message in messages {
                    scan.structured_blockers.push(format!(
                        "recording {} command {} {message}",
                        scan.recording,
                        request.ordinal()
                    ));
                }
            }
        }
    }
}
