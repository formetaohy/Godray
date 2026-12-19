use std::collections::{BTreeMap, BTreeSet};

use ash::vk;
use lampas_core::ObjectId;
use lampas_image::{AspectLayout, ImageAspect, SubresourceGeometry};
use lampas_model::vulkan::layout::{REMAINING_ARRAY_LAYERS, REMAINING_MIP_LEVELS, aspect_flag};
use lampas_model::vulkan::{Content, ContentLayer, ContentSnapshot, LayoutRange, SubresourceRange};

use crate::context::Context;
use crate::error::{Error, check};
use crate::object::Scene;
use crate::patch::Patcher;

const ALIGNMENT: u64 = 16;
const STAGING_CHUNK_BYTES: u64 = 64 << 20;

enum Job {
    Buffer {
        buffer: ObjectId,
        offset: u64,
        size: u64,
    },
    Image {
        image: ObjectId,
        aspect: ImageAspect,
        layer_index: usize,
        mip_level: u32,
        array_layer: u32,
        data_offset: u64,
        data_size: u64,
        offset: [u32; 3],
        extent: [u32; 3],
        row_length: u32,
    },
    Memory {
        memory: ObjectId,
        range: usize,
        memory_offset: u64,
        size: u64,
    },
}

impl Job {
    fn object(&self) -> ObjectId {
        match self {
            Self::Buffer { buffer, .. } => *buffer,
            Self::Image { image, .. } => *image,
            Self::Memory { memory, .. } => *memory,
        }
    }
}

struct Chunk {
    realm: usize,
    jobs: Vec<(Job, u64)>,
    bytes: u64,
}

impl Chunk {
    fn new() -> Self {
        Self {
            realm: 0,
            jobs: Vec::new(),
            bytes: 0,
        }
    }

    fn push(&mut self, job: Job, size: u64) {
        let offset = self.bytes;
        self.jobs.push((job, offset));
        self.bytes = align(offset + size);
    }

    fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }
}

struct Plan {
    chunks: Vec<Chunk>,
    remaining_layers: BTreeMap<ObjectId, usize>,
    layouts: BTreeMap<ObjectId, Vec<LayoutRange>>,
}

#[derive(Clone, Debug, Default)]
pub struct ContentStats {
    pub bytes: BTreeMap<usize, u64>,
}

impl ContentStats {
    pub fn account(&mut self, realm: usize, bytes: u64) {
        self.bytes
            .entry(realm)
            .and_modify(|total| *total = total.saturating_add(bytes))
            .or_insert(bytes);
    }

    pub fn total(&self) -> u64 {
        self.bytes.values().copied().sum()
    }

    pub fn realms(&self) -> usize {
        self.bytes.len()
    }
}

#[derive(Clone, Debug, Default)]
pub struct DeferredStartContents {
    pub by_sequence: BTreeMap<u64, BTreeSet<ObjectId>>,
    pub ids: BTreeSet<ObjectId>,
}

impl DeferredStartContents {
    pub fn due(&self, sequence: u64) -> BTreeSet<ObjectId> {
        self.by_sequence
            .range(..=sequence)
            .flat_map(|(_, ids)| ids.iter().copied())
            .collect()
    }

    pub fn remove(&mut self, ids: &BTreeSet<ObjectId>) {
        for id in ids {
            self.ids.remove(id);
        }
        self.by_sequence.retain(|_, pending| {
            pending.retain(|id| !ids.contains(id));
            !pending.is_empty()
        });
    }
}

pub fn schedule_start_contents(
    capture: &lampas_frame::Capture,
    frame: u32,
    model: &lampas_frame::Frame,
) -> DeferredStartContents {
    let mut first_use: BTreeMap<ObjectId, u64> = BTreeMap::new();
    let mut record = |id: ObjectId, sequence: u64| {
        if id.is_none() {
            return;
        }
        first_use
            .entry(id)
            .and_modify(|current| *current = (*current).min(sequence))
            .or_insert(sequence);
    };
    for event in &model.events {
        if event.kind == lampas_frame::EventKind::Snapshot
            || event.queue == lampas_frame::HOST_QUEUE
        {
            continue;
        }
        for edge in &event.edges {
            record(edge.resource, event.submission);
        }
        for attachment in &event.attachments {
            record(attachment.image, event.submission);
        }
        if let Some(target) = event.depth_target {
            record(target, event.submission);
        }
        for target in &event.targets {
            record(*target, event.submission);
        }
    }
    let mut entries: Vec<(ObjectId, u64, ObjectId, u64, u64)> = Vec::new();
    for entry in capture.objects.iter() {
        let Some(content) = capture.resource_content(frame, entry.id) else {
            continue;
        };
        let Some(start) = content.start.as_ref() else {
            continue;
        };
        if !start.is_complete() {
            continue;
        }
        let Some(binding) = entry.object.memory() else {
            continue;
        };
        let Some(memory) = binding.memory else {
            continue;
        };
        if binding.size == 0 {
            continue;
        }
        let use_sequence = first_use.get(&entry.id).copied().unwrap_or(0);
        entries.push((
            entry.id,
            use_sequence,
            memory,
            binding.offset,
            binding.offset.saturating_add(binding.size),
        ));
    }
    defer_aliased_start_contents(entries)
}

