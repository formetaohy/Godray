use std::collections::BTreeMap;
use std::ffi::c_void;
use std::ptr::NonNull;

use lampas_core::ObjectId;
use lampas_model::metal as md;
use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::sel;
use objc2_metal::{
    MTLBlitCommandEncoder, MTLBuffer, MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandEncoder,
    MTLOrigin, MTLRegion, MTLResource, MTLSize, MTLStorageMode, MTLTensor, MTLTensorExtents,
    MTLTexture,
};

use super::hook;
use super::metadata;
use crate::layout;

const ALIGNMENT: u64 = 256;

fn align_up(value: u64, alignment: u64) -> u64 {
    value.div_ceil(alignment).saturating_mul(alignment)
}

struct BufferTask {
    id: ObjectId,
    pointer: usize,
    length: u64,
    staging_offset: u64,
}

struct TextureSliceTask {
    mip: u32,
    layer: u32,
    sample: u32,
    width: u32,
    height: u32,
    depth: u32,
    row_bytes: u32,
    rows: u32,
    slices: u32,
    padded_row: u64,
    bytes_per_image: u64,
    staging_offset: u64,
    offset: u64,
}

struct TextureTask {
    id: ObjectId,
    pointer: usize,
    slices: Vec<TextureSliceTask>,
    canonical_len: u64,
    cpu_read: bool,
    samples: u32,
}

struct TensorTask {
    id: ObjectId,
    pointer: usize,
    desc: md::TensorDesc,
    len: u64,
}

enum Task {
    Buffer(BufferTask),
    Texture(TextureTask),
    Tensor(TensorTask),
}

fn tensor_cpu_accessible(options: u64) -> bool {
    (options >> 4) & 0xf == 0
}

