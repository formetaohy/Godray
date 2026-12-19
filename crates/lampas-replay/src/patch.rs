use std::collections::{BTreeMap, BTreeSet, HashMap};

use lampas_core::ObjectId;
use lampas_frame::{Capture, FrameOp};
use lampas_model::vulkan::{
    BuildGeometry, BuildRanges, Command, Content, ContentStage, HostWrite, Object, SbtRegion,
};

use crate::error::Error;
use crate::object::Scene;
use crate::scan::{BuildPosition, FrameScan, indirect_build_range};

const INSTANCE_BYTES: u64 = 64;
const INSTANCE_REFERENCE_OFFSET: u64 = 56;
const INSTANCE_REFERENCE_BYTES: u64 = 8;
const INSTANCE_POINTER_BYTES: u64 = 8;
const INSTANCE_POINTER_WIDTH: usize = INSTANCE_POINTER_BYTES as usize;
const DEVICE_ADDRESS_BYTES: u64 = 8;

const ACCELERATION_STRUCTURE_TOP_LEVEL: u32 = 0;
const ACCELERATION_STRUCTURE_BOTTOM_LEVEL: u32 = 1;
const ACCELERATION_STRUCTURE_GENERIC: u32 = 2;
const ACCELERATION_STRUCTURE_MID_LEVEL: u32 = 3;
const SERIALIZED_HEADER_BYTES: u64 = 56;
const SERIALIZED_BLOCK_FORMAT: u32 = 0xFFFF_FFFF;
const SERIALIZED_BLOCK_OPACITY_MICROMAP: u32 = 0;

const INDIRECT2_REGION_ADDRESSES: [u64; 4] = [0, 16, 40, 64];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub offset: u64,
    pub width: u64,
}

pub type MemorySegments = Vec<(u64, Vec<u8>)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PatchKind {
    Handle,
    Reference,
    Address,
    AddressOptional,
    NodeIndex,
}

#[derive(Clone, Copy, Debug)]
struct PatchPosition {
    offset: u64,
    kind: PatchKind,
    node: u32,
}