fn defer_aliased_start_contents(
    mut entries: Vec<(ObjectId, u64, ObjectId, u64, u64)>,
) -> DeferredStartContents {
    entries.sort_by_key(|(id, sequence, ..)| (*sequence, *id));
    let mut accepted: BTreeMap<ObjectId, Vec<(u64, u64)>> = BTreeMap::new();
    let mut deferred = DeferredStartContents::default();
    for (id, sequence, memory, start, end) in entries {
        let ranges = accepted.entry(memory).or_default();
        let overlaps = ranges
            .iter()
            .any(|(other_start, other_end)| start < *other_end && *other_start < end);
        ranges.push((start, end));
        if overlaps {
            deferred.ids.insert(id);
            deferred.by_sequence.entry(sequence).or_default().insert(id);
        }
    }
    deferred
}

pub fn upload(
    scene: &mut Scene,
    federation: &crate::federation::Federation,
    capture: &lampas_frame::Capture,
    frame: u32,
    warnings: &mut Vec<String>,
    patcher: &mut Patcher,
    deferred: &DeferredStartContents,
) -> Result<
    (
        Vec<Option<crate::transfer::Transfer>>,
        crate::multisample::MultisampleStats,
        ContentStats,
    ),
    Error,
> {
    let mut contents = std::mem::take(&mut scene.start_contents);
    for (id, snapshot) in contents.iter_mut() {
        if scene.emulated_image(*id).is_some() {
            *snapshot = scene.convert_content(*id, snapshot)?;
        }
    }
    let mut transfers: Vec<Option<crate::transfer::Transfer>> =
        (0..federation.realms.len()).map(|_| None).collect();
    let mut stats = ContentStats::default();
    let multisample = upload_plan(
        scene,
        federation,
        capture,
        frame,
        warnings,
        patcher,
        &mut transfers,
        &mut stats,
        &contents,
        &deferred.ids,
    )?;
    scene.start_contents = contents;
    Ok((transfers, multisample, stats))
}

pub fn upload_deferred(
    scene: &mut Scene,
    federation: &crate::federation::Federation,
    capture: &lampas_frame::Capture,
    frame: u32,
    warnings: &mut Vec<String>,
    patcher: &mut Patcher,
    transfers: &mut Vec<Option<crate::transfer::Transfer>>,
    stats: &mut ContentStats,
    ids: &BTreeSet<ObjectId>,
) -> Result<crate::multisample::MultisampleStats, Error> {
    let contents: BTreeMap<ObjectId, ContentSnapshot> = scene
        .start_contents
        .iter()
        .filter(|(id, _)| ids.contains(id))
        .map(|(id, snapshot)| (*id, snapshot.clone()))
        .collect();
    if contents.is_empty() {
        return Ok(crate::multisample::MultisampleStats::default());
    }
    upload_plan(
        scene,
        federation,
        capture,
        frame,
        warnings,
        patcher,
        transfers,
        stats,
        &contents,
        &BTreeSet::new(),
    )
}

fn upload_plan(
    scene: &mut Scene,
    federation: &crate::federation::Federation,
    capture: &lampas_frame::Capture,
    frame: u32,
    warnings: &mut Vec<String>,
    patcher: &mut Patcher,
    transfers: &mut Vec<Option<crate::transfer::Transfer>>,
    stats: &mut ContentStats,
    contents: &BTreeMap<ObjectId, ContentSnapshot>,
    excluded: &BTreeSet<ObjectId>,
) -> Result<crate::multisample::MultisampleStats, Error> {
    if transfers.len() < federation.realms.len() {
        transfers.resize_with(federation.realms.len(), || None);
    }
    let multisample = crate::multisample::restore_multisampled(
        scene, federation, capture, frame, contents, warnings, transfers, excluded,
    )?;
    let mut plan = Plan::build(scene, contents, warnings, excluded)?;
    if plan.chunks.is_empty() {
        return Ok(multisample);
    }
    let mut patched = Patched::default();
    for mut chunk in std::mem::take(&mut plan.chunks) {
        let realm = chunk.realm;
        stats.account(realm, chunk.bytes);
        let transfer = transfer_for(transfers, federation, capture, frame, realm)?;
        let context = federation.realm(realm);
        let mut lease = transfer.acquire()?;
        let dedicated = (chunk.bytes > lease.capacity())
            .then(|| create_staging(context, chunk.bytes))
            .transpose()?;
        let (staging, pointer) = match &dedicated {
            Some(staging) => {
                let mapped = check("vkMapMemory", unsafe {
                    context.device.map_memory(
                        staging.memory,
                        0,
                        vk::WHOLE_SIZE,
                        vk::MemoryMapFlags::empty(),
                    )
                })?;
                (staging.buffer, mapped.cast::<u8>())
            }
            None => (lease.buffer(), lease.memory()),
        };
        write_chunk(pointer, &chunk, contents, scene, patcher, &mut patched)?;
        if let Some(staging) = dedicated {
            unsafe { context.device.unmap_memory(staging.memory) };
            lease.defer(crate::transfer::Garbage::Buffer(staging.buffer));
            lease.defer(crate::transfer::Garbage::Memory(staging.memory));
        }
        let command = lease.command();
        record_chunk(
            &context.device,
            command,
            staging,
            &mut chunk,
            scene,
            &mut plan,
            contents,
            &mut lease,
        )?;
        lease.submit()?;
    }
    Ok(multisample)
}

