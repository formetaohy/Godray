use std::collections::BTreeMap;
use std::collections::BTreeSet;

use ash::vk::{self, Handle};
use godray_core::ObjectId;
use godray_model::vulkan::{
    BufferSlice, DescriptorBindingContent, DescriptorContent, ExecutionLayout, Indirect2Dispatch,
    SbtRegion,
};

use crate::layer::state::tables;

pub const INDIRECT2_WIDTH: u64 = godray_model::vulkan::INDIRECT2_BYTES;

#[derive(Clone)]
pub struct IndirectScan {
    pub recording: u32,
    pub dispatches: Vec<(u32, BufferSlice)>,
    pub range_arrays: Vec<(godray_core::ObjectId, u64, u64)>,
    pub memory: Vec<crate::layer::state::MemoryIndirectRequest>,
    pub structured: Vec<crate::layer::state::StructuredIndirectRequest>,
    pub reads: BTreeMap<u32, Vec<u8>>,
    pub memory_reads: BTreeMap<u32, MemoryIndirectReads>,
    pub structured_layouts: BTreeMap<u32, ExecutionLayout>,
    pub structured_blockers: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct MemoryIndirectReads {
    pub commands: Vec<u8>,
    pub count: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct ResolvedMemoryIndirect {
    pub resources: BTreeSet<ObjectId>,
    pub writes: Vec<(ObjectId, u64, u64)>,
    pub blockers: Vec<String>,
}

#[derive(Clone, Copy)]
pub struct IndirectDeclaration {
    pub command: u32,
    pub dispatch: Indirect2Dispatch,
}

pub fn read_structs(mut scans: Vec<IndirectScan>, trigger: vk::Queue) -> Vec<IndirectScan> {
    let dispatch_reads = {
        let mut grouped: BTreeMap<usize, Vec<(usize, u32, BufferSlice)>> = BTreeMap::new();
        for (scan_index, scan) in scans.iter().enumerate() {
            for (ordinal, slice) in &scan.dispatches {
                if let Some(device) = device_of_slice(slice) {
                    grouped
                        .entry(device)
                        .or_default()
                        .push((scan_index, *ordinal, *slice));
                }
            }
        }
        let mut reads: BTreeMap<(usize, u32), Vec<u8>> = BTreeMap::new();
        for (device, requests) in grouped {
            let Some(snapshot) = harness(device, trigger) else {
                continue;
            };
            let ranges: Vec<(vk::Buffer, u64, u64)> = requests
                .iter()
                .filter_map(|(_, _, slice)| {
                    let handle = tables().handles().handle(slice.buffer)?;
                    Some((
                        vk::Buffer::from_raw(handle as u64),
                        slice.offset,
                        INDIRECT2_WIDTH,
                    ))
                })
                .collect();
            if ranges.len() != requests.len() {
                continue;
            }
            let mut read_warnings = Vec::new();
            let Some(contents) = snapshot.read_ranges(&ranges, &mut read_warnings) else {
                continue;
            };
            for ((scan_index, ordinal, _), bytes) in requests.iter().zip(contents) {
                reads.insert((*scan_index, *ordinal), bytes);
            }
        }
        reads
    };
    for (key, bytes) in dispatch_reads {
        if let Some(scan) = scans.get_mut(key.0) {
            scan.reads.insert(key.1, bytes);
        }
    }

    #[derive(Clone, Copy)]
    struct MemoryRangeRequest {
        scan: usize,
        request: usize,
        slice: BufferSlice,
        size: u64,
    }
    fn read_memory_ranges(
        requests: &[MemoryRangeRequest],
        trigger: vk::Queue,
    ) -> BTreeMap<(usize, usize), Vec<u8>> {
        let mut grouped: BTreeMap<usize, Vec<MemoryRangeRequest>> = BTreeMap::new();
        for request in requests {
            if request.slice.buffer.is_none() || request.size == 0 {
                continue;
            }
            let Some(device) = device_of_slice(&request.slice) else {
                continue;
            };
            grouped.entry(device).or_default().push(*request);
        }
        let mut output = BTreeMap::new();
        for (device, requests) in grouped {
            let Some(snapshot) = harness(device, trigger) else {
                continue;
            };
            let mut ranges: Vec<(vk::Buffer, u64, u64)> = Vec::with_capacity(requests.len());
            let mut usable: Vec<MemoryRangeRequest> = Vec::with_capacity(requests.len());
            for request in requests {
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
            let mut read_warnings = Vec::new();
            let Some(contents) = snapshot.read_ranges(&ranges, &mut read_warnings) else {
                continue;
            };
            for (request, bytes) in usable.into_iter().zip(contents) {
                output.insert((request.scan, request.request), bytes);
            }
        }
        output
    }

    let mut count_requests = Vec::new();
    for (scan_index, scan) in scans.iter().enumerate() {
        for (request_index, request) in scan.memory.iter().enumerate() {
            if let Some(count) = request.count {
                count_requests.push(MemoryRangeRequest {
                    scan: scan_index,
                    request: request_index,
                    slice: count,
                    size: 4,
                });
            }
        }
    }
    let counts = read_memory_ranges(&count_requests, trigger);
    let mut command_requests = Vec::new();
    let mut parsed_counts: BTreeMap<(usize, usize), Option<u32>> = BTreeMap::new();
    for (scan_index, scan) in scans.iter().enumerate() {
        for (request_index, request) in scan.memory.iter().enumerate() {
            let count_value = if request.count.is_some() {
                counts
                    .get(&(scan_index, request_index))
                    .and_then(|bytes| bytes.get(0..4))
                    .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("four bytes")))
            } else {
                None
            };
            parsed_counts.insert((scan_index, request_index), count_value);
            let size = match request.count {
                Some(_) => {
                    let Some(value) = count_value else {
                        continue;
                    };
                    let value = request
                        .max_count
                        .map_or(value, |maximum| value.min(maximum));
                    u64::from(value).saturating_mul(request.stride)
                }
                None => request.commands_size,
            };
            command_requests.push(MemoryRangeRequest {
                scan: scan_index,
                request: request_index,
                slice: request.commands,
                size,
            });
        }
    }
    let command_reads = read_memory_ranges(&command_requests, trigger);
    for (scan_index, scan) in scans.iter_mut().enumerate() {
        for (request_index, request) in scan.memory.iter().enumerate() {
            let count = parsed_counts
                .get(&(scan_index, request_index))
                .copied()
                .flatten();
            let commands = command_reads
                .get(&(scan_index, request_index))
                .cloned()
                .unwrap_or_default();
            scan.memory_reads
                .insert(request.ordinal, MemoryIndirectReads { commands, count });
        }
    }
    crate::layer::indirect_acceleration::read_structured(&mut scans, trigger);
    scans
}

pub fn resolve_memory_indirect(scan: &IndirectScan) -> ResolvedMemoryIndirect {
    let mut resolved = ResolvedMemoryIndirect::default();
    for request in &scan.memory {
        let Some(read) = scan.memory_reads.get(&request.ordinal) else {
            resolved.blockers.push(format!(
                "recording {} command {} reads indirect memory command data that the capture could not read back, so its resources cannot be tracked",
                scan.recording, request.ordinal
            ));
            continue;
        };
        let subject = match request.kind {
            crate::layer::state::MEMORY_INDIRECT_COPY_MEMORY => "vkCmdCopyMemoryIndirect",
            crate::layer::state::MEMORY_INDIRECT_COPY_IMAGE => "vkCmdCopyMemoryToImageIndirect",
            crate::layer::state::MEMORY_INDIRECT_DECOMPRESS_NV => {
                "vkCmdDecompressMemoryIndirectCountNV"
            }
            crate::layer::state::MEMORY_INDIRECT_DECOMPRESS_EXT => {
                "vkCmdDecompressMemoryIndirectCountEXT"
            }
            _ => "indirect memory copy",
        };
        match request.kind {
            crate::layer::state::MEMORY_INDIRECT_COPY_MEMORY => {
                let entry = 24u64;
                for index in 0..u64::from(request.copy_count) {
                    let base = index.saturating_mul(request.stride);
                    let Some(bytes) = slice_entry(&read.commands, base, entry) else {
                        resolved.blockers.push(format!(
                            "recording {} command {} {subject} command {index} lies beyond the captured indirect command bytes",
                            scan.recording, request.ordinal
                        ));
                        break;
                    };
                    let source = u64::from_le_bytes(bytes[0..8].try_into().expect("eight bytes"));
                    let destination =
                        u64::from_le_bytes(bytes[8..16].try_into().expect("eight bytes"));
                    let size = u64::from_le_bytes(bytes[16..24].try_into().expect("eight bytes"));
                    let Some((source_buffer, _)) =
                        resolve_span(source, 0, subject, &mut resolved.blockers)
                    else {
                        continue;
                    };
                    let Some((destination_buffer, destination_offset)) =
                        resolve_span(destination, size, subject, &mut resolved.blockers)
                    else {
                        continue;
                    };
                    resolved.resources.insert(source_buffer);
                    resolved.resources.insert(destination_buffer);
                    if !destination_buffer.is_none() {
                        resolved.writes.push((
                            destination_buffer,
                            destination_offset,
                            destination_offset.saturating_add(size),
                        ));
                    }
                }
            }
            crate::layer::state::MEMORY_INDIRECT_COPY_IMAGE => {
                let entry = 56u64;
                for index in 0..u64::from(request.copy_count) {
                    let base = index.saturating_mul(request.stride);
                    let Some(bytes) = slice_entry(&read.commands, base, entry) else {
                        resolved.blockers.push(format!(
                            "recording {} command {} {subject} command {index} lies beyond the captured indirect command bytes",
                            scan.recording, request.ordinal
                        ));
                        break;
                    };
                    let source = u64::from_le_bytes(bytes[0..8].try_into().expect("eight bytes"));
                    if let Some((source_buffer, _)) =
                        resolve_span(source, 0, subject, &mut resolved.blockers)
                    {
                        resolved.resources.insert(source_buffer);
                    }
                }
            }
            crate::layer::state::MEMORY_INDIRECT_DECOMPRESS_NV
            | crate::layer::state::MEMORY_INDIRECT_DECOMPRESS_EXT => {
                let entry = if request.kind == crate::layer::state::MEMORY_INDIRECT_DECOMPRESS_EXT {
                    32u64
                } else {
                    40u64
                };
                let Some(count) = read.count else {
                    resolved.blockers.push(format!(
                        "recording {} command {} {subject} indirect decompression count could not be read back",
                        scan.recording, request.ordinal
                    ));
                    continue;
                };
                let count = request
                    .max_count
                    .map_or(count, |maximum| count.min(maximum));
                for index in 0..u64::from(count) {
                    let base = index.saturating_mul(request.stride);
                    let Some(bytes) = slice_entry(&read.commands, base, entry) else {
                        resolved.blockers.push(format!(
                            "recording {} command {} {subject} region {index} lies beyond the captured indirect command bytes",
                            scan.recording, request.ordinal
                        ));
                        break;
                    };
                    let source = u64::from_le_bytes(bytes[0..8].try_into().expect("eight bytes"));
                    let destination =
                        u64::from_le_bytes(bytes[8..16].try_into().expect("eight bytes"));
                    let compressed =
                        u64::from_le_bytes(bytes[16..24].try_into().expect("eight bytes"));
                    let decompressed =
                        u64::from_le_bytes(bytes[24..32].try_into().expect("eight bytes"));
                    let Some((source_buffer, _)) =
                        resolve_span(source, compressed, subject, &mut resolved.blockers)
                    else {
                        continue;
                    };
                    let Some((destination_buffer, destination_offset)) =
                        resolve_span(destination, decompressed, subject, &mut resolved.blockers)
                    else {
                        continue;
                    };
                    resolved.resources.insert(source_buffer);
                    resolved.resources.insert(destination_buffer);
                    if !destination_buffer.is_none() {
                        resolved.writes.push((
                            destination_buffer,
                            destination_offset,
                            destination_offset.saturating_add(decompressed),
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    resolved
}

fn slice_entry(bytes: &[u8], base: u64, size: u64) -> Option<&[u8]> {
    let start = usize::try_from(base).ok()?;
    let length = usize::try_from(size).ok()?;
    let end = start.checked_add(length)?;
    bytes.get(start..end)
}

fn resolve_span(
    address: u64,
    size: u64,
    subject: &str,
    blockers: &mut Vec<String>,
) -> Option<(ObjectId, u64)> {
    if address == 0 {
        blockers.push(format!(
            "{subject} references device address 0, so its resource cannot be tracked"
        ));
        return None;
    }
    match crate::layer::state::buffer_span_at_address(address, size) {
        Some(span) => Some(span),
        None => {
            blockers.push(format!(
                "{subject} references device address {address:#x} for {size} byte(s), which does not belong to a captured buffer on the same device"
            ));
            None
        }
    }
}

pub fn device_of_slice(slice: &BufferSlice) -> Option<usize> {
    match tables().resources_read().get(&slice.buffer) {
        Some(crate::layer::state::ResourceEntry::Buffer { device, .. }) => Some(*device),
        _ => None,
    }
}

pub fn queues_of_device(device: usize) -> Vec<vk::Queue> {
    tables()
        .registry_read()
        .queues
        .iter()
        .filter(|(_, candidate)| candidate.device == device)
        .map(|(handle, _)| vk::Queue::from_raw(*handle as u64))
        .collect()
}

pub(crate) fn harness(
    device: usize,
    trigger: vk::Queue,
) -> Option<crate::layer::readback::Snapshot> {
    let registry = tables().registry_read();
    let data = registry.devices.get(&device)?;
    let (queue, family) = {
        if let Some(trigger_data) = crate::layer::state::queue_data_of(trigger)
            && trigger_data.device == device
        {
            (trigger, trigger_data.info.family)
        } else {
            let (handle, family) = registry
                .queues
                .iter()
                .find(|(_, candidate)| candidate.device == device)
                .map(|(handle, candidate)| (*handle, candidate.info.family))?;
            (vk::Queue::from_raw(handle as u64), family)
        }
    };
    Some(crate::layer::readback::Snapshot {
        device: vk::Device::from_raw(device as u64),
        device_index: device,
        next: std::sync::Arc::clone(&data.next),
        instance: data.instance,
        physical_device: data.physical_device,
        queue,
        family,
        graphics: true,
        features: data.features,
        ash: std::sync::Arc::clone(&data.ash),
        buffers: Vec::new(),
        images: Vec::new(),
        memories: Vec::new(),
    })
}

fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    let end = offset.saturating_add(8).min(bytes.len());
    if offset >= end || end - offset < 8 {
        return 0;
    }
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap_or([0; 8]))
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    let end = offset.saturating_add(4).min(bytes.len());
    if offset >= end || end - offset < 4 {
        return 0;
    }
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap_or([0; 4]))
}

fn resolve_region(
    address: u64,
    stride: u64,
    size: u64,
    raygen: bool,
    warnings: &mut Vec<String>,
) -> SbtRegion {
    let empty = SbtRegion {
        buffer: ObjectId::NONE,
        offset: 0,
        stride,
        size,
    };
    if address == 0 || size == 0 {
        return empty;
    }
    if !raygen && stride == 0 {
        warnings.push(
            "an indirect ray tracing structure names a shader binding table region whose stride is zero, so the table cannot be rebuilt"
                .to_owned(),
        );
        return empty;
    }
    let Some((buffer, offset)) = crate::layer::state::buffer_span_at_address(address, size) else {
        warnings.push(format!(
            "an indirect ray tracing structure points its shader binding table at device address 0x{address:x}, which does not cover a buffer range of {size} byte(s) the capture saw, so the table cannot be rebuilt"
        ));
        return empty;
    };
    SbtRegion {
        buffer,
        offset,
        stride,
        size,
    }
}

pub fn resolve_scan(scan: &IndirectScan, blockers: &mut Vec<String>) -> Vec<IndirectDeclaration> {
    let mut declarations = Vec::new();
    for (ordinal, slice) in &scan.dispatches {
        let Some(bytes) = scan.reads.get(ordinal) else {
            blockers.push(format!(
                "vkCmdTraceRaysIndirect2KHR in recording {} command {ordinal} reads its indirect structure from buffer #{}, but the capture could not read that structure back, so the shader binding tables cannot be declared",
                scan.recording, slice.buffer
            ));
            continue;
        };
        let mut invalid = Vec::new();
        let dispatch = parse_structure(bytes, &mut invalid);
        for message in invalid {
            blockers.push(format!(
                "vkCmdTraceRaysIndirect2KHR in recording {} command {ordinal}: {message}",
                scan.recording
            ));
        }
        declarations.push(IndirectDeclaration {
            command: *ordinal,
            dispatch,
        });
    }
    declarations
}

pub fn check_structure_writes(
    scan: &IndirectScan,
    regions: &[(ObjectId, u64, u64)],
    batch: &BTreeMap<u32, std::sync::Arc<crate::layer::state::RecordingScan>>,
    window: &BTreeMap<u32, std::sync::Arc<crate::layer::state::RecordingScan>>,
) -> Vec<String> {
    let mut blockers = Vec::new();
    let structures: Vec<(ObjectId, u64, u64)> = scan
        .dispatches
        .iter()
        .map(|(_, slice)| {
            (
                slice.buffer,
                slice.offset,
                slice.offset.saturating_add(INDIRECT2_WIDTH),
            )
        })
        .chain(
            scan.range_arrays
                .iter()
                .map(|(buffer, offset, size)| (*buffer, *offset, offset.saturating_add(*size))),
        )
        .collect();
    if !structures.is_empty() && shader_written(window, &structures) {
        blockers.push(format!(
            "recording {} traces rays or builds acceleration structures from an indirect structure shaders write inside the captured frame, and replay cannot track relocated values shaders move into the structure",
            scan.recording
        ));
    }
    if !structures.is_empty() && transfer_written(batch, &structures) {
        blockers.push(format!(
            "recording {} traces rays or builds acceleration structures from an indirect structure transfer commands write inside its own submission batch, so the structure the capture read back does not match the execution content",
            scan.recording
        ));
    }
    let mut memory_ranges: Vec<(ObjectId, u64, u64)> = Vec::new();
    for request in &scan.memory {
        if !request.commands.buffer.is_none() {
            let end = buffer_size(request.commands.buffer)
                .map(|size| request.commands.offset.saturating_add(size))
                .unwrap_or(u64::MAX);
            memory_ranges.push((request.commands.buffer, request.commands.offset, end));
        }
        if let Some(count) = request.count
            && !count.buffer.is_none()
        {
            memory_ranges.push((count.buffer, count.offset, count.offset.saturating_add(4)));
        }
    }
    if !memory_ranges.is_empty() && shader_written(window, &memory_ranges) {
        blockers.push(format!(
            "recording {} reads an indirect memory command buffer that shaders write inside the captured frame, and replay cannot track the relocated addresses shaders move into the command buffer",
            scan.recording
        ));
    }
    if !memory_ranges.is_empty() && transfer_written(batch, &memory_ranges) {
        blockers.push(format!(
            "recording {} reads an indirect memory command buffer that transfer commands write inside its own submission batch, so the commands the capture read back do not match the execution content",
            scan.recording
        ));
    }
    if !regions.is_empty() && shader_written(window, regions) {
        blockers.push(format!(
            "recording {} traces rays through a shader binding table shaders write inside the captured frame, and replay cannot track relocated shader group handles shaders move into the table",
            scan.recording
        ));
    }
    blockers
}

fn buffer_size(buffer: ObjectId) -> Option<u64> {
    match tables().resources_read().get(&buffer) {
        Some(crate::layer::state::ResourceEntry::Buffer { size, .. }) => Some(*size),
        _ => None,
    }
}

pub fn parse_structure(bytes: &[u8], warnings: &mut Vec<String>) -> Indirect2Dispatch {
    const ADDRESS_OFFSETS: [usize; 4] = [0, 16, 40, 64];
    const SIZE_OFFSETS: [usize; 4] = [8, 32, 56, 80];
    const STRIDE_OFFSETS: [usize; 4] = [8, 24, 48, 72];
    let mut regions = Vec::with_capacity(4);
    for field in 0..4 {
        let address = u64_at(bytes, ADDRESS_OFFSETS[field]);
        let size = u64_at(bytes, SIZE_OFFSETS[field]);
        let stride = u64_at(bytes, STRIDE_OFFSETS[field]);
        regions.push(resolve_region(address, stride, size, field == 0, warnings));
    }
    Indirect2Dispatch {
        raygen: regions[0],
        miss: regions[1],
        hit: regions[2],
        callable: regions[3],
        width: u32_at(bytes, 88),
        height: u32_at(bytes, 92),
        depth: u32_at(bytes, 96),
    }
}

pub fn transfer_written(
    scans: &BTreeMap<u32, std::sync::Arc<crate::layer::state::RecordingScan>>,
    targets: &[(ObjectId, u64, u64)],
) -> bool {
    for scan in scans.values() {
        let hit = scan.transfer_writes.iter().any(|note| match note {
            crate::layer::state::WriteNote::Bytes {
                resource,
                start,
                end,
            } => targets
                .iter()
                .any(|(buffer, first, last)| resource == buffer && start < last && first < end),
            crate::layer::state::WriteNote::ImageCells { .. } => false,
        });
        if hit {
            return true;
        }
    }
    false
}

pub fn shader_written(
    scans: &BTreeMap<u32, std::sync::Arc<crate::layer::state::RecordingScan>>,
    targets: &[(ObjectId, u64, u64)],
) -> bool {
    let mut shader_buffers: BTreeSet<ObjectId> = BTreeSet::new();
    let mut writes = false;
    for scan in scans.values() {
        if !scan.shader_writes {
            continue;
        }
        writes = true;
        for set in scan.descriptor_sets.iter() {
            if let Some(bindings) = crate::layer::state::descriptor_bindings(*set) {
                storage_buffers(&bindings, &mut shader_buffers);
            }
        }
        for (backing, offset, layout) in scan.descriptor_buffers.iter() {
            if let Ok(resolved) =
                crate::layer::state::resolve_descriptor_buffer_cached(*backing, *offset, *layout)
            {
                storage_buffers(&resolved.bindings, &mut shader_buffers);
            }
        }
        let pushed: Vec<DescriptorBindingContent> =
            scan.pushed_descriptors.iter().cloned().collect();
        storage_buffers(&pushed, &mut shader_buffers);
    }
    writes
        && targets
            .iter()
            .any(|(buffer, _, _)| shader_buffers.contains(buffer))
}

fn storage_buffers(bindings: &[DescriptorBindingContent], buffers: &mut BTreeSet<ObjectId>) {
    for binding in bindings {
        let writable = matches!(
            binding.descriptor_type,
            godray_model::vulkan::DescriptorKind::StorageBuffer
                | godray_model::vulkan::DescriptorKind::StorageBufferDynamic
                | godray_model::vulkan::DescriptorKind::StorageTexelBuffer
        );
        if !writable {
            continue;
        }
        match &binding.content {
            DescriptorContent::Buffer { buffer, .. }
            | DescriptorContent::TexelBufferRange { buffer, .. } => {
                if !buffer.is_none() {
                    buffers.insert(*buffer);
                }
            }
            DescriptorContent::TexelBuffer { view } => {
                if let Some(buffer) = crate::layer::state::buffer_of_view(*view)
                    && !buffer.is_none()
                {
                    buffers.insert(buffer);
                }
            }
            _ => {}
        }
    }
}