fn tensor_extents(values: &[u64]) -> Result<Retained<MTLTensorExtents>, String> {
    let values = values
        .iter()
        .map(|value| {
            isize::try_from(*value).map_err(|_| format!("Metal tensor extent {value} overflows"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let pointer = if values.is_empty() {
        std::ptr::null()
    } else {
        values.as_ptr()
    };
    unsafe {
        MTLTensorExtents::initWithRank_values(MTLTensorExtents::alloc(), values.len(), pointer)
    }
    .ok_or_else(|| "Metal tensor extents could not be created".to_owned())
}

fn read_tensor_content(task: &TensorTask) -> Result<Vec<u8>, String> {
    let tensor = unsafe { metadata::tensor(task.pointer as *mut AnyObject) };
    let len = usize::try_from(task.len)
        .map_err(|_| "Metal tensor snapshot length exceeds addressable memory".to_owned())?;
    let mut data = vec![0u8; len];
    let dimensions = tensor_extents(&task.desc.dimensions)?;
    let origin = tensor_extents(&vec![0; task.desc.dimensions.len()])?;
    let strides = task
        .desc
        .effective_strides()
        .ok_or_else(|| format!("Metal tensor {} has invalid strides", task.id.raw()))?;
    let strides = tensor_extents(&strides)?;
    let pointer = NonNull::new(data.as_mut_ptr().cast::<c_void>())
        .ok_or_else(|| "Metal tensor snapshot pointer is null".to_owned())?;
    unsafe {
        tensor.getBytes_strides_fromSliceOrigin_sliceDimensions(
            pointer,
            &strides,
            &origin,
            &dimensions,
        );
    }
    Ok(data)
}

pub struct Snapshot {
    pub contents: BTreeMap<ObjectId, Vec<u8>>,
    pub blockers: Vec<String>,
}

pub fn resource_content_bytes(kind: &md::ResourceKind) -> Option<u64> {
    match kind {
        md::ResourceKind::Buffer(desc) => Some(desc.length),
        md::ResourceKind::Texture(desc) => Some(
            layout::texture_layout(desc)
                .map(|slices| slices.iter().map(|slice| slice.len).sum())
                .unwrap_or(0),
        ),
        md::ResourceKind::Tensor(desc) => Some(desc.byte_len().unwrap_or(0)),
        _ => None,
    }
}

unsafe fn raw_command_buffer(queue: *mut AnyObject) -> *mut AnyObject {
    let imp = hook::original_imp("commandBuffer", queue);
    let call: unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject =
        unsafe { std::mem::transmute(imp) };
    unsafe { call(queue, sel!(commandBuffer)) }
}

unsafe fn raw_staging_buffer(
    device: *mut AnyObject,
    length: usize,
    options: usize,
) -> *mut AnyObject {
    let imp = hook::original_imp("newBufferWithLength:options:", device);
    let call: unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize) -> *mut AnyObject =
        unsafe { std::mem::transmute(imp) };
    unsafe { call(device, sel!(newBufferWithLength:options:), length, options) }
}

fn build_tasks(resources: &[(ObjectId, md::ResourceKind, usize)]) -> (Vec<Task>, Vec<String>) {
    let mut blockers = Vec::new();
    let mut tasks = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut staging_offset = 0u64;
    for &(id, ref kind, pointer) in resources {
        if !seen.insert(id) {
            continue;
        }
        match kind {
            md::ResourceKind::Buffer(desc) => {
                let length = desc.length;
                if length == 0 {
                    continue;
                }
                staging_offset = align_up(staging_offset, ALIGNMENT);
                let offset = staging_offset;
                staging_offset = align_up(staging_offset.saturating_add(length), ALIGNMENT);
                tasks.push(Task::Buffer(BufferTask {
                    id,
                    pointer,
                    length,
                    staging_offset: offset,
                }));
            }
            md::ResourceKind::Texture(desc) => {
                let slices = match layout::texture_layout(desc) {
                    Ok(slices) => slices,
                    Err(error) => {
                        blockers.push(format!(
                            "Metal texture {} is not captured: {error}",
                            id.raw()
                        ));
                        continue;
                    }
                };
                let cpu_read = desc.sample_count > 1;
                let samples = desc.sample_count.max(1);
                let mut slice_tasks = Vec::with_capacity(slices.len());
                let mut canonical_len = 0u64;
                for slice in slices {
                    if cpu_read {
                        slice_tasks.push(TextureSliceTask {
                            mip: slice.mip,
                            layer: slice.layer,
                            sample: slice.sample,
                            width: slice.width,
                            height: slice.height,
                            depth: slice.depth,
                            row_bytes: slice.row_bytes,
                            rows: slice.rows,
                            slices: slice.slices,
                            padded_row: 0,
                            bytes_per_image: 0,
                            staging_offset: 0,
                            offset: slice.offset,
                        });
                    } else {
                        let padded_row = align_up(u64::from(slice.row_bytes), ALIGNMENT);
                        let bytes_per_image = padded_row.saturating_mul(u64::from(slice.rows));
                        let read_len = bytes_per_image.saturating_mul(u64::from(slice.slices));
                        staging_offset = align_up(staging_offset, ALIGNMENT);
                        let offset = staging_offset;
                        staging_offset =
                            align_up(staging_offset.saturating_add(read_len), ALIGNMENT);
                        slice_tasks.push(TextureSliceTask {
                            mip: slice.mip,
                            layer: slice.layer,
                            sample: slice.sample,
                            width: slice.width,
                            height: slice.height,
                            depth: slice.depth,
                            row_bytes: slice.row_bytes,
                            rows: slice.rows,
                            slices: slice.slices,
                            padded_row,
                            bytes_per_image,
                            staging_offset: offset,
                            offset: slice.offset,
                        });
                    }
                    canonical_len = canonical_len.saturating_add(slice.len);
                }
                tasks.push(Task::Texture(TextureTask {
                    id,
                    pointer,
                    slices: slice_tasks,
                    canonical_len,
                    cpu_read,
                    samples,
                }));
            }
            md::ResourceKind::Tensor(desc) => {
                if !tensor_cpu_accessible(desc.resource_options) {
                    blockers.push(format!(
                        "Metal tensor {} has private or memoryless storage and is not captured",
                        id.raw()
                    ));
                    continue;
                }
                let Some(len) = desc.byte_len() else {
                    blockers.push(format!("Metal tensor {} has no valid layout", id.raw()));
                    continue;
                };
                if len == 0 {
                    continue;
                }
                tasks.push(Task::Tensor(TensorTask {
                    id,
                    pointer,
                    desc: desc.clone(),
                    len,
                }));
            }
            md::ResourceKind::IndirectCommandBuffer(_) => {}
            md::ResourceKind::AccelerationStructure(_) => {}
            md::ResourceKind::VisibleFunctionTable(_) => {}
            md::ResourceKind::IntersectionFunctionTable(_) => {}
            md::ResourceKind::Heap(_) => {}
            md::ResourceKind::Fence | md::ResourceKind::Event(_) => {}
        }
    }
    (tasks, blockers)
}

pub fn snapshot(
    device: *mut AnyObject,
    queue: *mut AnyObject,
    resources: &[(ObjectId, md::ResourceKind, usize)],
) -> Result<Snapshot, String> {
    let (tasks, blockers) = build_tasks(resources);
    if tasks.is_empty() {
        return Ok(Snapshot {
            contents: BTreeMap::new(),
            blockers,
        });
    }
    let mut total = 0u64;
    for task in &tasks {
        match task {
            Task::Buffer(task) => {
                total = total.max(task.staging_offset.saturating_add(task.length));
            }
            Task::Texture(task) => {
                for slice in &task.slices {
                    let read_len = slice
                        .bytes_per_image
                        .saturating_mul(u64::from(slice.slices));
                    total = total.max(slice.staging_offset.saturating_add(read_len));
                }
            }
            Task::Tensor(_) => {}
        }
    }
    if total == 0
        && !tasks.iter().any(|task| {
            matches!(task, Task::Texture(task) if task.cpu_read) || matches!(task, Task::Tensor(_))
        })
    {
        return Ok(Snapshot {
            contents: BTreeMap::new(),
            blockers,
        });
    }
    let total_usize = usize::try_from(total)
        .map_err(|_| format!("Metal capture snapshot size {total} exceeds addressable memory"))?;
    let staging = if total > 0 {
        let staging_pointer = unsafe { raw_staging_buffer(device, total_usize, 0) };
        if staging_pointer.is_null() {
            return Err(format!(
                "Metal capture could not allocate a {total_usize}-byte staging buffer"
            ));
        }
        Some(unsafe {
            Retained::from_raw(staging_pointer as *mut ProtocolObject<dyn MTLBuffer>)
                .ok_or_else(|| "Metal staging buffer pointer is null".to_owned())?
        })
    } else {
        None
    };
    let command_buffer_pointer = unsafe { raw_command_buffer(queue) };
    if command_buffer_pointer.is_null() {
        return Err("Metal capture could not create a snapshot command buffer".to_owned());
    }
    let command_buffer: Retained<ProtocolObject<dyn MTLCommandBuffer>> = unsafe {
        Retained::retain(command_buffer_pointer as *mut ProtocolObject<dyn MTLCommandBuffer>)
            .ok_or_else(|| "Metal snapshot command buffer pointer is null".to_owned())?
    };
    let encoder: Retained<ProtocolObject<dyn MTLBlitCommandEncoder>> = command_buffer
        .blitCommandEncoder()
        .ok_or_else(|| "Metal capture could not create a blit encoder for snapshots".to_owned())?;
    for task in &tasks {
        match task {
            Task::Buffer(task) => {
                let staging = staging
                    .as_ref()
                    .expect("staged tasks allocated a staging buffer");
                let source = unsafe { metadata::buffer(task.pointer as *mut AnyObject) };
                unsafe {
                    encoder.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                        source,
                        0,
                        staging,
                        task.staging_offset as usize,
                        task.length as usize,
                    );
                }
            }
            Task::Texture(task) if task.cpu_read => {
                let texture = unsafe { metadata::texture(task.pointer as *mut AnyObject) };
                if texture.storageMode() != MTLStorageMode::Shared {
                    return Err(format!(
                        "Metal multisample texture {} is not shared, so its samples cannot be read back",
                        task.id.raw()
                    ));
                }
                for layer in task
                    .slices
                    .iter()
                    .map(|slice| slice.layer)
                    .collect::<std::collections::BTreeSet<_>>()
                {
                    unsafe { encoder.synchronizeTexture_slice_level(texture, layer as usize, 0) };
                }
            }
            Task::Texture(task) => {
                let staging = staging
                    .as_ref()
                    .expect("staged tasks allocated a staging buffer");
                let texture = unsafe { metadata::texture(task.pointer as *mut AnyObject) };
                for slice in &task.slices {
                    let image_stride = if slice.slices > 1 {
                        slice.bytes_per_image as usize
                    } else {
                        0
                    };
                    unsafe {
                        encoder
                            .copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage(
                                texture,
                                slice.layer as usize,
                                slice.mip as usize,
                                MTLOrigin { x: 0, y: 0, z: 0 },
                                MTLSize {
                                    width: slice.width as usize,
                                    height: slice.height as usize,
                                    depth: slice.depth as usize,
                                },
                                staging,
                                slice.staging_offset as usize,
                                slice.padded_row as usize,
                                image_stride,
                            );
                    }
                }
            }
            Task::Tensor(_) => {}
        }
    }
    encoder.endEncoding();
    command_buffer.commit();
    command_buffer.waitUntilCompleted();
    let status = command_buffer.status();
    if status != MTLCommandBufferStatus::Completed {
        let detail = command_buffer
            .error()
            .map(|error| error.localizedDescription().to_string())
            .unwrap_or_else(|| format!("status {}", status.0));
        return Err(format!(
            "Metal capture snapshot command buffer failed: {detail}"
        ));
    }
    let staging_bytes = match staging.as_ref() {
        Some(staging) => {
            let contents_pointer = staging.contents().as_ptr() as *const u8;
            if contents_pointer.is_null() {
                return Err("Metal staging buffer has no CPU contents".to_owned());
            }
            Some(unsafe { std::slice::from_raw_parts(contents_pointer, total_usize) })
        }
        None => None,
    };
    let mut contents = BTreeMap::new();
    for task in &tasks {
        match task {
            Task::Buffer(task) => {
                let staging_bytes = staging_bytes.expect("staged tasks allocated a staging buffer");
                let start = usize::try_from(task.staging_offset)
                    .map_err(|_| "Metal snapshot offset overflow".to_owned())?;
                let len = usize::try_from(task.length)
                    .map_err(|_| "Metal snapshot length overflow".to_owned())?;
                let end = start
                    .checked_add(len)
                    .ok_or_else(|| "Metal snapshot range overflow".to_owned())?;
                let data = staging_bytes
                    .get(start..end)
                    .ok_or_else(|| "Metal snapshot staging range is truncated".to_owned())?;
                contents.insert(task.id, data.to_vec());
            }
            Task::Texture(task) if task.cpu_read => {
                let data = read_multisample_texture(task)?;
                contents.insert(task.id, data);
            }
            Task::Texture(task) => {
                let staging_bytes = staging_bytes.expect("staged tasks allocated a staging buffer");
                let len = usize::try_from(task.canonical_len)
                    .map_err(|_| "Metal texture snapshot length overflow".to_owned())?;
                let mut data = Vec::with_capacity(len);
                for slice in &task.slices {
                    let base = usize::try_from(slice.staging_offset)
                        .map_err(|_| "Metal texture snapshot offset overflow".to_owned())?;
                    let padded_row = usize::try_from(slice.padded_row)
                        .map_err(|_| "Metal texture row stride overflow".to_owned())?;
                    let bytes_per_image = usize::try_from(slice.bytes_per_image)
                        .map_err(|_| "Metal texture image stride overflow".to_owned())?;
                    let row_bytes = slice.row_bytes as usize;
                    for z in 0..slice.slices as usize {
                        for row in 0..slice.rows as usize {
                            let start = base
                                .checked_add(z.saturating_mul(bytes_per_image))
                                .and_then(|value| value.checked_add(row.saturating_mul(padded_row)))
                                .ok_or_else(|| {
                                    "Metal texture snapshot offset overflow".to_owned()
                                })?;
                            let end = start.checked_add(row_bytes).ok_or_else(|| {
                                "Metal texture snapshot offset overflow".to_owned()
                            })?;
                            let row_data = staging_bytes.get(start..end).ok_or_else(|| {
                                "Metal texture snapshot staging range is truncated".to_owned()
                            })?;
                            data.extend_from_slice(row_data);
                        }
                    }
                }
                if data.len() != len {
                    return Err(format!(
                        "Metal texture snapshot produced {} bytes, expected {len}",
                        data.len()
                    ));
                }
                contents.insert(task.id, data);
            }
            Task::Tensor(task) => {
                let data = read_tensor_content(task)?;
                contents.insert(task.id, data);
            }
        }
    }
    Ok(Snapshot { contents, blockers })
}

fn read_multisample_texture(task: &TextureTask) -> Result<Vec<u8>, String> {
    let texture = unsafe { metadata::texture(task.pointer as *mut AnyObject) };
    let len = usize::try_from(task.canonical_len)
        .map_err(|_| "Metal multisample texture snapshot length overflow".to_owned())?;
    let mut data = vec![0u8; len];
    let layers: std::collections::BTreeSet<u32> =
        task.slices.iter().map(|slice| slice.layer).collect();
    for layer in layers {
        let Some(first) = task.slices.iter().find(|slice| slice.layer == layer) else {
            continue;
        };
        let width = first.width as usize;
        let height = first.height as usize;
        if width == 0 || height == 0 || !(first.row_bytes as usize).is_multiple_of(width) {
            return Err(format!(
                "Metal multisample texture {} has an invalid row size",
                task.id.raw()
            ));
        }
        let pixel_bytes = first.row_bytes as usize / width;
        let samples = task.samples as usize;
        let interleaved_row = first
            .row_bytes
            .checked_mul(task.samples)
            .ok_or_else(|| "Metal multisample texture row overflow".to_owned())?
            as usize;
        let layer_bytes = interleaved_row
            .checked_mul(height)
            .ok_or_else(|| "Metal multisample texture layer overflow".to_owned())?;
        let mut interleaved = vec![0u8; layer_bytes];
        let pointer = NonNull::new(interleaved.as_mut_ptr().cast::<c_void>())
            .ok_or_else(|| "Metal multisample texture read pointer is null".to_owned())?;
        unsafe {
            texture.getBytes_bytesPerRow_bytesPerImage_fromRegion_mipmapLevel_slice(
                pointer,
                interleaved_row,
                layer_bytes,
                MTLRegion {
                    origin: MTLOrigin { x: 0, y: 0, z: 0 },
                    size: MTLSize {
                        width,
                        height,
                        depth: 1,
                    },
                },
                0,
                layer as usize,
            );
        }
        for slice in task.slices.iter().filter(|slice| slice.layer == layer) {
            let base = usize::try_from(slice.offset)
                .map_err(|_| "Metal multisample texture snapshot offset overflow".to_owned())?;
            let sample = slice.sample as usize;
            if sample >= samples {
                return Err(format!(
                    "Metal multisample texture {} sample {sample} exceeds {samples} samples",
                    task.id.raw()
                ));
            }
            for y in 0..height {
                for x in 0..width {
                    let source = ((y * width + x) * samples + sample) * pixel_bytes;
                    let destination = base + (y * width + x) * pixel_bytes;
                    let end = source
                        .checked_add(pixel_bytes)
                        .ok_or_else(|| "Metal multisample texture source overflow".to_owned())?;
                    let target_end = destination.checked_add(pixel_bytes).ok_or_else(|| {
                        "Metal multisample texture destination overflow".to_owned()
                    })?;
                    let source_bytes = interleaved.get(source..end).ok_or_else(|| {
                        "Metal multisample texture readback staging range is truncated".to_owned()
                    })?;
                    let target = data.get_mut(destination..target_end).ok_or_else(|| {
                        "Metal multisample texture snapshot range overflow".to_owned()
                    })?;
                    target.copy_from_slice(source_bytes);
                }
            }
        }
    }
    Ok(data)
}