#[derive(Default)]
struct Patched {
    buffers: BTreeMap<ObjectId, Vec<u8>>,
    memories: BTreeMap<ObjectId, crate::patch::MemorySegments>,
}

impl Patched {
    fn buffer_image<'a>(
        &'a mut self,
        patcher: &mut Patcher,
        buffer: ObjectId,
        data: &[u8],
    ) -> Result<&'a [u8], Error> {
        if let std::collections::btree_map::Entry::Vacant(entry) = self.buffers.entry(buffer) {
            entry.insert(patcher.patched_content(buffer, data)?);
        }
        Ok(self.buffers.get(&buffer).expect("patched image"))
    }

    fn memory(
        &mut self,
        patcher: &mut Patcher,
        memory: ObjectId,
        allocation: u64,
        ranges: &[lampas_model::vulkan::MemoryContentRange],
    ) -> Result<(), Error> {
        if self.memories.contains_key(&memory) {
            return Ok(());
        }
        let segments = patcher
            .memory_ranges_patched(memory, allocation, ranges)?
            .unwrap_or_default();
        self.memories.insert(memory, segments);
        Ok(())
    }

    fn memory_segment(&self, memory: ObjectId, index: usize) -> Option<&(u64, Vec<u8>)> {
        let segments = self.memories.get(&memory)?;
        if segments.is_empty() {
            return None;
        }
        segments.get(index)
    }
}

pub(crate) fn transfer_for<'a>(
    transfers: &'a mut [Option<crate::transfer::Transfer>],
    federation: &crate::federation::Federation,
    capture: &lampas_frame::Capture,
    frame: u32,
    realm: usize,
) -> Result<&'a mut crate::transfer::Transfer, Error> {
    if transfers[realm].is_none() {
        let context = federation.realm(realm);
        let (queue, family) = context.upload_queue(capture, frame)?;
        transfers[realm] = Some(crate::transfer::Transfer::create(
            context,
            queue,
            family,
            STAGING_CHUNK_BYTES,
            vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::STORAGE_BUFFER,
            true,
        )?);
    }
    Ok(transfers[realm]
        .as_mut()
        .expect("lampas upload transfer exists after creation"))
}

impl Plan {
    fn build(
        scene: &Scene,
        contents: &BTreeMap<ObjectId, ContentSnapshot>,
        warnings: &mut Vec<String>,
        excluded: &BTreeSet<ObjectId>,
    ) -> Result<Self, Error> {
        let mut plan = Self {
            chunks: Vec::new(),
            remaining_layers: BTreeMap::new(),
            layouts: BTreeMap::new(),
        };
        let mut chunk = Chunk::new();
        for memory_first in [true, false] {
            for (id, snapshot) in contents {
                if excluded.contains(id) {
                    continue;
                }
                let memory = matches!(snapshot.content, Content::Memory { .. });
                if memory != memory_first {
                    continue;
                }
                if !snapshot.is_complete() {
                    let reasons = snapshot
                        .completeness
                        .gaps
                        .iter()
                        .map(|gap| gap.describe())
                        .collect::<Vec<_>>()
                        .join("; ");
                    warnings.push(format!(
                    "resource #{id} was captured with incomplete content because {reasons}, so replay starts without it"
                ));
                    continue;
                }
                match &snapshot.content {
                    Content::Buffer { data, .. } => {
                        if data.is_empty() {
                            continue;
                        }
                        let size = scene
                            .buffer_sizes
                            .get(id)
                            .copied()
                            .ok_or(Error::MissingObject(id.raw()))?;
                        if data.len() as u64 > size {
                            return Err(Error::OverflowingContent {
                                resource: id.raw(),
                                captured: data.len() as u64,
                                available: size,
                            });
                        }
                        let mut offset = 0u64;
                        while offset < data.len() as u64 {
                            let size = (data.len() as u64 - offset).min(STAGING_CHUNK_BYTES);
                            push(
                                &mut plan,
                                &mut chunk,
                                scene,
                                Job::Buffer {
                                    buffer: *id,
                                    offset,
                                    size,
                                },
                                size,
                            )?;
                            offset += size;
                        }
                    }
                    Content::Image {
                        format,
                        extent,
                        source_samples,
                        layers,
                        ..
                    } => {
                        if *source_samples > 1 {
                            continue;
                        }
                        if layers.is_empty() {
                            continue;
                        }
                        let mut pieces = 0usize;
                        if !snapshot.layouts.is_empty() {
                            plan.layouts.insert(*id, snapshot.layouts.clone());
                        }
                        for (layer_index, layer) in layers.iter().enumerate() {
                            pieces += push_image_layer(
                                &mut plan,
                                &mut chunk,
                                scene,
                                *id,
                                *format,
                                *extent,
                                layer_index,
                                layer,
                            )?;
                        }
                        if pieces != 0 {
                            plan.remaining_layers.insert(*id, pieces);
                        }
                    }
                    Content::Memory { ranges, .. } => {
                        let allocation = scene.memory_size(*id)?;
                        for (index, range) in ranges.iter().enumerate() {
                            if range.data.is_empty() {
                                continue;
                            }
                            let end = range.offset.checked_add(range.data.len() as u64).ok_or(
                                Error::MemoryContentOverflow {
                                    memory: id.raw(),
                                    end: u64::MAX,
                                    allocation,
                                },
                            )?;
                            if end > allocation {
                                return Err(Error::MemoryContentOverflow {
                                    memory: id.raw(),
                                    end,
                                    allocation,
                                });
                            }
                            let mut written = 0u64;
                            while written < range.data.len() as u64 {
                                let size =
                                    (range.data.len() as u64 - written).min(STAGING_CHUNK_BYTES);
                                push(
                                    &mut plan,
                                    &mut chunk,
                                    scene,
                                    Job::Memory {
                                        memory: *id,
                                        range: index,
                                        memory_offset: range.offset + written,
                                        size,
                                    },
                                    size,
                                )?;
                                written += size;
                            }
                        }
                    }
                    Content::Alias { .. } => {
                        unreachable!(
                            "content aliases resolve to their source before replay planning"
                        )
                    }
                    Content::Sparse { .. } => {
                        unreachable!("sparse content materializes before replay planning")
                    }
                }
            }
        }
        if !chunk.is_empty() {
            plan.seal(&mut chunk);
        }
        Ok(plan)
    }