impl PatchPosition {
    const fn width(self, handle_size: usize) -> u64 {
        match self.kind {
            PatchKind::Handle => handle_size as u64,
            PatchKind::Reference => INSTANCE_REFERENCE_BYTES,
            PatchKind::Address | PatchKind::AddressOptional => DEVICE_ADDRESS_BYTES,
            PatchKind::NodeIndex => 4,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct CapturedRange {
    base: u64,
    end: u64,
    buffer: ObjectId,
}

#[derive(Default)]
struct AddressSpace {
    captured: BTreeMap<usize, Vec<CapturedRange>>,
    replay: BTreeMap<ObjectId, u64>,
    replay_ranges: Vec<(u64, u64)>,
    devices: BTreeMap<ObjectId, usize>,
}

impl AddressSpace {
    fn of(capture: &Capture, scene: &Scene) -> Self {
        let mut space = Self::default();
        for entry in capture.objects.iter() {
            if let Some(device) = entry.device {
                space.devices.insert(entry.id, device as usize);
            }
        }
        for (buffer, address) in &capture.buffer_addresses {
            let Some(entry) = capture.objects.get(*buffer) else {
                continue;
            };
            let Object::Buffer(object) = &entry.object else {
                continue;
            };
            let device = entry.device.unwrap_or(0) as usize;
            space.devices.insert(*buffer, device);
            space
                .captured
                .entry(device)
                .or_default()
                .push(CapturedRange {
                    base: *address,
                    end: address.saturating_add(object.size),
                    buffer: *buffer,
                });
            if let Ok(replay) = scene.buffer_address(*buffer) {
                space.replay.insert(*buffer, replay);
                space
                    .replay_ranges
                    .push((replay, replay.saturating_add(object.size)));
            }
        }
        for ranges in space.captured.values_mut() {
            ranges.sort_unstable_by_key(|range| range.base);
        }
        space.replay_ranges.sort_unstable();
        space
    }

    fn is_replay_address(&self, address: u64) -> bool {
        let index = self
            .replay_ranges
            .partition_point(|(base, _)| *base <= address);
        self.replay_ranges
            .get(index.saturating_sub(1))
            .is_some_and(|(base, end)| *base <= address && address < *end)
    }

    fn device_of(&self, buffer: ObjectId) -> Option<usize> {
        self.devices.get(&buffer).copied()
    }

    fn locate(&self, address: u64, device: usize) -> Option<(ObjectId, u64)> {
        let ranges = self.captured.get(&device)?;
        let index = ranges.partition_point(|range| range.base <= address);
        let range = ranges.get(index.checked_sub(1)?)?;
        (address < range.end).then_some((range.buffer, address - range.base))
    }

    fn restore(&self, address: u64, device: usize) -> Option<u64> {
        let ranges = self.captured.get(&device)?;
        for range in ranges {
            let replay = *self.replay.get(&range.buffer)?;
            let size = range.end.checked_sub(range.base)?;
            if address >= replay && address < replay.checked_add(size)? {
                return Some(range.base + (address - replay));
            }
        }
        None
    }

    fn replay_address(&self, buffer: ObjectId) -> Result<u64, Error> {
        self.replay
            .get(&buffer)
            .copied()
            .ok_or(Error::MissingBufferAddress(buffer))
    }
}

type HostWriteOriginals = BTreeMap<(u64, ObjectId, u64), Vec<u8>>;

pub struct Patcher {
    handle_tables: BTreeMap<usize, HandleTable>,
    positions: BTreeMap<ObjectId, Vec<PatchPosition>>,
    references: BTreeMap<u64, u64>,
    addresses: AddressSpace,
    spans: BTreeMap<ObjectId, Vec<Span>>,
    bindings: BTreeMap<ObjectId, (ObjectId, u64)>,
    host_write_originals: HostWriteOriginals,
}

#[derive(Debug)]
struct HandleTable {
    handle_size: usize,
    tokens: BTreeMap<Vec<u8>, Vec<u8>>,
}

#[derive(Clone, Copy)]
struct Translated {
    offset: u64,
    kind: PatchKind,
    node: u32,
}

impl Translated {
    const fn width(self, handle_size: usize) -> u64 {
        match self.kind {
            PatchKind::Handle => handle_size as u64,
            PatchKind::Reference => INSTANCE_REFERENCE_BYTES,
            PatchKind::Address | PatchKind::AddressOptional => DEVICE_ADDRESS_BYTES,
            PatchKind::NodeIndex => 4,
        }
    }
}

fn buffer_memory_spans(
    positions: &BTreeMap<ObjectId, Vec<PatchPosition>>,
    bindings: &BTreeMap<ObjectId, (ObjectId, u64)>,
    handle_sizes: &BTreeMap<ObjectId, usize>,
) -> BTreeMap<ObjectId, Vec<Span>> {
    let mut spans: BTreeMap<ObjectId, Vec<Span>> = BTreeMap::new();
    for (buffer, entries) in positions {
        let Some((memory, base)) = bindings.get(buffer).copied() else {
            continue;
        };
        let handle_size = handle_sizes.get(buffer).copied().unwrap_or(0);
        for position in entries {
            let width = position.width(handle_size);
            if width == 0 {
                continue;
            }
            spans.entry(memory).or_default().push(Span {
                offset: base.saturating_add(position.offset),
                width,
            });
        }
    }
    for widths in spans.values_mut() {
        widths.sort_unstable_by_key(|span| span.offset);
        widths.dedup();
    }
    spans
}

impl Patcher {
    pub fn build(
        capture: &Capture,
        frame: u32,
        scene: &Scene,
        scan: &FrameScan,
        model: &lampas_frame::Frame,
    ) -> Result<Self, Error> {
        let recordings = scan.recordings();
        let handle_tables = build_handle_tables(capture, &scene.ray_tracing_handles)?;
        let mut references = BTreeMap::new();
        for (id, structure) in &scene.acceleration_structures {
            let Some(Object::AccelerationStructure(captured)) =
                capture.objects.get(*id).map(|entry| &entry.object)
            else {
                continue;
            };
            let (captured_reference, replay_reference) = match &captured.nv {
                Some(nv) => (nv.handle, structure.nv_reference),
                None => (captured.device_address, structure.address),
            };
            if captured_reference != 0 {
                references.insert(captured_reference, replay_reference);
            }
        }
        let addresses = AddressSpace::of(capture, scene);
        let mut bindings: BTreeMap<ObjectId, (ObjectId, u64)> = BTreeMap::new();
        for entry in capture.objects.iter() {
            let Object::Buffer(object) = &entry.object else {
                continue;
            };
            let Some(memory) = object.memory.memory else {
                continue;
            };
            bindings.insert(entry.id, (memory, object.memory.offset));
        }
        let mut positions: BTreeMap<ObjectId, Vec<PatchPosition>> = BTreeMap::new();
        let mut memory: VirtualMemory = VirtualMemory::new(capture, frame);
        for &recording in recordings {
            if !capture.recordings.contains_key(&recording) {
                continue;
            }
            let mut stream = capture.command_stream(recording)?;
            let mut ordinal = 0usize;
            let mut bound_execution_graph = None;
            while let Some(command) = stream.next_command() {
                let command = command?;
                if let Command::BindPipeline {
                    bind_point,
                    pipeline,
                } = &*command
                    && *bind_point
                        == lampas_model::vulkan::execution_graph::PIPELINE_BIND_POINT_EXECUTION_GRAPH_AMDX
                {
                    bound_execution_graph = Some(*pipeline);
                }
                declare_positions(
                    capture,
                    recording,
                    ordinal as u32,
                    &command,
                    scan,
                    &mut memory,
                    &addresses,
                    &handle_tables,
                    &references,
                    Some(&scene.execution_graph_nodes),
                    bound_execution_graph,
                    &mut positions,
                )?;
                ordinal += 1;
            }
        }
        for patch in &model.address_patches {
            if patch.buffer.is_none() {
                continue;
            }
            positions
                .entry(patch.buffer)
                .or_default()
                .push(PatchPosition {
                    offset: patch.offset,
                    kind: PatchKind::Address,
                    node: 0,
                });
        }
        for chain in capture.acceleration_builds.values() {
            for build in chain {
                direct_instance_positions(
                    capture,
                    scan,
                    None,
                    &mut memory,
                    &addresses,
                    build,
                    &mut positions,
                )?;
                indirect_instance_positions(
                    scan,
                    None,
                    &mut memory,
                    &addresses,
                    build,
                    &mut positions,
                )?;
            }
        }
        propagate_copies(capture, recordings, &mut positions)?;
        let handle_sizes: BTreeMap<ObjectId, usize> = positions
            .keys()
            .map(|buffer| {
                let size = addresses
                    .device_of(*buffer)
                    .and_then(|device| handle_tables.get(&device))
                    .map(|table| table.handle_size)
                    .unwrap_or(0);
                (*buffer, size)
            })
            .collect();
        verify_contents(capture, frame, &positions, &handle_sizes)?;
        let mut spans: BTreeMap<ObjectId, Vec<Span>> = BTreeMap::new();
        for (buffer, entries) in &positions {
            let handle_size = handle_sizes.get(buffer).copied().unwrap_or(0);
            if handle_size == 0
                && entries
                    .iter()
                    .all(|position| matches!(position.kind, PatchKind::Handle))
            {
                continue;
            }
            let mut widths: Vec<Span> = entries
                .iter()
                .map(|position| Span {
                    offset: position.offset,
                    width: position.width(handle_size),
                })
                .collect();
            widths.sort_unstable_by_key(|span| span.offset);
            widths.dedup();
            spans.insert(*buffer, widths);
        }
        for (memory, widths) in buffer_memory_spans(&positions, &bindings, &handle_sizes) {
            let combined = spans.entry(memory).or_default();
            combined.extend(widths);
            combined.sort_unstable_by_key(|span| span.offset);
            combined.dedup();
        }
        let host_write_originals =
            collect_host_write_originals(capture, frame, &positions, &handle_sizes, &bindings)?;
        Ok(Self {
            handle_tables,
            positions,
            references,
            addresses,
            spans,
            bindings,
            host_write_originals,
        })
    }

    fn replacement(
        &self,
        position: PatchPosition,
        original: &[u8],
        handle_size: usize,
        buffer: ObjectId,
    ) -> Result<Option<Vec<u8>>, Error> {
        let table = self
            .addresses
            .device_of(buffer)
            .and_then(|device| self.handle_tables.get(&device));
        let empty = BTreeMap::new();
        let tokens = table.map_or(&empty, |table| &table.tokens);
        replacement(
            position,
            handle_size,
            tokens,
            &self.references,
            &self.addresses,
            original,
            buffer,
        )
    }

    pub fn patched_host_write(&self, write: &HostWrite) -> Result<(u64, Vec<u8>), Error> {
        let Some(entries) = self.positions.get(&write.resource) else {
            return Ok((write.offset, write.data.clone()));
        };
        let handle_size = self.handle_size_for(write.resource);
        let window_start = write.offset;
        let window_end = window_start
            .checked_add(write.data.len() as u64)
            .ok_or_else(|| {
                Error::UnsupportedCapture(format!(
                    "host write at offset {window_start} of buffer #{} overflows its own byte space",
                    write.resource.raw()
                ))
            })?;
        let mut replacements = Vec::new();
        let mut expanded_start = window_start;
        let mut expanded_end = window_end;
        for position in entries {
            let width = position.width(handle_size);
            if width == 0 {
                continue;
            }
            let end = position.offset.checked_add(width).ok_or_else(|| {
                Error::UnsupportedCapture(format!(
                    "buffer #{} needs patching at offset {}, which overflows its own byte space",
                    write.resource.raw(),
                    position.offset
                ))
            })?;
            if end <= window_start || position.offset >= window_end {
                continue;
            }
            let inside = position.offset >= window_start && end <= window_end;
            let original = if inside {
                let relative = usize::try_from(position.offset - window_start).expect("in window");
                write.data[relative..relative + width as usize].to_vec()
            } else {
                self.host_write_originals
                    .get(&(write.sequence, write.resource, position.offset))
                    .cloned()
                    .ok_or_else(|| {
                        Error::UnsupportedCapture(format!(
                            "buffer #{} needs patching at offset {} with width {width}, which straddles the host write window [{window_start}, {window_end}), and the capture holds no complete field bytes there",
                            write.resource.raw(),
                            position.offset
                        ))
                    })?
            };
            let Some(bytes) =
                self.replacement(*position, &original, handle_size, write.resource)?
            else {
                continue;
            };
            if !inside {
                expanded_start = expanded_start.min(position.offset);
                expanded_end = expanded_end.max(end);
            }
            replacements.push((position.offset, bytes));
        }
        if expanded_start == window_start && expanded_end == window_end {
            let mut data = write.data.clone();
            for (offset, bytes) in replacements {
                let relative = usize::try_from(offset - window_start).expect("in window");
                data[relative..relative + bytes.len()].copy_from_slice(&bytes);
            }
            return Ok((window_start, data));
        }
        let mut data = vec![
            0u8;
            usize::try_from(expanded_end - expanded_start).map_err(|_| {
                Error::UnsupportedCapture(
                    "expanded host write range exceeds this host's address space".to_owned(),
                )
            })?
        ];
        let relative = usize::try_from(window_start - expanded_start).expect("expanded window");
        data[relative..relative + write.data.len()].copy_from_slice(&write.data);
        for (offset, bytes) in replacements {
            let relative = usize::try_from(offset - expanded_start).expect("expanded window");
            data[relative..relative + bytes.len()].copy_from_slice(&bytes);
        }
        Ok((expanded_start, data))
    }

    pub fn needs(&self, buffer: ObjectId) -> bool {
        self.positions.contains_key(&buffer)
    }

    fn handle_size_for(&self, buffer: ObjectId) -> usize {
        self.addresses
            .device_of(buffer)
            .and_then(|device| self.handle_tables.get(&device))
            .map(|table| table.handle_size)
            .unwrap_or(0)
    }

    pub fn patch(&mut self, buffer: ObjectId, base: u64, data: &mut [u8]) -> Result<(), Error> {
        let Some(entries) = self.positions.get(&buffer) else {
            return Ok(());
        };
        let table = self
            .addresses
            .device_of(buffer)
            .and_then(|device| self.handle_tables.get(&device));
        let handle_size = table.map(|table| table.handle_size).unwrap_or(0);
        let empty = BTreeMap::new();
        let tokens = table.map_or(&empty, |table| &table.tokens);
        for position in entries {
            apply(
                *position,
                handle_size,
                tokens,
                &self.references,
                &self.addresses,
                base,
                data,
                buffer,
            )?;
        }
        Ok(())
    }

    pub fn patch_bytes(
        &mut self,
        buffer: ObjectId,
        offset: u64,
        data: &mut [u8],
    ) -> Result<(), Error> {
        self.patch(buffer, offset, data)
    }

    pub fn patch_serialized(
        &self,
        object: ObjectId,
        kind: u32,
        data: &mut [u8],
    ) -> Result<(), Error> {
        let positions = serialized_positions(data, 0, kind)?;
        if positions.is_empty() {
            return Ok(());
        }
        let handle_size = self.handle_size_for(object);
        let empty = BTreeMap::new();
        let tokens = self
            .addresses
            .device_of(object)
            .and_then(|device| self.handle_tables.get(&device))
            .map_or(&empty, |table| &table.tokens);
        for position in positions {
            apply(
                position,
                handle_size,
                tokens,
                &self.references,
                &self.addresses,
                0,
                data,
                object,
            )?;
        }
        Ok(())
    }

    pub fn patched_content(&mut self, buffer: ObjectId, data: &[u8]) -> Result<Vec<u8>, Error> {
        let mut image = data.to_vec();
        if self.positions.contains_key(&buffer) {
            self.patch(buffer, 0, &mut image)?;
        }
        Ok(image)
    }

    fn memory_positions(&self, memory: ObjectId) -> Vec<(ObjectId, Translated)> {
        let mut translated: Vec<(ObjectId, Translated)> = Vec::new();
        for (buffer, entries) in &self.positions {
            let Some((binding_memory, binding_offset)) = self.bindings.get(buffer).copied() else {
                continue;
            };
            if binding_memory != memory {
                continue;
            };
            for position in entries {
                let Some(offset) = position.offset.checked_add(binding_offset) else {
                    continue;
                };
                translated.push((
                    *buffer,
                    Translated {
                        offset,
                        kind: position.kind,
                        node: position.node,
                    },
                ));
            }
        }
        translated
    }

    pub fn memory_ranges_patched(
        &self,
        memory: ObjectId,
        allocation: u64,
        ranges: &[lampas_model::vulkan::MemoryContentRange],
    ) -> Result<Option<MemorySegments>, Error> {
        let translated = self.memory_positions(memory);
        if translated.is_empty() {
            return Ok(None);
        }
        let mut segments: Vec<(u64, Vec<u8>)> = ranges
            .iter()
            .map(|range| (range.offset, range.data.clone()))
            .collect();
        let covered = |offset: u64, width: u64| -> bool {
            segments.iter().any(|(start, data)| {
                let end = start + data.len() as u64;
                offset >= *start && offset + width <= end
            })
        };
        let mut patches: Vec<(ObjectId, Translated, u64)> = Vec::new();
        for (buffer, position) in &translated {
            let width = position.width(self.handle_size_for(*buffer));
            if width == 0 {
                continue;
            }
            let end = position.offset.saturating_add(width);
            if end > allocation {
                return Err(Error::UnsupportedCapture(format!(
                    "buffer #{} needs patching at memory offset {}, which its backing memory #{memory} never allocates beyond {allocation}",
                    buffer.raw(),
                    position.offset
                )));
            }
            if !covered(position.offset, width) {
                continue;
            }
            patches.push((*buffer, *position, width));
        }
        for (buffer, position, width) in patches {
            self.patch_memory_position(&mut segments, buffer, position, width)?;
        }
        Ok(Some(segments))
    }

    fn patch_memory_position(
        &self,
        segments: &mut [(u64, Vec<u8>)],
        buffer: ObjectId,
        position: Translated,
        width: u64,
    ) -> Result<(), Error> {
        let mut original: Vec<u8> = Vec::with_capacity(width as usize);
        for index in 0..width {
            let absolute = position.offset + index;
            let byte = segments
                .iter()
                .find(|(start, data)| absolute >= *start && absolute < start + data.len() as u64)
                .map(|(start, data)| data[(absolute - start) as usize]);
            let Some(byte) = byte else {
                return Err(Error::UnsupportedCapture(
                    "a patch position crossed a captured memory coverage hole".to_owned(),
                ));
            };
            original.push(byte);
        }
        let replacement: Option<Vec<u8>> = match position.kind {
            PatchKind::Handle => {
                let table = self
                    .addresses
                    .device_of(buffer)
                    .and_then(|device| self.handle_tables.get(&device));
                let Some(table) = table else {
                    return Err(Error::UnsupportedCapture(format!(
                        "buffer #{} holds shader group handle bytes at memory offset {} on a device with no captured ray tracing pipeline handles, so replay cannot substitute its own handle without corruption",
                        buffer.raw(),
                        position.offset
                    )));
                };
                match table.tokens.get(original.as_slice()) {
                    Some(replacement) => Some(replacement.clone()),
                    None if original.iter().all(|byte| *byte == 0) => None,
                    None => {
                        return Err(Error::UnsupportedCapture(format!(
                            "buffer #{} holds shader group handle bytes at memory offset {} that no captured ray tracing pipeline recorded, so replay cannot substitute its own handle without corruption",
                            buffer.raw(),
                            position.offset
                        )));
                    }
                }
            }
            PatchKind::Reference => {
                let reference =
                    u64::from_le_bytes(original.as_slice().try_into().expect("eight bytes"));
                if reference == 0 || self.references.values().any(|value| *value == reference) {
                    None
                } else if let Some(replacement) = self.references.get(&reference) {
                    Some(replacement.to_le_bytes().to_vec())
                } else if let Some((target, offset)) = self
                    .addresses
                    .device_of(buffer)
                    .and_then(|device| self.addresses.locate(reference, device))
                {
                    Some(
                        self.addresses
                            .replay_address(target)?
                            .saturating_add(offset)
                            .to_le_bytes()
                            .to_vec(),
                    )
                } else if self.addresses.is_replay_address(reference) {
                    None
                } else {
                    return Err(Error::UnsupportedCapture(format!(
                        "buffer #{} holds an acceleration structure reference {reference:#x} at memory offset {}, which no captured acceleration structure or cluster acceleration storage owns, so replay cannot relocate it",
                        buffer.raw(),
                        position.offset
                    )));
                }
            }
            PatchKind::Address => {
                let captured =
                    u64::from_le_bytes(original.as_slice().try_into().expect("eight bytes"));
                match captured {
                    0 => None,
                    _ => {
                        if let Some(replacement) = self.references.get(&captured) {
                            Some(replacement.to_le_bytes().to_vec())
                        } else if self.references.values().any(|value| *value == captured) {
                            None
                        } else {
                            match self
                                .addresses
                                .device_of(buffer)
                                .and_then(|device| self.addresses.locate(captured, device))
                            {
                                Some((target, offset)) => Some(
                                    self.addresses
                                        .replay_address(target)?
                                        .saturating_add(offset)
                                        .to_le_bytes()
                                        .to_vec(),
                                ),
                                None if self.addresses.is_replay_address(captured) => None,
                                None => {
                                    return Err(Error::UnsupportedCapture(format!(
                                        "buffer #{} holds a device address {captured:#x} at memory offset {}, which no captured buffer on the same device owns, so replay cannot relocate it",
                                        buffer.raw(),
                                        position.offset
                                    )));
                                }
                            }
                        }
                    }
                }
            }
            PatchKind::AddressOptional => {
                let captured =
                    u64::from_le_bytes(original.as_slice().try_into().expect("eight bytes"));
                if captured == 0 {
                    None
                } else if let Some(replacement) = self.references.get(&captured) {
                    Some(replacement.to_le_bytes().to_vec())
                } else if self.references.values().any(|value| *value == captured) {
                    None
                } else if let Some((target, offset)) = self
                    .addresses
                    .device_of(buffer)
                    .and_then(|device| self.addresses.locate(captured, device))
                {
                    Some(
                        self.addresses
                            .replay_address(target)?
                            .saturating_add(offset)
                            .to_le_bytes()
                            .to_vec(),
                    )
                } else {
                    None
                }
            }
            PatchKind::NodeIndex => Some(position.node.to_le_bytes().to_vec()),
        };
        let Some(replacement) = replacement else {
            return Ok(());
        };
        for (index, byte) in replacement.iter().enumerate() {
            let absolute = position.offset + index as u64;
            if let Some((start, data)) = segments
                .iter_mut()
                .find(|(start, data)| absolute >= *start && absolute < start + data.len() as u64)
            {
                data[(absolute - *start) as usize] = *byte;
            }
        }
        Ok(())
    }

    pub fn relocate_addresses(&self, data: &mut [u8], device: usize) -> Result<(), Error> {
        if (self.addresses.captured.is_empty() && self.references.is_empty())
            || data.len() < DEVICE_ADDRESS_BYTES as usize
        {
            return Ok(());
        }
        for index in 0..=data.len() - DEVICE_ADDRESS_BYTES as usize {
            let captured = u64::from_le_bytes(
                data[index..index + DEVICE_ADDRESS_BYTES as usize]
                    .try_into()
                    .expect("eight bytes"),
            );
            if captured == 0 {
                continue;
            }
            if let Some(replacement) = self.references.get(&captured) {
                data[index..index + DEVICE_ADDRESS_BYTES as usize]
                    .copy_from_slice(&replacement.to_le_bytes());
                continue;
            }
            let Some((target, offset)) = self.addresses.locate(captured, device) else {
                continue;
            };
            let address = self
                .addresses
                .replay_address(target)?
                .saturating_add(offset);
            data[index..index + DEVICE_ADDRESS_BYTES as usize]
                .copy_from_slice(&address.to_le_bytes());
        }
        Ok(())
    }

    pub fn relocated(&self) -> &BTreeMap<ObjectId, Vec<Span>> {
        &self.spans
    }

    pub fn replay_buffers(&self) -> Vec<(ObjectId, u64, u64)> {
        let mut buffers = Vec::new();
        for (&buffer, &replay) in &self.addresses.replay {
            let size = self
                .addresses
                .captured
                .values()
                .flatten()
                .filter(|range| range.buffer == buffer)
                .map(|range| range.end.saturating_sub(range.base))
                .max()
                .unwrap_or(0);
            if size != 0 {
                buffers.push((buffer, replay, size));
            }
        }
        buffers
    }

    pub fn restore_captured(&self, buffer: ObjectId, offset: u64, data: &mut [u8]) {
        let Some(entries) = self.positions.get(&buffer) else {
            return;
        };
        let end = offset.saturating_add(data.len() as u64);
        let handle_size = self.handle_size_for(buffer);
        for position in entries {
            let width = position.width(handle_size);
            if width == 0 || position.offset < offset || position.offset.saturating_add(width) > end
            {
                continue;
            }
            let start = (position.offset - offset) as usize;
            let slice = &mut data[start..start + width as usize];
            match position.kind {
                PatchKind::Address | PatchKind::AddressOptional => {
                    if width != DEVICE_ADDRESS_BYTES {
                        continue;
                    }
                    let value = u64::from_le_bytes(slice.try_into().expect("eight bytes"));
                    if value == 0 {
                        continue;
                    }
                    let restored = self
                        .references
                        .iter()
                        .find_map(|(captured, replay)| (*replay == value).then_some(*captured));
                    let restored = restored.or_else(|| {
                        let device = self.addresses.device_of(buffer)?;
                        self.addresses.restore(value, device)
                    });
                    if let Some(captured) = restored {
                        slice.copy_from_slice(&captured.to_le_bytes());
                    }
                }
                PatchKind::Reference => {
                    if width != DEVICE_ADDRESS_BYTES {
                        continue;
                    }
                    let value = u64::from_le_bytes(slice.try_into().expect("eight bytes"));
                    if value == 0 {
                        continue;
                    }
                    let restored = self
                        .references
                        .iter()
                        .find_map(|(captured, replay)| (*replay == value).then_some(*captured));
                    let restored = restored.or_else(|| {
                        let device = self.addresses.device_of(buffer)?;
                        self.addresses.restore(value, device)
                    });
                    if let Some(captured) = restored {
                        slice.copy_from_slice(&captured.to_le_bytes());
                    }
                }
                PatchKind::Handle => {
                    let Some(table) = self
                        .addresses
                        .device_of(buffer)
                        .and_then(|device| self.handle_tables.get(&device))
                    else {
                        continue;
                    };
                    if let Some((captured, _)) = table
                        .tokens
                        .iter()
                        .find(|(_, replay)| replay.as_slice() == slice)
                    {
                        slice.copy_from_slice(captured);
                    }
                }
                PatchKind::NodeIndex => {}
            }
        }
    }
}

fn build_handle_tables(
    capture: &Capture,
    tables: &std::collections::HashMap<ObjectId, crate::object::RayTracingHandles>,
) -> Result<BTreeMap<usize, HandleTable>, Error> {
    let mut handle_tables: BTreeMap<usize, HandleTable> = BTreeMap::new();
    for (id, table) in tables {
        if table.handle_size == 0 {
            continue;
        }
        let device = capture
            .objects
            .get(*id)
            .and_then(|entry| entry.device)
            .unwrap_or(0) as usize;
        let entry = handle_tables.entry(device).or_insert_with(|| HandleTable {
            handle_size: table.handle_size,
            tokens: BTreeMap::new(),
        });
        if entry.handle_size != table.handle_size {
            return Err(Error::UnsupportedCapture(format!(
                "ray tracing pipelines on vk device 0x{device:x} report shader group handles of {} and {} bytes, which replay cannot rewrite for that device",
                entry.handle_size, table.handle_size
            )));
        }
        for (shot, replay) in table
            .captured
            .chunks_exact(table.handle_size)
            .zip(table.replay.chunks_exact(table.handle_size))
        {
            if let Some(existing) = entry.tokens.get(shot)
                && existing.as_slice() != replay
            {
                return Err(Error::UnsupportedCapture(format!(
                    "two ray tracing shader groups on vk device 0x{device:x} captured identical handle bytes but map to different replay handles, so replay cannot rewrite shader binding tables without risking silent corruption"
                )));
            }
            entry.tokens.insert(shot.to_vec(), replay.to_vec());
        }
    }
    Ok(handle_tables)
}

struct VirtualMemory<'a> {
    capture: &'a Capture,
    frame: u32,
    buffers: BTreeMap<(ObjectId, ContentStage), Option<Vec<u8>>>,
}

impl<'a> VirtualMemory<'a> {
    fn new(capture: &'a Capture, frame: u32) -> Self {
        Self {
            capture,
            frame,
            buffers: BTreeMap::new(),
        }
    }

    fn bytes(&mut self, buffer: ObjectId) -> Result<Option<&[u8]>, Error> {
        self.bytes_at(buffer, ContentStage::Start)
    }

    fn bytes_any(&mut self, buffer: ObjectId) -> Result<Option<&[u8]>, Error> {
        let has_start = match self.bytes_at(buffer, ContentStage::Start) {
            Ok(Some(_)) => true,
            Ok(None) | Err(Error::IncompleteContent(..)) => false,
            Err(error) => return Err(error),
        };
        if has_start {
            self.bytes_at(buffer, ContentStage::Start)
        } else {
            self.bytes_at(buffer, ContentStage::End)
        }
    }

    fn bytes_at(&mut self, buffer: ObjectId, stage: ContentStage) -> Result<Option<&[u8]>, Error> {
        let key = (buffer, stage);
        if !self.buffers.contains_key(&key) {
            let content = self.reconstruct(buffer, stage)?;
            self.buffers.insert(key, content);
        }
        Ok(self
            .buffers
            .get(&key)
            .and_then(|content| content.as_deref()))
    }

    fn reconstruct(&self, buffer: ObjectId, stage: ContentStage) -> Result<Option<Vec<u8>>, Error> {
        let snapshot = self
            .capture
            .resource_content(self.frame, buffer)
            .and_then(|content| content.at(stage));
        let Some(snapshot) = snapshot else {
            return Ok(None);
        };
        if !snapshot.is_complete() {
            return Err(Error::IncompleteContent(buffer));
        }
        let Content::Buffer { data, .. } = &snapshot.content else {
            return Ok(None);
        };
        let mut content = data.clone();
        let binding = self.capture.objects.get(buffer).and_then(|entry| {
            if let lampas_model::vulkan::Object::Buffer(object) = &entry.object {
                Some(object.memory)
            } else {
                None
            }
        });
        for operation in self.capture.frame_ops_for(self.frame) {
            let FrameOp::HostWrite(write) = operation else {
                continue;
            };
            let (start, source) = if write.resource == buffer {
                (write.offset, 0u64)
            } else {
                let Some(binding) = binding else {
                    continue;
                };
                let memory = match binding.memory {
                    Some(memory) => memory,
                    None => continue,
                };
                if memory != write.memory || binding.size == 0 {
                    continue;
                }
                let first = write.memory_offset.max(binding.offset);
                let last = write
                    .memory_offset
                    .saturating_add(write.data.len() as u64)
                    .min(binding.offset.saturating_add(binding.size));
                if last <= first {
                    continue;
                }
                (first - binding.offset, first - write.memory_offset)
            };
            let Ok(start) = usize::try_from(start) else {
                continue;
            };
            let Ok(source) = usize::try_from(source) else {
                continue;
            };
            let available = write.data.len().saturating_sub(source);
            let end = start.saturating_add(available);
            if end > content.len() {
                continue;
            }
            content[start..end].copy_from_slice(&write.data[source..source + end - start]);
        }
        Ok(Some(content))
    }
}

fn declare_positions(
    capture: &Capture,
    recording: u32,
    ordinal: u32,
    command: &Command,
    scan: &FrameScan,
    memory: &mut VirtualMemory,
    addresses: &AddressSpace,
    handle_tables: &BTreeMap<usize, HandleTable>,
    references: &BTreeMap<u64, u64>,
    execution_graph_nodes: Option<&HashMap<ObjectId, HashMap<u32, u32>>>,
    bound_pipeline: Option<ObjectId>,
    positions: &mut BTreeMap<ObjectId, Vec<PatchPosition>>,
) -> Result<(), Error> {
    if let Some(regions) = command.sbt_regions() {
        for region in regions {
            table_positions(
                capture,
                region,
                memory,
                addresses,
                handle_tables,
                references,
                positions,
            )?;
        }
        return Ok(());
    }
    match command {
        Command::BuildAccelerationStructures { builds } => {
            let position = scan.build_position(recording, ordinal);
            for build in builds {
                direct_instance_positions(
                    capture, scan, position, memory, addresses, build, positions,
                )?;
                indirect_instance_positions(scan, position, memory, addresses, build, positions)?;
            }
        }
        Command::BuildClusterAccelerationStructure { .. }
        | Command::BuildPartitionedAccelerationStructures { .. } => {
            let Some(layout) = capture
                .indirect_acceleration_layouts
                .get(&(recording, ordinal))
            else {
                return Err(Error::UnsupportedCapture(format!(
                    "recording {recording} command {ordinal} builds an acceleration structure without a captured address layout, so its device addresses cannot be relocated"
                )));
            };
            for patch in &layout.patches {
                positions
                    .entry(patch.buffer)
                    .or_default()
                    .push(PatchPosition {
                        offset: patch.offset,
                        kind: PatchKind::Address,
                        node: 0,
                    });
            }
        }
        Command::TraceRaysIndirect2 { dispatch } => {
            let key = (recording, ordinal);
            let Some(declaration) = capture.indirect2_layouts.get(&key) else {
                return Err(Error::UnsupportedCapture(format!(
                    "recording {recording} command {ordinal} traces rays through vkCmdTraceRaysIndirect2KHR, but the capture declares no indirect structure layout for it, so the shader binding tables cannot be rebuilt"
                )));
            };
            for (index, region) in declaration.regions().iter().enumerate() {
                let offset = dispatch
                    .offset
                    .checked_add(INDIRECT2_REGION_ADDRESSES[index])
                    .ok_or_else(|| {
                        Error::UnsupportedCapture(format!(
                            "recording {recording} command {ordinal} indirect dispatch at offset {} overflows its own byte space",
                            dispatch.offset
                        ))
                    })?;
                positions
                    .entry(dispatch.buffer)
                    .or_default()
                    .push(PatchPosition {
                        offset,
                        kind: PatchKind::Address,
                        node: 0,
                    });
                table_positions(
                    capture,
                    region,
                    memory,
                    addresses,
                    handle_tables,
                    references,
                    positions,
                )?;
            }
        }
        Command::ExecuteGeneratedCommands { info } => {
            dgc_positions(capture, info, positions)?;
        }
        Command::CopyMemoryIndirect {
            commands,
            copy_count,
            stride,
            ..
        } => {
            if commands.buffer.is_none() || *copy_count == 0 {
                return Ok(());
            }
            let size = buffer_size(capture, commands.buffer)?;
            let entries = positions.entry(commands.buffer).or_default();
            for index in 0..u64::from(*copy_count) {
                let base = index
                    .checked_mul(*stride)
                    .and_then(|shift| commands.offset.checked_add(shift))
                    .ok_or_else(|| {
                        Error::UnsupportedCapture(
                            "an indirect memory copy command offset overflows its own byte space"
                                .to_owned(),
                        )
                    })?;
                if base.saturating_add(24) > size {
                    return Err(Error::UnsupportedCapture(format!(
                        "indirect memory copy command {index} reaches offset {base}, beyond the {size} captured bytes of buffer #{}",
                        commands.buffer.raw()
                    )));
                }
                for field in [0u64, 8] {
                    entries.push(PatchPosition {
                        offset: base + field,
                        kind: PatchKind::Address,
                        node: 0,
                    });
                }
            }
        }
        Command::CopyMemoryToImageIndirect {
            commands,
            copy_count,
            stride,
            ..
        } => {
            if commands.buffer.is_none() || *copy_count == 0 {
                return Ok(());
            }
            let size = buffer_size(capture, commands.buffer)?;
            let entries = positions.entry(commands.buffer).or_default();
            for index in 0..u64::from(*copy_count) {
                let base = index
                    .checked_mul(*stride)
                    .and_then(|shift| commands.offset.checked_add(shift))
                    .ok_or_else(|| {
                        Error::UnsupportedCapture(
                            "an indirect memory to image copy command offset overflows its own byte space"
                                .to_owned(),
                        )
                    })?;
                if base.saturating_add(56) > size {
                    return Err(Error::UnsupportedCapture(format!(
                        "indirect memory to image copy command {index} reaches offset {base}, beyond the {size} captured bytes of buffer #{}",
                        commands.buffer.raw()
                    )));
                }
                entries.push(PatchPosition {
                    offset: base,
                    kind: PatchKind::Address,
                    node: 0,
                });
            }
        }
        Command::DecompressMemoryIndirect {
            commands,
            stride,
            method,
            max_count,
            ..
        } => {
            if commands.buffer.is_none() {
                return Ok(());
            }
            let entry_size = if method.is_some() { 32u64 } else { 40u64 };
            let stride = u64::from(*stride);
            if stride < entry_size {
                return Err(Error::UnsupportedCapture(
                    "an indirect memory decompression stride is smaller than its command structure"
                        .to_owned(),
                ));
            }
            let size = buffer_size(capture, commands.buffer)?;
            let limit = match max_count {
                Some(maximum) => u64::from(*maximum),
                None => {
                    let count = size.saturating_sub(commands.offset) / stride;
                    u32::try_from(count).unwrap_or(u32::MAX) as u64
                }
            };
            let entries = positions.entry(commands.buffer).or_default();
            for index in 0..limit {
                let base = index
                    .checked_mul(stride)
                    .and_then(|shift| commands.offset.checked_add(shift))
                    .ok_or_else(|| {
                        Error::UnsupportedCapture(
                            "an indirect memory decompression command offset overflows its own byte space"
                                .to_owned(),
                        )
                    })?;
                if base.saturating_add(8) > size {
                    break;
                }
                for field in [0u64, 8] {
                    entries.push(PatchPosition {
                        offset: base + field,
                        kind: PatchKind::AddressOptional,
                        node: 0,
                    });
                }
            }
        }
        Command::CopyMemoryToAccelerationStructure {
            source,
            destination,
            ..
        } => {
            if source.buffer.is_none() {
                return Ok(());
            }
            let Some(kind) = acceleration_structure_kind(capture, *destination) else {
                return Ok(());
            };
            let Some(content) = memory.bytes(source.buffer)? else {
                return Ok(());
            };
            positions
                .entry(source.buffer)
                .or_default()
                .extend(serialized_positions(content, source.offset, kind)?);
        }
        Command::DispatchGraphIndirect {
            count,
            infos,
            stride,
            ..
        } => {
            if infos.buffer.is_none() || *count == 0 {
                return Ok(());
            }
            declare_graph_infos(
                capture,
                memory,
                addresses,
                execution_graph_nodes,
                bound_pipeline,
                infos.buffer,
                infos.offset,
                *count,
                *stride,
                positions,
            )?;
        }
        Command::DispatchGraphIndirectCount { count_info, .. } => {
            if count_info.buffer.is_none() {
                return Ok(());
            }
            let count;
            let infos_address;
            let stride;
            {
                let Some(content) = memory.bytes_any(count_info.buffer)? else {
                    return Err(Error::UnsupportedCapture(format!(
                        "buffer #{} has no captured content for an execution graph indirect count info, so replay cannot relocate it",
                        count_info.buffer.raw()
                    )));
                };
                let start = usize::try_from(count_info.offset).map_err(|_| {
                    Error::UnsupportedCapture(
                        "an execution graph indirect count info offset does not fit this host"
                            .to_owned(),
                    )
                })?;
                let bytes = content.get(start..start.saturating_add(24)).ok_or_else(|| {
                    Error::UnsupportedCapture(format!(
                        "buffer #{} captured content does not cover an execution graph indirect count info at offset {}",
                        count_info.buffer.raw(),
                        count_info.offset
                    ))
                })?;
                count = u32::from_le_bytes(bytes[0..4].try_into().expect("four bytes"));
                infos_address = u64::from_le_bytes(bytes[8..16].try_into().expect("eight bytes"));
                stride = u64::from_le_bytes(bytes[16..24].try_into().expect("eight bytes"));
            }
            let kind = if count == 0 {
                PatchKind::AddressOptional
            } else {
                PatchKind::Address
            };
            positions
                .entry(count_info.buffer)
                .or_default()
                .push(PatchPosition {
                    offset: count_info.offset + 8,
                    kind,
                    node: 0,
                });
            if count == 0 {
                return Ok(());
            }
            let Some(device) = addresses.device_of(count_info.buffer) else {
                return Err(Error::UnsupportedCapture(
                    "an execution graph indirect count info belongs to a buffer without a captured device, so replay cannot relocate its infos address"
                        .to_owned(),
                ));
            };
            let Some((infos_buffer, infos_offset)) = addresses.locate(infos_address, device) else {
                return Err(Error::UnsupportedCapture(format!(
                    "an execution graph indirect count info points at device address {infos_address:#x}, which no captured buffer on the same device owns, so replay cannot relocate the infos"
                )));
            };
            declare_graph_infos(
                capture,
                memory,
                addresses,
                execution_graph_nodes,
                bound_pipeline,
                infos_buffer,
                infos_offset,
                count,
                stride,
                positions,
            )?;
        }
        _ => {}
    }
    Ok(())
}

fn acceleration_structure_kind(capture: &Capture, structure: ObjectId) -> Option<u32> {
    match crate::acceleration::effective_acceleration_structure_kind(capture, structure)? {
        lampas_model::vulkan::acceleration::ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL_KHR => {
            Some(ACCELERATION_STRUCTURE_TOP_LEVEL)
        }
        lampas_model::vulkan::acceleration::ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL_KHR => {
            Some(ACCELERATION_STRUCTURE_BOTTOM_LEVEL)
        }
        lampas_model::vulkan::acceleration::ACCELERATION_STRUCTURE_TYPE_MID_LEVEL_AMDX => {
            Some(ACCELERATION_STRUCTURE_MID_LEVEL)
        }
        _ => Some(ACCELERATION_STRUCTURE_GENERIC),
    }
}

#[derive(Clone, Copy)]
struct GraphDispatchInfoBytes {
    node_index: u32,
    payload_count: u32,
    payloads: u64,
    payload_stride: u64,
}

fn graph_dispatch_info_at(content: &[u8], offset: u64) -> Result<GraphDispatchInfoBytes, Error> {
    let start = usize::try_from(offset).map_err(|_| {
        Error::UnsupportedCapture(
            "an execution graph dispatch info offset does not fit this host".to_owned(),
        )
    })?;
    let end = start.checked_add(24).ok_or_else(|| {
        Error::UnsupportedCapture(
            "an execution graph dispatch info offset overflows its own byte space".to_owned(),
        )
    })?;
    let bytes = content.get(start..end).ok_or_else(|| {
        Error::UnsupportedCapture(format!(
            "captured buffer content does not cover an execution graph dispatch info at offset {offset}"
        ))
    })?;
    Ok(GraphDispatchInfoBytes {
        node_index: u32::from_le_bytes(bytes[0..4].try_into().expect("four bytes")),
        payload_count: u32::from_le_bytes(bytes[4..8].try_into().expect("four bytes")),
        payloads: u64::from_le_bytes(bytes[8..16].try_into().expect("eight bytes")),
        payload_stride: u64::from_le_bytes(bytes[16..24].try_into().expect("eight bytes")),
    })
}

fn declare_graph_infos(
    capture: &Capture,
    memory: &mut VirtualMemory,
    addresses: &AddressSpace,
    execution_graph_nodes: Option<&HashMap<ObjectId, HashMap<u32, u32>>>,
    bound_pipeline: Option<ObjectId>,
    buffer: ObjectId,
    offset: u64,
    count: u32,
    stride: u64,
    positions: &mut BTreeMap<ObjectId, Vec<PatchPosition>>,
) -> Result<(), Error> {
    if count == 0 {
        return Ok(());
    }
    if stride < 24 {
        return Err(Error::UnsupportedCapture(
            "an execution graph dispatch infos stride is smaller than its dispatch info structure"
                .to_owned(),
        ));
    }
    let total = u64::from(count).checked_mul(stride).ok_or_else(|| {
        Error::UnsupportedCapture(
            "an execution graph dispatch infos byte count overflows its own byte space".to_owned(),
        )
    })?;
    let size = buffer_size(capture, buffer)?;
    if offset.checked_add(total).is_none_or(|end| end > size) {
        return Err(Error::UnsupportedCapture(format!(
            "execution graph dispatch infos in buffer #{} reach past its {size} captured bytes",
            buffer.raw()
        )));
    }
    let mut infos = Vec::with_capacity((count as usize).min(1 << 16));
    {
        let Some(content) = memory.bytes_any(buffer)? else {
            return Err(Error::UnsupportedCapture(format!(
                "buffer #{} has no captured content for execution graph dispatch infos, so replay cannot relocate them",
                buffer.raw()
            )));
        };
        for index in 0..u64::from(count) {
            let info_offset = offset.checked_add(index * stride).ok_or_else(|| {
                Error::UnsupportedCapture(
                    "an execution graph dispatch info offset overflows its own byte space"
                        .to_owned(),
                )
            })?;
            infos.push(graph_dispatch_info_at(content, info_offset)?);
        }
    }
    let Some(pipeline) = bound_pipeline else {
        return Err(Error::UnsupportedCapture(
            "an execution graph dispatch command ran without a bound execution graph pipeline, so replay cannot map its node indices"
                .to_owned(),
        ));
    };
    let device = addresses.device_of(buffer);
    for (index, info) in infos.iter().enumerate() {
        let info_offset = offset + index as u64 * stride;
        let replay_node = execution_graph_nodes
            .and_then(|nodes| nodes.get(&pipeline))
            .and_then(|nodes| nodes.get(&info.node_index).copied())
            .ok_or_else(|| {
                Error::UnsupportedCapture(format!(
                    "an execution graph dispatch info names captured node index {}, which the captured pipeline never queried for a node index",
                    info.node_index
                ))
            })?;
        {
            let entries = positions.entry(buffer).or_default();
            entries.push(PatchPosition {
                offset: info_offset,
                kind: PatchKind::NodeIndex,
                node: replay_node,
            });
            entries.push(PatchPosition {
                offset: info_offset + 8,
                kind: if info.payload_count == 0 {
                    PatchKind::AddressOptional
                } else {
                    PatchKind::Address
                },
                node: 0,
            });
        }
        if info.payload_count == 0 {
            continue;
        }
        if info.payload_stride == 0 {
            return Err(Error::UnsupportedCapture(
                "an execution graph dispatch info declares payloads with a zero stride".to_owned(),
            ));
        }
        if info.payloads == 0 {
            return Err(Error::UnsupportedCapture(
                "an execution graph dispatch info declares payloads with a null device address"
                    .to_owned(),
            ));
        }
        let Some((target, target_offset)) =
            device.and_then(|device| addresses.locate(info.payloads, device))
        else {
            return Err(Error::UnsupportedCapture(format!(
                "an execution graph dispatch info points its payloads at device address {:#x}, which no captured buffer on the same device owns, so replay cannot relocate them",
                info.payloads
            )));
        };
        let payload_bytes = u64::from(info.payload_count)
            .checked_mul(info.payload_stride)
            .ok_or_else(|| {
                Error::UnsupportedCapture(
                    "execution graph dispatch payload bytes overflow their own byte space"
                        .to_owned(),
                )
            })?;
        let target_size = buffer_size(capture, target)?;
        if target_offset
            .checked_add(payload_bytes)
            .is_none_or(|end| end > target_size)
        {
            return Err(Error::UnsupportedCapture(format!(
                "execution graph dispatch payloads in buffer #{} reach past its {target_size} captured bytes",
                target.raw()
            )));
        }
        let entries = positions.entry(target).or_default();
        for payload in 0..u64::from(info.payload_count) {
            let start = target_offset + payload * info.payload_stride;
            let mut word = 0u64;
            while word + 8 <= info.payload_stride {
                entries.push(PatchPosition {
                    offset: start + word,
                    kind: PatchKind::AddressOptional,
                    node: 0,
                });
                word += 8;
            }
        }
    }
    Ok(())
}

fn dgc_positions(
    capture: &Capture,
    info: &lampas_model::vulkan::GeneratedCommandsInfo,
    positions: &mut BTreeMap<ObjectId, Vec<PatchPosition>>,
) -> Result<(), Error> {
    match info {
        lampas_model::vulkan::GeneratedCommandsInfo::Ext(info) => {
            let Some(Object::IndirectCommandsLayoutExt(layout)) =
                capture.objects.get(info.layout).map(|entry| &entry.object)
            else {
                return Err(Error::UnsupportedCapture(
                    "generated commands declare no captured layout".to_owned(),
                ));
            };
            for token in &layout.tokens {
                if !matches!(
                    token.kind,
                    lampas_model::vulkan::indirect::TOKEN_INDEX_BUFFER
                        | lampas_model::vulkan::indirect::TOKEN_VERTEX_BUFFER
                        | lampas_model::vulkan::indirect::TOKEN_DRAW_COUNT
                        | lampas_model::vulkan::indirect::TOKEN_DRAW_INDEXED_COUNT
                ) {
                    continue;
                }
                if info.indirect.buffer.is_none() {
                    continue;
                }
                let size = buffer_size(capture, info.indirect.buffer)?;
                let entries = positions.entry(info.indirect.buffer).or_default();
                for sequence in 0..u64::from(info.max_sequence_count) {
                    let offset = sequence
                        .checked_mul(u64::from(layout.stride))
                        .and_then(|shift| info.indirect.offset.checked_add(shift))
                        .and_then(|start| start.checked_add(u64::from(token.offset)))
                        .ok_or_else(|| {
                            Error::UnsupportedCapture(
                                "generated commands indirect buffer offset overflows".to_owned(),
                            )
                        })?;
                    if offset.saturating_add(8) > size {
                        return Err(Error::UnsupportedCapture(format!(
                            "generated commands indirect buffer #{} reaches a token address at offset {offset}, beyond its {size} captured bytes",
                            info.indirect.buffer.raw()
                        )));
                    }
                    entries.push(PatchPosition {
                        offset,
                        kind: PatchKind::Address,
                        node: 0,
                    });
                }
            }
        }
        lampas_model::vulkan::GeneratedCommandsInfo::Nv(info) => {
            let Some(Object::IndirectCommandsLayoutNv(layout)) =
                capture.objects.get(info.layout).map(|entry| &entry.object)
            else {
                return Err(Error::UnsupportedCapture(
                    "NV generated commands declare no captured layout".to_owned(),
                ));
            };
            for (index, stream) in info.streams.iter().enumerate() {
                if stream.buffer.is_none() {
                    continue;
                }
                let stride = u64::from(layout.stream_strides.get(index).copied().unwrap_or(0));
                if stride == 0 {
                    return Err(Error::UnsupportedCapture(
                        "NV generated commands stream has no stride".to_owned(),
                    ));
                }
                let size = buffer_size(capture, stream.buffer)?;
                let entries = positions.entry(stream.buffer).or_default();
                for token in layout
                    .tokens
                    .iter()
                    .filter(|token| token.stream as usize == index)
                {
                    let kind = match token.kind {
                        lampas_model::vulkan::indirect::TOKEN_NV_INDEX_BUFFER
                        | lampas_model::vulkan::indirect::TOKEN_NV_VERTEX_BUFFER => {
                            PatchKind::Address
                        }
                        lampas_model::vulkan::indirect::TOKEN_NV_PIPELINE => PatchKind::Address,
                        _ => continue,
                    };
                    for sequence in 0..u64::from(info.sequences_count) {
                        let offset = sequence
                            .checked_mul(stride)
                            .and_then(|shift| stream.offset.checked_add(shift))
                            .and_then(|start| start.checked_add(u64::from(token.offset)))
                            .ok_or_else(|| {
                                Error::UnsupportedCapture(
                                    "NV generated commands stream offset overflows".to_owned(),
                                )
                            })?;
                        if offset.saturating_add(8) > size {
                            return Err(Error::UnsupportedCapture(format!(
                                "NV generated commands stream buffer #{} reaches a token address at offset {offset}, beyond its {size} captured bytes",
                                stream.buffer.raw()
                            )));
                        }
                        entries.push(PatchPosition {
                            offset,
                            kind,
                            node: 0,
                        });
                    }
                }
            }
        }
    }
    Ok(())
}

fn buffer_size(capture: &Capture, buffer: ObjectId) -> Result<u64, Error> {
    match capture.objects.get(buffer).map(|entry| &entry.object) {
        Some(Object::Buffer(object)) => Ok(object.size),
        _ => Err(Error::MissingObject(buffer.raw())),
    }
}

fn serialized_positions(data: &[u8], base: u64, kind: u32) -> Result<Vec<PatchPosition>, Error> {
    let length = data.len() as u64;
    if base > length || length - base < SERIALIZED_HEADER_BYTES {
        return Ok(Vec::new());
    }
    let start = usize::try_from(base).expect("serialized base fits this address space");
    let bytes = &data[start..];
    let total = u64::from_le_bytes(
        bytes[32..40]
            .try_into()
            .expect("serialized header carries a total size"),
    );
    let deserialized = u64::from_le_bytes(
        bytes[40..48]
            .try_into()
            .expect("serialized header carries a deserialized size"),
    );
    if total == 0 || deserialized == 0 || total > length - base {
        return Ok(Vec::new());
    }
    let data_end = total;
    let marker = u64::from_le_bytes(
        bytes[48..56]
            .try_into()
            .expect("serialized header carries a type marker"),
    );
    let block_format = (marker >> 32) as u32 == SERIALIZED_BLOCK_FORMAT;
    let bottom = match kind {
        ACCELERATION_STRUCTURE_TOP_LEVEL | ACCELERATION_STRUCTURE_MID_LEVEL => false,
        ACCELERATION_STRUCTURE_BOTTOM_LEVEL => true,
        ACCELERATION_STRUCTURE_GENERIC => block_format,
        _ => {
            return Err(Error::UnsupportedCapture(format!(
                "a serialized acceleration structure names type {kind}, which replay does not model"
            )));
        }
    };
    if !bottom {
        let count = marker;
        let handles = count.checked_mul(DEVICE_ADDRESS_BYTES).ok_or_else(|| {
            Error::UnsupportedCapture(format!(
                "a serialized top-level acceleration structure declares {count} handles, which overflows its byte space"
            ))
        })?;
        if SERIALIZED_HEADER_BYTES
            .checked_add(handles)
            .is_none_or(|end| end > total)
        {
            return Ok(Vec::new());
        }
        return Ok((0..count)
            .map(|index| PatchPosition {
                offset: base + SERIALIZED_HEADER_BYTES + index * DEVICE_ADDRESS_BYTES,
                kind: PatchKind::Reference,
                node: 0,
            })
            .collect());
    }
    if !block_format {
        return Ok(Vec::new());
    }
    let blocks = marker & u64::from(u32::MAX);
    if blocks > (data_end - SERIALIZED_HEADER_BYTES) / 16 {
        return Ok(Vec::new());
    }
    let blocks = usize::try_from(blocks).expect("serialized block count fits this address space");
    let mut cursor = SERIALIZED_HEADER_BYTES;
    let mut positions = Vec::new();
    for block in 0..blocks {
        let header_end = cursor.checked_add(16).ok_or_else(|| {
            Error::UnsupportedCapture(format!(
                "serialized acceleration structure block {block} overflows its byte space"
            ))
        })?;
        if header_end > data_end {
            return Ok(Vec::new());
        }
        let at = usize::try_from(cursor).expect("serialized cursor fits this address space");
        let block_type = u32::from_le_bytes(
            bytes[at..at + 4]
                .try_into()
                .expect("serialized block carries a type"),
        );
        if block_type != SERIALIZED_BLOCK_OPACITY_MICROMAP {
            return Err(Error::UnsupportedCapture(format!(
                "serialized acceleration structure block {block} uses type {block_type}, which replay does not model"
            )));
        }
        let addresses = u64::from_le_bytes(
            bytes[at + 8..at + 16]
                .try_into()
                .expect("serialized block carries an address count"),
        );
        cursor = header_end;
        let payload = addresses.checked_mul(DEVICE_ADDRESS_BYTES).ok_or_else(|| {
            Error::UnsupportedCapture(format!(
                "serialized acceleration structure block {block} declares {addresses} addresses, which overflows its byte space"
            ))
        })?;
        if cursor.checked_add(payload).is_none_or(|end| end > data_end) {
            return Ok(Vec::new());
        }
        for index in 0..addresses {
            positions.push(PatchPosition {
                offset: base + cursor + index * DEVICE_ADDRESS_BYTES,
                kind: PatchKind::Address,
                node: 0,
            });
        }
        cursor += payload;
    }
    Ok(positions)
}

fn record_positions(
    buffer: ObjectId,
    device: Option<usize>,
    offset: u64,
    length: u64,
    handle_size: u64,
    content: Option<&[u8]>,
    addresses: &AddressSpace,
    references: &BTreeMap<u64, u64>,
    positions: &mut BTreeMap<ObjectId, Vec<PatchPosition>>,
) -> Result<(), Error> {
    let entries = positions.entry(buffer).or_default();
    entries.push(PatchPosition {
        offset,
        kind: PatchKind::Handle,
        node: 0,
    });
    if handle_size == 0 || length <= handle_size {
        return Ok(());
    }
    let Some(content) = content else {
        return Ok(());
    };
    let payload_start = offset.checked_add(handle_size).ok_or_else(|| {
        Error::UnsupportedCapture(format!(
            "shader binding table record of buffer #{} overflows its own byte space",
            buffer.raw()
        ))
    })?;
    let payload_end = offset.checked_add(length).ok_or_else(|| {
        Error::UnsupportedCapture(format!(
            "shader binding table record of buffer #{} overflows its own byte space",
            buffer.raw()
        ))
    })?;
    let mut slot = payload_start.div_ceil(DEVICE_ADDRESS_BYTES) * DEVICE_ADDRESS_BYTES;
    while let Some(end) = slot.checked_add(DEVICE_ADDRESS_BYTES) {
        if end > payload_end {
            break;
        }
        let start_index = usize::try_from(slot).expect("captured offset fits this address space");
        let end_index = usize::try_from(end).expect("captured offset fits this address space");
        if let Some(bytes) = content.get(start_index..end_index) {
            let value = u64::from_le_bytes(bytes.try_into().expect("eight bytes"));
            let located = device
                .and_then(|device| addresses.locate(value, device))
                .is_some();
            if value != 0 && (located || references.contains_key(&value)) {
                entries.push(PatchPosition {
                    offset: slot,
                    kind: PatchKind::Address,
                    node: 0,
                });
            }
        }
        slot = end;
    }
    Ok(())
}

fn table_positions(
    capture: &Capture,
    region: &SbtRegion,
    memory: &mut VirtualMemory,
    addresses: &AddressSpace,
    handle_tables: &BTreeMap<usize, HandleTable>,
    references: &BTreeMap<u64, u64>,
    positions: &mut BTreeMap<ObjectId, Vec<PatchPosition>>,
) -> Result<(), Error> {
    if region.buffer.is_none() || region.size == 0 {
        return Ok(());
    }
    let size = buffer_size(capture, region.buffer)?;
    let device = addresses.device_of(region.buffer);
    let handle_size = device
        .and_then(|device| handle_tables.get(&device))
        .map(|table| table.handle_size as u64)
        .unwrap_or(0);
    let content = memory.bytes(region.buffer)?.map(|bytes| bytes.to_vec());
    if region.stride == 0 {
        if region.offset >= size {
            return Err(Error::UnsupportedCapture(format!(
                "shader binding table region of buffer #{} starts at offset {}, beyond the {} captured bytes, so its handles cannot be rebuilt",
                region.buffer.raw(),
                region.offset,
                size
            )));
        }
        return record_positions(
            region.buffer,
            device,
            region.offset,
            region.size.min(size.saturating_sub(region.offset)),
            handle_size,
            content.as_deref(),
            addresses,
            references,
            positions,
        );
    }
    let count = region.size / region.stride;
    for index in 0..count {
        let offset = index
            .checked_mul(region.stride)
            .and_then(|shift| region.offset.checked_add(shift))
            .ok_or_else(|| {
                Error::UnsupportedCapture(format!(
                    "shader binding table region of buffer #{} overflows its own byte space while declaring handle {index}",
                    region.buffer.raw()
                ))
            })?;
        if offset >= size {
            return Err(Error::UnsupportedCapture(format!(
                "shader binding table region of buffer #{} reaches handle {index} at offset {offset}, beyond the {size} captured bytes, so its handles cannot be rebuilt",
                region.buffer.raw()
            )));
        }
        record_positions(
            region.buffer,
            device,
            offset,
            region.stride,
            handle_size,
            content.as_deref(),
            addresses,
            references,
            positions,
        )?;
    }
    Ok(())
}

fn build_content_stage(
    scan: &FrameScan,
    position: Option<BuildPosition>,
    build: &lampas_model::vulkan::AccelerationStructureBuild,
    buffer: ObjectId,
) -> Result<ContentStage, Error> {
    let Some(position) = position else {
        return Ok(ContentStage::Start);
    };
    let writes = scan
        .write_positions()
        .get(&buffer)
        .map(Vec::as_slice)
        .unwrap_or_default();
    crate::scan::build_instance_stage(
        writes,
        position,
        build.destination,
        buffer,
        scan.unpositioned_writers().contains(&buffer),
    )
}

fn direct_instance_positions(
    capture: &Capture,
    scan: &FrameScan,
    position: Option<BuildPosition>,
    memory: &mut VirtualMemory,
    addresses: &AddressSpace,
    build: &lampas_model::vulkan::AccelerationStructureBuild,
    positions: &mut BTreeMap<ObjectId, Vec<PatchPosition>>,
) -> Result<(), Error> {
    if build.ranges.direct().is_none() {
        return Ok(());
    }
    for (index, geometry) in build.geometries.iter().enumerate() {
        let BuildGeometry::Instances {
            instances,
            array_of_pointers,
            ..
        } = geometry
        else {
            continue;
        };
        let range = build.ranges.range(index).ok_or_else(|| {
            Error::UnsupportedCapture(format!(
                "acceleration structure #{} geometry {index} carries no build range, so replay cannot prove which instances it refers to",
                build.destination.raw()
            ))
        })?;
        let stage = build_content_stage(scan, position, build, instances.buffer)?;
        instance_span(
            capture,
            memory,
            addresses,
            *instances,
            stage,
            u64::from(range.primitive_offset),
            u64::from(range.primitive_count),
            *array_of_pointers,
            positions,
        )?;
    }
    Ok(())
}

fn indirect_instance_positions(
    scan: &FrameScan,
    position: Option<BuildPosition>,
    memory: &mut VirtualMemory,
    addresses: &AddressSpace,
    build: &lampas_model::vulkan::AccelerationStructureBuild,
    positions: &mut BTreeMap<ObjectId, Vec<PatchPosition>>,
) -> Result<(), Error> {
    let BuildRanges::Indirect { indirect, .. } = &build.ranges else {
        return Ok(());
    };
    let instances: Vec<(usize, lampas_model::vulkan::BufferSlice, bool)> = build
        .geometries
        .iter()
        .enumerate()
        .filter_map(|(index, geometry)| match geometry {
            BuildGeometry::Instances {
                instances,
                array_of_pointers,
                ..
            } if !instances.buffer.is_none() => Some((index, *instances, *array_of_pointers)),
            _ => None,
        })
        .collect();
    if instances.is_empty() {
        return Ok(());
    }
    let range_stage = build_content_stage(scan, position, build, indirect.address.buffer)?;
    let Some(content) = memory.bytes_at(indirect.address.buffer, range_stage)? else {
        return Err(Error::UnsupportedCapture(format!(
            "buffer #{} holds indirect build ranges with no captured content, so acceleration structure instances cannot be rebuilt",
            indirect.address.buffer
        )));
    };
    let content = content.to_vec();
    for (index, instance, array_of_pointers) in instances {
        let range = indirect_build_range(indirect, index, &content)?;
        let stage = build_content_stage(scan, position, build, instance.buffer)?;
        instance_span(
            memory.capture,
            memory,
            addresses,
            instance,
            stage,
            u64::from(range.primitive_offset),
            u64::from(range.primitive_count),
            array_of_pointers,
            positions,
        )?;
    }
    Ok(())
}

fn instance_span(
    capture: &Capture,
    memory: &mut VirtualMemory,
    addresses: &AddressSpace,
    slice: lampas_model::vulkan::BufferSlice,
    stage: ContentStage,
    primitive_offset: u64,
    primitive_count: u64,
    array_of_pointers: bool,
    positions: &mut BTreeMap<ObjectId, Vec<PatchPosition>>,
) -> Result<(), Error> {
    if slice.buffer.is_none() {
        return Ok(());
    }
    if array_of_pointers {
        return pointer_array_span(
            capture,
            memory,
            addresses,
            slice,
            stage,
            primitive_offset,
            primitive_count,
            positions,
        );
    }
    direct_instance_reference_span(
        capture,
        slice.buffer,
        slice.offset,
        primitive_offset,
        primitive_count,
        positions,
    )
}

fn direct_instance_reference_span(
    capture: &Capture,
    buffer: ObjectId,
    offset: u64,
    primitive_offset: u64,
    primitive_count: u64,
    positions: &mut BTreeMap<ObjectId, Vec<PatchPosition>>,
) -> Result<(), Error> {
    let size = buffer_size(capture, buffer)?;
    let base = offset.checked_add(primitive_offset).ok_or_else(|| {
        Error::UnsupportedCapture(format!(
            "instance buffer #{} build offset {offset} plus primitive offset {primitive_offset} overflows its own byte space",
            buffer.raw()
        ))
    })?;
    let entries = positions.entry(buffer).or_default();
    for index in 0..primitive_count {
        let at = index
            .checked_mul(INSTANCE_BYTES)
            .and_then(|shift| base.checked_add(shift))
            .and_then(|start| start.checked_add(INSTANCE_REFERENCE_OFFSET))
            .ok_or_else(|| {
                Error::UnsupportedCapture(format!(
                    "instance {index} of buffer #{} overflows its own byte space",
                    buffer.raw()
                ))
            })?;
        if at
            .checked_add(INSTANCE_REFERENCE_BYTES)
            .is_none_or(|end| end > size)
        {
            return Err(Error::UnsupportedCapture(format!(
                "instance {index} of buffer #{} reaches offset {at}, beyond the {size} captured bytes, so its acceleration structure reference cannot be rebuilt",
                buffer.raw()
            )));
        }
        entries.push(PatchPosition {
            offset: at,
            kind: PatchKind::Reference,
            node: 0,
        });
    }
    Ok(())
}

fn pointer_array_span(
    capture: &Capture,
    memory: &mut VirtualMemory,
    addresses: &AddressSpace,
    slice: lampas_model::vulkan::BufferSlice,
    stage: ContentStage,
    primitive_offset: u64,
    primitive_count: u64,
    positions: &mut BTreeMap<ObjectId, Vec<PatchPosition>>,
) -> Result<(), Error> {
    let size = buffer_size(capture, slice.buffer)?;
    let base = slice
        .offset
        .checked_add(primitive_offset.checked_mul(INSTANCE_POINTER_BYTES).ok_or_else(|| {
            Error::UnsupportedCapture(format!(
                "instance pointer buffer #{} primitive offset {primitive_offset} overflows its own byte space",
                slice.buffer.raw()
            ))
        })?)
        .ok_or_else(|| {
            Error::UnsupportedCapture(format!(
                "instance pointer buffer #{} build offset {} plus primitive offset {primitive_offset} overflows its own byte space",
                slice.buffer.raw(),
                slice.offset
            ))
        })?;
    let end = primitive_count
        .checked_mul(INSTANCE_POINTER_BYTES)
        .and_then(|bytes| base.checked_add(bytes))
        .ok_or_else(|| {
            Error::UnsupportedCapture(format!(
                "instance pointer buffer #{} instance count {primitive_count} overflows its own byte space",
                slice.buffer.raw()
            ))
        })?;
    if end > size {
        return Err(Error::UnsupportedCapture(format!(
            "instance pointer buffer #{} reaches offset {end}, beyond the {size} captured bytes, so replay cannot rebuild the instance array",
            slice.buffer.raw()
        )));
    }
    let Some(content) = memory.bytes_at(slice.buffer, stage)? else {
        return Err(Error::UnsupportedCapture(format!(
            "instance pointer buffer #{} has no captured content, so replay cannot rebuild the instance array",
            slice.buffer.raw()
        )));
    };
    let start = usize::try_from(base).expect("captured offset fits usize");
    let stop = usize::try_from(end).expect("captured offset fits usize");
    let Some(pointers) = content.get(start..stop) else {
        return Err(Error::UnsupportedCapture(format!(
            "instance pointer buffer #{} captured content does not cover offsets {base}..{end}, so replay cannot rebuild the instance array",
            slice.buffer.raw()
        )));
    };
    let device = addresses.device_of(slice.buffer);
    for (index, bytes) in pointers
        .as_chunks::<INSTANCE_POINTER_WIDTH>()
        .0
        .iter()
        .enumerate()
    {
        let offset = base
            .checked_add((index as u64).saturating_mul(INSTANCE_POINTER_BYTES))
            .expect("pointer array fits its captured byte space");
        positions
            .entry(slice.buffer)
            .or_default()
            .push(PatchPosition {
                offset,
                kind: PatchKind::Address,
                node: 0,
            });
        let pointer = u64::from_le_bytes(*bytes);
        if pointer == 0 {
            continue;
        }
        let Some((target, target_offset)) =
            device.and_then(|device| addresses.locate(pointer, device))
        else {
            return Err(Error::UnsupportedCapture(format!(
                "instance pointer buffer #{} holds a device address {pointer:#x} at offset {offset}, which no captured buffer on the same device owns, so replay cannot rebuild the instance array",
                slice.buffer.raw()
            )));
        };
        let target_size = buffer_size(capture, target)?;
        let at = target_offset
            .checked_add(INSTANCE_REFERENCE_OFFSET)
            .ok_or_else(|| {
                Error::UnsupportedCapture(format!(
                    "instance buffer #{target} at offset {target_offset} overflows its own byte space"
                ))
            })?;
        if at
            .checked_add(INSTANCE_REFERENCE_BYTES)
            .is_none_or(|end| end > target_size)
        {
            return Err(Error::UnsupportedCapture(format!(
                "instance {index} of buffer #{target} reaches offset {at}, beyond the {target_size} captured bytes, so its acceleration structure reference cannot be rebuilt"
            )));
        }
        positions.entry(target).or_default().push(PatchPosition {
            offset: at,
            kind: PatchKind::Reference,
            node: 0,
        });
    }
    Ok(())
}

fn replacement(
    position: PatchPosition,
    handle_size: usize,
    tokens: &BTreeMap<Vec<u8>, Vec<u8>>,
    references: &BTreeMap<u64, u64>,
    addresses: &AddressSpace,
    original: &[u8],
    object: ObjectId,
) -> Result<Option<Vec<u8>>, Error> {
    let width = position.width(handle_size);
    if width == 0 {
        return Ok(None);
    }
    if original.len() as u64 != width {
        return Err(Error::UnsupportedCapture(format!(
            "buffer #{object} needs patching at offset {} with width {width}, but only {} captured byte(s) are available",
            position.offset,
            original.len()
        )));
    }
    let result = match position.kind {
        PatchKind::Handle => {
            let Some(replacement) = tokens.get(original) else {
                if original.iter().all(|byte| *byte == 0) {
                    return Ok(None);
                }
                return Err(Error::UnsupportedCapture(format!(
                    "buffer #{object} holds shader group handle bytes at offset {} that no captured ray tracing pipeline recorded, so replay cannot substitute its own handle without corruption",
                    position.offset
                )));
            };
            Some(replacement.clone())
        }
        PatchKind::Reference => {
            let reference = u64::from_le_bytes(original.try_into().expect("eight bytes"));
            if reference == 0 || references.values().any(|value| *value == reference) {
                return Ok(None);
            }
            if let Some(replacement) = references.get(&reference) {
                Some(replacement.to_le_bytes().to_vec())
            } else if let Some((target, offset)) = addresses
                .device_of(object)
                .and_then(|device| addresses.locate(reference, device))
            {
                Some(
                    addresses
                        .replay_address(target)?
                        .saturating_add(offset)
                        .to_le_bytes()
                        .to_vec(),
                )
            } else if addresses.is_replay_address(reference) {
                return Ok(None);
            } else {
                return Err(Error::UnsupportedCapture(format!(
                    "buffer #{object} holds an acceleration structure reference {reference:#x} at offset {}, which no captured acceleration structure or cluster acceleration storage owns, so replay cannot relocate it",
                    position.offset
                )));
            }
        }
        PatchKind::Address => {
            let captured = u64::from_le_bytes(original.try_into().expect("eight bytes"));
            if captured == 0 || references.values().any(|value| *value == captured) {
                return Ok(None);
            }
            if let Some(replacement) = references.get(&captured) {
                Some(replacement.to_le_bytes().to_vec())
            } else {
                let Some((target, offset)) = addresses
                    .device_of(object)
                    .and_then(|device| addresses.locate(captured, device))
                else {
                    if addresses.is_replay_address(captured) {
                        return Ok(None);
                    }
                    return Err(Error::UnsupportedCapture(format!(
                        "buffer #{object} holds a device address {captured:#x} at offset {}, which no captured buffer on the same device owns, so replay cannot relocate it",
                        position.offset
                    )));
                };
                Some(
                    addresses
                        .replay_address(target)?
                        .saturating_add(offset)
                        .to_le_bytes()
                        .to_vec(),
                )
            }
        }
        PatchKind::AddressOptional => {
            let captured = u64::from_le_bytes(original.try_into().expect("eight bytes"));
            if captured == 0 || references.values().any(|value| *value == captured) {
                return Ok(None);
            }
            if let Some(replacement) = references.get(&captured) {
                Some(replacement.to_le_bytes().to_vec())
            } else if let Some((target, offset)) = addresses
                .device_of(object)
                .and_then(|device| addresses.locate(captured, device))
            {
                Some(
                    addresses
                        .replay_address(target)?
                        .saturating_add(offset)
                        .to_le_bytes()
                        .to_vec(),
                )
            } else {
                None
            }
        }
        PatchKind::NodeIndex => Some(position.node.to_le_bytes().to_vec()),
    };
    Ok(result)
}

fn apply(
    position: PatchPosition,
    handle_size: usize,
    tokens: &BTreeMap<Vec<u8>, Vec<u8>>,
    references: &BTreeMap<u64, u64>,
    addresses: &AddressSpace,
    base: u64,
    data: &mut [u8],
    object: ObjectId,
) -> Result<(), Error> {
    let width = position.width(handle_size);
    if width == 0 {
        return Ok(());
    }
    let Some(end) = position.offset.checked_add(width) else {
        return Err(Error::UnsupportedCapture(format!(
            "buffer #{object} needs patching at offset {}, which overflows its own byte space",
            position.offset
        )));
    };
    let window_end = base.saturating_add(data.len() as u64);
    if end <= base || position.offset >= window_end {
        return Ok(());
    }
    let inside = position.offset >= base && end <= window_end;
    if !inside {
        return Err(Error::UnsupportedCapture(format!(
            "buffer #{object} needs patching at offset {} with width {width}, which straddles the write window [{base}, {window_end}), so the captured device handle bytes cannot be substituted without corruption",
            position.offset
        )));
    }
    let relative = usize::try_from(position.offset - base).expect("in window");
    let original = data[relative..relative + width as usize].to_vec();
    if let Some(bytes) = replacement(
        position,
        handle_size,
        tokens,
        references,
        addresses,
        &original,
        object,
    )? {
        data[relative..relative + width as usize].copy_from_slice(&bytes);
    }
    Ok(())
}

struct HostWriteField {
    offset: u64,
    width: u64,
    bytes: Option<Vec<u8>>,
}

fn snapshot_field_bytes(
    capture: &Capture,
    frame: u32,
    buffer: ObjectId,
    binding: Option<(ObjectId, u64, u64)>,
    offset: u64,
    width: u64,
) -> Option<Vec<u8>> {
    let end = offset.checked_add(width)?;
    let content = capture.resource_content(frame, buffer);
    if let Some(data) = content
        .and_then(|content| {
            content
                .at(ContentStage::Start)
                .or_else(|| content.at(ContentStage::End))
        })
        .filter(|snapshot| snapshot.is_complete())
        .and_then(|snapshot| match &snapshot.content {
            Content::Buffer { data, .. } => Some(data),
            _ => None,
        })
    {
        let start = usize::try_from(offset).ok()?;
        let end = usize::try_from(end).ok()?;
        if let Some(bytes) = data.get(start..end) {
            return Some(bytes.to_vec());
        }
    }
    let (memory, binding_offset, _) = binding?;
    let snapshot = capture
        .resource_content(frame, memory)
        .and_then(|content| {
            content
                .at(ContentStage::Start)
                .or_else(|| content.at(ContentStage::End))
        })
        .filter(|snapshot| snapshot.is_complete())?;
    let Content::Memory { ranges, .. } = &snapshot.content else {
        return None;
    };
    let mut cursor = binding_offset.checked_add(offset)?;
    let end = cursor.checked_add(width)?;
    let mut bytes = Vec::with_capacity(usize::try_from(width).ok()?);
    while cursor < end {
        let range = ranges.iter().find(|range| {
            range.offset <= cursor && cursor < range.offset.saturating_add(range.data.len() as u64)
        })?;
        let delta = usize::try_from(cursor - range.offset).ok()?;
        let available = range.data.len().saturating_sub(delta);
        if available == 0 {
            return None;
        }
        let take = usize::try_from(end - cursor).ok()?.min(available);
        bytes.extend_from_slice(&range.data[delta..delta + take]);
        cursor = cursor.checked_add(take as u64)?;
    }
    Some(bytes)
}

fn collect_host_write_originals(
    capture: &Capture,
    frame: u32,
    positions: &BTreeMap<ObjectId, Vec<PatchPosition>>,
    handle_sizes: &BTreeMap<ObjectId, usize>,
    bindings: &BTreeMap<ObjectId, (ObjectId, u64)>,
) -> Result<HostWriteOriginals, Error> {
    let mut originals = BTreeMap::new();
    if positions.is_empty() {
        return Ok(originals);
    }
    let mut writes: Vec<&HostWrite> = capture
        .frame_ops_for(frame)
        .filter_map(|operation| match operation {
            FrameOp::HostWrite(write) => Some(write),
            _ => None,
        })
        .collect();
    if writes.is_empty() {
        return Ok(originals);
    }
    writes.sort_by_key(|write| write.sequence);
    for (buffer, entries) in positions {
        let handle_size = handle_sizes.get(buffer).copied().unwrap_or(0);
        let mut fields: Vec<HostWriteField> = Vec::new();
        for position in entries {
            let width = position.width(handle_size);
            if width == 0
                || fields
                    .iter()
                    .any(|field| field.offset == position.offset && field.width == width)
            {
                continue;
            }
            let binding = bindings.get(buffer).copied().and_then(|(memory, offset)| {
                let Object::Buffer(object) = &capture.objects.get(*buffer)?.object else {
                    return None;
                };
                Some((memory, offset, object.memory.size))
            });
            let bytes =
                snapshot_field_bytes(capture, frame, *buffer, binding, position.offset, width);
            fields.push(HostWriteField {
                offset: position.offset,
                width,
                bytes,
            });
        }
        if fields.is_empty() {
            continue;
        }
        fields.sort_unstable_by_key(|field| field.offset);
        for write in &writes {
            let (range_start, source) = if write.resource == *buffer {
                (write.offset, 0u64)
            } else {
                let Some((memory, binding_offset)) = bindings.get(buffer).copied() else {
                    continue;
                };
                let Some(binding_size) = capture.objects.get(*buffer).and_then(|entry| {
                    if let Object::Buffer(object) = &entry.object {
                        Some(object.memory.size)
                    } else {
                        None
                    }
                }) else {
                    continue;
                };
                if memory != write.memory || binding_size == 0 {
                    continue;
                }
                let first = write.memory_offset.max(binding_offset);
                let last = write
                    .memory_offset
                    .saturating_add(write.data.len() as u64)
                    .min(binding_offset.saturating_add(binding_size));
                if last <= first {
                    continue;
                }
                (first - binding_offset, first - write.memory_offset)
            };
            let range_end = range_start
                .saturating_add(write.data.len() as u64 - source.min(write.data.len() as u64));
            if range_end <= range_start {
                continue;
            }
            let mut index = fields
                .partition_point(|field| field.offset.saturating_add(field.width) <= range_start);
            while index < fields.len() && fields[index].offset < range_end {
                let field = &mut fields[index];
                let field_end = field.offset.saturating_add(field.width);
                let overlap_start = field.offset.max(range_start);
                let overlap_end = field_end.min(range_end);
                if overlap_start < overlap_end {
                    let length = usize::try_from(overlap_end - overlap_start).unwrap_or(0);
                    let source_start =
                        usize::try_from(overlap_start - range_start + source).unwrap_or(usize::MAX);
                    if let Some(bytes) = &mut field.bytes
                        && source_start
                            .checked_add(length)
                            .is_some_and(|end| end <= write.data.len())
                    {
                        let target_start =
                            usize::try_from(overlap_start - field.offset).unwrap_or(0);
                        bytes[target_start..target_start + length]
                            .copy_from_slice(&write.data[source_start..source_start + length]);
                    }
                    let partial = !(field.offset >= range_start && field_end <= range_end);
                    if partial && let Some(bytes) = &field.bytes {
                        originals.insert((write.sequence, *buffer, field.offset), bytes.clone());
                    }
                }
                index += 1;
            }
        }
    }
    Ok(originals)
}

fn verify_contents(
    capture: &Capture,
    frame: u32,
    positions: &BTreeMap<ObjectId, Vec<PatchPosition>>,
    handle_sizes: &BTreeMap<ObjectId, usize>,
) -> Result<(), Error> {
    for buffer in positions.keys() {
        let handle_size = handle_sizes.get(buffer).copied().unwrap_or(0);
        let content = capture.resource_content(frame, *buffer);
        let snapshot = content.and_then(|content| {
            content
                .at(ContentStage::Start)
                .or_else(|| content.at(ContentStage::End))
        });
        let Some(snapshot) = snapshot.filter(|snapshot| snapshot.is_complete()) else {
            return Err(Error::MissingContent(*buffer));
        };
        let buffer_bytes = match &snapshot.content {
            Content::Buffer { data, .. } => Some(data.len() as u64),
            _ => None,
        };
        let memory_ranges: Vec<(u64, u64)> = memory_coverage(capture, frame, *buffer);
        for position in &positions[buffer] {
            let width = position.width(handle_size).max(INSTANCE_REFERENCE_BYTES);
            let end = position.offset.saturating_add(width);
            let in_buffer = buffer_bytes.is_some_and(|bytes| end <= bytes);
            let in_memory = memory_ranges
                .iter()
                .any(|(start, memory_end)| position.offset >= *start && end <= *memory_end);
            if in_buffer || in_memory {
                continue;
            }
            return Err(Error::UnsupportedCapture(format!(
                "buffer #{buffer} needs patching at offset {} with width {width}, which neither its captured content nor its backing memory coverage proves, so replay cannot substitute the captured device bytes there",
                position.offset
            )));
        }
    }
    Ok(())
}

fn memory_coverage(capture: &Capture, frame: u32, buffer: ObjectId) -> Vec<(u64, u64)> {
    let Some(entry) = capture.objects.get(buffer) else {
        return Vec::new();
    };
    let Object::Buffer(object) = &entry.object else {
        return Vec::new();
    };
    let Some(memory) = object.memory.memory else {
        return Vec::new();
    };
    let Some(snapshot) = capture
        .resource_content(frame, memory)
        .and_then(|content| content.start.as_ref())
    else {
        return Vec::new();
    };
    if !snapshot.is_complete() {
        return Vec::new();
    }
    let Content::Memory { ranges, .. } = &snapshot.content else {
        return Vec::new();
    };
    let base = object.memory.offset;
    ranges
        .iter()
        .filter_map(|range| {
            let start = range.offset.checked_sub(base)?;
            let end = range
                .offset
                .checked_add(range.data.len() as u64)?
                .checked_sub(base)?;
            Some((start, end))
        })
        .collect()
}

struct CopyEdge {
    source: ObjectId,
    destination: ObjectId,
    regions: Vec<lampas_model::vulkan::BufferCopy>,
}

fn propagate_copies(
    capture: &Capture,
    recordings: &BTreeSet<u32>,
    positions: &mut BTreeMap<ObjectId, Vec<PatchPosition>>,
) -> Result<(), Error> {
    let mut edges = Vec::new();
    for recording in recordings {
        if !capture.recordings.contains_key(recording) {
            continue;
        }
        let mut stream = capture.command_stream(*recording)?;
        while let Some(command) = stream.next_command() {
            let command = command?;
            let Command::CopyBuffer {
                source,
                destination,
                regions,
            } = &*command
            else {
                continue;
            };
            edges.push(CopyEdge {
                source: *source,
                destination: *destination,
                regions: regions.clone(),
            });
        }
    }
    propagate_positions(&edges, positions)
}

fn propagate_positions(
    edges: &[CopyEdge],
    positions: &mut BTreeMap<ObjectId, Vec<PatchPosition>>,
) -> Result<(), Error> {
    fn kind_code(kind: PatchKind) -> u8 {
        match kind {
            PatchKind::Handle => 0,
            PatchKind::Reference => 1,
            PatchKind::Address => 2,
            PatchKind::AddressOptional => 3,
            PatchKind::NodeIndex => 4,
        }
    }
    let mut by_destination: BTreeMap<ObjectId, Vec<usize>> = BTreeMap::new();
    for (index, edge) in edges.iter().enumerate() {
        by_destination
            .entry(edge.destination)
            .or_default()
            .push(index);
    }
    let mut queue: std::collections::VecDeque<ObjectId> = positions.keys().copied().collect();
    let mut queued: BTreeSet<ObjectId> = queue.iter().copied().collect();
    while let Some(destination) = queue.pop_front() {
        queued.remove(&destination);
        let Some(edge_indices) = by_destination.get(&destination) else {
            continue;
        };
        let destination_positions = positions.get(&destination).cloned().unwrap_or_default();
        for &index in edge_indices {
            let edge = &edges[index];
            for region in &edge.regions {
                let start = region.destination_offset;
                let end = start.saturating_add(region.size);
                let mut mapped: Vec<PatchPosition> = Vec::new();
                for position in &destination_positions {
                    if position.offset < start || position.offset >= end {
                        continue;
                    }
                    let offset = region
                        .source_offset
                        .checked_add(position.offset - start)
                        .ok_or_else(|| {
                            Error::UnsupportedCapture(format!(
                                "copy into buffer #{} maps a patch position at offset {} beyond its own byte space",
                                destination.raw(),
                                position.offset
                            ))
                        })?;
                    mapped.push(PatchPosition {
                        offset,
                        kind: position.kind,
                        node: position.node,
                    });
                }
                if mapped.is_empty() {
                    continue;
                }
                let mut grew = false;
                {
                    let entry = positions.entry(edge.source).or_default();
                    let known: BTreeSet<(u64, u8, u32)> = entry
                        .iter()
                        .map(|position| (position.offset, kind_code(position.kind), position.node))
                        .collect();
                    for position in mapped {
                        let key = (position.offset, kind_code(position.kind), position.node);
                        if known.contains(&key) {
                            continue;
                        }
                        entry.push(position);
                        grew = true;
                    }
                }
                if grew && queued.insert(edge.source) {
                    queue.push_back(edge.source);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Error;
    use lampas_core::{GraphicsApi, ObjectId};
    use lampas_frame::capture::ResourceContent;
    use lampas_model::vulkan::{
        AccelerationStructure, Buffer, BufferSlice, Completeness, ContentSnapshot,
        Indirect2Dispatch, MemoryBinding, Object,
    };
    use std::collections::{BTreeMap, HashMap};

    fn buffer() -> ObjectId {
        ObjectId::from_raw(7)
    }

    fn edge(
        source: u32,
        destination: u32,
        source_offset: u64,
        destination_offset: u64,
        size: u64,
    ) -> CopyEdge {
        CopyEdge {
            source: ObjectId::from_raw(source),
            destination: ObjectId::from_raw(destination),
            regions: vec![lampas_model::vulkan::BufferCopy {
                source_offset,
                destination_offset,
                size,
            }],
        }
    }

    fn offsets(positions: &BTreeMap<ObjectId, Vec<PatchPosition>>, id: u32) -> Vec<u64> {
        let mut values: Vec<u64> = positions
            .get(&ObjectId::from_raw(id))
            .map(|entries| entries.iter().map(|position| position.offset).collect())
            .unwrap_or_default();
        values.sort_unstable();
        values
    }

    fn capture_with_layout(layout: Option<(u32, u32, Indirect2Dispatch)>) -> Capture {
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        let buffer = ObjectId::from_raw(7);
        capture.objects.insert(
            buffer,
            Some(0),
            "sbt".to_owned(),
            Object::Buffer(Buffer {
                size: 256,
                usage: 0,
                usage_flags2: false,
                flags: 0,
                sharing_mode: 0,
                queue_families: Vec::new(),
                external_handle_types: 0,
                device_address_alignment: None,

                memory: MemoryBinding::default(),

                memory_group: None,
                video_profiles: Vec::new(),
            }),
        );
        if let Some((recording, ordinal, layout)) = layout {
            capture
                .indirect2_layouts
                .insert((recording, ordinal), layout);
        }
        capture
    }

    fn empty_region() -> SbtRegion {
        SbtRegion {
            buffer: ObjectId::NONE,
            offset: 0,
            stride: 0,
            size: 0,
        }
    }

    fn layout() -> Indirect2Dispatch {
        Indirect2Dispatch {
            raygen: empty_region(),
            miss: empty_region(),
            hit: empty_region(),
            callable: empty_region(),
            ..Default::default()
        }
    }

    fn serialized_header(total: u64, deserialized: u64, marker: u64) -> Vec<u8> {
        let mut data = vec![0u8; 56];
        data[32..40].copy_from_slice(&total.to_le_bytes());
        data[40..48].copy_from_slice(&deserialized.to_le_bytes());
        data[48..56].copy_from_slice(&marker.to_le_bytes());
        data
    }

    fn handles(
        captured: &[u8],
        replay: &[u8],
        handle_size: usize,
    ) -> crate::object::RayTracingHandles {
        crate::object::RayTracingHandles {
            captured: captured.to_vec(),
            replay: replay.to_vec(),
            handle_size,
        }
    }

    fn capture_with_devices(entries: &[(ObjectId, u32)]) -> Capture {
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        for (id, device) in entries {
            capture.objects.insert(
                *id,
                Some(*device),
                String::new(),
                Object::AccelerationStructure(AccelerationStructure::default()),
            );
        }
        capture
    }

    fn snapshot(buffer: ObjectId, data: Vec<u8>) -> ContentSnapshot {
        ContentSnapshot {
            stage: ContentStage::Start,
            layouts: Vec::new(),
            content: Content::Buffer { buffer, data },
            completeness: Completeness::complete(),
        }
    }

    #[test]
    fn patch_apply_and_propagation_rewrite_values_and_copy_chains_with_fail_fast_errors() {
        let memory = ObjectId::from_raw(9);
        let positions = BTreeMap::from([(
            buffer(),
            vec![PatchPosition {
                offset: 0x10,
                kind: PatchKind::Address,
                node: 0,
            }],
        )]);
        let bindings = BTreeMap::from([(buffer(), (memory, 0x100))]);
        let spans =
            buffer_memory_spans(&positions, &bindings, &BTreeMap::from([(buffer(), 8usize)]));
        assert_eq!(
            spans.get(&memory),
            Some(&vec![Span {
                offset: 0x110,
                width: 8,
            }])
        );

        let tokens: BTreeMap<Vec<u8>, Vec<u8>> = BTreeMap::from([(vec![1u8; 8], vec![2u8; 8])]);
        let spaces = AddressSpace::default();
        let mut hit = vec![1u8; 8];
        apply(
            PatchPosition {
                offset: 0,
                kind: PatchKind::Handle,
                node: 0,
            },
            8,
            &tokens,
            &BTreeMap::new(),
            &spaces,
            0,
            &mut hit,
            buffer(),
        )
        .unwrap();
        assert_eq!(hit, vec![2u8; 8]);
        let mut empty = vec![0u8; 8];
        apply(
            PatchPosition {
                offset: 0,
                kind: PatchKind::Handle,
                node: 0,
            },
            8,
            &tokens,
            &BTreeMap::new(),
            &spaces,
            0,
            &mut empty,
            buffer(),
        )
        .unwrap();
        assert_eq!(empty, vec![0u8; 8]);
        let mut data = vec![9u8; 8];
        let result = apply(
            PatchPosition {
                offset: 0,
                kind: PatchKind::Handle,
                node: 0,
            },
            8,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &AddressSpace::default(),
            0,
            &mut data,
            buffer(),
        );
        assert!(matches!(result, Err(Error::UnsupportedCapture(_))));

        let references: BTreeMap<u64, u64> = BTreeMap::from([(0x1000u64, 0x9000u64)]);
        let mut hit = 0x1000u64.to_le_bytes().to_vec();
        apply(
            PatchPosition {
                offset: 0,
                kind: PatchKind::Reference,
                node: 0,
            },
            8,
            &BTreeMap::new(),
            &references,
            &AddressSpace::default(),
            0,
            &mut hit,
            buffer(),
        )
        .unwrap();
        assert_eq!(hit, 0x9000u64.to_le_bytes().to_vec());
        apply(
            PatchPosition {
                offset: 0,
                kind: PatchKind::Reference,
                node: 0,
            },
            8,
            &BTreeMap::new(),
            &references,
            &AddressSpace::default(),
            0,
            &mut hit,
            buffer(),
        )
        .unwrap();
        assert_eq!(hit, 0x9000u64.to_le_bytes().to_vec());
        let mut zero = vec![0u8; 8];
        apply(
            PatchPosition {
                offset: 0,
                kind: PatchKind::Reference,
                node: 0,
            },
            8,
            &BTreeMap::new(),
            &references,
            &AddressSpace::default(),
            0,
            &mut zero,
            buffer(),
        )
        .unwrap();
        assert_eq!(zero, vec![0u8; 8]);
        let mut alien = 0x2000u64.to_le_bytes().to_vec();
        let result = apply(
            PatchPosition {
                offset: 0,
                kind: PatchKind::Reference,
                node: 0,
            },
            8,
            &BTreeMap::new(),
            &references,
            &AddressSpace::default(),
            0,
            &mut alien,
            buffer(),
        );
        assert!(matches!(result, Err(Error::UnsupportedCapture(_))));

        let spaces = AddressSpace {
            captured: BTreeMap::from([(
                0,
                vec![CapturedRange {
                    base: 0x1000,
                    end: 0x2000,
                    buffer: buffer(),
                }],
            )]),
            replay: BTreeMap::from([(buffer(), 0x9000u64)]),
            replay_ranges: vec![(0x9000, 0xa000)],
            devices: BTreeMap::from([(buffer(), 0)]),
        };
        let mut hit = 0x1010u64.to_le_bytes().to_vec();
        apply(
            PatchPosition {
                offset: 0,
                kind: PatchKind::Address,
                node: 0,
            },
            8,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &spaces,
            0,
            &mut hit,
            buffer(),
        )
        .unwrap();
        assert_eq!(hit, 0x9010u64.to_le_bytes().to_vec());
        apply(
            PatchPosition {
                offset: 0,
                kind: PatchKind::Address,
                node: 0,
            },
            8,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &spaces,
            0,
            &mut hit,
            buffer(),
        )
        .unwrap();
        assert_eq!(hit, 0x9010u64.to_le_bytes().to_vec());
        let mut zero = vec![0u8; 8];
        apply(
            PatchPosition {
                offset: 0,
                kind: PatchKind::Address,
                node: 0,
            },
            8,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &spaces,
            0,
            &mut zero,
            buffer(),
        )
        .unwrap();
        assert_eq!(zero, vec![0u8; 8]);
        let mut alien = 0x5000u64.to_le_bytes().to_vec();
        let result = apply(
            PatchPosition {
                offset: 0,
                kind: PatchKind::Address,
                node: 0,
            },
            8,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &spaces,
            0,
            &mut alien,
            buffer(),
        );
        assert!(matches!(result, Err(Error::UnsupportedCapture(_))));

        let first = ObjectId::from_raw(7);
        let second = ObjectId::from_raw(8);
        let spaces = AddressSpace {
            captured: BTreeMap::from([
                (
                    0,
                    vec![CapturedRange {
                        base: 0x1000,
                        end: 0x2000,
                        buffer: first,
                    }],
                ),
                (
                    1,
                    vec![CapturedRange {
                        base: 0x1000,
                        end: 0x2000,
                        buffer: second,
                    }],
                ),
            ]),
            replay: BTreeMap::from([(first, 0x9000u64), (second, 0xa000u64)]),
            replay_ranges: vec![(0x9000, 0x9100), (0xa000, 0xa100)],
            devices: BTreeMap::from([(first, 0), (second, 1)]),
        };
        assert_eq!(spaces.locate(0x1010, 0), Some((first, 0x10)));
        assert_eq!(spaces.locate(0x1010, 1), Some((second, 0x10)));
        assert!(spaces.locate(0x1010, 2).is_none());
        assert!(spaces.locate(0x2000, 0).is_none());
        let mut on_first = 0x1010u64.to_le_bytes().to_vec();
        apply(
            PatchPosition {
                offset: 0,
                kind: PatchKind::Address,
                node: 0,
            },
            8,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &spaces,
            0,
            &mut on_first,
            first,
        )
        .unwrap();
        assert_eq!(on_first, 0x9010u64.to_le_bytes().to_vec());
        let mut on_second = 0x1010u64.to_le_bytes().to_vec();
        apply(
            PatchPosition {
                offset: 0,
                kind: PatchKind::Address,
                node: 0,
            },
            8,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &spaces,
            0,
            &mut on_second,
            second,
        )
        .unwrap();
        assert_eq!(on_second, 0xa010u64.to_le_bytes().to_vec());

        let mut positions: BTreeMap<ObjectId, Vec<PatchPosition>> = BTreeMap::from([(
            ObjectId::from_raw(3),
            vec![PatchPosition {
                offset: 16,
                kind: PatchKind::Handle,
                node: 0,
            }],
        )]);
        let edges = vec![
            edge(2, 3, 100, 0, 64),
            edge(1, 2, 0, 116, 8),
            edge(4, 1, 40, 500, 64),
        ];
        propagate_positions(&edges, &mut positions).unwrap();
        assert_eq!(offsets(&positions, 2), vec![116]);
        assert_eq!(offsets(&positions, 1), vec![0]);
        assert!(offsets(&positions, 4).is_empty());

        let mut positions: BTreeMap<ObjectId, Vec<PatchPosition>> = BTreeMap::from([(
            ObjectId::from_raw(1),
            vec![PatchPosition {
                offset: 8,
                kind: PatchKind::Reference,
                node: 0,
            }],
        )]);
        let edges = vec![edge(2, 1, 0, 0, 64), edge(1, 2, 8, 0, 64)];
        propagate_positions(&edges, &mut positions).unwrap();
        assert_eq!(offsets(&positions, 2), vec![8, 16, 24, 32, 40, 48, 56]);
        assert_eq!(offsets(&positions, 1), vec![8, 16, 24, 32, 40, 48, 56, 64]);

        let mut positions: BTreeMap<ObjectId, Vec<PatchPosition>> = BTreeMap::from([(
            ObjectId::from_raw(2),
            vec![PatchPosition {
                offset: 8,
                kind: PatchKind::Address,
                node: 0,
            }],
        )]);
        let edges = vec![edge(1, 2, u64::MAX, 0, 16)];
        let result = propagate_positions(&edges, &mut positions);
        assert!(matches!(result, Err(Error::UnsupportedCapture(_))));
    }

    #[test]
    fn ray_tracing_relocation_declares_indirect2_generated_and_serialized_addresses() {
        let capture = capture_with_layout(Some((1, 0, layout())));
        let command = Command::TraceRaysIndirect2 {
            dispatch: BufferSlice {
                buffer: ObjectId::from_raw(7),
                offset: 100,
            },
        };
        let mut memory = VirtualMemory::new(&capture, 0);
        let mut positions = BTreeMap::new();
        declare_positions(
            &capture,
            1,
            0,
            &command,
            &FrameScan::default(),
            &mut memory,
            &AddressSpace::default(),
            &BTreeMap::new(),
            &BTreeMap::new(),
            None,
            None,
            &mut positions,
        )
        .unwrap();
        let entries = positions
            .get(&ObjectId::from_raw(7))
            .expect("indirect2 addresses");
        let offsets: Vec<u64> = entries.iter().map(|position| position.offset).collect();
        assert_eq!(offsets, vec![100, 116, 140, 164]);
        assert!(
            entries
                .iter()
                .all(|position| matches!(position.kind, PatchKind::Address))
        );
        let capture = capture_with_layout(None);
        let mut positions = BTreeMap::new();
        let result = declare_positions(
            &capture,
            1,
            0,
            &command,
            &FrameScan::default(),
            &mut memory,
            &AddressSpace::default(),
            &BTreeMap::new(),
            &BTreeMap::new(),
            None,
            None,
            &mut positions,
        );
        assert!(matches!(result, Err(Error::UnsupportedCapture(_))));

        use lampas_model::vulkan::indirect::{
            LAYOUT_NV_INDEXED_SEQUENCES, NvGeneratedCommandsInfo, NvIndirectCommandsLayout,
            NvIndirectCommandsToken, TOKEN_NV_DRAW_INDEXED, TOKEN_NV_INDEX_BUFFER,
            TOKEN_NV_VERTEX_BUFFER,
        };
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        let stream = ObjectId::from_raw(7);
        capture.objects.insert(
            stream,
            Some(0),
            "stream".to_owned(),
            Object::Buffer(Buffer {
                size: 256,
                usage: 0,
                usage_flags2: false,
                flags: 0,
                sharing_mode: 0,
                queue_families: Vec::new(),
                external_handle_types: 0,
                device_address_alignment: None,

                memory: MemoryBinding::default(),

                memory_group: None,
                video_profiles: Vec::new(),
            }),
        );
        let token = |kind| NvIndirectCommandsToken {
            kind,
            stream: 0,
            offset: match kind {
                TOKEN_NV_VERTEX_BUFFER => 0,
                TOKEN_NV_INDEX_BUFFER => 16,
                _ => 32,
            },
            vertex_binding_unit: 0,
            vertex_dynamic_stride: false,
            push_constant: None,
            indirect_state_flags: 0,
            index_types: Vec::new(),
            index_type_values: Vec::new(),
        };
        let layout_id = ObjectId::from_raw(8);
        capture.objects.insert(
            layout_id,
            Some(0),
            "layout".to_owned(),
            Object::IndirectCommandsLayoutNv(NvIndirectCommandsLayout {
                flags: LAYOUT_NV_INDEXED_SEQUENCES,
                bind_point: 0,
                stream_strides: vec![64],
                tokens: vec![
                    token(TOKEN_NV_VERTEX_BUFFER),
                    token(TOKEN_NV_INDEX_BUFFER),
                    token(TOKEN_NV_DRAW_INDEXED),
                ],
            }),
        );
        let info = lampas_model::vulkan::GeneratedCommandsInfo::Nv(NvGeneratedCommandsInfo {
            bind_point: 0,
            pipeline: ObjectId::NONE,
            layout: layout_id,
            streams: vec![BufferSlice {
                buffer: stream,
                offset: 0,
            }],
            sequences_count: 2,
            preprocess: BufferSlice {
                buffer: ObjectId::NONE,
                offset: 0,
            },
            preprocess_size: 0,
            count_buffer: None,
            index_buffer: Some(BufferSlice {
                buffer: ObjectId::from_raw(9),
                offset: 0,
            }),
            is_preprocessed: false,
        });
        let mut positions = BTreeMap::new();
        dgc_positions(&capture, &info, &mut positions).unwrap();
        let entries = positions.get(&stream).expect("stream addresses");
        let mut offsets: Vec<u64> = entries.iter().map(|entry| entry.offset).collect();
        offsets.sort_unstable();
        assert_eq!(offsets, vec![0, 16, 64, 80]);
        assert!(
            entries
                .iter()
                .all(|entry| matches!(entry.kind, PatchKind::Address))
        );

        let mut data = serialized_header(72, 4096, 2);
        data.extend_from_slice(&0x1000u64.to_le_bytes());
        data.extend_from_slice(&0x2000u64.to_le_bytes());
        let positions = serialized_positions(&data, 0, ACCELERATION_STRUCTURE_TOP_LEVEL).unwrap();
        assert_eq!(positions.len(), 2);
        assert_eq!(positions[0].offset, 56);
        assert_eq!(positions[1].offset, 64);
        assert!(
            positions
                .iter()
                .all(|position| matches!(position.kind, PatchKind::Reference))
        );
        let mid = serialized_positions(&data, 0, ACCELERATION_STRUCTURE_MID_LEVEL).unwrap();
        assert_eq!(mid.len(), 2);
        assert_eq!(mid[0].offset, 56);
        assert_eq!(mid[1].offset, 64);
        assert!(
            mid.iter()
                .all(|position| matches!(position.kind, PatchKind::Reference))
        );
        let mut data = vec![0u8; 16];
        data.extend_from_slice(&serialized_header(88, 4096, 0xFFFF_FFFF_0000_0001));
        data.extend_from_slice(&SERIALIZED_BLOCK_OPACITY_MICROMAP.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(&2u64.to_le_bytes());
        data.extend_from_slice(&0x3000u64.to_le_bytes());
        data.extend_from_slice(&0x4000u64.to_le_bytes());
        let positions =
            serialized_positions(&data, 16, ACCELERATION_STRUCTURE_BOTTOM_LEVEL).unwrap();
        assert_eq!(positions.len(), 2);
        assert_eq!(positions[0].offset, 88);
        assert_eq!(positions[1].offset, 96);
        assert!(
            positions
                .iter()
                .all(|position| matches!(position.kind, PatchKind::Address))
        );
        let data = vec![0u8; 128];
        assert!(
            serialized_positions(&data, 0, ACCELERATION_STRUCTURE_TOP_LEVEL)
                .unwrap()
                .is_empty()
        );
        assert!(
            serialized_positions(&data, 0, ACCELERATION_STRUCTURE_BOTTOM_LEVEL)
                .unwrap()
                .is_empty()
        );
        let mut data = serialized_header(72, 4096, 0xFFFF_FFFF_0000_0001);
        data.extend_from_slice(&7u32.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(&0u64.to_le_bytes());
        let result = serialized_positions(&data, 0, ACCELERATION_STRUCTURE_BOTTOM_LEVEL);
        assert!(matches!(result, Err(Error::UnsupportedCapture(_))));
    }

    #[test]
    fn ray_tracing_handle_tables_and_shader_records_partition_relocation_by_device() {
        let first = ObjectId::from_raw(1);
        let second = ObjectId::from_raw(2);
        let capture = capture_with_devices(&[(first, 0), (second, 1)]);
        let tables = HashMap::from([
            (first, handles(&[1, 2, 3, 4], &[9, 9, 9, 9], 4)),
            (second, handles(&[1, 2, 3, 4], &[8, 8, 8, 8], 4)),
        ]);
        let built = build_handle_tables(&capture, &tables).unwrap();
        assert_eq!(built[&0].tokens[&vec![1, 2, 3, 4]], vec![9, 9, 9, 9]);
        assert_eq!(built[&1].tokens[&vec![1, 2, 3, 4]], vec![8, 8, 8, 8]);

        let capture = capture_with_devices(&[(first, 0), (second, 0)]);
        let tables = HashMap::from([
            (first, handles(&[1, 2], &[9, 9], 2)),
            (second, handles(&[1, 2], &[8, 8], 2)),
        ]);
        let error = build_handle_tables(&capture, &tables).unwrap_err();
        assert!(
            matches!(error, Error::UnsupportedCapture(message) if message.contains("identical handle bytes"))
        );
        let capture = capture_with_devices(&[(first, 0), (second, 1)]);
        let tables = HashMap::from([
            (first, handles(&[1, 2, 3, 4], &[5, 6, 7, 8], 4)),
            (second, handles(&[1, 2], &[3, 4], 2)),
        ]);
        let built = build_handle_tables(&capture, &tables).unwrap();
        assert_eq!(built[&0].handle_size, 4);
        assert_eq!(built[&1].handle_size, 2);
        let capture = capture_with_devices(&[(first, 0), (second, 0)]);
        let tables = HashMap::from([
            (first, handles(&[1, 2, 3, 4], &[5, 6, 7, 8], 4)),
            (second, handles(&[1, 2], &[3, 4], 2)),
        ]);
        let error = build_handle_tables(&capture, &tables).unwrap_err();
        assert!(
            matches!(error, Error::UnsupportedCapture(message) if message.contains("shader group handles"))
        );

        let buffer_a = ObjectId::from_raw(10);
        let buffer_b = ObjectId::from_raw(11);
        let mut addresses = AddressSpace::default();
        addresses.devices.insert(buffer_a, 0);
        addresses.devices.insert(buffer_b, 1);
        let mut patcher = Patcher {
            handle_tables: BTreeMap::from([
                (
                    0,
                    HandleTable {
                        handle_size: 4,
                        tokens: BTreeMap::from([(vec![1, 2, 3, 4], vec![9, 9, 9, 9])]),
                    },
                ),
                (
                    1,
                    HandleTable {
                        handle_size: 4,
                        tokens: BTreeMap::from([(vec![1, 2, 3, 4], vec![8, 8, 8, 8])]),
                    },
                ),
            ]),
            positions: BTreeMap::from([
                (
                    buffer_a,
                    vec![PatchPosition {
                        offset: 0,
                        kind: PatchKind::Handle,
                        node: 0,
                    }],
                ),
                (
                    buffer_b,
                    vec![PatchPosition {
                        offset: 0,
                        kind: PatchKind::Handle,
                        node: 0,
                    }],
                ),
            ]),
            references: BTreeMap::new(),
            addresses,
            spans: BTreeMap::new(),
            bindings: BTreeMap::new(),
            host_write_originals: BTreeMap::new(),
        };
        let mut data_a = vec![1u8, 2, 3, 4];
        let mut data_b = vec![1u8, 2, 3, 4];
        patcher.patch(buffer_a, 0, &mut data_a).unwrap();
        patcher.patch(buffer_b, 0, &mut data_b).unwrap();
        assert_eq!(data_a, vec![9, 9, 9, 9]);
        assert_eq!(data_b, vec![8, 8, 8, 8]);

        let sbt = ObjectId::from_raw(7);
        let target = ObjectId::from_raw(9);
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        capture.objects.insert(
            sbt,
            Some(0),
            "sbt".to_owned(),
            Object::Buffer(Buffer {
                size: 256,
                usage: 0,
                usage_flags2: false,
                flags: 0,
                sharing_mode: 0,
                queue_families: Vec::new(),
                external_handle_types: 0,
                device_address_alignment: None,

                memory: MemoryBinding::default(),

                memory_group: None,
                video_profiles: Vec::new(),
            }),
        );
        let mut data = vec![0u8; 64];
        data[0..8].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        data[8..16].copy_from_slice(&0x1010u64.to_le_bytes());
        data[16..24].copy_from_slice(&0x7000u64.to_le_bytes());
        data[24..32].copy_from_slice(&12345u64.to_le_bytes());
        let mut content = ResourceContent::default();
        content.insert(snapshot(sbt, data.clone()));
        capture.contents.insert((0, sbt), content);
        let mut addresses = AddressSpace::default();
        addresses.devices.insert(sbt, 0);
        addresses.devices.insert(target, 0);
        addresses.captured.insert(
            0,
            vec![CapturedRange {
                base: 0x1000,
                end: 0x1100,
                buffer: target,
            }],
        );
        addresses.replay.insert(target, 0x9000);
        addresses.replay_ranges.push((0x9000, 0x9100));
        let references = BTreeMap::from([(0x7000u64, 0xa000u64)]);
        let handle_tables = BTreeMap::from([(
            0usize,
            HandleTable {
                handle_size: 8,
                tokens: BTreeMap::from([(vec![1, 2, 3, 4, 5, 6, 7, 8], vec![8; 8])]),
            },
        )]);
        let region = SbtRegion {
            buffer: sbt,
            offset: 0,
            stride: 32,
            size: 32,
        };
        let mut memory = VirtualMemory::new(&capture, 0);
        let mut positions = BTreeMap::new();
        table_positions(
            &capture,
            &region,
            &mut memory,
            &addresses,
            &handle_tables,
            &references,
            &mut positions,
        )
        .unwrap();
        let entries = positions.get(&sbt).unwrap();
        assert!(
            entries
                .iter()
                .any(|entry| { entry.offset == 0 && matches!(entry.kind, PatchKind::Handle) })
        );
        assert_eq!(
            entries
                .iter()
                .filter(|entry| matches!(entry.kind, PatchKind::Address))
                .map(|entry| entry.offset)
                .collect::<Vec<_>>(),
            vec![8, 16]
        );
        let mut patched = data;
        for entry in entries {
            apply(
                *entry,
                8,
                &handle_tables[&0].tokens,
                &references,
                &addresses,
                0,
                &mut patched,
                sbt,
            )
            .unwrap();
        }
        assert_eq!(&patched[0..8], &[8; 8]);
        assert_eq!(
            u64::from_le_bytes(patched[8..16].try_into().unwrap()),
            0x9010
        );
        assert_eq!(
            u64::from_le_bytes(patched[16..24].try_into().unwrap()),
            0xa000
        );
        assert_eq!(
            u64::from_le_bytes(patched[24..32].try_into().unwrap()),
            12345
        );
    }

    #[test]
    fn reference_patch_relocates_cluster_storage_addresses_and_rejects_unknown_ones() {
        let storage = ObjectId::from_raw(7);
        let spaces = AddressSpace {
            captured: BTreeMap::from([(
                0,
                vec![CapturedRange {
                    base: 0x1000,
                    end: 0x2000,
                    buffer: storage,
                }],
            )]),
            replay: BTreeMap::from([(storage, 0x9000u64)]),
            replay_ranges: vec![(0x9000, 0xa000)],
            devices: BTreeMap::from([(storage, 0)]),
        };
        let mut cluster = 0x1100u64.to_le_bytes().to_vec();
        apply(
            PatchPosition {
                offset: 0,
                kind: PatchKind::Reference,
                node: 0,
            },
            8,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &spaces,
            0,
            &mut cluster,
            storage,
        )
        .unwrap();
        assert_eq!(cluster, 0x9100u64.to_le_bytes().to_vec());
        let mut alien = 0x3000u64.to_le_bytes().to_vec();
        let result = apply(
            PatchPosition {
                offset: 0,
                kind: PatchKind::Reference,
                node: 0,
            },
            8,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &spaces,
            0,
            &mut alien,
            storage,
        );
        assert!(matches!(result, Err(Error::UnsupportedCapture(_))));
    }

    #[test]
    fn execution_graph_indirect_patches_relocate_node_indices_and_payload_addresses() {
        let infos = ObjectId::from_raw(20);
        let payload = ObjectId::from_raw(21);
        let count_info = ObjectId::from_raw(22);
        let pipeline = ObjectId::from_raw(30);
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        for (id, size) in [(infos, 128u64), (payload, 64), (count_info, 128)] {
            capture.objects.insert(
                id,
                Some(0),
                String::new(),
                Object::Buffer(Buffer {
                    size,
                    usage: 0,
                    usage_flags2: false,
                    flags: 0,
                    sharing_mode: 0,
                    queue_families: Vec::new(),
                    external_handle_types: 0,
                    device_address_alignment: None,

                    memory: MemoryBinding::default(),

                    memory_group: None,
                    video_profiles: Vec::new(),
                }),
            );
        }
        let mut infos_data = vec![0u8; 128];
        infos_data[8..12].copy_from_slice(&100u32.to_le_bytes());
        infos_data[12..16].copy_from_slice(&1u32.to_le_bytes());
        infos_data[16..24].copy_from_slice(&0x1000u64.to_le_bytes());
        infos_data[24..32].copy_from_slice(&16u64.to_le_bytes());
        let mut payload_data = vec![0u8; 64];
        payload_data[0..8].copy_from_slice(&0x1008u64.to_le_bytes());
        payload_data[8..16].copy_from_slice(&123u64.to_le_bytes());
        let mut count_data = vec![0u8; 128];
        count_data[4..8].copy_from_slice(&1u32.to_le_bytes());
        count_data[12..20].copy_from_slice(&0x2008u64.to_le_bytes());
        count_data[20..28].copy_from_slice(&32u64.to_le_bytes());
        for (id, data) in [
            (infos, infos_data.clone()),
            (payload, payload_data.clone()),
            (count_info, count_data.clone()),
        ] {
            let mut content = ResourceContent::default();
            content.insert(snapshot(id, data));
            capture.contents.insert((0, id), content);
        }
        let spaces = AddressSpace {
            captured: BTreeMap::from([(
                0,
                vec![
                    CapturedRange {
                        base: 0x1000,
                        end: 0x1040,
                        buffer: payload,
                    },
                    CapturedRange {
                        base: 0x2000,
                        end: 0x2080,
                        buffer: infos,
                    },
                    CapturedRange {
                        base: 0x3000,
                        end: 0x3080,
                        buffer: count_info,
                    },
                ],
            )]),
            replay: BTreeMap::from([
                (infos, 0x9000u64),
                (payload, 0xa000u64),
                (count_info, 0xb000u64),
            ]),
            replay_ranges: vec![(0x9000, 0x9080), (0xa000, 0xa040), (0xb000, 0xb080)],
            devices: BTreeMap::from([(infos, 0), (payload, 0), (count_info, 0)]),
        };
        let nodes = HashMap::from([(pipeline, HashMap::from([(100u32, 7u32)]))]);
        let empty_tables = BTreeMap::new();
        let empty_references = BTreeMap::new();
        let command = Command::DispatchGraphIndirect {
            scratch: BufferSlice {
                buffer: ObjectId::NONE,
                offset: 0,
            },
            scratch_size: 0,
            count: 1,
            infos: BufferSlice {
                buffer: infos,
                offset: 8,
            },
            stride: 32,
        };
        let mut positions = BTreeMap::new();
        declare_positions(
            &capture,
            1,
            0,
            &command,
            &FrameScan::default(),
            &mut VirtualMemory::new(&capture, 0),
            &spaces,
            &empty_tables,
            &empty_references,
            Some(&nodes),
            Some(pipeline),
            &mut positions,
        )
        .unwrap();
        let info_positions = positions.get(&infos).unwrap();
        assert_eq!(
            info_positions
                .iter()
                .map(|position| (position.offset, position.kind, position.node))
                .collect::<Vec<_>>(),
            vec![(8, PatchKind::NodeIndex, 7), (16, PatchKind::Address, 0)]
        );
        let payload_positions = positions.get(&payload).unwrap();
        assert_eq!(
            payload_positions
                .iter()
                .map(|position| (position.offset, position.kind))
                .collect::<Vec<_>>(),
            vec![
                (0, PatchKind::AddressOptional),
                (8, PatchKind::AddressOptional)
            ]
        );
        let empty = BTreeMap::new();
        let mut patched_infos = infos_data.clone();
        for position in info_positions {
            apply(
                *position,
                0,
                &empty,
                &empty_references,
                &spaces,
                0,
                &mut patched_infos,
                infos,
            )
            .unwrap();
        }
        assert_eq!(
            u32::from_le_bytes(patched_infos[8..12].try_into().unwrap()),
            7
        );
        assert_eq!(
            u64::from_le_bytes(patched_infos[16..24].try_into().unwrap()),
            0xa000
        );
        let mut patched_payload = payload_data.clone();
        for position in payload_positions {
            apply(
                *position,
                0,
                &empty,
                &empty_references,
                &spaces,
                0,
                &mut patched_payload,
                payload,
            )
            .unwrap();
        }
        assert_eq!(
            u64::from_le_bytes(patched_payload[0..8].try_into().unwrap()),
            0xa008
        );
        assert_eq!(
            u64::from_le_bytes(patched_payload[8..16].try_into().unwrap()),
            123
        );

        let command = Command::DispatchGraphIndirectCount {
            scratch: BufferSlice {
                buffer: ObjectId::NONE,
                offset: 0,
            },
            scratch_size: 0,
            count_info: BufferSlice {
                buffer: count_info,
                offset: 4,
            },
        };
        let mut positions = BTreeMap::new();
        declare_positions(
            &capture,
            1,
            0,
            &command,
            &FrameScan::default(),
            &mut VirtualMemory::new(&capture, 0),
            &spaces,
            &empty_tables,
            &empty_references,
            Some(&nodes),
            Some(pipeline),
            &mut positions,
        )
        .unwrap();
        let count_positions = positions.get(&count_info).unwrap();
        assert_eq!(
            count_positions
                .iter()
                .map(|position| (position.offset, position.kind))
                .collect::<Vec<_>>(),
            vec![(12, PatchKind::Address)]
        );
        let mut patched_count = count_data.clone();
        for position in count_positions {
            apply(
                *position,
                0,
                &empty,
                &empty_references,
                &spaces,
                0,
                &mut patched_count,
                count_info,
            )
            .unwrap();
        }
        assert_eq!(
            u64::from_le_bytes(patched_count[12..20].try_into().unwrap()),
            0x9008
        );
        assert!(positions.contains_key(&infos));
        assert!(positions.contains_key(&payload));
    }

    #[test]
    fn host_write_patching_expands_straddling_reference_and_handle_fields() {
        let buffer = buffer();
        let positions = BTreeMap::from([(
            buffer,
            vec![
                PatchPosition {
                    offset: 56,
                    kind: PatchKind::Reference,
                    node: 0,
                },
                PatchPosition {
                    offset: 128,
                    kind: PatchKind::Handle,
                    node: 0,
                },
            ],
        )]);
        let handle = vec![1u8; 32];
        let replacement = vec![2u8; 32];
        let mut addresses = AddressSpace::default();
        addresses.devices.insert(buffer, 0);
        let originals = BTreeMap::from([
            ((1u64, buffer, 56u64), (0x1000u64).to_le_bytes().to_vec()),
            ((2u64, buffer, 128u64), handle.clone()),
        ]);
        let patcher = Patcher {
            handle_tables: BTreeMap::from([(
                0,
                HandleTable {
                    handle_size: 32,
                    tokens: BTreeMap::from([(handle.clone(), replacement.clone())]),
                },
            )]),
            positions,
            references: BTreeMap::from([(0x1000u64, 0x9000u64)]),
            addresses,
            spans: BTreeMap::new(),
            bindings: BTreeMap::new(),
            host_write_originals: originals,
        };
        let mut reference_write = HostWrite {
            sequence: 1,
            frame_index: 0,
            resource: buffer,
            offset: 2,
            memory: ObjectId::NONE,
            memory_offset: 0,
            data: vec![0u8; 58],
        };
        reference_write.data[54..58].copy_from_slice(&0x1000u64.to_le_bytes()[..4]);
        let (offset, data) = patcher.patched_host_write(&reference_write).unwrap();
        assert_eq!(offset, 2);
        assert_eq!(data.len(), 62);
        assert_eq!(&data[54..62], &0x9000u64.to_le_bytes());

        let mut handle_write = HostWrite {
            sequence: 2,
            frame_index: 0,
            resource: buffer,
            offset: 0,
            memory: ObjectId::NONE,
            memory_offset: 0,
            data: vec![0u8; 135],
        };
        handle_write.data[128..135].copy_from_slice(&handle[..7]);
        let (offset, data) = patcher.patched_host_write(&handle_write).unwrap();
        assert_eq!(offset, 0);
        assert_eq!(data.len(), 160);
        assert_eq!(&data[128..160], replacement.as_slice());

        let missing = HostWrite {
            sequence: 3,
            frame_index: 0,
            resource: buffer,
            offset: 2,
            memory: ObjectId::NONE,
            memory_offset: 0,
            data: vec![0u8; 58],
        };
        assert!(matches!(
            patcher.patched_host_write(&missing),
            Err(Error::UnsupportedCapture(_))
        ));
    }

    #[test]
    fn host_write_originals_follow_partial_writes_in_sequence() {
        let buffer = ObjectId::from_raw(42);
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        capture.objects.insert(
            buffer,
            Some(0),
            String::new(),
            Object::Buffer(Buffer {
                size: 64,
                usage: 0,
                usage_flags2: false,
                flags: 0,
                sharing_mode: 0,
                queue_families: Vec::new(),
                external_handle_types: 0,
                device_address_alignment: None,
                memory: MemoryBinding::default(),
                memory_group: None,
                video_profiles: Vec::new(),
            }),
        );
        let mut content_data = vec![0u8; 64];
        content_data[56..64].copy_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());
        let mut content = ResourceContent::default();
        content.insert(ContentSnapshot {
            stage: ContentStage::Start,
            layouts: Vec::new(),
            content: Content::Buffer {
                buffer,
                data: content_data,
            },
            completeness: Completeness::complete(),
        });
        capture.contents.insert((0, buffer), content);
        capture.frame_ops.push(FrameOp::HostWrite(HostWrite {
            sequence: 5,
            frame_index: 0,
            resource: buffer,
            offset: 58,
            memory: ObjectId::NONE,
            memory_offset: 0,
            data: vec![0xaa, 0xbb],
        }));
        capture.frame_ops.push(FrameOp::HostWrite(HostWrite {
            sequence: 6,
            frame_index: 0,
            resource: buffer,
            offset: 56,
            memory: ObjectId::NONE,
            memory_offset: 0,
            data: vec![1, 2, 3, 4, 5, 6],
        }));
        let positions = BTreeMap::from([(
            buffer,
            vec![PatchPosition {
                offset: 56,
                kind: PatchKind::Reference,
                node: 0,
            }],
        )]);
        let originals = collect_host_write_originals(
            &capture,
            0,
            &positions,
            &BTreeMap::new(),
            &BTreeMap::new(),
        )
        .unwrap();
        assert_eq!(
            originals.get(&(5, buffer, 56)).unwrap(),
            &vec![0x88, 0x77, 0xaa, 0xbb, 0x44, 0x33, 0x22, 0x11]
        );
        assert_eq!(
            originals.get(&(6, buffer, 56)).unwrap(),
            &vec![1, 2, 3, 4, 5, 6, 0x22, 0x11]
        );
    }
}