    fn seal(&mut self, chunk: &mut Chunk) {
        let sealed = std::mem::replace(chunk, Chunk::new());
        if !sealed.is_empty() {
            self.chunks.push(sealed);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn push_image_layer(
    plan: &mut Plan,
    chunk: &mut Chunk,
    scene: &Scene,
    image: ObjectId,
    format: lampas_image::PixelFormat,
    extent: [u32; 3],
    layer_index: usize,
    layer: &ContentLayer,
) -> Result<usize, Error> {
    let layer_geometry = layer_geometry(image, format, extent, layer)?;
    let geometry = layer_geometry.geometry;
    let layout = layer_geometry.layout;
    if geometry.bytes() == 0 {
        return Ok(0);
    }
    let row_pitch = u64::from(layer_geometry.row_pitch);
    let rows = u64::from(geometry.rows);
    let slices = geometry.slices;
    let copy_extent = geometry.copy_extent;
    let slice_bytes = row_pitch * rows;
    let row_scale = if layout.plane().is_some() {
        1
    } else {
        layout.subsample_height.max(1)
    };
    let depth_scale = layout.element_depth.max(1);
    let mut pieces = 0usize;
    if slice_bytes <= STAGING_CHUNK_BYTES {
        let per_job = (STAGING_CHUNK_BYTES / slice_bytes).max(1);
        let mut slice = 0u32;
        while slice < slices {
            let count = per_job.min(u64::from(slices - slice)) as u32;
            let z = slice * depth_scale;
            let depth = (count * depth_scale).min(copy_extent[2] - z);
            let data_offset = u64::from(slice) * slice_bytes;
            let data_size = u64::from(count) * slice_bytes;
            push(
                plan,
                chunk,
                scene,
                Job::Image {
                    image,
                    aspect: layer.aspect,
                    layer_index,
                    mip_level: layer.mip_level,
                    array_layer: layer.array_layer,
                    data_offset,
                    data_size,
                    offset: [0, 0, z],
                    extent: [copy_extent[0], copy_extent[1], depth],
                    row_length: layer_geometry.row_length,
                },
                data_size,
            )?;
            pieces += 1;
            slice += count;
        }
        return Ok(pieces);
    }
    let per_job_rows = (STAGING_CHUNK_BYTES / row_pitch).max(1);
    for slice in 0..slices {
        let z = slice * depth_scale;
        let depth = depth_scale.min(copy_extent[2] - z);
        let mut row = 0u32;
        while row < geometry.rows {
            let count = per_job_rows.min(u64::from(geometry.rows - row)) as u32;
            let y = row * row_scale;
            let height = (count * row_scale).min(copy_extent[1] - y);
            let data_offset = u64::from(slice) * slice_bytes + u64::from(row) * row_pitch;
            let data_size = u64::from(count) * row_pitch;
            push(
                plan,
                chunk,
                scene,
                Job::Image {
                    image,
                    aspect: layer.aspect,
                    layer_index,
                    mip_level: layer.mip_level,
                    array_layer: layer.array_layer,
                    data_offset,
                    data_size,
                    offset: [0, y, z],
                    extent: [copy_extent[0], height, depth],
                    row_length: layer_geometry.row_length,
                },
                data_size,
            )?;
            pieces += 1;
            row += count;
        }
    }
    Ok(pieces)
}

fn push(
    plan: &mut Plan,
    chunk: &mut Chunk,
    scene: &Scene,
    job: Job,
    size: u64,
) -> Result<(), Error> {
    let realm = scene.owner(job.object())?;
    if chunk.bytes != 0 && chunk.realm != realm {
        plan.seal(chunk);
    }
    if chunk.bytes != 0 && chunk.bytes + size > STAGING_CHUNK_BYTES {
        plan.seal(chunk);
    }
    chunk.realm = realm;
    chunk.push(job, size);
    if chunk.bytes >= STAGING_CHUNK_BYTES {
        plan.seal(chunk);
    }
    Ok(())
}

pub(crate) struct Staging {
    pub(crate) buffer: vk::Buffer,
    pub(crate) memory: vk::DeviceMemory,
}

pub(crate) fn create_staging(context: &Context, size: u64) -> Result<Staging, Error> {
    let info = vk::BufferCreateInfo::default()
        .size(size)
        .usage(vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::STORAGE_BUFFER)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let buffer = check("vkCreateBuffer", unsafe {
        context.device.create_buffer(&info, None)
    })?;
    let requirements = unsafe { context.device.get_buffer_memory_requirements(buffer) };
    let visible = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
    let preferred = context.find_memory_type(
        requirements.memory_type_bits,
        visible,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    );
    let fallback = context.find_memory_type(
        requirements.memory_type_bits,
        visible,
        vk::MemoryPropertyFlags::empty(),
    );
    let mut candidates: Vec<u32> = [preferred, fallback].into_iter().flatten().collect();
    candidates.dedup();
    for memory_type in candidates {
        let allocate = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size.max(1))
            .memory_type_index(memory_type);
        match unsafe { context.device.allocate_memory(&allocate, None) } {
            Ok(memory) => {
                check("vkBindBufferMemory", unsafe {
                    context.device.bind_buffer_memory(buffer, memory, 0)
                })?;
                return Ok(Staging { buffer, memory });
            }
            Err(_) => continue,
        }
    }
    unsafe { context.device.destroy_buffer(buffer, None) };
    Err(Error::MemoryType)
}

fn write_chunk(
    base: *mut u8,
    chunk: &Chunk,
    contents: &BTreeMap<ObjectId, ContentSnapshot>,
    scene: &Scene,
    patcher: &mut Patcher,
    patched: &mut Patched,
) -> Result<(), Error> {
    for (job, offset) in &chunk.jobs {
        let (source, length): (&[u8], usize) = match job {
            Job::Buffer {
                buffer,
                offset,
                size,
            } => {
                let snapshot = contents
                    .get(buffer)
                    .ok_or(Error::MissingObject(buffer.raw()))?;
                let Content::Buffer { data, .. } = &snapshot.content else {
                    return Err(Error::MissingContent(*buffer));
                };
                let start = *offset as usize;
                let left = data.len().saturating_sub(start);
                let length = left.min(*size as usize);
                let bytes = if patcher.needs(*buffer) {
                    let image = patched.buffer_image(patcher, *buffer, data)?;
                    &image[start..start + length]
                } else {
                    &data[start..start + length]
                };
                (bytes, length)
            }
            Job::Image {
                image,
                layer_index,
                data_offset,
                data_size,
                ..
            } => {
                let snapshot = contents
                    .get(image)
                    .ok_or(Error::MissingObject(image.raw()))?;
                let Content::Image { layers, .. } = &snapshot.content else {
                    return Err(Error::MissingContent(*image));
                };
                let layer = layers
                    .get(*layer_index)
                    .ok_or(Error::MissingContent(*image))?;
                let available = layer.data.len() as u64;
                let overflow = |captured: u64| Error::OverflowingContent {
                    resource: image.raw(),
                    captured,
                    available,
                };
                let start = usize::try_from(*data_offset).map_err(|_| overflow(*data_offset))?;
                let length = usize::try_from(*data_size).map_err(|_| overflow(*data_size))?;
                let end = start
                    .checked_add(length)
                    .ok_or_else(|| overflow(*data_offset))?;
                let bytes = layer
                    .data
                    .get(start..end)
                    .ok_or_else(|| overflow(*data_offset))?;
                (bytes, bytes.len())
            }
            Job::Memory {
                memory,
                range,
                memory_offset,
                size,
            } => {
                let snapshot = contents
                    .get(memory)
                    .ok_or(Error::MissingObject(memory.raw()))?;
                let Content::Memory { ranges, .. } = &snapshot.content else {
                    return Err(Error::MissingContent(*memory));
                };
                let allocation = scene.memory_size(*memory)?;
                patched.memory(patcher, *memory, allocation, ranges)?;
                let index = *range;
                let range = ranges.get(index).ok_or(Error::MissingContent(*memory))?;
                let start = memory_offset
                    .checked_sub(range.offset)
                    .ok_or(Error::MissingContent(*memory))? as usize;
                let left = range.data.len().saturating_sub(start);
                let length = left.min(*size as usize);
                let segment = patched
                    .memory_segment(*memory, index)
                    .filter(|(offset, data)| {
                        *offset == range.offset && data.len() == range.data.len()
                    });
                let bytes = match segment {
                    Some((_, data)) => &data[start..start + length],
                    None => &range.data[start..start + length],
                };
                (bytes, length)
            }
        };
        if length != 0 {
            unsafe {
                std::ptr::copy_nonoverlapping(source.as_ptr(), base.add(*offset as usize), length);
            }
        }
    }
    Ok(())
}

fn record_chunk(
    device: &ash::Device,
    command_buffer: vk::CommandBuffer,
    staging: vk::Buffer,
    chunk: &mut Chunk,
    scene: &mut Scene,
    plan: &mut Plan,
    contents: &BTreeMap<ObjectId, ContentSnapshot>,
    lease: &mut crate::transfer::Lease<'_>,
) -> Result<(), Error> {
    let mut prepared: Vec<ObjectId> = Vec::new();
    for (job, _) in &chunk.jobs {
        let Job::Image { image, .. } = job else {
            continue;
        };
        if prepared.contains(image) {
            continue;
        }
        prepared.push(*image);
        let Some(snapshot) = contents.get(image) else {
            continue;
        };
        let Content::Image { layers, .. } = &snapshot.content else {
            continue;
        };
        let mut aspects = Vec::new();
        for layer in layers {
            if !aspects.contains(&layer.aspect) {
                aspects.push(layer.aspect);
            }
        }
        for aspect in aspects {
            scene.ensure_layout(
                device,
                command_buffer,
                *image,
                &full_range(aspect),
                vk::ImageLayout::TRANSFER_DST_OPTIMAL.as_raw() as u32,
            )?;
        }
    }
    for (job, offset) in &chunk.jobs {
        match job {
            Job::Buffer {
                buffer,
                offset: source,
                size,
            } => {
                let handle = scene
                    .buffers
                    .get(buffer)
                    .copied()
                    .ok_or(Error::MissingObject(buffer.raw()))?;
                let region = vk::BufferCopy::default()
                    .src_offset(*offset)
                    .dst_offset(*source)
                    .size(*size);
                unsafe {
                    device.cmd_copy_buffer(command_buffer, staging, handle, &[region]);
                }
            }
            Job::Memory {
                memory,
                memory_offset,
                size,
                ..
            } => {
                let handle = scene.memory(*memory)?;
                let allocation = scene.memory_size(*memory)?;
                let external_handle_types = scene.memory_external_handle_types(*memory)?;
                let (alias, pad) = bind_alias(
                    device,
                    *memory,
                    handle,
                    *memory_offset,
                    *size,
                    allocation,
                    vk::BufferUsageFlags::TRANSFER_DST,
                    external_handle_types,
                )?;
                lease.defer(crate::transfer::Garbage::Buffer(alias));
                let region = vk::BufferCopy::default()
                    .src_offset(*offset)
                    .dst_offset(pad)
                    .size(*size);
                unsafe {
                    device.cmd_copy_buffer(command_buffer, staging, alias, &[region]);
                }
            }
            Job::Image {
                image,
                aspect,
                mip_level,
                array_layer,
                offset: image_offset,
                extent: image_extent,
                row_length,
                ..
            } => {
                let handle = scene
                    .images
                    .get(image)
                    .copied()
                    .ok_or(Error::MissingObject(image.raw()))?;
                let region = vk::BufferImageCopy::default()
                    .buffer_offset(*offset)
                    .buffer_row_length(*row_length)
                    .buffer_image_height(0)
                    .image_subresource(
                        vk::ImageSubresourceLayers::default()
                            .aspect_mask(aspect_flags(*aspect))
                            .mip_level(*mip_level)
                            .base_array_layer(*array_layer)
                            .layer_count(1),
                    )
                    .image_offset(vk::Offset3D {
                        x: image_offset[0] as i32,
                        y: image_offset[1] as i32,
                        z: image_offset[2] as i32,
                    })
                    .image_extent(vk::Extent3D {
                        width: image_extent[0],
                        height: image_extent[1],
                        depth: image_extent[2],
                    });
                unsafe {
                    device.cmd_copy_buffer_to_image(
                        command_buffer,
                        staging,
                        handle,
                        vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                        &[region],
                    );
                }
            }
        }
    }
    let mut uploaded = BTreeMap::new();
    for (job, _) in &chunk.jobs {
        if let Job::Image { image, .. } = job {
            *uploaded.entry(*image).or_insert(0usize) += 1;
        }
    }
    let mut completed: Vec<ObjectId> = Vec::new();
    for (image, count) in uploaded {
        let Some(remaining) = plan.remaining_layers.get_mut(&image) else {
            continue;
        };
        let Some(left) = remaining.checked_sub(count) else {
            continue;
        };
        *remaining = left;
        if left == 0 {
            completed.push(image);
        }
    }
    let mut finished = Vec::new();
    for image in completed {
        plan.remaining_layers.remove(&image);
        let Some(records) = plan.layouts.get(&image) else {
            continue;
        };
        finished.push((image, records.clone()));
    }
    for (image, records) in finished {
        for entry in &records {
            scene.ensure_layout(device, command_buffer, image, &entry.range, entry.layout)?;
        }
    }
    Ok(())
}

pub(crate) fn bind_alias(
    device: &ash::Device,
    memory: ObjectId,
    handle: vk::DeviceMemory,
    memory_offset: u64,
    size: u64,
    allocation: u64,
    usage: vk::BufferUsageFlags,
    external_handle_types: u32,
) -> Result<(vk::Buffer, u64), Error> {
    let mut pad = 0u64;
    for _ in 0..4 {
        let extent = size + pad;
        let mut external = vk::ExternalMemoryBufferCreateInfo::default().handle_types(
            vk::ExternalMemoryHandleTypeFlags::from_raw(external_handle_types),
        );
        let mut info = vk::BufferCreateInfo::default()
            .size(extent.max(1))
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        if external_handle_types != 0 {
            info = info.push_next(&mut external);
        }
        let buffer = check("vkCreateBuffer", unsafe {
            device.create_buffer(&info, None)
        })?;
        let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
        let alignment = requirements.alignment.max(1);
        let bind_offset = memory_offset - memory_offset % alignment;
        let bind_end =
            bind_offset
                .checked_add(requirements.size)
                .ok_or(Error::UnaliasableMemoryRange {
                    memory: memory.raw(),
                    offset: memory_offset,
                })?;
        if memory_offset - bind_offset == pad {
            if bind_end > allocation {
                unsafe { device.destroy_buffer(buffer, None) };
                return Err(Error::UnaliasableMemoryRange {
                    memory: memory.raw(),
                    offset: memory_offset,
                });
            }
            check("vkBindBufferMemory", unsafe {
                device.bind_buffer_memory(buffer, handle, bind_offset)
            })?;
            return Ok((buffer, pad));
        }
        pad = memory_offset - bind_offset;
        unsafe { device.destroy_buffer(buffer, None) };
    }
    Err(Error::UnaliasableMemoryRange {
        memory: memory.raw(),
        offset: memory_offset,
    })
}

pub(crate) fn full_range(aspect: ImageAspect) -> SubresourceRange {
    SubresourceRange {
        aspect: aspect_flag(aspect),
        base_mip_level: 0,
        level_count: REMAINING_MIP_LEVELS,
        base_array_layer: 0,
        layer_count: REMAINING_ARRAY_LAYERS,
    }
}

#[derive(Clone, Copy)]
pub(crate) struct LayerGeometry {
    pub geometry: SubresourceGeometry,
    pub layout: AspectLayout,
    pub row_pitch: u32,
    pub row_length: u32,
}

pub(crate) fn layer_geometry(
    image: ObjectId,
    format: lampas_image::PixelFormat,
    extent: [u32; 3],
    layer: &ContentLayer,
) -> Result<LayerGeometry, Error> {
    let layout = format
        .aspect_layout(layer.aspect)
        .ok_or(Error::UnreadableFormat {
            id: image,
            format: format.name(),
        })?;
    let geometry = layout.geometry(extent, layer.mip_level);
    let invalid = || Error::ContentGeometry {
        id: image,
        mip_level: layer.mip_level,
        array_layer: layer.array_layer,
        aspect: layer.aspect.name(),
    };
    if layer.row_pitch < geometry.row_bytes {
        return Err(invalid());
    }
    let row_pitch = u64::from(layer.row_pitch);
    let rows = u64::from(geometry.rows);
    let slices = u64::from(geometry.slices);
    let bytes = row_pitch
        .checked_mul(rows)
        .and_then(|value| value.checked_mul(slices))
        .ok_or_else(invalid)?;
    if bytes != layer.data.len() as u64 {
        return Err(invalid());
    }
    let row_length = if layer.row_pitch == geometry.row_bytes {
        0
    } else {
        let element_bytes = u64::from(layout.element_bytes);
        if element_bytes == 0 || row_pitch % element_bytes != 0 {
            return Err(invalid());
        }
        let blocks = row_pitch / element_bytes;
        let texels = if layout.plane.is_none() && format.is_compressed() {
            blocks
                .checked_mul(u64::from(layout.subsample_width))
                .ok_or_else(invalid)?
        } else {
            blocks
        };
        u32::try_from(texels).map_err(|_| invalid())?
    };
    Ok(LayerGeometry {
        geometry,
        layout,
        row_pitch: layer.row_pitch,
        row_length,
    })
}

pub(crate) fn upload_region(
    layer: &ContentLayer,
    offset: u64,
    geometry: LayerGeometry,
) -> vk::BufferImageCopy {
    vk::BufferImageCopy::default()
        .buffer_offset(offset)
        .buffer_row_length(geometry.row_length)
        .buffer_image_height(0)
        .image_subresource(
            vk::ImageSubresourceLayers::default()
                .aspect_mask(aspect_flags(layer.aspect))
                .mip_level(layer.mip_level)
                .base_array_layer(layer.array_layer)
                .layer_count(1),
        )
        .image_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
        .image_extent(vk::Extent3D {
            width: geometry.geometry.copy_extent[0],
            height: geometry.geometry.copy_extent[1],
            depth: geometry.geometry.copy_extent[2],
        })
}

pub(crate) fn align(value: u64) -> u64 {
    value.div_ceil(ALIGNMENT) * ALIGNMENT
}

fn aspect_flags(aspect: ImageAspect) -> vk::ImageAspectFlags {
    match aspect {
        ImageAspect::Color => vk::ImageAspectFlags::COLOR,
        ImageAspect::Depth => vk::ImageAspectFlags::DEPTH,
        ImageAspect::Stencil => vk::ImageAspectFlags::STENCIL,
        ImageAspect::Plane0 => vk::ImageAspectFlags::PLANE_0,
        ImageAspect::Plane1 => vk::ImageAspectFlags::PLANE_1,
        ImageAspect::Plane2 => vk::ImageAspectFlags::PLANE_2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content_layer(
        format: lampas_image::PixelFormat,
        aspect: ImageAspect,
        extent: [u32; 3],
        row_pitch: u32,
    ) -> ContentLayer {
        let layout = format.aspect_layout(aspect).unwrap();
        let geometry = layout.geometry(extent, 0);
        let bytes = u64::from(row_pitch) * u64::from(geometry.rows) * u64::from(geometry.slices);
        ContentLayer {
            mip_level: 0,
            array_layer: 0,
            sample: 0,
            aspect,
            row_pitch,
            data: vec![0u8; usize::try_from(bytes).unwrap()],
        }
    }

    #[test]
    fn layer_geometry_accepts_padded_rows_and_reports_buffer_row_lengths() {
        let format = lampas_image::PixelFormat::BC3UnormBlock;
        let layer = content_layer(format, ImageAspect::Color, [8, 8, 1], 48);
        let geometry = layer_geometry(ObjectId::from_raw(1), format, [8, 8, 1], &layer).unwrap();
        assert_eq!(geometry.geometry.row_bytes, 32);
        assert_eq!(geometry.row_pitch, 48);
        assert_eq!(geometry.row_length, 12);

        let format = lampas_image::PixelFormat::G8B8R82Plane420Unorm;
        let layer = content_layer(format, ImageAspect::Plane1, [8, 8, 1], 12);
        let geometry = layer_geometry(ObjectId::from_raw(2), format, [8, 8, 1], &layer).unwrap();
        assert_eq!(geometry.geometry.row_bytes, 8);
        assert_eq!(geometry.row_length, 6);

        let format = lampas_image::PixelFormat::R8G8B8A8Unorm;
        let layer = content_layer(format, ImageAspect::Color, [4, 3, 1], 20);
        let geometry = layer_geometry(ObjectId::from_raw(3), format, [4, 3, 1], &layer).unwrap();
        assert_eq!(geometry.row_length, 5);
    }

    #[test]
    fn layer_geometry_rejects_narrow_or_misaligned_padded_rows() {
        let format = lampas_image::PixelFormat::BC3UnormBlock;
        let mut layer = content_layer(format, ImageAspect::Color, [8, 8, 1], 48);
        layer.row_pitch = 16;
        layer.data.resize(16 * 2, 0);
        assert!(matches!(
            layer_geometry(ObjectId::from_raw(1), format, [8, 8, 1], &layer),
            Err(Error::ContentGeometry { .. })
        ));
        let mut layer = content_layer(format, ImageAspect::Color, [8, 8, 1], 48);
        layer.row_pitch = 40;
        assert!(matches!(
            layer_geometry(ObjectId::from_raw(1), format, [8, 8, 1], &layer),
            Err(Error::ContentGeometry { .. })
        ));
        let mut layer = content_layer(format, ImageAspect::Color, [8, 8, 1], 48);
        layer.data.pop();
        assert!(matches!(
            layer_geometry(ObjectId::from_raw(1), format, [8, 8, 1], &layer),
            Err(Error::ContentGeometry { .. })
        ));
    }

    #[test]
    fn aliased_start_contents_are_deferred_to_the_later_first_use() {
        let memory = ObjectId::from_raw(7);
        let schedule = defer_aliased_start_contents(vec![
            (ObjectId::from_raw(30), 540, memory, 4096, 8192),
            (ObjectId::from_raw(10), 263, memory, 4096, 12288),
            (ObjectId::from_raw(20), 300, memory, 16384, 32768),
            (ObjectId::from_raw(40), 600, memory, 24576, 32768),
        ]);
        assert_eq!(schedule.ids.len(), 2);
        assert!(schedule.ids.contains(&ObjectId::from_raw(30)));
        assert!(schedule.ids.contains(&ObjectId::from_raw(40)));
        assert_eq!(
            schedule.due(540),
            [ObjectId::from_raw(30)].into_iter().collect()
        );
        assert_eq!(
            schedule.due(600),
            [ObjectId::from_raw(30), ObjectId::from_raw(40)]
                .into_iter()
                .collect()
        );
    }

    #[test]
    fn disjoint_memory_ranges_upload_start_contents_immediately() {
        let memory = ObjectId::from_raw(7);
        let schedule = defer_aliased_start_contents(vec![
            (ObjectId::from_raw(10), 100, memory, 0, 4096),
            (ObjectId::from_raw(20), 200, memory, 4096, 8192),
            (
                ObjectId::from_raw(30),
                300,
                ObjectId::from_raw(8),
                4096,
                8192,
            ),
        ]);
        assert!(schedule.ids.is_empty());
        assert!(schedule.by_sequence.is_empty());
    }
}
